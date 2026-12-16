use crate::{
    execute,
    model::*,
    queue::{self, Claim},
    report,
    store::*,
};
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
pub enum Source<'a> {
    Git(Option<&'a Path>, &'a str),
    Frozen(&'a Run),
}
pub fn create(
    home: &Path,
    plan: Plan,
    source: Source<'_>,
    local: bool,
    agents: usize,
    event: Option<serde_json::Value>,
    budget: Option<&str>,
) -> Result<Run> {
    prepare(home, plan, source, local, agents, event, budget)?.publish(home)
}
pub struct Staged {
    dir: tempfile::TempDir,
    pub run: Run,
    checkout: Option<PathBuf>,
}
impl Staged {
    fn publish(self, home: &Path) -> Result<Run> {
        self.commit(home, |_, _, _| Ok(()))
    }
    pub fn commit(
        mut self,
        home: &Path,
        extra: impl FnOnce(&rusqlite::Connection, &str, &Run) -> Result<()>,
    ) -> Result<Run> {
        let r = &mut self.run;
        transitions(home, r);
        // Make the snapshot available before its row becomes visible. A crash can
        // leave an unreferenced directory, never a runnable entry without a source.
        let target = directory(home, r);
        crate::db::write(home, |tx, p| {
            if let Some(key) = &r.budget {
                crate::project::reserve(tx, p, key, &r.id)?;
            }
            crate::db::insert(tx, p, r)?;
            crate::drift::bind(tx, p, r, self.checkout.as_deref())?;
            extra(tx, p, r)?;
            fs::rename(self.dir.path(), target)?;
            Ok(())
        })?;
        Ok(self.run)
    }
}
pub fn prepare(
    home: &Path,
    plan: Plan,
    source: Source<'_>,
    local: bool,
    agents: usize,
    event: Option<serde_json::Value>,
    budget: Option<&str>,
) -> Result<Staged> {
    let parent = match source {
        Source::Frozen(r) => Some(r),
        _ => None,
    };
    let input = crate::intake::bind(&plan, event)?;
    let mut staged = stage(
        home,
        plan,
        local,
        agents,
        Setup {
            parent,
            input,
            budget,
        },
        |dir| {
            let Source::Git(repo, at) = source else {
                unreachable!()
            };
            snapshot(home, dir, repo, at)
        },
    )?;
    if let Source::Git(Some(repo), _) = source {
        staged.checkout = Some(repo.canonicalize()?);
    }
    Ok(staged)
}

pub fn capture(home: &Path, name: String, data: &[u8]) -> Result<Run> {
    ensure!(
        name.len() <= 128
            && name.starts_with(|c: char| c.is_ascii_alphanumeric())
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)),
        "expected a simple file name, e.g. issue.json"
    );
    let plan = Plan {
        version: 1,
        title: format!("Capture {name}"),
        description: Default::default(),
        tags: vec![],
        parallel: 1,
        steps: vec![Step {
            id: "capture".into(),
            capture: true,
            outputs: vec![name.clone().into()],
            ..Step::default()
        }],
    };
    stage(home, plan, false, 0, Setup::default(), |dir| {
        let source = dir.join("source");
        fs::create_dir(&source)?;
        fs::write(source.join(&name), data)?;
        Ok((format!("stdin/{name}"), tree(&source)?))
    })?
    .publish(home)
}

pub fn import(
    home: &Path,
    origin: String,
    files: std::collections::BTreeMap<String, Vec<u8>>,
    removals: std::collections::BTreeMap<String, String>,
) -> Result<Run> {
    let plan = Plan {
        version: 1,
        title: "Import reviewed files".into(),
        description: Default::default(),
        tags: vec![],
        parallel: 1,
        steps: vec![Step {
            id: "import".into(),
            capture: true,
            outputs: files.keys().map(PathBuf::from).collect(),
            removals: removals.keys().map(PathBuf::from).collect(),
            ..Step::default()
        }],
    };
    // Validate all names and detect collisions before writing any package files.
    plan.check(false)?;
    stage(home, plan, false, 0, Setup::default(), |dir| {
        let source = dir.join("source");
        fs::create_dir(&source)?;
        let write = |group: &str, key: &str, bytes: &[u8]| -> Result<()> {
            let dest = source.join(group).join(key);
            fs::create_dir_all(dest.parent().context("missing package directory")?)?;
            crate::maintenance::write_new(&dest, blake3::hash(bytes).to_hex().as_str(), bytes)?;
            Ok(())
        };
        for (key, data) in files {
            write("artifacts", &key, &data)?;
        }
        for (key, hash) in removals {
            write("removals", &key, hash.as_bytes())?;
        }
        Ok((origin, tree(&source)?))
    })?
    .publish(home)
}

