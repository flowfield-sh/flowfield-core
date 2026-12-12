use crate::{execute, model::*, report, store::*};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    os::unix::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
pub fn create(
    home: &Path,
    mut plan: Plan,
    repo: Option<&Path>,
    at: &str,
    local: bool,
    agents: usize,
    parent: Option<&Run>,
) -> Result<Run> {
    plan.check(local)?;
    ensure!(
        plan.steps.iter().filter(|s| s.agent.is_some()).count() <= agents,
        "agent allowance exceeded. Set --agents N for authorized native sessions"
    );
    execute::resolve_images(&mut plan)?;
    let id = id();
    let tmp = tempfile::Builder::new().prefix("stage-").tempdir_in(home)?;
    let (source, digest) = if let Some(prev) = parent {
        copy(
            &home.join("runs").join(&prev.id).join("source"),
            &tmp.path().join("source"),
        )?;
        ensure!(
            tree(&tmp.path().join("source"))? == prev.snapshot,
            "source has changed"
        );
        (prev.source.clone(), prev.snapshot.clone())
    } else {
        snapshot(tmp.path(), repo, at)?
    };
    let mut r = Run {
        id,
        actor: std::env::var("USER").unwrap_or_else(|_| "local".into()),
        created_ms: now(),
        ended_ms: None,
        state: State::Queued,
        source,
        snapshot: digest,
        plan,
        parent: parent.map(|p| p.id.clone()),
        results: Default::default(),
        events: vec![],
    };
    checkpoint(&tmp.path().join("run.json"), &mut r)?;
    fs::rename(tmp.path(), home.join("runs").join(&r.id))?;
    Ok(r)
}
pub fn directory(home: &Path, r: &Run) -> PathBuf {
    home.join("runs").join(&r.id)
}
pub fn spawn(home: &Path, r: &Run) -> Result<()> {
    let f = File::create(directory(home, r).join("supervisor.log"))?;
    Command::new(std::env::current_exe()?)
        .arg("--home")
        .arg(home)
        .args(["drive", &r.id])
        .stdin(Stdio::null())
        .stdout(Stdio::from(f.try_clone()?))
        .stderr(f)
        .process_group(0)
        .spawn()?;
    Ok(())
}
// Validate the evidence the human saw before recording an answer, and again
// when a supervisor takes over (which can happen in another process).
fn verify_checkpoint(dir: &Path, r: &Run) -> Result<()> {
    ensure!(tree(&dir.join("source"))? == r.snapshot, "changed source");
    for (step, outcome) in &r.results {
        for key in outcome.files.keys() {
            artifact_path(dir, r, step, key).with_context(|| format!("verify {step}/{key}"))?;
        }
    }
    Ok(())
}

pub fn drive(home: &Path, key: &str) -> Result<Run> {
    name(key)?;
    let dir = home.join("runs").join(key);
    let _guard = lock(&dir.join("owner"))?.context("another supervisor owns the run")?;
    let mut r = load(home, key)?;
    ensure!(r.state == State::Queued, "run is not queued");
    r.plan.check(true)?;
    verify_checkpoint(&dir, &r)?;
    let cancel = Arc::new(AtomicBool::new(false));
    for sig in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(sig, cancel.clone())?;
    }
    let record = dir.join("run.json");
    r.state = State::Running;
    checkpoint(&record, &mut r)?;
    let plan = r.plan.clone();
    let mut workers = vec![];
    let (tx, rx) = std::sync::mpsc::channel::<(String, Outcome)>();
    loop {
        let stopped = cancel.load(Ordering::Relaxed) || dir.join("stop").exists();
        let mut dirty = false;
        for step in &plan.steps {
            if r.results.contains_key(&step.id) {
                continue;
            }
            if stopped {
                r.results
                    .insert(step.id.clone(), Outcome::new(State::Stopped));
                dirty = true;
                continue;
            }
            if step
                .needs
                .iter()
                .any(|k| r.results.get(k).is_none_or(|o| o.state.active()))
            {
                continue;
            }
            if step
                .needs
                .iter()
                .any(|k| r.results[k].state != State::Passed)
            {
                r.results
                    .insert(step.id.clone(), Outcome::new(State::Skipped));
                dirty = true;
                continue;
            }
            if r.results.values().filter(|o| o.state.active()).count() >= r.plan.parallel {
                break;
            }
            if let Some(q) = &step.question {
                if r.results.values().any(|o| o.state.active()) {
                    continue;
                }
                let mut pending = Outcome::new(State::Waiting);
                pending.note = q.clone();
                r.results.insert(step.id.clone(), pending);
                r.state = State::Waiting;
                checkpoint(&record, &mut r)?;
                report::render(&dir, &r)?;
                if dir.join("stop").exists() {
                    return stop_waiting(&dir, r);
                }
                return Ok(r);
            }
            let lease = if let Some(k) = &step.resource {
                match crate::maintenance::Lease::claim(home, k, key) {
                    Ok(Some(l)) => Some(l),
                    Ok(None) => continue,
                    Err(e) => {
                        let mut blocked = Outcome::new(State::Failed);
                        blocked.worker_started = step.agent.as_ref().map(|_| false);
                        blocked.note = e.to_string();
                        r.results.insert(step.id.clone(), blocked);
                        dirty = true;
                        continue;
                    }
                }
            } else {
                None
            };
            r.results
                .insert(step.id.clone(), Outcome::new(State::Running));
            checkpoint(&record, &mut r)?;
            let (step, dir, run, cancel, tx) = (
                step.clone(),
                dir.clone(),
                r.clone(),
                cancel.clone(),
                tx.clone(),
            );
            workers.push(std::thread::spawn(move || {
                let result =
                    std::panic::catch_unwind(|| execute::perform(&dir, &run, &step, &cancel))
                        .unwrap_or_else(|_| Outcome::new(State::Failed));
                drop(lease);
                let _ = tx.send((step.id, result));
            }));
        }
        if dirty {
            checkpoint(&record, &mut r)?;
        }
        if r.results.len() == r.plan.steps.len() && !r.results.values().any(|o| o.state.active()) {
            break;
        }
        if let Ok((k, out)) = rx.recv_timeout(Duration::from_millis(75)) {
            r.results.insert(k, out);
            checkpoint(&record, &mut r)?;
        }
    }
    for w in workers {
        let _ = w.join();
    }
    r.ended_ms = Some(now());
    r.state = if dir.join("stop").exists() || r.results.values().any(|o| o.state == State::Stopped)
    {
        State::Stopped
    } else if r.results.values().any(|o| o.state == State::Declined)
        && !r.results.values().any(|o| o.state == State::Failed)
    {
        State::Declined
    } else if r.results.values().all(|o| o.state == State::Passed) {
        State::Passed
    } else {
        State::Failed
    };
    let rendered = report::render(&dir, &r);
    checkpoint(&record, &mut r)?;
    rendered?;
    Ok(r)
}

