//! The store marker identifies the Rust storage family. SQLite user_version
//! advances transactionally; no filesystem edit is part of a schema change.
use super::*;
use std::os::unix::fs::OpenOptionsExt;

const BASELINE: u32 = 4;
// Append one SQL file per published transition. Never synthesize migrations for
// previous development layouts. The first release uses the baseline directly.
const CHANGES: &[&str] = &[];
pub const CURRENT: u32 = BASELINE + CHANGES.len() as u32;

pub fn lease(root: &Path, key: &str, exclusive: bool) -> Result<fs::File> {
    let guard = fs::File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join("locks").join(key))?;
    if exclusive {
        guard
            .try_lock()
            .context("store in use. Finish active commands before maintenance")?
    } else {
        guard
            .try_lock_shared()
            .context("store maintenance in progress. Retry when finished")?
    }
    Ok(guard)
}

fn integrity(db: &Connection) -> Result<()> {
    let result: String = db.query_row("PRAGMA integrity_check", [], |r| r.get(0))?;
    ensure!(result == "ok", "database integrity check failed: {result}");
    ensure!(
        !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "database contains broken references"
    );
    Ok(())
}

fn upgrade(root: &Path, db: &mut Connection, changes: &[&str], check: bool) -> Result<Value> {
    let from = version(db)?;
    let to = BASELINE + changes.len() as u32;
    ensure!(
        (BASELINE..=to).contains(&from),
        "unsupported database version {from}. This build reads {BASELINE} through {to}"
    );
    integrity(db)?;
    let busy:u64=db.query_row("SELECT count(*) FROM runs WHERE state IN ('running','queued','interrupted') AND NOT EXISTS (SELECT 1 FROM records WHERE records.project=runs.project AND kind='reconciled' AND key=runs.id)",[],|r|r.get(0))?;
    let mut info =
        json!({"current":from,"target":to,"pending":to-from,"active_or_unreconciled":busy});
    if check || from == to {
        return Ok(info);
    }
    ensure!(busy == 0, "finish or reconcile work before upgrading");
    let backup = root.join(format!("history-v{from}-{}.sqlite3", id()));
    let backup_name = backup.to_str().context("backup path must be UTF-8")?;
    db.execute("VACUUM INTO ?1", [backup_name])?;
    let snapshot = Connection::open_with_flags(&backup, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    integrity(&snapshot)?;
    ensure!(version(&snapshot)? == from, "unexpected backup version");
    fs::File::open(&backup)?.sync_all()?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Exclusive)?;
    ensure!(version(&tx)? == from, "concurrent migration");
    for (offset, sql) in changes.iter().enumerate().skip((from - BASELINE) as usize) {
        tx.execute_batch(sql)?;
        ensure!(
            !tx.is_autocommit(),
            "migration must stay inside the upgrade transaction"
        );
        tx.pragma_update(None, "user_version", BASELINE + 1 + offset as u32)?;
    }
    integrity(&tx)?;
    tx.commit()?;
    info["backup"] = json!(backup);
    info["previous"] = json!(from);
    info["current"] = json!(to);
    info["pending"] = json!(0);
    Ok(info)
}

pub fn run(root: &Path, check: bool) -> Result<Value> {
    ensure!(
        fs::read(root.join(GUARD)).context("choose an existing Rust store")? == super::MARKER,
        "unsupported store format"
    );
    let _guard = lease(root, "database", !check)?;
    let mut db = connect(root, false)?;
    upgrade(root, &mut db, CHANGES, check)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn migration_is_checked_atomic_and_recoverable() {
        let d = tempfile::tempdir().unwrap();
        let root = &d.path().canonicalize().unwrap();
        let mut db = connect(root, true).unwrap();
        db.execute_batch(include_str!("../schema.sql")).unwrap();
        db.pragma_update(None, "user_version", BASELINE).unwrap();
        db.execute_batch("INSERT INTO projects VALUES ('example')")
            .unwrap();
        let add = "ALTER TABLE projects ADD COLUMN label TEXT";
        assert_eq!(upgrade(root, &mut db, &[add], true).unwrap()["pending"], 1);
        assert!(!root.read_dir().unwrap().any(|e| {
            e.unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with("history-v")
        }));
        assert!(upgrade(root, &mut db, &[add, "INVALID SQL"], false).is_err());
        assert_eq!(version(&db).unwrap(), BASELINE);
        let v = upgrade(
            root,
            &mut db,
            &[add, "UPDATE projects SET label=project"],
            false,
        )
        .unwrap();
        assert_eq!(version(&db).unwrap(), BASELINE + 2);
        let backup = Connection::open(v["backup"].as_str().unwrap()).unwrap();
        assert_eq!(version(&backup).unwrap(), BASELINE);
        assert_eq!(
            strings(&backup, "SELECT project FROM projects", []).unwrap(),
            ["example"]
        );
        assert_eq!(
            strings(&db, "SELECT label FROM projects", []).unwrap(),
            ["example"]
        );
        assert!(upgrade(root, &mut db, &[], false).is_err());
    }
}