#[derive(Default)]
struct Setup<'a> {
    parent: Option<&'a Run>,
    input: Option<crate::intake::Input>,
    budget: Option<&'a str>,
}

fn stage(
    home: &Path,
    mut plan: Plan,
    local: bool,
    agents: usize,
    setup: Setup<'_>,
    prepare: impl FnOnce(&Path) -> Result<(String, String)>,
) -> Result<Staged> {
    let Setup {
        parent,
        input,
        budget,
    } = setup;
    // Keep the original binding even if the policy changes while we copy a snapshot.
    let policy = if let Some(prev) = parent {
        crate::project::current(home, prev)?;
        crate::project::verify_budget(home, prev)?;
        prev.policy.clone()
    } else {
        crate::project::fingerprint(home)?
    };
    crate::project::execution(home, &plan)?;
    plan.check(local)?;
    crate::runner::preflight(&plan)?;
    ensure!(
        plan.steps.iter().filter(|s| s.agent.is_some()).count() <= agents,
        "agent allowance exceeded. Set --agents N for authorized native sessions"
    );
    let mut recipe_hash = crate::library::hash_plan(&plan)?;
    if let Some(prev) = parent
        && recipe_hash == crate::library::hash_plan(&prev.plan)?
        && let Some(hash) = &prev.recipe_hash
    {
        recipe_hash = hash.clone();
    }
    execute::resolve_images(&mut plan)?;
    let id = id();
    let tmp = tempfile::Builder::new().prefix("stage-").tempdir_in(home)?;
    let (source, digest) = if let Some(prev) = parent {
        repeat_source(
            &home.join("runs").join(&prev.id).join("source"),
            &tmp.path().join("source"),
        )?;
        ensure!(
            freeze(home, &tmp.path().join("source"))? == prev.snapshot,
            "source has changed"
        );
        (prev.source.clone(), prev.snapshot.clone())
    } else {
        prepare(tmp.path())?
    };
    ensure!(
        source.starts_with("package ")
            || plan
                .steps
                .iter()
                .all(|s| !s.capture || s.removals.is_empty()),
        "only package captures can carry removals"
    );
    for agent in plan.steps.iter().filter_map(|s| s.agent.as_ref()) {
        agent.verify_context(&tmp.path().join("source"), None)?;
    }
    let r = Run {
        pruned_ms: None,
        decisions: vec![],
        id,
        actor: std::env::var("USER").unwrap_or_else(|_| "local".into()),
        created_ms: now(),
        ended_ms: None,
        state: State::Queued,
        source,
        snapshot: digest,
        recipe_hash: Some(recipe_hash),
        plan,
        parent: parent.map(|p| p.id.clone()),
        input,
        policy,
        budget: budget.map(str::to_owned),
        results: Default::default(),
        events: vec![],
    };
    Ok(Staged {
        dir: tmp,
        run: r,
        checkout: None,
    })
}
pub fn directory(home: &Path, r: &Run) -> PathBuf {
    home.join("runs").join(&r.id)
}
pub fn spawn(home: &Path, r: &Run) -> Result<()> {
    let f = File::create(directory(home, r).join("supervisor.log"))?;
    let (root, project) = crate::db::scope(home)?;
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--home").arg(root);
    if !project.is_empty() {
        command.args(["--project", project]);
    }
    let mut child = command
        .args(["drive", &r.id])
        .stdin(Stdio::null())
        .stdout(Stdio::from(f.try_clone()?))
        .stderr(f)
        .process_group(0)
        .spawn()?;
    // A persistent controller must collect its children.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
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

/// Record changes of holder without writing the run on every poll.
fn queue_for_resource(
    r: &mut Run,
    step: &Step,
    k: &str,
    position: usize,
    holder: Option<String>,
) -> bool {
    let outcome = r.results.entry(step.id.clone()).or_insert_with(|| {
        let mut o = Outcome::new(State::Queued);
        o.worker_started = step.agent.as_ref().map(|_| false);
        o
    });
    if outcome
        .resource_wait
        .as_ref()
        .is_none_or(|w| w.holder != holder || w.position != Some(position))
    {
        outcome.note = format!(
            "Waiting for {k}{} · Queue position {position}",
            holder
                .as_deref()
                .map(|h| format!(" held by {h}"))
                .unwrap_or_default()
        );
        outcome.resource_wait = Some(ResourceWait {
            position: Some(position),
            since_ms: outcome.started_ms,
            holder,
            elapsed_ms: 0,
        });
        return true;
    }

    false
}

fn finish_wait(run: &mut Run, step: &Step, state: State, note: String) {
    let mut result = Outcome::new(state);
    result.worker_started = step.agent.as_ref().map(|_| false);
    result.note = note;
    result.resource_wait = run.results.remove(&step.id).and_then(|o| o.resource_wait);
    if let Some(wait) = &mut result.resource_wait {
        wait.position = None;
        wait.elapsed_ms = now().saturating_sub(wait.since_ms);
        result.elapsed_ms = wait.elapsed_ms;
        result.started_ms = wait.since_ms;
    }
    run.results.insert(step.id.clone(), result);
}

pub fn drive(home: &Path, key: &str) -> Result<Run> {
    name(key)?;
    let dir = home.join("runs").join(key);
    let _guard = lock(&dir.join("owner"))?.context("another supervisor owns the run")?;
    let mut r = load(home, key)?;
    ensure!(r.state == State::Queued, "run is not queued");
    ensure!(
        !r.results.values().any(|o| o.state == State::Running),
        "queued run has unresolved work"
    );
    r.plan.check(true)?;
    for step in &r.plan.steps {
        ensure!(
            !crate::runner::worker_live(&dir, &step.id)?,
            "worker process still active. Inspect the queue"
        );
    }
    crate::project::verify_budget(home, &r)?;
    crate::runner::preflight(&r.plan)?;
    verify_checkpoint(&dir, &r)?;
    if let Err(error) =
        crate::project::current(home, &r).and_then(|_| crate::project::execution(home, &r.plan))
    {
        // A rejection must remain possible after policy drift, but must never
        // resume independent work under the stale policy.
        if !r.results.values().any(|o| o.state == State::Declined) {
            return Err(error);
        }
        for s in &r.plan.steps {
            let o = r
                .results
                .entry(s.id.clone())
                .or_insert_with(|| Outcome::new(State::Skipped));
            if o.state == State::Queued {
                o.state = State::Skipped;
            }
            if o.state == State::Skipped {
                o.note = "Project policy changed".into();
            }
        }
        r.ended_ms = Some(now());
        r.state = State::Declined;
        checkpoint(home, &mut r)?;
        report::render(&dir, &r)?;
        return Ok(r);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    for sig in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(sig, cancel.clone())?;
    }
    r.state = State::Running;
    checkpoint(home, &mut r)?;
    let plan = r.plan.clone();
    let parallel = crate::project::parallel(home)?;
    let mut workers = vec![];
    let (tx, rx) = std::sync::mpsc::channel::<(String, Outcome)>();
    loop {
        let stopped = cancel.load(Ordering::Relaxed) || dir.join("stop").exists();
        let mut dirty = false;
        for step in &plan.steps {
            if r.results
                .get(&step.id)
                .is_some_and(|o| o.state != State::Queued)
            {
                continue;
            }
            if stopped {
                finish_wait(&mut r, step, State::Stopped, String::new());
                dirty = true;
                continue;
            }
            if let Some(wait) = r
                .results
                .get(&step.id)
                .and_then(|o| o.resource_wait.as_ref())
                && let Some(limit) = step.resource_timeout
                && now().saturating_sub(wait.since_ms) >= limit.saturating_mul(1000)
            {
                finish_wait(
                    &mut r,
                    step,
                    State::Failed,
                    format!(
                        "Timed out waiting for resource {} after {limit}s",
                        step.resource.as_deref().unwrap_or_default()
                    ),
                );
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
            if r.results
                .values()
                .filter(|o| o.state == State::Running)
                .count()
                >= r.plan.parallel
            {
                // A step that cannot launch must not block a ready step in another run.
                if let Some(o) = r.results.get_mut(&step.id)
                    && let Some(wait) = &mut o.resource_wait
                    && wait.position.take().is_some()
                {
                    o.note = "Waiting for a parallel slot".to_owned();
                    dirty = true;
                }
                continue;
            }
            if let Some(q) = &step.question {
                if r.results.values().any(|o| o.state.active()) {
                    continue;
                }
                let mut pending = Outcome::new(State::Waiting);
                pending.note = q.clone();
                r.results.insert(step.id.clone(), pending);
                r.state = State::Waiting;
                checkpoint(home, &mut r)?;
                report::render(&dir, &r)?;
                if dir.join("stop").exists() {
                    return stop_waiting(home, &dir, r);
                }
                return Ok(r);
            }
            // Project slots apply across processes. Never hold one while waiting
            // for a named resource or a human decision.
            let slot = if let Some(n) = parallel {
                let mut slot = None;
                for i in 0..n {
                    if let Some(file) = lock(&home.join("locks").join(format!("parallel.{i}")))? {
                        slot = Some(file);
                        break;
                    }
                }
                if slot.is_none() {
                    let o = r
                        .results
                        .entry(step.id.clone())
                        .or_insert_with(|| Outcome::new(State::Queued));
                    if o.note != "Waiting for a project slot" {
                        o.note = "Waiting for a project slot".into();
                        if let Some(w) = o.resource_wait.as_mut() {
                            w.position = None;
                        }
                        dirty = true;
                    }
                    continue;
                }
                slot
            } else {
                None
            };
            if let Some(k) = &step.resource {
                match queue::claim(home, k, key, &step.id) {
                    Ok(Claim::Granted) => {}
                    Ok(Claim::Waiting(position, holder)) => {
                        dirty |= queue_for_resource(&mut r, step, k, position, holder);
                        continue;
                    }
                    Err(e) => {
                        finish_wait(&mut r, step, State::Failed, e.to_string());
                        dirty = true;
                        continue;
                    }
                }
            }
            let mut active = Outcome::new(State::Running);
            active.resource_wait = r.results.remove(&step.id).and_then(|o| o.resource_wait);
            if let Some(wait) = &mut active.resource_wait {
                wait.position = None;
                wait.elapsed_ms = now().saturating_sub(wait.since_ms);
            }
            r.results.insert(step.id.clone(), active);
            checkpoint(home, &mut r)?;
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
                drop(slot);
                let _ = tx.send((step.id, result));
            }));
        }
        if dirty {
            checkpoint(home, &mut r)?;
        }
        if r.results.len() == r.plan.steps.len() && !r.results.values().any(|o| o.state.active()) {
            break;
        }
        if let Ok((k, mut out)) = rx.recv_timeout(Duration::from_millis(75)) {
            out.resource_wait = r.results.remove(&k).and_then(|o| o.resource_wait);
            let step = dir.join("steps").join(&k);
            r.results.insert(k, out);
            checkpoint(home, &mut r)?;
            crate::logs::cleanup(&step);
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
    checkpoint(home, &mut r)?;
    rendered?;
    Ok(r)
}

pub fn answer(
    home: &Path,
    key: &str,
    step: &str,
    answer: &str,
    verdict: Option<Verdict>,
    revision: Option<&str>,
) -> Result<Run> {
    let reject = matches!(verdict, Some(Verdict::ChangesRequested | Verdict::Decline));
    name(key)?;
    name(step)?;
    ensure!(!answer.trim().is_empty(), "empty response");
    let dir = home.join("runs").join(key);
    let _guard = lock(&dir.join("owner"))?.context("run still being updated")?;
    let mut r = load(home, key)?;
    ensure!(r.state == State::Waiting, "no pending question");
    if let Some(expected) = revision {
        ensure!(
            crate::drift::revision(&r, &crate::drift::status(home, &r))? == expected,
            "review changed. Reload the run before deciding"
        )
    }
    if !reject && verdict != Some(Verdict::Hold) {
        crate::project::current(home, &r)?;
        crate::project::execution(home, &r.plan)?;
    }
    ensure!(!dir.join("stop").exists(), "stop requested");
    verify_checkpoint(&dir, &r)?;
    let o = r.results.get_mut(step).context("unknown question")?;
    ensure!(o.state == State::Waiting, "question already resolved");
    if let Some(verdict) = verdict {
        ensure!(answer.len() <= 8192, "keep decision reasons under 8 KiB");
        let actor = std::env::var("USER").unwrap_or_else(|_| "local".into());
        if !r.decisions.last().is_some_and(|d| {
            d.step == step && d.verdict == verdict && d.actor == actor && d.reason == answer
        }) {
            r.decisions.push(Decision {
                step: step.into(),
                verdict,
                at_ms: now(),
                actor,
                reason: answer.into(),
            });
        }
        if verdict == Verdict::Hold {
            o.note = "On hold".into();
            checkpoint(home, &mut r)?;
            report::render(&dir, &r)?;
            return Ok(r);
        }
    }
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
    checkpoint(home, &mut r)?;
    Ok(r)
}

fn stop_waiting(home: &Path, dir: &Path, mut r: Run) -> Result<Run> {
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
    checkpoint(home, &mut r)?;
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
            return Ok(crate::summary(home, &stop_waiting(home, &dir, r)?));
        }
    }
    Ok(serde_json::json!({"stop_requested":id}))
}
