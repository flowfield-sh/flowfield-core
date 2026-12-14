//! Disposable query index. Run checkpoints and artifact files remain authoritative.
use crate::{dashboard, model::*, store::*, stream};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, TransactionBehavior, params};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, os::unix::fs::MetadataExt, path::Path, time::Duration};

pub fn open(home: &Path) -> Result<Connection> {
    let path = home.join("history.sqlite3");
    ensure!(!path.is_symlink(), "invalid history path");
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_secs(10))?;
    db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF;")?;
    let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    ensure!(version <= 1, "history index needs a newer Flowfield");
    if version == 0 {
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
        BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS runs (
          project TEXT NOT NULL, id TEXT NOT NULL, stamp TEXT NOT NULL, created INTEGER NOT NULL,
          state TEXT NOT NULL, search TEXT NOT NULL, summary TEXT NOT NULL, PRIMARY KEY(project,id)
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS recent ON runs(created DESC,id,project);
        CREATE INDEX IF NOT EXISTS project_history ON runs(project,created DESC,id);
        CREATE INDEX IF NOT EXISTS inbox ON runs(state,created DESC,id);
        CREATE TABLE IF NOT EXISTS attempts (
          project TEXT NOT NULL, id TEXT NOT NULL, ordinal INTEGER NOT NULL,
          tokens INTEGER, cached INTEGER, reported REAL, estimated REAL, detail TEXT NOT NULL,
          PRIMARY KEY(project,id,ordinal), FOREIGN KEY(project,id) REFERENCES runs ON DELETE CASCADE
        ) WITHOUT ROWID;
        PRAGMA user_version=1; COMMIT;",
        )?;
    }
    Ok(db)
}
fn sync_project(db: &Connection, home: &Path, project: &str) -> Result<()> {
    let mut streams: HashMap<String, Vec<String>> = HashMap::new();
    if home.join("streams").try_exists()? {
        for name in stream::names(home)? {
            let ids: Vec<String> = read(&home.join("streams").join(format!("{name}.json")))?;
            for id in ids {
                streams.entry(id).or_default().push(name.clone());
            }
        }
    }
    let mut previous: HashMap<String, String> = db
        .prepare("SELECT id,stamp FROM runs WHERE project=?")?
        .query_map([project], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let rates = blake3::hash(include_bytes!("prices.json"));
    let mut insert = db.prepare_cached("INSERT OR REPLACE INTO runs VALUES (?,?,?,?,?,?,?)")?;
    let mut attempt = db.prepare_cached("INSERT INTO attempts VALUES (?,?,?,?,?,?,?,?)")?;
    for entry in fs::read_dir(home.join("runs"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let meta = match fs::symlink_metadata(entry.path().join("run.json")) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        ensure!(meta.is_file(), "invalid run record");
        let key = entry.file_name();
        let id = key.to_str().context("run ID")?;
        let names = streams.remove(id).unwrap_or_default();
        let stamp = format!(
            "{}:{}:{}:{}:{}:{rates}:{names:?}",
            meta.ino(),
            meta.len(),
            meta.mtime(),
            meta.mtime_nsec(),
            meta.ctime_nsec()
        );
        if previous.remove(id).as_ref() == Some(&stamp) {
            continue;
        }
        let r = load(home, id)?;
        let mut row = dashboard::summarize(&r, now())?;
        row["streams"] = json!(names);
        row["project"] = json!((!project.is_empty()).then_some(project));
        let data = row["attempts"].take();
        let label = if project.is_empty() {
            "Default"
        } else {
            project
        };
        let search = json!([
            r.plan.title,
            id,
            label,
            row["questions"],
            names,
            row["failed"]
        ])
        .to_string()
        .to_lowercase();
        insert.execute(params![
            project,
            id,
            stamp,
            r.created_ms,
            r.state.to_string(),
            search,
            row.to_string()
        ])?;
        for (i, a) in data.as_array().context("attempts")?.iter().enumerate() {
            let usage = &a["usage"];
            let session = &a["session"];
            attempt.execute(params![
                project,
                id,
                i,
                usage["total"].as_f64(),
                usage["cached"].as_f64(),
                session["reported_usd"].as_f64(),
                session["api_estimate"]["usd"].as_f64(),
                a.to_string()
            ])?;
        }
    }
    for id in previous.keys() {
        db.execute(
            "DELETE FROM runs WHERE project=? AND id=?",
            params![project, id],
        )?;
    }
    Ok(())
}
pub fn refresh(db: &mut Connection, home: &Path) -> Result<Value> {
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut names = vec![];
    let mut recipes = vec![];
    sync_project(&tx, home, "")?;
    dashboard::recipes(home, None, None, &mut recipes)?;
    let projects = home.join("projects");
    if projects.try_exists()? {
        ensure!(
            projects.symlink_metadata()?.is_dir(),
            "invalid projects directory"
        );
        for entry in fs::read_dir(projects)? {
            let entry = entry?;
            let dir = entry.path();
            if !entry.file_type()?.is_dir() || !dir.join("runs").try_exists()? {
                continue;
            }
            ensure!(
                dir.join("runs").symlink_metadata()?.is_dir(),
                "invalid runs directory"
            );
            let key = entry.file_name();
            let project = key.to_str().context("project")?;
            name(project)?;
            sync_project(&tx, &dir, project)?;
            names.push(project.to_owned());
            dashboard::recipes(&dir, Some(project), None, &mut recipes)?;
        }
    }
    names.sort();
    tx.execute(
        "DELETE FROM runs WHERE project<>'' AND project NOT IN (SELECT value FROM json_each(?))",
        [json!(names).to_string()],
    )?;
    tx.commit()?;
    Ok(json!({"names":names,"recipes":recipes}))
}
const FILTER: &str = " WHERE (?1='*' OR project=?1) AND (?2='' OR state=?2)
  AND NOT EXISTS (SELECT 1 FROM json_each(?3) WHERE instr(search, value)=0)";
fn terms(q: &str) -> String {
    json!(q.to_lowercase().split_whitespace().collect::<Vec<_>>()).to_string()
}
pub fn list(root: &Path, home: &Path, project: &str, page: u32, q: &str) -> Result<Value> {
    ensure!(page > 0, "page must be positive");
    let mut db = open(root)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    sync_project(&tx, home, project)?;
    tx.commit()?;
    let mut stmt = db.prepare(&format!(
        "SELECT id FROM runs{FILTER} ORDER BY created DESC,id LIMIT 50 OFFSET ?4"
    ))?;
    let mut rows = vec![];
    for id in stmt.query_map(
        params![project, "", terms(q), u64::from(page - 1) * 50],
        |r| r.get::<_, String>(0),
    )? {
        rows.push(crate::summary(home, &load(home, &id?)?));
    }
    Ok(Value::Array(rows))
}
fn decode(s: String) -> Result<Value> {
    let mut r: Value = serde_json::from_str(&s)?;
    if matches!(r["state"].as_str(), Some("running" | "waiting" | "queued")) {
        r["elapsed"] = json!(now().saturating_sub(r["created"].as_u64().unwrap_or_default()));
    }
    Ok(r)
}
pub fn get(db: &Connection, project: &str, id: &str) -> Result<Value> {
    decode(
        db.query_row(
            "SELECT summary FROM runs WHERE project=? AND id=?",
            params![project, id],
            |r| r.get(0),
        )
        .context("Run unavailable")?,
    )
}
pub fn rows(
    db: &Connection,
    project: &str,
    state: &str,
    q: &str,
    offset: usize,
    size: i64,
) -> Result<Vec<Value>> {
    let mut stmt = db.prepare(&format!(
        "SELECT summary FROM runs{FILTER} ORDER BY created DESC,id,project LIMIT ?4 OFFSET ?5"
    ))?;
    stmt.query_map(params![project, state, terms(q), size, offset], |r| {
        r.get(0)
    })?
    .map(|r| decode(r?))
    .collect()
}
pub fn count(db: &Connection, project: &str, state: &str, q: &str) -> Result<usize> {
    Ok(db.query_row(
        &format!("SELECT count(*) FROM runs{FILTER}"),
        params![project, state, terms(q)],
        |r| r.get(0),
    )?)
}
pub fn with_attempts(db: &Connection, project: &str, rows: &mut [Value]) -> Result<()> {
    let mut stmt =
        db.prepare("SELECT detail FROM attempts WHERE project=? AND id=? ORDER BY ordinal")?;
    for row in rows {
        let values: Vec<_> = stmt
            .query_map(params![project, row["id"].as_str()], |r| {
                r.get::<_, String>(0)
            })?
            .map(|s| Ok(serde_json::from_str(&s?)?))
            .collect::<Result<_>>()?;
        row["attempts"] = Value::Array(values);
    }
    Ok(())
}
pub fn usage(
    db: &Connection,
    project: &str,
    n: usize,
    size: usize,
    runs: usize,
    waiting: usize,
) -> Result<Value> {
    let (total, stats): (usize, Value) = db.query_row(
        "SELECT count(*),count(tokens),sum(1.0*tokens),total(cached),
                count(reported),sum(reported),count(estimated),sum(estimated)
           FROM attempts WHERE ?1='*' OR project=?1",
        [project],
        |r| {
            let stats = json!({
                "runs":runs,"waiting":waiting,
                "measured":r.get::<_,usize>(1)?,"tokens":r.get::<_,Option<f64>>(2)?,
                "cached":r.get::<_,f64>(3)?,"priced":r.get::<_,usize>(4)?,
                "cost":r.get::<_,Option<f64>>(5)?,"estimated":r.get::<_,usize>(6)?,
                "api":r.get::<_,Option<f64>>(7)?
            });
            Ok((r.get(0)?, stats))
        },
    )?;
    let page = n.clamp(1, total.div_ceil(size).max(1));
    let mut stmt=db.prepare("SELECT summary,detail FROM attempts JOIN runs USING(project,id) WHERE ?1='*' OR project=?1 ORDER BY created DESC,id,project,ordinal LIMIT ?2 OFFSET ?3")?;
    let mut rows = vec![];
    for row in stmt.query_map(params![project, size, (page - 1) * size], |r| {
        Ok((r.get(0)?, r.get::<_, String>(1)?))
    })? {
        let (s, a) = row?;
        rows.push(json!({"run":crate::panel::brief(&decode(s)?),"attempt":serde_json::from_str::<Value>(&a)?}));
    }
    Ok(json!({"rows":rows,"page":page,"size":size,"total":total,"stats":stats}))
}
