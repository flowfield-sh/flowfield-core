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
    parent: Option<&Run>,
) -> Result<Run> {
    plan.check(local)?;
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
    let r = Run {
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
    };
    save(&tmp.path().join("run.json"), &r)?;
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
pub fn drive(home: &Path, key: &str) -> Result<Run> {
    name(key)?;
    let dir = home.join("runs").join(key);
    let _guard = lock(&dir.join("owner"))?.context("another supervisor owns the run")?;
    let mut r = load(home, key)?;
    ensure!(r.state == State::Queued, "run is not queued");
    ensure!(tree(&dir.join("source"))? == r.snapshot, "changed source");
    let cancel = Arc::new(AtomicBool::new(false));
    for sig in [libc::SIGINT, libc::SIGTERM] {
        signal_hook::flag::register(sig, cancel.clone())?;
    }
    let record = dir.join("run.json");
    r.state = State::Running;
    save(&record, &r)?;
    let mut workers = vec![];
    let (tx, rx) = std::sync::mpsc::channel::<(String, Outcome)>();
    loop {
        let stopped = cancel.load(Ordering::Relaxed) || dir.join("stop").exists();
        let mut dirty = false;
        for step in &r.plan.steps {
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
            let lease = if let Some(k) = &step.resource {
                let Some(l) = lock(&home.join("locks").join(k))? else {
                    continue;
                };
                Some(l)
            } else {
                None
            };
            r.results
                .insert(step.id.clone(), Outcome::new(State::Running));
            save(&record, &r)?;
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
            save(&record, &r)?;
        }
        if r.results.len() == r.plan.steps.len() && !r.results.values().any(|o| o.state.active()) {
            break;
        }
        if let Ok((k, out)) = rx.recv_timeout(Duration::from_millis(75)) {
            r.results.insert(k, out);
            save(&record, &r)?;
        }
    }
    for w in workers {
        let _ = w.join();
    }
    r.ended_ms = Some(now());
    r.state = if r.results.values().any(|o| o.state == State::Stopped) {
        State::Stopped
    } else if r.results.values().all(|o| o.state == State::Passed) {
        State::Passed
    } else {
        State::Failed
    };
    save(&record, &r)?;
    report::render(&dir, &r)?;
    Ok(r)
}
