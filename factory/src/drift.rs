//! Live review context is local to a controller. Never serialize a checkout
//! path into portable records, static reports, or an agent response.
use crate::{
    db,
    model::*,
    store::{git, working_tree},
};
use anyhow::{Result, ensure};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use std::{ffi::OsStr, os::unix::ffi::OsStrExt, path::Path};

fn commit(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn head(repo: &Path) -> Result<String> {
    let raw = git(
        repo,
        &["rev-parse", "--show-prefix", "--verify", "HEAD^{commit}"],
    )?;
    let sha = std::str::from_utf8(&raw)?.trim_end();
    let sha = sha.strip_prefix('\n').unwrap_or(sha);
    ensure!(commit(sha), "expected a Git checkout root");
    Ok(sha.into())
}

pub fn bind(tx: &Connection, p: &str, r: &Run, path: Option<&Path>) -> Result<()> {
    if let Some(path) = path {
        tx.execute(
            "INSERT INTO checkouts(project,id,path) VALUES(?,?,?)",
            params![p, r.id, path.as_os_str().as_bytes()],
        )?;
    } else if let Some(parent) = &r.parent {
        tx.execute("INSERT INTO checkouts(project,id,path) SELECT project,?,path FROM checkouts WHERE project=? AND id=?",
            [&r.id,p,parent])?;
    }
    Ok(())
}

/// An old run cannot identify its checkout by project name alone.
pub fn track(home: &Path, run: &Run, repo: &Path) -> Result<()> {
    ensure!(
        run.state == State::Waiting && commit(&run.source),
        "choose a pending commit review"
    );
    let path = repo.canonicalize()?;
    head(&path)?;
    let object = git(
        &path,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{}^{{commit}}", run.source),
        ],
    )?;
    ensure!(
        object.trim_ascii() == run.source.as_bytes(),
        "reviewed commit is missing"
    );
    db::write(home, |tx, p| {
        let n=tx.execute("INSERT INTO checkouts(project,id,path) SELECT project,id,? FROM runs WHERE project=? AND id=? AND state='waiting'
            ON CONFLICT(project,id) DO UPDATE SET path=excluded.path",
            params![path.as_os_str().as_bytes(),p,run.id])?;
        ensure!(n == 1, "review no longer waiting");
        Ok(())
    })
}

fn inspect(home: &Path, r: &Run) -> Result<Value> {
    let path: Option<Vec<u8>> = db::open(home)?
        .query_row(
            "SELECT path FROM checkouts WHERE project=? AND id=?",
            [db::scope(home)?.1, &r.id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(path) = path else {
        return Ok(
            json!({"status":"unlinked","warning":"This review has no linked checkout. Check the source before deciding."}),
        );
    };
    let repo = Path::new(OsStr::from_bytes(&path));
    if commit(&r.source) {
        let now = head(repo)?;
        let mut info = json!({"status":"current","reviewed":r.source,"head":now});
        if now != r.source {
            info["status"] = json!("changed");
            info["warning"] = json!(format!(
                "Reviewing {}. The checkout is now at {}.",
                &r.source[..8],
                &now[..8]
            ));
        }
        Ok(info)
    } else {
        ensure!(
            git(repo, &["rev-parse", "--show-prefix"])?
                .trim_ascii()
                .is_empty(),
            "checkout moved"
        );
        let now = working_tree(repo)?;
        let mut info = json!({"status":"current","reviewed":r.snapshot,"working":now});
        if now != r.snapshot {
            info["status"] = json!("changed");
            info["warning"] = json!("Tracked files have changed since this review began.");
        }
        Ok(info)
    }
}

pub fn status(home: &Path, r: &Run) -> Value {
    if r.state != State::Waiting || !(commit(&r.source) || r.source == "working (tracked only)") {
        return Value::Null;
    }
    inspect(home,r).unwrap_or_else(|_| json!({
        "status":"unavailable",
        "warning":"Could not check the current source. This decision applies to the saved snapshot."
    }))
}

pub fn revision(r: &Run, status: &Value) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(&(r, status))?)
        .to_hex()
        .to_string())
}
