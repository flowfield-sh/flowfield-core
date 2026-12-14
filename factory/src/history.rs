//! SQL projections for dashboard pages, search, and accounting.
use crate::{dashboard, db, model::*};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};
use std::path::Path;

fn rates() -> String {
    blake3::hash(include_bytes!("prices.json"))
        .to_hex()
        .to_string()
}
pub fn save_rates(db: &Connection) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO metadata VALUES ('prices',?)",
        [rates()],
    )?;
    Ok(())
}
// A price change only affects projections for runs with worker attempts.
pub fn update_rates(db: &mut Connection) -> Result<()> {
    let prior: Option<String> = db
        .query_row("SELECT value FROM metadata WHERE key='prices'", [], |r| {
            r.get(0)
        })
        .optional()?;
    if prior.as_deref() == Some(&rates()) {
        return Ok(());
    }
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let ids = tx
        .prepare("SELECT DISTINCT project,id FROM attempts")?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (p, id) in ids {
        project(&tx, &p, &db::run(&tx, &p, &id)?)?;
    }
    save_rates(&tx)?;
    tx.commit()?;
    Ok(())
}
pub fn project(db: &Connection, project: &str, r: &Run) -> Result<()> {
    let id = r.id.as_str();
    let names = db::strings(
        db,
        "SELECT name FROM streams WHERE project=? AND id=? ORDER BY name",
        [project, id],
    )?;
    let mut attempt = db.prepare_cached("INSERT INTO attempts VALUES (?,?,?,?,?,?,?,?)")?;
    db.prepare_cached("DELETE FROM attempts WHERE project=? AND id=?")?
        .execute([project, id])?;
    let mut row = dashboard::summarize(r, now())?;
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

    db.prepare_cached("INSERT OR REPLACE INTO summaries VALUES(?,?,?,?)")?
        .execute(params![project, id, search, row.to_string()])?;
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

    Ok(())
}
pub fn recipes(home: &Path, names: &[String]) -> Result<Value> {
    let mut recipes = vec![];
    dashboard::recipes(home, None, None, &mut recipes)?;
    for project in names {
        crate::model::name(project)?;
        dashboard::recipes(
            &home.join("projects").join(project),
            Some(project),
            None,
            &mut recipes,
        )?;
    }
    Ok(json!(recipes))
}
// Keep empty searches on the ordered runs indexes. Only text queries need
// the search projection. Bind every user-supplied value.
fn filter(project: &str, state: &str, q: &str) -> (String, Vec<String>) {
    let mut conditions = vec![];
    let mut values = vec![];
    if project != "*" {
        conditions.push("project=?");
        values.push(project.to_owned());
    }
    if !state.is_empty() {
        conditions.push("state=?");
        values.push(state.to_owned());
    }
    if !q.trim().is_empty() {
        conditions.push("NOT EXISTS (SELECT 1 FROM json_each(?) WHERE instr(search,value)=0)");
        values.push(json!(q.to_lowercase().split_whitespace().collect::<Vec<_>>()).to_string());
    }
    let clause = if conditions.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", conditions.join(" AND "))
    };
    (clause, values)
}
fn from(q: &str) -> &'static str {
    if q.trim().is_empty() {
        "runs"
    } else {
        "runs JOIN summaries USING(project,id)"
    }
}
pub fn list(home: &Path, page: u32, q: &str) -> Result<Value> {
    ensure!(page > 0, "page must be positive");
    let project = db::scope(home)?.1;
    let conn = db::open(home)?;
    let db = conn.unchecked_transaction()?;
    let (clause, values) = filter(project, "", q);
    let offset = u64::from(page - 1) * 50;
    let ids = db::strings(
        &db,
        &format!(
            "SELECT id FROM {}{clause} ORDER BY created DESC,id LIMIT 50 OFFSET {offset}",
            from(q)
        ),
        rusqlite::params_from_iter(values),
    )?;
    let mut rows = vec![];
    for id in ids {
        rows.push(crate::summary(home, &db::run(&db, project, &id)?));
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
            "SELECT summary FROM summaries WHERE project=? AND id=?",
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
    let (clause, values) = filter(project, state, q);
    let sql = format!(
        "SELECT summary FROM runs JOIN summaries USING(project,id){clause}
          ORDER BY created DESC,id,project LIMIT {size} OFFSET {offset}"
    );
    db::strings(db, &sql, rusqlite::params_from_iter(values))?
        .into_iter()
        .map(decode)
        .collect()
}
pub fn count(db: &Connection, project: &str, state: &str, q: &str) -> Result<usize> {
    let (clause, values) = filter(project, state, q);
    Ok(db.query_row(
        &format!("SELECT count(*) FROM {}{clause}", from(q)),
        rusqlite::params_from_iter(values),
        |row| row.get(0),
    )?)
}
pub fn stream_rows(db: &Connection, project: &str, name: &str) -> Result<Vec<Value>> {
    let sql="SELECT summary FROM runs JOIN summaries USING(project,id)
        WHERE (?1='*' OR project=?1) AND EXISTS
        (SELECT 1 FROM streams s WHERE s.project=runs.project AND s.id=runs.id AND (?2='' OR name=?2))
        ORDER BY created DESC,id,project";
    db::strings(db, sql, [project, name])?
        .into_iter()
        .map(decode)
        .collect()
}
pub fn matching(db: &Connection, project: &str, hash: &str) -> Result<Vec<Value>> {
    let sql = "SELECT summary FROM runs JOIN summaries USING(project,id) WHERE project=?1
        AND (recipe_hash=?2 OR json_extract(summary,'$.resolvedHash')=?2) ORDER BY created DESC,id";
    db::strings(db, sql, [project, hash])?
        .into_iter()
        .map(decode)
        .collect()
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
    let mut stmt=db.prepare("SELECT summary,detail FROM attempts JOIN runs USING(project,id) JOIN summaries USING(project,id) WHERE ?1='*' OR project=?1 ORDER BY created DESC,id,project,ordinal LIMIT ?2 OFFSET ?3")?;
    let mut rows = vec![];
    for row in stmt.query_map(params![project, size, (page - 1) * size], |r| {
        Ok((r.get(0)?, r.get::<_, String>(1)?))
    })? {
        let (s, a) = row?;
        rows.push(json!({"run":crate::panel::brief(&decode(s)?),"attempt":serde_json::from_str::<Value>(&a)?}));
    }
    Ok(json!({"rows":rows,"page":page,"size":size,"total":total,"stats":stats}))
}
