//! Trusted, pinned workflows. A registration refers to one frozen, proven run.
use crate::{engine, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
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
    // Persist the latest key and reservation in the same atomic replacement.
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
fn record(home: &Path, k: &str) -> Result<PathBuf> {
    name(k)?;
    Ok(home.join("catalog").join(format!("{k}.json")))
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
    let path = record(home, k)?;
    ensure!(!path.exists(), "name already registered, choose a new name");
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
    save(&path, &w)?;
    crate::store::changed(home);
    Ok(w.summary())
}
pub fn pause(home: &Path, k: &str, paused: bool) -> Result<Value> {
    let _l = locked(home, k)?;
    let path = record(home, k)?;
    let mut w: Workflow = read(&path)?;
    ensure!(w.name == k, "registration name must match case");
    w.paused = paused;
    save(&path, &w)?;
    crate::store::changed(home);
    Ok(w.summary())
}
pub fn list(home: &Path) -> Result<Value> {
    let mut out = vec![];
    for entry in fs::read_dir(home.join("catalog"))? {
        let p = entry?.path();
        if p.extension().is_some_and(|s| s == "json") {
            out.push(read::<Workflow>(&p)?);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(Value::Array(
        out.into_iter().map(Workflow::summary).collect(),
    ))
}
fn retain_receipt(path: &Path, id: &str) -> Result<()> {
    if path.try_exists()? {
        ensure!(
            read::<String>(path)? == id,
            "dispatch receipt disagrees with registration"
        );
    } else {
        save(path, &id)?;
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
    let path = record(home, k)?;
    let mut w: Workflow = read(&path)?;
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
    let receipt = home.join("requests").join(&req_id);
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
        retain_receipt(&receipt, prior)?;
        return Ok(Some((run, false)));
    }
    if receipt.try_exists()? {
        let prior: String = read(&receipt)?;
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
        let previous = home.join("requests").join(request);
        retain_receipt(&previous, last)?;
        w.previous.insert(request.clone(), last.clone());
    }
    let src = load(home, &w.origin)?;
    ensure!(
        digest(&src)? == w.definition,
        "registered definition has changed"
    );
    let mut r = engine::create(
        home,
        src.plan.clone(),
        engine::Source::Frozen(&src),
        true,
        src.plan.steps.len(),
        event,
        src.budget.as_deref(),
    )?;
    r.actor = actor.to_owned();
    if let Some(event) = r.events.first_mut() {
        event.actor = actor.to_owned();
    }
    save(&engine::directory(home, &r).join("run.json"), &r)?;
    crate::store::changed(home);
    w.last = Some(r.id.clone());
    w.last_request = Some(req_id);
    if key.is_none() {
        w.remaining -= 1;
        w.next_ms = now() + w.interval_s.context("interval")? * 1000;
    }
    // Persist the reservation before starting any work. A lost start stays queued.
    save(&path, &w)?;
    crate::store::changed(home);
    save(&receipt, &r.id)?;
    Ok(Some((r, true)))
}
/// Cross-check the authoritative reservation against its external index.
/// The verifier can rebuild missing entries but never overwrite conflicts.
pub fn verify(home: &Path, k: &str, repair: bool, audit: &mut crate::verify::Audit) -> Result<()> {
    let _guard = if repair { Some(locked(home, k)?) } else { None };
    let w: Workflow = read(&record(home, k)?)?;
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
            let p = home.join("requests").join(&request);
            match p.symlink_metadata() {
                Ok(m) => ensure!(
                    m.is_file() && read::<String>(&p)? == id,
                    "conflicting receipt"
                ),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    ensure!(repair, "missing receipt");
                    fs::create_dir_all(home.join("requests"))?;
                    let mut tmp = tempfile::NamedTempFile::new_in(home.join("requests"))?;
                    serde_json::to_writer(&mut tmp, &id)?;
                    tmp.as_file().sync_all()?;
                    tmp.persist_noclobber(p)?;
                    return Ok(true);
                }
                Err(e) => return Err(e.into()),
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
