//! One local database per controller home. Only an explicit project selects a namespace.
use crate::{history, model::*, store};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OpenFlags, OptionalExtension, TransactionBehavior, params};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

static ROOT: OnceLock<PathBuf> = OnceLock::new();
const FILE: &str = "history.sqlite3";
const GUARD: &str = ".store-version";
pub mod upgrade;
pub const VERSION: u32 = upgrade::CURRENT;
const MARKER: &[u8] = b"4\n";

pub fn scope(home: &Path) -> Result<(&Path, &str)> {
    let root = ROOT.get().context("missing controller home")?.as_path();
    if home == root {
        return Ok((root, ""));
    }
    let project = home
        .strip_prefix(root.join("projects"))?
        .to_str()
        .context("invalid project")?;
    name(project)?;
    Ok((root, project))
}

fn connect(root: &Path, create: bool) -> Result<Connection> {
    let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NOFOLLOW;
    if create {
        flags |= OpenFlags::SQLITE_OPEN_CREATE;
    }
    let db = Connection::open_with_flags(root.join(FILE), flags).context(
        "cannot open history.sqlite3. Restore the complete store from backup if missing",
    )?;
    db.busy_timeout(Duration::from_secs(15))?;
    db.execute_batch(
        "PRAGMA foreign_keys=ON; PRAGMA trusted_schema=OFF; PRAGMA synchronous=FULL;",
    )?;
    Ok(db)
}

fn version(db: &Connection) -> Result<u32> {
    Ok(db.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

pub fn open(home: &Path) -> Result<Connection> {
    let (root, _) = scope(home)?;
    let db = connect(root, false)?;
    ensure!(
        version(&db)? == VERSION,
        "unexpected database version. Check the store backup"
    );
    Ok(db)
}

pub fn initialize(root: &Path, home: &Path, verify: bool) -> Result<()> {
    ROOT.set(root.canonicalize()?)
        .map_err(|_| anyhow::anyhow!("controller already set"))?;
    let (root, project) = scope(home)?;
    if root == home
        && let Some(parent) = root
            .parent()
            .filter(|p| p.ends_with("projects"))
            .and_then(Path::parent)
    {
        ensure!(
            !parent.join(GUARD).try_exists()?,
            "this is a project directory. Use the controller home with --project NAME"
        );
    }
    if root != home {
        ensure!(
            !home.join(GUARD).try_exists()?,
            "project directory belongs to a separate controller"
        );
    }
    let guard = root.join(GUARD);
    let installed = guard.try_exists()?;
    let marker = MARKER;
    if installed {
        ensure!(fs::read(&guard)? == marker, "unsupported store version");
    }
    let mut db = connect(root, !installed && !verify)?;
    if !installed && !verify {
        // Serialize first use, including the journal mode switch, across CLI processes.
        let gate = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("locks/storage.init"))?;
        gate.lock()?;
        if version(&db)? == 0 {
            ensure!(
                !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| r
                    .get::<_, bool>(0))?,
                "expected an empty history database"
            );
            db.execute_batch("PRAGMA journal_mode=WAL;")?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(include_str!("schema.sql"))?;
            tx.pragma_update(None, "user_version", VERSION)?;
            tx.execute("INSERT INTO projects VALUES ('')", [])?;
            history::save_rates(&tx)?;
            tx.commit()?;
        }
        ensure!(version(&db)? == VERSION, "unsupported database version");
        store::atomic(&guard, marker)?;
    }
    let stored = version(&db)?;
    ensure!(
        stored == VERSION,
        "database version {stored}, expected {VERSION}. Check flowfield migrate --check before continuing"
    );
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM projects WHERE project=?)",
        [project],
        |r| r.get::<_, bool>(0),
    )? {
        ensure!(!verify, "unknown project");
        db.execute("INSERT OR IGNORE INTO projects VALUES (?)", [project])?;
    }
    if !verify {
        history::update_rates(&mut db)?;
    }
    Ok(())
}

pub fn write<T>(home: &Path, f: impl FnOnce(&Connection, &str) -> Result<T>) -> Result<T> {
    let mut db = open(home)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let out = f(&tx, scope(home)?.1)?;
    tx.commit()?;
    Ok(out)
}

