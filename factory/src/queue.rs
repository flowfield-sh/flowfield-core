//! Resource ownership and arrival order are transactional. Only the supervisor's
//! existing per-run OS lock tells us whether a process is still alive.
use crate::{db, model::name};
use anyhow::{Result, ensure};
use rusqlite::{OptionalExtension, params};
use std::{
    fs::{File, TryLockError},
    path::Path,
};

pub enum Claim {
    Granted,
    Waiting(usize, Option<String>),
}

fn live(home: &Path, id: &str) -> Result<bool> {
    name(id)?;
    let f = File::open(home.join("runs").join(id).join("owner"))?;
    match f.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(e)) => Err(e.into()),
    }
}

pub fn claim(home: &Path, key: &str, run: &str, step: &str) -> Result<Claim> {
    name(key)?;
    db::write(home, |tx, p| {
        let existing = tx
            .query_row(
                "SELECT ticket FROM resource_queue WHERE project=? AND id=? AND step=?",
                [p, run, step],
                |row| row.get::<_, i64>(0),
            )
            .optional()?;
        let mine = match existing {
            Some(ticket) => ticket,
            None => tx.query_row(
                "INSERT INTO resource_queue(project,resource,id,step)
                 VALUES (?,?,?,?) RETURNING ticket",
                [p, key, run, step],
                |row| row.get(0),
            )?,
        };
        loop {
            let (ticket, id, held): (i64, String, bool) = tx.query_row(
                "SELECT ticket,id,held FROM resource_queue
                 WHERE project=? AND resource=? ORDER BY ticket LIMIT 1",
                [p, key],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            if ticket == mine {
                ensure!(!held, "resource already reserved");
                tx.execute("UPDATE resource_queue SET held=1 WHERE ticket=?", [mine])?;
                return Ok(Claim::Granted);
            }
            if id != run && !live(home, &id)? {
                // A dead waiter never launched a worker. A dead holder may have.
                ensure!(
                    !held,
                    "resource {key} still reserved by interrupted run {id}. Check its workers before recovery"
                );
                tx.execute(
                    "DELETE FROM resource_queue WHERE ticket=? AND held=0",
                    [ticket],
                )?;
                continue;
            }
            // Reap dead waiters ahead of this ticket even while a live holder remains.
            if held {
                let waiting = db::strings(
                    tx,
                    "SELECT DISTINCT id FROM resource_queue WHERE project=? AND resource=? AND held=0 AND ticket<?",
                    params![p, key, mine],
                )?;
                for other in waiting {
                    if other != run && !live(home, &other)? {
                        tx.execute(
                            "DELETE FROM resource_queue
                             WHERE project=? AND resource=? AND id=? AND held=0",
                            [p, key, &other],
                        )?;
                    }
                }
            }
            let ahead: usize = tx.query_row(
                "SELECT count(*) FROM resource_queue
                 WHERE project=? AND resource=? AND ticket<? AND held=0",
                params![p, key, mine],
                |row| row.get(0),
            )?;
            return Ok(Claim::Waiting(ahead + 1, held.then_some(id)));
        }
    })
}
