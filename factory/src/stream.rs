//! A workstream is an ordered, deduplicated set of run references, never a second owner.
use crate::db;
use crate::model::*;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

pub fn names(home: &Path) -> Result<Vec<String>> {
    db::strings(
        &db::open(home)?,
        "SELECT DISTINCT name FROM streams WHERE project=? ORDER BY name",
        [db::scope(home)?.1],
    )
}
pub fn group(home: &Path, key: &str, add: &[String]) -> Result<Vec<Run>> {
    name(key)?;
    if !add.is_empty() {
        db::write(home, |tx, p| {
            for id in add {
                if tx.execute("INSERT OR IGNORE INTO streams VALUES(?,?,?)", [p, key, id])? != 0 {
                    crate::history::project(tx, p, &db::run(tx, p, id)?)?;
                }
            }
            Ok(())
        })?;
    }
    let conn = db::open(home)?;
    let tx = conn.unchecked_transaction()?;
    let p = db::scope(home)?.1;
    let ids = db::strings(
        &tx,
        "SELECT id FROM streams JOIN runs USING(project,id) WHERE project=? AND name=? ORDER BY created DESC,id",
        [p, key],
    )?;
    ensure!(!ids.is_empty(), "new stream requires a run ID");
    ids.iter().map(|id| db::run(&tx, p, id)).collect()
}
pub fn usage(items: &[Run]) -> Value {
    crate::agent::aggregate(items.iter())
}
pub fn show(home: &Path, key: &str, add: &[String]) -> Result<Value> {
    let items = group(home, key, add)?;
    let rows:Vec<_>=items.iter().map(|r|json!({"id":r.id,"title":r.plan.title,"state":r.state,"created_ms":r.created_ms,"parent":r.parent})).collect();
    Ok(json!({"name":key,"usage":usage(&items),"runs":rows}))
}

/// Export only finalized attempts. The identity stays stable across collections and imports.
pub fn ledger(home: &Path, key: &str) -> Result<Value> {
    let runs = group(home, key, &[])?;
    let mut events = vec![];
    for r in &runs {
        for (s, o) in crate::agent::attempts(r) {
            if o.state.active() {
                continue;
            }
            let u = o.usage.as_ref();
            let agent = s.agent.as_ref().context("unknown agent")?;
            let mut event = json!({
                "id":format!("{}/{}",r.id,s.id), "state":o.state,
                "started_ms":o.started_ms, "elapsed_ms":o.elapsed_ms,
                "harness":agent.harness, "model":agent.model,
                "input_tokens":u.map(|v|v.input), "output_tokens":u.map(|v|v.output),
                "cached_input_tokens":u.and_then(|v|v.cached),
            });
            event.as_object_mut().unwrap().extend(
                crate::session::fields(agent, o)
                    .as_object()
                    .unwrap()
                    .clone(),
            );
            events.push(event);
        }
    }
    events.sort_by_key(|e| e["started_ms"].as_u64());
    Ok(json!({"version":1,"kind":"flowfield.usage","stream":key,"events":events}))
}

/// Delivery identifiers, destinations and external result text stay in the receipt.
#[derive(Default, serde::Serialize)]
pub struct Deliveries {
    pending: usize,
    confirmed: usize,
}
pub fn deliveries(home: &Path) -> Result<std::collections::HashMap<String, Deliveries>> {
    let mut table = std::collections::HashMap::new();
    let conn = db::open(home)?;
    let mut stmt=conn.prepare("SELECT json_extract(data,'$.binding.run'),count(*) FILTER (WHERE json_type(data,'$.result')='null'),count(*) FILTER (WHERE json_type(data,'$.result')='text') FROM records WHERE project=? AND kind='deliveries' GROUP BY 1")?;
    let mut rows = stmt.query([db::scope(home)?.1])?;
    while let Some(row) = rows.next()? {
        table.insert(
            row.get(0)?,
            Deliveries {
                pending: row.get(1)?,
                confirmed: row.get(2)?,
            },
        );
    }
    Ok(table)
}
pub fn review_ms(run: &Run, at: u64) -> u64 {
    run.plan
        .steps
        .iter()
        .filter(|s| s.question.is_some())
        .filter_map(|s| run.results.get(&s.id))
        .map(|o| {
            if o.state == State::Waiting {
                at.saturating_sub(o.started_ms)
            } else {
                o.elapsed_ms
            }
        })
        .fold(0, u64::saturating_add)
}
pub fn decision(run: &Run) -> Option<&Decision> {
    run.decisions.last().filter(|d| {
        if run.state == State::Waiting && d.verdict != Verdict::Hold {
            return false;
        }
        let Some(o) = run.results.get(&d.step) else {
            return false;
        };
        match d.verdict {
            Verdict::Hold => o.state == State::Waiting,
            Verdict::Approve => o.state == State::Passed,
            Verdict::ChangesRequested | Verdict::Decline => o.state == State::Declined,
        }
    })
}
pub fn approval_ms(run: &Run) -> Option<u64> {
    decision(run)
        .filter(|d| d.verdict == Verdict::Approve && run.state == State::Passed)
        .map(|d| d.at_ms.saturating_sub(run.created_ms))
}
pub fn summaries(home: &Path) -> Result<Value> {
    let table = deliveries(home)?;
    let at = now();
    let mut out = vec![];
    for key in names(home)? {
        let runs = group(home, &key, &[])?;
        let r = runs.first().context("empty workstream")?;
        let mut counts = Deliveries::default();
        for run in &runs {
            if let Some(n) = table.get(&run.id) {
                counts.pending += n.pending;
                counts.confirmed += n.confirmed;
            }
        }
        let mut waiting = 0;
        let mut failed = 0;
        for run in &runs {
            waiting += usize::from(run.state == State::Waiting);
            failed += usize::from(matches!(run.state, State::Interrupted | State::Failed));
        }
        let latest = decision(r);
        out.push(json!({"name":key,"runs":runs.len(),"latest":{"id":r.id,"state":r.state,"title":r.plan.title,"created_ms":r.created_ms,
            "approval_ms":approval_ms(r),"decision":latest.map(|d|d.verdict)},"waiting":waiting,"failed":failed,"deliveries":counts,
            "review_ms":runs.iter().map(|r|review_ms(r,at)).fold(0,u64::saturating_add),
            "usage":usage(&runs)}));
    }
    out.sort_by_key(|v| std::cmp::Reverse(v["latest"]["created_ms"].as_u64()));
    Ok(json!(out))
}
