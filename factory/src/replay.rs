//! Replay is a plan transformation. The normal scheduler, permissions, saved
//! output verifier and accounting rules apply to every child run.
use crate::{engine::directory, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::path::Path;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    All,
    Recheck,
    Failed,
}

pub fn plan(home: &Path, old: &Run, mode: Mode) -> Result<Plan> {
    let mut plan = old.plan.clone();
    match mode {
        Mode::All => return Ok(plan),
        Mode::Recheck => {
            ensure!(
                plan.steps.iter().any(|s| s.agent.is_some()),
                "no agent results to reuse"
            );
            plan.title = format!("Recheck · {}", plan.title);
        }
        Mode::Failed => {
            ensure!(old.state == State::Failed, "--failed requires a failed run");
            plan.title = format!("Retry · {}", plan.title);
        }
    }
    let dir = directory(home, old);
    for s in &mut plan.steps {
        if s.event.is_some() || (mode == Mode::Recheck && s.agent.is_none()) {
            continue;
        }
        let outcome = old.results.get(&s.id).context("missing step outcome")?;
        if mode == Mode::Failed {
            if outcome.state == State::Skipped || outcome.state == State::Failed {
                continue;
            }
            ensure!(
                s.question.is_none(),
                "a decision was already made. Review side effects before a full repeat"
            );
        }
        ensure!(outcome.state == State::Passed, "step {} did not pass", s.id);
        // Check all reused branches before allowing even an independent command
        // to start. The saved step checks each copy again at execution time.
        let mut hashes = std::collections::BTreeMap::new();
        for (key, artifact) in &outcome.files {
            artifact_path(&dir, old, &s.id, key)?;
            hashes.insert(key.clone(), artifact.hash.clone());
        }
        *s = Step {
            id: s.id.clone(),
            needs: std::mem::take(&mut s.needs),
            timeout_s: s.timeout_s,
            saved: Some(Saved {
                run: old.id.clone(),
                step: s.id.clone(),
                hashes,
            }),
            ..Step::default()
        };
    }
    plan.check(true)?;
    Ok(plan)
}

pub fn dry_run(home: &Path, old: &Run, plan: &Plan) -> Result<Value> {
    plan.check(true)?;
    ensure!(
        tree(&directory(home, old).join("source"))? == old.snapshot,
        "changed source"
    );
    let mut agents = 0;
    let mut local = false;
    let steps: Vec<_> = plan
        .steps
        .iter()
        .map(|s| {
            let action = if s.event.is_some() {
                "event"
            } else if s.capture {
                "capture"
            } else if s.saved.is_some() {
                "reuse"
            } else if s.agent.is_some() {
                agents += 1;
                "agent"
            } else if s.question.is_some() {
                "question"
            } else if s.image.is_some() {
                "docker"
            } else {
                local = true;
                "local"
            };
            json!({"id":s.id,"action":action})
        })
        .collect();
    Ok(
        json!({"parent":old.id, "snapshot":old.snapshot, "steps":steps,
              "requires_allow_local":local, "agents":agents}),
    )
}