pub fn answer(home: &Path, key: &str, step: &str, answer: &str, reject: bool) -> Result<Run> {
    name(key)?;
    name(step)?;
    ensure!(!answer.trim().is_empty(), "empty response");
    let dir = home.join("runs").join(key);
    let _guard = lock(&dir.join("owner"))?.context("run still being updated")?;
    let mut r = load(home, key)?;
    ensure!(r.state == State::Waiting, "no pending question");
    ensure!(!dir.join("stop").exists(), "stop requested");
    verify_checkpoint(&dir, &r)?;
    let o = r.results.get_mut(step).context("unknown question")?;
    ensure!(o.state == State::Waiting, "question already resolved");
    let files = dir.join("steps").join(step).join("files");
    fs::create_dir_all(&files)?;
    atomic(&files.join("stdout"), answer.as_bytes())?;
    o.files
        .insert("stdout".into(), hash(&files.join("stdout"))?);
    o.elapsed_ms = now().saturating_sub(o.started_ms);
    o.state = if reject {
        State::Declined
    } else {
        State::Passed
    };
    o.note = format!(
        "{} by {}",
        if reject { "Rejected" } else { "Answered" },
        std::env::var("USER").unwrap_or_else(|_| "local".into())
    );
    r.state = State::Queued;
    checkpoint(&dir.join("run.json"), &mut r)?;
    Ok(r)
}

fn stop_waiting(dir: &Path, mut r: Run) -> Result<Run> {
    for s in &r.plan.steps {
        let outcome = r
            .results
            .entry(s.id.clone())
            .or_insert_with(|| Outcome::new(State::Stopped));
        if outcome.state == State::Waiting {
            outcome.state = State::Stopped;
            outcome.note = "Stopped before a decision".into();
            outcome.elapsed_ms = now().saturating_sub(outcome.started_ms);
        }
    }
    r.ended_ms = Some(now());
    r.state = State::Stopped;
    let rendered = report::render(dir, &r);
    checkpoint(&dir.join("run.json"), &mut r)?;
    rendered?;
    Ok(r)
}

pub fn stop(home: &Path, id: &str, actor: &str) -> Result<serde_json::Value> {
    let r = load(home, id)?;
    ensure!(
        r.state.active() || r.state == State::Waiting,
        "already finished"
    );
    let dir = directory(home, &r);
    atomic(&dir.join("stop"), actor.as_bytes())?;
    // A decision has no live supervisor. Serialize with an answer or a just-finished pause.
    if load(home, id)?.state == State::Waiting {
        let guard = File::options()
            .read(true)
            .write(true)
            .open(dir.join("owner"))?;
        guard.lock()?;
        let r = load(home, id)?;
        if r.state == State::Waiting {
            return Ok(crate::summary(home, &stop_waiting(&dir, r)?));
        }
    }
    Ok(serde_json::json!({"stop_requested":id}))
}
