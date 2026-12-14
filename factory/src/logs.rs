//! One bounded ring per pipe. Absolute cursors survive wraparound and finalization.
use crate::{engine::directory, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::fs::FileExt,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
};

// Separate readers keep the pipes open if a supervisor is lost. They cannot
// start a worker, classify a run as passed or schedule a successor.
#[derive(serde::Serialize, serde::Deserialize, Default)]
pub struct Receipt {
    pub discarded: u64,
    pub session: Option<crate::session::Session>,
    pub usage: Option<crate::agent::Usage>,
    pub error: Option<String>,
}

pub fn drain(file: &str, limit: u64, harness: Option<crate::agent::Harness>) -> Result<()> {
    ensure!(
        matches!(file, "stdout" | "stderr") && limit > 0,
        "invalid stream"
    );
    let dir = Path::new(".");
    ensure!(
        dir.join("files").symlink_metadata()?.is_dir(),
        "invalid log directory"
    );
    let mut receipt = Receipt::default();
    let mut input = io::stdin().lock();
    if let Some(h) = harness {
        let mut session = crate::session::Session::default();
        let parsed = crate::agent::parse_session(h, &mut input, &mut session);
        // A malformed event must not block a producer still writing the rest.
        io::copy(&mut input, &mut io::sink())?;
        receipt.session = Some(session);
        match parsed {
            Ok((text, usage)) => {
                receipt.usage = usage;
                File::create_new(dir.join("files/stdout"))?.write_all(text.as_bytes())?;
            }
            Err(error) => receipt.error = Some(format!("{error:#}")),
        }
    } else {
        receipt.discarded = capture(input, dir, file, limit)?;
    }
    save(&dir.join(format!("log-{file}.json")), &receipt)
}

pub fn start(
    dir: &Path,
    file: &str,
    limit: u64,
    harness: Option<crate::agent::Harness>,
    input: impl Into<Stdio>,
) -> Result<Child> {
    let mut cmd = Command::new(std::env::current_exe()?);
    cmd.arg("drain").arg(file).arg(limit.to_string());
    if let Some(h) = harness {
        cmd.arg(serde_json::to_value(h)?.as_str().context("harness")?);
    }
    Ok(cmd
        .current_dir(dir)
        .env_clear()
        .stdin(input)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?)
}

pub fn collect(dir: &Path, key: &str, out: &mut Outcome) -> Result<()> {
    let path = dir.join(format!("log-{key}.json"));
    let mut receipt: Receipt = read(&path)?;
    if let Some(mut session) = receipt.session.take() {
        session.version = out.session.take().and_then(|s| s.version);
        out.session = Some(session);
        out.usage = receipt.usage;
    }
    if receipt.discarded > 0 {
        out.discarded_bytes
            .insert(key.to_owned(), receipt.discarded);
    }
    if let Some(error) = receipt.error {
        if out.exit == Some(0) && out.note.is_empty() {
            anyhow::bail!("{error}")
        }
    } else {
        let path = file(&dir.join("files"), Path::new(key))?;
        out.files.insert(key.to_owned(), hash(&path)?);
    }
    Ok(())
}
pub fn cleanup(dir: &Path) {
    for k in [
        "live-stdout",
        "live-stderr",
        "log-stdout.json",
        "log-stderr.json",
    ] {
        let _ = fs::remove_file(dir.join(k));
    }
}

const HEADER: u64 = 16;
fn copy_range(f: &File, cap: u64, mut start: u64, end: u64, mut dest: impl Write) -> Result<()> {
    let mut buf = [0; 32768];
    while start < end {
        let i = start % cap;
        let n = (cap - i).min(end - start).min(buf.len() as u64) as usize;
        f.read_exact_at(&mut buf[..n], HEADER + i)?;
        dest.write_all(&buf[..n])?;
        start += n as u64;
    }
    Ok(())
}
pub fn capture(mut pipe: impl Read, dir: &Path, key: &str, cap: u64) -> Result<u64> {
    let path = dir.join(format!("live-{key}"));
    let result = (|| -> Result<u64> {
        let f = File::options()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)?;
        let mut buf = [0; 32768];
        let mut end = 0u64;
        loop {
            let n = pipe.read(&mut buf)?;
            if n == 0 {
                break;
            }
            end += n as u64;
            let data = &buf[n.saturating_sub(cap as usize)..n];
            let n = data.len() as u64;
            let i = (end - n) % cap;
            let (a, b) = data.split_at((cap - i).min(n) as usize);
            f.lock()?;
            f.write_all_at(a, HEADER + i)?;
            f.write_all_at(b, HEADER)?;
            f.write_all_at(&cap.to_le_bytes(), 0)?;
            f.write_all_at(&end.to_le_bytes(), 8)?;
            f.unlock()?;
        }
        let start = end.saturating_sub(cap);
        copy_range(
            &f,
            cap,
            start,
            end,
            File::create_new(dir.join("files").join(key))?,
        )?;
        Ok(start)
    })();
    // Even a full disk must not turn an otherwise healthy writer into a broken pipe.
    if result.is_err() {
        let _ = io::copy(&mut pipe, &mut io::sink());
    }
    result
}

