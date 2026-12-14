//! Trusted, pinned workflows. A registration refers to one frozen, proven run.
use crate::{db, engine, model::*, store::*};
use anyhow::{Context, Result, ensure};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{fs, path::Path};
#[derive(Serialize, Deserialize)]
struct Workflow {
    name: String,
    origin: String,
    definition: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event: Option<crate::intake::Schema>,
    paused: bool,
    interval_s: Option<u64>,
    next_ms: u64,
    remaining: u32,
    last: Option<String>,
    // The last reservation and its receipt commit with the queued run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_request: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    previous: std::collections::BTreeMap<String, String>,
}
impl Workflow {
    fn summary(mut self) -> Value {
        self.last_request = None;
        self.previous.clear();
        json!(self)
    }
}
fn workflow(home: &Path, k: &str) -> Result<Workflow> {
    name(k)?;
    db::get(home, "catalog", k)?.context("unknown registration")
}
fn locked(home: &Path, k: &str) -> Result<fs::File> {
    name(k)?;
    let guard = fs::File::options()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(home.join("locks").join(format!("catalog.{k}")))?;
    guard.lock()?;
    Ok(guard)
}
fn digest(r: &Run) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(&(&r.plan, &r.snapshot))?)
        .to_hex()
        .to_string())
}
pub fn register(
    home: &Path,
    k: &str,
    id: &str,
    interval: Option<u64>,
    limit: Option<u32>,
) -> Result<Value> {
    let _l = locked(home, k)?;
    ensure!(
        db::get::<Workflow>(home, "catalog", k)?.is_none(),
        "name already registered, choose a new name"
    );
    ensure!(
        interval.is_some() == limit.is_some(),
        "use --every and --count together"
    );
    if let Some(s) = interval {
        ensure!(
            (1..=31_536_000).contains(&s) && limit.is_some_and(|n| (1..=10_000).contains(&n)),
            "invalid interval or count"
        );
    }
    let r = load(home, id)?;
    ensure!(
        r.state == State::Passed,
        "only passed runs can be registered"
    );
    crate::project::current(home, &r)?;
    let event = crate::intake::schema(&r.plan).cloned();
    ensure!(
        event.is_none() || interval.is_none(),
        "event recipes need an explicit dispatch"
    );
    let w = Workflow {
        event,
        name: k.into(),
        origin: id.into(),
        definition: digest(&r)?,
        interval_s: interval,
        next_ms: now(),
        remaining: limit.unwrap_or(0),
        last: None,
        last_request: None,
        previous: Default::default(),
        paused: false,
    };
    db::set(home, "catalog", k, &w)?;
    Ok(w.summary())
}
pub fn pause(home: &Path, k: &str, paused: bool) -> Result<Value> {
    let _l = locked(home, k)?;
    let mut w = workflow(home, k)?;
    ensure!(w.name == k, "registration name must match case");
    w.paused = paused;
    db::set(home, "catalog", k, &w)?;
    Ok(w.summary())
}
pub fn list(home: &Path) -> Result<Value> {
    let rows = db::strings(
        &db::open(home)?,
        "SELECT data FROM records WHERE project=? AND kind='catalog' ORDER BY key",
        [db::scope(home)?.1],
    )?;
    Ok(Value::Array(
        rows.iter()
            .map(|s| Ok(serde_json::from_str::<Workflow>(s)?.summary()))
            .collect::<Result<_>>()?,
    ))
}
fn receipt(home: &Path, key: &str) -> Result<Option<String>> {
    Ok(db::open(home)?
        .query_row(
            "SELECT id FROM requests WHERE project=? AND request=?",
            [db::scope(home)?.1, key],
            |r| r.get(0),
        )
        .optional()?)
}
fn retain_receipt(home: &Path, key: &str, id: &str) -> Result<()> {
    if let Some(prior) = receipt(home, key)? {
        ensure!(prior == id, "dispatch receipt disagrees with registration");
    } else {
        db::write(home, |tx, p| {
            tx.execute("INSERT INTO requests VALUES(?,?,?)", [p, key, id])?;
            Ok(())
        })?;
    }
    Ok(())
}
fn claim(
    home: &Path,
    k: &str,
    actor: &str,
    key: Option<&str>,
    event: Option<Value>,
) -> Result<Option<(Run, bool)>> {
    let _l = locked(home, k)?;
    let mut w = workflow(home, k)?;
    ensure!(w.name == k, "registration name must match case");
    let request = if let Some(key) = key {
        name(key)?;
        if w.event.is_some() {
            format!("event/{key}")
        } else {
            format!("manual/{actor}/{key}")
        }
    } else {
        if w.paused || w.remaining == 0 || w.next_ms > now() {
            return Ok(None);
        }
        format!("scheduled/{}", w.remaining)
    };
    let req_id = blake3::hash(&serde_json::to_vec(&(k, &request))?)
        .to_hex()
        .to_string();
    let reserved = if w.last_request.as_ref() == Some(&req_id) {
        Some(w.last.as_deref().context("missing dispatch reservation")?)
    } else {
        w.previous.get(&req_id).map(String::as_str)
    };
    if let Some(prior) = reserved {
        let run = load(home, prior)?;
        ensure!(
            run.parent.as_ref() == Some(&w.origin)
                && (w.event.is_some() || run.actor == actor)
                && run.input.as_ref().map(|v| &v.data) == event.as_ref()
                && digest(&run)? == w.definition,
            "dispatch belongs to a different registration, actor or event"
        );
        retain_receipt(home, &req_id, prior)?;
        return Ok(Some((run, false)));
    }
    if let Some(prior) = receipt(home, &req_id)? {
        let run = load(home, &prior)?;
        ensure!(
            run.parent.as_ref() == Some(&w.origin)
                && (w.event.is_some() || run.actor == actor)
                && run.input.as_ref().map(|v| &v.data) == event.as_ref()
                && digest(&run)? == w.definition,
            "receipt belongs to a different registration, actor or event"
        );
        return Ok(Some((run, false)));
    }
    ensure!(!w.paused, "registration paused");
    // The previous timer reservation is independent of any interleaved
    // manual requests. Use the same durable keys as dispatch recovery.
    let earlier = blake3::hash(&serde_json::to_vec(&(
        k,
        format!("scheduled/{}", w.remaining.saturating_add(1)),
    ))?)
    .to_hex()
    .to_string();
    let scheduled = if w.last_request.as_ref() == Some(&earlier) {
        w.last.as_ref()
    } else {
        w.previous.get(&earlier)
    };
    if key.is_none()
        && let Some(prev) = scheduled
    {
        let r = load(home, prev)?;
        if !r.state.active() && !matches!(r.state, State::Passed | State::Waiting) {
            let manual = w
                .last
                .as_deref()
                .filter(|id| *id != prev)
                .map(|id| load(home, id))
                .transpose()?;
            ensure!(
                manual.is_some_and(|run| run.state == State::Passed
                    && run.created_ms >= r.ended_ms.unwrap_or(r.created_ms)),
                "unsuccessful schedule. Inspect {prev} and dispatch manually to continue"
            );
        }
        if r.state.active() || r.state == State::Waiting {
            return Ok(None);
        }
    }
    // Don't replace the only remaining copy of the previous reservation.
    if let (Some(last), Some(request)) = (&w.last, &w.last_request) {
        name(request)?;
        retain_receipt(home, request, last)?;
        w.previous.insert(request.clone(), last.clone());
    }
    let src = load(home, &w.origin)?;
    ensure!(
        digest(&src)? == w.definition,
        "registered definition has changed"
    );
    let mut stage = engine::prepare(
        home,
        src.plan.clone(),
        engine::Source::Frozen(&src),
        true,
        src.plan.steps.len(),
        event,
        src.budget.as_deref(),
    )?;
    stage.run.actor = actor.to_owned();
    w.last = Some(stage.run.id.clone());
    w.last_request = Some(req_id.clone());
    if key.is_none() {
        w.remaining -= 1;
        w.next_ms = now() + w.interval_s.context("interval")? * 1000;
    }
    let r = stage.commit(home, |tx, p, r| {
        db::put(tx, p, "catalog", k, &w)?;
        tx.execute("INSERT INTO requests VALUES(?,?,?)", [p, &req_id, &r.id])?;
        Ok(())
    })?;
    Ok(Some((r, true)))
}
/// Recreate a missing receipt only if the saved reservation proves its identity.
pub fn verify(home: &Path, k: &str, repair: bool, audit: &mut crate::verify::Audit) -> Result<()> {
    let _guard = if repair { Some(locked(home, k)?) } else { None };
    let w = workflow(home, k)?;
    ensure!(w.name == k, "registration name mismatch");
    let source = load(home, &w.origin)?;
    ensure!(
        source.state == State::Passed && digest(&source)? == w.definition,
        "registered definition mismatch"
    );
    ensure!(
        serde_json::to_value(&w.event)?
            == serde_json::to_value(crate::intake::schema(&source.plan))?,
        "event schema mismatch"
    );
    let mut all = w.previous;
    if let Some(request) = w.last_request {
        let prior = w.last.context("missing last run")?;
        ensure!(
            all.insert(request, prior).is_none(),
            "duplicate reservation"
        );
    } else if let Some(id) = w.last {
        load(home, &id)?;
    }
    for (request, id) in all {
        let check = || -> Result<bool> {
            ensure!(
                request.len() == 64 && request.bytes().all(|b| b.is_ascii_hexdigit()),
                "invalid request digest"
            );
            let r = load(home, &id)?;
            ensure!(
                r.parent.as_ref() == Some(&w.origin)
                    && digest(&r)? == w.definition
                    && r.budget == source.budget
                    && r.policy == source.policy,
                "wrong dispatch target"
            );
            match receipt(home, &request)? {
                Some(existing) => ensure!(existing == id, "conflicting receipt"),
                None => {
                    ensure!(repair, "missing receipt");
                    retain_receipt(home, &request, &id)?;
                    return Ok(true);
                }
            }
            Ok(false)
        };
        match check() {
            Ok(true) => audit.repaired += 1,
            Ok(false) => {}
            Err(e) => audit
                .issues
                .push(format!("registration {k}, dispatch {id}: {e}")),
        }
    }
    Ok(())
}

pub fn dispatch(
    home: &Path,
    k: &str,
    actor: &str,
    key: &str,
    event: Option<Value>,
) -> Result<Value> {
    let (r, start) = claim(home, k, actor, Some(key), event)?.context("nothing to run")?;
    if start {
        engine::spawn(home, &r)?;
    }
    Ok(crate::summary(home, &r))
}
pub fn tick(home: &Path) -> Result<Value> {
    let mut submitted = vec![];
    for w in list(home)?.as_array().context("catalog")? {
        let k = w["name"].as_str().context("workflow")?;
        match claim(home, k, "timer", None, None) {
            Ok(Some((r, true))) => {
                engine::spawn(home, &r)?;
                submitted.push(json!({"name":k,"id":r.id}));
            }
            Err(e) => submitted.push(json!({"name":k,"error":e.to_string()})),
            _ => {}
        }
    }
    Ok(json!(submitted))
}
