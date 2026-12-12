//! Per-resource arrival order across independent supervisors in one store.
//! A waiter holds a ticket, never the resource. Losing a waiting process releases
//! its ticket lock. Losing an executing process still needs manual recovery.
use crate::{maintenance::Lease, model::name};
use anyhow::{Context, Result};
use std::{
    collections::HashMap,
    fs::{self, File, TryLockError},
    io::ErrorKind,
    path::{Path, PathBuf},
};

struct Ticket {
    _lock: File,
    path: PathBuf,
    number: u64,
}
impl Drop for Ticket {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}
#[derive(Default)]
pub struct Queue(HashMap<String, Ticket>);

pub enum Claim {
    Granted(Lease),
    Waiting(usize),
}

impl Queue {
    pub fn leave(&mut self, step: &str) {
        self.0.remove(step);
    }

    pub fn claim(&mut self, home: &Path, key: &str, run: &str, step: &str) -> Result<Claim> {
        name(key)?;
        let dir = home.join("locks").join("queue.d").join(key);
        fs::create_dir_all(&dir)?;
        let gate = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("gate"))?;
        gate.lock()?;
        let mine = self.0.get(step).map(|t| t.number);
        let mut ahead = 0;
        let mut last = 0;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if entry.file_name() == "gate" {
                continue;
            }
            let number = entry
                .file_name()
                .to_string_lossy()
                .parse::<u64>()
                .context("invalid resource ticket")?;
            if Some(number) == mine {
                continue;
            }
            let file = match File::open(entry.path()) {
                Ok(file) => file,
                Err(e) if e.kind() == ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            match file.try_lock() {
                Ok(()) => {
                    // No supervisor is waiting on this ticket anymore.
                    if let Err(e) = fs::remove_file(entry.path())
                        && e.kind() != ErrorKind::NotFound
                    {
                        return Err(e.into());
                    }
                    continue;
                }
                Err(TryLockError::WouldBlock) => {}
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
            last = last.max(number);
            if mine.is_none_or(|n| number < n) {
                ahead += 1;
            }
        }
        if ahead == 0
            && let Some(lease) = Lease::claim(home, key, run)?
        {
            self.leave(step);
            return Ok(Claim::Granted(lease));
        }
        if mine.is_none() {
            let number = last.checked_add(1).context("resource queue full")?;
            let path = dir.join(number.to_string());
            let file = File::create_new(&path)?;
            file.lock()?;
            self.0.insert(
                step.into(),
                Ticket {
                    _lock: file,
                    path,
                    number,
                },
            );
        }
        Ok(Claim::Waiting(ahead + 1))
    }
}