fn chunk(
    cursor: Option<u64>,
    limit: u64,
    base: u64,
    end: u64,
    finished: bool,
    read: impl FnOnce(u64, &mut [u8]) -> Result<()>,
) -> Result<Value> {
    let requested = cursor.unwrap_or_else(|| end.saturating_sub(limit));
    let start = requested.max(base).min(end);
    let mut buf = vec![0; (end - start).min(limit) as usize];
    if !buf.is_empty() {
        read(start, &mut buf)?;
    }
    // Keep a partial UTF-8 code point for the next poll.
    if (!finished || start + (buf.len() as u64) < end)
        && let Err(e) = std::str::from_utf8(&buf)
        && e.error_len().is_none()
        && (e.valid_up_to() > 0 || buf.len() < limit as usize)
    {
        buf.truncate(e.valid_up_to());
    }
    let next = start + buf.len() as u64;
    Ok(
        json!({"text":String::from_utf8_lossy(&buf),"cursor":next,"discarded_bytes":base,"skipped_bytes":start.saturating_sub(cursor.unwrap_or(0)),"done":finished && next==end}),
    )
}
pub fn live(dir: &Path, key: &str, cursor: Option<u64>, limit: u64) -> Result<Value> {
    let f = match File::open(dir.join(format!("live-{key}"))) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return chunk(cursor, limit, 0, cursor.unwrap_or(0), false, |_, _| Ok(()));
        }
        Err(e) => return Err(e.into()),
    };
    f.lock_shared()?;
    if f.metadata()?.len() < HEADER {
        return chunk(cursor, limit, 0, 0, false, |_, _| Ok(()));
    }
    let mut b = [0; 8];
    f.read_exact_at(&mut b, 0)?;
    let cap = u64::from_le_bytes(b);
    ensure!(cap > 0, "invalid log header");
    f.read_exact_at(&mut b, 8)?;
    let end = u64::from_le_bytes(b);
    chunk(
        cursor,
        limit,
        end.saturating_sub(cap),
        end,
        false,
        |start, buf| copy_range(&f, cap, start, start + buf.len() as u64, buf),
    )
}
pub fn tail(
    home: &Path,
    id: &str,
    step: &str,
    key: &str,
    cursor: Option<u64>,
    bytes: u64,
) -> Result<Value> {
    ensure!(
        matches!(key, "stdout" | "stderr"),
        "choose stdout or stderr"
    );
    ensure!(
        (1..=1_048_576).contains(&bytes),
        "bytes must be 1 to 1048576"
    );
    name(step)?;
    let r = load(home, id)?;
    let d = directory(home, &r);
    let spec = r
        .plan
        .steps
        .iter()
        .find(|s| s.id == step)
        .context("unknown step")?;
    let result = r.results.get(step);
    if let Some(o) = result
        && o.files.contains_key(key)
    {
        let path = artifact_path(&d, &r, step, key)?;
        let f = File::open(path)?;
        let base = o.discarded_bytes.get(key).copied().unwrap_or(0);
        return chunk(
            cursor,
            bytes,
            base,
            base + f.metadata()?.len(),
            true,
            |start, buf| Ok(f.read_exact_at(buf, start - base)?),
        );
    }
    if result.map_or(r.state.active(), |o| o.state.active())
        && (!spec.command.is_empty() || spec.agent.is_some())
    {
        return live(&d.join("steps").join(step), key, cursor, bytes);
    }
    chunk(cursor, bytes, 0, cursor.unwrap_or(0), true, |_, _| Ok(()))
}