pub fn strings(db: &Connection, sql: &str, args: impl rusqlite::Params) -> Result<Vec<String>> {
    Ok(db
        .prepare_cached(sql)?
        .query_map(args, |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?)
}
pub fn projects(db: &Connection) -> Result<Vec<String>> {
    strings(
        db,
        "SELECT project FROM projects WHERE project<>'' ORDER BY project",
        [],
    )
}

pub fn record<T: DeserializeOwned>(
    db: &Connection,
    p: &str,
    kind: &str,
    key: &str,
) -> Result<Option<T>> {
    let s: Option<String> = db
        .query_row(
            "SELECT data FROM records WHERE project=? AND kind=? AND key=?",
            params![p, kind, key],
            |r| r.get(0),
        )
        .optional()?;
    Ok(s.map(|s| serde_json::from_str(&s)).transpose()?)
}
pub fn get<T: DeserializeOwned>(home: &Path, kind: &str, key: &str) -> Result<Option<T>> {
    record(&open(home)?, scope(home)?.1, kind, key)
}
pub fn keys(home: &Path, kind: &str) -> Result<Vec<String>> {
    strings(
        &open(home)?,
        "SELECT key FROM records WHERE project=? AND kind=? ORDER BY key",
        [scope(home)?.1, kind],
    )
}
pub fn put(db: &Connection, p: &str, kind: &str, key: &str, value: &impl Serialize) -> Result<()> {
    db.prepare_cached("INSERT INTO records VALUES (?,?,?,?) ON CONFLICT(project,kind,key) DO UPDATE SET data=excluded.data")?
        .execute(params![p,kind,key,serde_json::to_string(value)?])?;
    Ok(())
}
pub fn set(home: &Path, kind: &str, key: &str, value: &impl Serialize) -> Result<()> {
    write(home, |db, p| put(db, p, kind, key, value))
}

pub fn load(home: &Path, id: &str) -> Result<Run> {
    let db = open(home)?;
    let tx = db.unchecked_transaction()?;
    run(&tx, scope(home)?.1, id)
}
fn parse<T: DeserializeOwned>(text: String) -> Result<T> {
    Ok(serde_json::from_str(&text)?)
}
pub fn run(db: &Connection, p: &str, id: &str) -> Result<Run> {
    let mut header=db.prepare_cached(
        "SELECT created,ended,state,actor,source,snapshot,parent,recipe_hash,policy,budget,input,plan,
         (SELECT json_extract(data,'$.at_ms') FROM records WHERE project=runs.project AND kind='pruned' AND key=runs.id)
         FROM runs WHERE project=? AND id=?")?;
    let mut headers = header.query([p, id])?;
    let row = headers.next()?.context("run unavailable")?;
    let mut r = Run {
        pruned_ms: row.get(12)?,
        id: id.into(),
        created_ms: row.get(0)?,
        ended_ms: row.get(1)?,
        state: serde_json::from_value(Value::String(row.get(2)?))?,
        actor: row.get(3)?,
        source: row.get(4)?,
        snapshot: row.get(5)?,
        parent: row.get(6)?,
        recipe_hash: row.get(7)?,
        policy: row.get(8)?,
        budget: row.get(9)?,
        input: row.get::<_, Option<String>>(10)?.map(parse).transpose()?,
        plan: parse(row.get(11)?)?,
        results: Default::default(),
        events: vec![],
        decisions: vec![],
    };
    ensure!(r.plan.steps.is_empty(), "invalid run header");
    let mut stmt = db.prepare_cached(
        "SELECT step,definition,outcome FROM steps WHERE project=? AND id=? ORDER BY ordinal",
    )?;
    let mut rows = stmt.query([p, id])?;
    while let Some(row) = rows.next()? {
        let key: String = row.get(0)?;
        let step: Step = parse(row.get(1)?)?;
        ensure!(step.id == key, "invalid step ID");
        r.plan.steps.push(step);
        if let Some(s) = row.get::<_, Option<String>>(2)? {
            r.results.insert(key, parse(s)?);
        }
    }
    let mut stmt =
        db.prepare_cached("SELECT step,path,hash,bytes FROM artifacts WHERE project=? AND id=?")?;
    let mut rows = stmt.query([p, id])?;
    while let Some(row) = rows.next()? {
        let step: String = row.get(0)?;
        r.results
            .get_mut(&step)
            .context("output without a result")?
            .files
            .insert(
                row.get(1)?,
                Artifact {
                    hash: row.get(2)?,
                    bytes: row.get(3)?,
                },
            );
    }
    let mut stmt = db.prepare_cached(
        "SELECT step,at_ms,actor,state FROM events WHERE project=? AND id=? ORDER BY ordinal",
    )?;
    let mut rows = stmt.query([p, id])?;
    while let Some(row) = rows.next()? {
        r.events.push(Event {
            step: row.get(0)?,
            at_ms: row.get(1)?,
            actor: row.get(2)?,
            state: serde_json::from_value(Value::String(row.get(3)?))?,
        });
    }
    let mut stmt=db.prepare_cached("SELECT step,at_ms,actor,verdict,reason FROM decisions WHERE project=? AND id=? ORDER BY ordinal")?;
    let mut rows = stmt.query([p, id])?;
    while let Some(row) = rows.next()? {
        r.decisions.push(Decision {
            step: row.get(0)?,
            at_ms: row.get(1)?,
            actor: row.get(2)?,
            verdict: serde_json::from_value(Value::String(row.get(3)?))?,
            reason: row.get(4)?,
        });
    }
    store::validate(id, &r)?;
    Ok(r)
}

pub fn insert(db: &Connection, p: &str, r: &Run) -> Result<()> {
    let mut plan = serde_json::to_value(&r.plan)?;
    plan["steps"] = json!([]);
    let mut header=db.prepare_cached(
        "INSERT INTO runs(project,id,created,ended,state,actor,source,snapshot,parent,recipe_hash,policy,budget,input,plan)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)")?;
    header.execute(params![
        p,
        r.id,
        r.created_ms,
        r.ended_ms,
        r.state.to_string(),
        r.actor,
        r.source,
        r.snapshot,
        r.parent,
        r.recipe_hash,
        r.policy,
        r.budget,
        r.input.as_ref().map(serde_json::to_string).transpose()?,
        plan.to_string()
    ])?;
    let mut stmt = db.prepare_cached(
        "INSERT INTO steps(project,id,step,ordinal,definition) VALUES(?,?,?,?,?)",
    )?;
    for (i, s) in r.plan.steps.iter().enumerate() {
        stmt.execute(params![p, r.id, s.id, i, serde_json::to_string(s)?])?;
    }
    checkpoint(db, p, r)
}

// Only the owner of a run can advance its state. Definitions and past transitions are immutable.
pub fn checkpoint(db: &Connection, p: &str, r: &Run) -> Result<()> {
    ensure!(
        db.prepare_cached("UPDATE runs SET ended=?, state=? WHERE project=? AND id=?")?
            .execute(params![r.ended_ms, r.state.to_string(), p, r.id])?
            == 1,
        "missing run"
    );
    let mut step = db.prepare_cached(
        "UPDATE steps SET outcome=?1 WHERE project=?2 AND id=?3 AND step=?4 AND outcome IS NOT ?1",
    )?;
    let mut file = db.prepare_cached("INSERT INTO artifacts VALUES(?,?,?,?,?,?)")?;
    for (key, o) in &r.results {
        let mut o_json = serde_json::to_value(o)?;
        o_json["files"] = json!({});
        if step.execute(params![o_json.to_string(), p, r.id, key])? != 0 {
            db.prepare_cached("DELETE FROM artifacts WHERE project=? AND id=? AND step=?")?
                .execute([p, &r.id, key])?;
            for (path, f) in &o.files {
                file.execute(params![p, r.id, key, path, f.hash, f.bytes])?;
            }
        }
    }
    // Commit the result and release ownership together. Queued work gives up
    // its place when it loses eligibility for a parallel slot.
    if r.plan.steps.iter().any(|s| s.resource.is_some()) {
        db.execute("DELETE FROM resource_queue AS q WHERE project=? AND id=? AND NOT EXISTS (
            SELECT 1 FROM steps s WHERE s.project=q.project AND s.id=q.id AND s.step=q.step AND
            (s.state='running' OR (s.state='queued' AND json_extract(s.outcome,'$.resource_wait.position') IS NOT NULL))
        )",[p,&r.id])?;
    }
    let count = |sql: &str| {
        db.prepare_cached(sql)?
            .query_row([p, &r.id], |row| row.get::<_, usize>(0))
    };
    let events = count("SELECT coalesce(max(ordinal)+1,0) FROM events WHERE project=? AND id=?")?;
    let decisions =
        count("SELECT coalesce(max(ordinal)+1,0) FROM decisions WHERE project=? AND id=?")?;
    ensure!(
        r.events.len() >= events && r.decisions.len() >= decisions,
        "stale checkpoint"
    );
    let mut stmt = db.prepare_cached("INSERT INTO events VALUES(?,?,?,?,?,?,?)")?;
    for (i, e) in r.events.iter().enumerate().skip(events) {
        stmt.execute(params![
            p,
            r.id,
            i,
            e.step,
            e.at_ms,
            e.actor,
            e.state.to_string()
        ])?;
    }
    let mut stmt = db.prepare_cached("INSERT INTO decisions VALUES(?,?,?,?,?,?,?,?)")?;
    for (i, d) in r.decisions.iter().enumerate().skip(decisions) {
        stmt.execute(params![
            p,
            r.id,
            i,
            d.step,
            d.at_ms,
            d.actor,
            serde_json::to_value(d.verdict)?.as_str(),
            d.reason
        ])?;
    }
    history::project(db, p, r)
}
