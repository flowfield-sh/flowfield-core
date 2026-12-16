//! Inspect a restored store independently of execution. Never run a recipe,
//! infer an answer, or change a retained snapshot to make a check pass.
use crate::{catalog, model::State, store::*};
use anyhow::{Context, Result, ensure};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs, path::Path};

#[derive(Default, Serialize)]
pub struct Audit {
    runs: usize,
    files: usize,
    workflows: usize,
    receipts: usize,
    pub repaired: usize,
    pruned: usize,
    pub issues: Vec<String>,
}

fn inspect_run(home: &Path, id: &str, audit: &mut Audit) -> Result<()> {
    let run = load(home, id)?;
    let dir = home.join("runs").join(id);
    audit.runs += 1;
    run.plan.check(true)?;
    crate::project::verify_budget(home, &run)?;
    if run.pruned_ms.is_some() {
        ensure!(
            run.ended_ms.is_some() && !run.state.active() && run.state != State::Waiting,
            "invalid retention record"
        );
        let mark =
            crate::db::get::<Value>(home, "pruned", id)?.context("missing retention receipt")?;
        ensure!(
            mark["complete"] == true && !dir.try_exists()?,
            "cleanup interrupted. Inspect retention --prune"
        );
        audit.pruned += 1;
        return Ok(());
    }
    for d in &run.decisions {
        ensure!(
            run.plan
                .steps
                .iter()
                .any(|s| s.id == d.step && s.question.is_some())
                && !d.reason.trim().is_empty(),
            "invalid decision"
        );
        if d.verdict != crate::model::Verdict::Hold {
            let outcome = run.results.get(&d.step).context("missing reviewed step")?;
            let expected = if d.verdict == crate::model::Verdict::Approve {
                State::Passed
            } else {
                State::Declined
            };
            let answer = artifact_path(&dir, &run, &d.step, "stdout")?;
            ensure!(
                outcome.state == expected && fs::read(answer)? == d.reason.as_bytes(),
                "decision disagrees with answer"
            );
        }
    }
    if run.state == State::Passed
        && run.plan.steps.iter().any(|step| {
            run.results
                .get(&step.id)
                .is_none_or(|o| o.state != State::Passed)
        })
    {
        audit
            .issues
            .push(format!("run {id}: incomplete results for passed run"));
    }
    if tree(&dir.join("source")).ok().as_ref() != Some(&run.snapshot) {
        audit
            .issues
            .push(format!("run {id}: missing or changed snapshot"));
    }
    for (step, outcome) in &run.results {
        let Some(definition) = run.plan.steps.iter().find(|s| s.id == *step) else {
            audit
                .issues
                .push(format!("run {id}: result for unknown step {step}"));
            continue;
        };
        if outcome.state == State::Passed {
            let mut expected = definition
                .outputs
                .iter()
                .map(|p| format!("artifacts/{}", p.display()))
                .chain(
                    definition
                        .removals
                        .iter()
                        .map(|p| format!("removals/{}", p.display())),
                )
                .collect::<Vec<_>>();
            if let Some(pin) = &definition.saved {
                expected.extend(pin.hashes.keys().cloned());
            } else if definition.event.is_some() {
                let key = crate::intake::KEY;
                ensure!(
                    outcome
                        .files
                        .get(key)
                        .is_some_and(|a| Some(&a.hash) == run.input.as_ref().map(|e| &e.hash)),
                    "event output mismatch"
                );
            } else if !outcome.reused && !definition.capture {
                expected.push("stdout".to_owned());
            }
            for key in expected {
                if !outcome.files.contains_key(&key) {
                    audit
                        .issues
                        .push(format!("run {id}: missing evidence record {step}/{key}"));
                }
            }
        }
        for (key, receipt) in &outcome.files {
            audit.files += 1;
            if artifact_path(&dir, &run, step, key)
                .and_then(|p| Ok(p.metadata()?.len()))
                .ok()
                != Some(receipt.bytes)
            {
                audit.issues.push(format!(
                    "run {id}: missing or changed evidence {step}/{key}"
                ));
            }
        }
    }
    if let Some(parent) = run.parent {
        load(home, &parent).context("missing parent run")?;
    }
    for step in &run.plan.steps {
        if let Some(saved) = &step.saved {
            let source = load(home, &saved.run).context("missing pinned run")?;
            for (key, hash) in &saved.hashes {
                if source
                    .results
                    .get(&saved.step)
                    .and_then(|o| o.files.get(key))
                    .is_none_or(|a| a.hash != *hash)
                {
                    audit
                        .issues
                        .push(format!("run {id}: invalid pin {}/{key}", step.id));
                }
            }
        }
    }
    Ok(())
}

pub fn store(home: &Path, repair: bool) -> Result<(Value, bool)> {
    use crate::db;
    let mut audit = Audit::default();
    let conn = db::open(home)?;
    let p = db::scope(home)?.1;
    for issue in db::strings(&conn, "PRAGMA integrity_check", [])? {
        if issue != "ok" {
            audit.issues.push(issue);
        }
    }
    for issue in db::strings(
        &conn,
        "SELECT DISTINCT \"table\" FROM pragma_foreign_key_check",
        [],
    )? {
        audit.issues.push(format!("broken reference in {issue}"));
    }
    if !home
        .join("locks")
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
    {
        audit
            .issues
            .push("missing or invalid locks directory".into());
    }
    for id in db::strings(&conn, "SELECT id FROM runs WHERE project=?", [p])? {
        if let Err(e) = inspect_run(home, &id, &mut audit) {
            audit.issues.push(format!("run {id}: {e:#}"));
        }
    }
    for key in db::keys(home, "catalog")? {
        audit.workflows += 1;
        if let Err(e) = catalog::verify(home, &key, repair, &mut audit) {
            audit.issues.push(format!("registration {key}: {e:#}"));
        }
    }
    for key in db::strings(&conn, "SELECT request FROM requests WHERE project=?", [p])? {
        if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            audit.issues.push("invalid receipt name".into());
        }
        audit.receipts += 1;
    }
    for key in db::keys(home, "deliveries")? {
        if let Err(e) = crate::transfer::verify_receipt(home, &key) {
            audit.issues.push(format!("delivery {key}: {e:#}"));
        }
    }
    if let Err(e) = crate::library::check(home) {
        audit.issues.push(format!("recipes: {e:#}"));
    }
    audit.issues.sort();
    Ok((json!(audit), audit.issues.is_empty()))
}
