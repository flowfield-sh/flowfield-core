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
    pub issues: Vec<String>,
}

fn inspect_run(home: &Path, id: &str, audit: &mut Audit) -> Result<()> {
    let run = load(home, id)?;
    let dir = home.join("runs").join(id);
    audit.runs += 1;
    run.plan.check(true)?;
    crate::project::verify_budget(home, &run)?;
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

fn check_entry(
    home: &Path,
    kind: &str,
    path: &Path,
    repair: bool,
    audit: &mut Audit,
) -> Result<()> {
    let id = path
        .file_name()
        .and_then(|k| k.to_str())
        .context("invalid record name")?;
    let meta = path.symlink_metadata()?;
    if kind == "runs" {
        ensure!(meta.is_dir(), "invalid run directory");
        return inspect_run(home, id, audit);
    }
    ensure!(meta.is_file(), "expected a regular record");
    match kind {
        "catalog" => {
            let key = id
                .strip_suffix(".json")
                .context("unexpected catalog record")?;
            audit.workflows += 1;
            catalog::verify(home, key, repair, audit)?;
        }
        "streams" => {
            let ids: Vec<String> = read(path)?;
            for run in ids {
                load(home, &run).context("missing stream member")?;
            }
        }
        "requests" => {
            ensure!(
                id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit()),
                "invalid receipt name"
            );
            let target: String = read(path)?;
            load(home, &target).context("receipt target missing")?;
            audit.receipts += 1;
        }
        _ => unreachable!(),
    }
    Ok(())
}

pub fn store(home: &Path, repair: bool) -> Result<(Value, bool)> {
    let mut audit = Audit::default();
    if repair {
        for kind in ["requests", "locks"] {
            let dir = home.join(kind);
            match dir.symlink_metadata() {
                Ok(meta) => ensure!(meta.is_dir(), "invalid {kind} directory"),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
        }
    }
    if !home
        .join("locks")
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
    {
        audit.issues.push("missing or invalid locks directory. Confirm all runners stopped and restore controller state".into());
    }
    for kind in ["runs", "catalog", "streams", "requests"] {
        let dir = home.join(kind);
        if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            audit
                .issues
                .push(format!("missing or invalid {kind} directory"));
            continue;
        }
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if let Err(e) = check_entry(home, kind, &path, repair, &mut audit) {
                audit
                    .issues
                    .push(format!("{}: {e}", path.strip_prefix(home)?.display()));
            }
        }
    }
    let deliveries = home.join("deliveries");
    if deliveries.try_exists()? {
        ensure!(
            deliveries.symlink_metadata()?.is_dir(),
            "invalid deliveries directory"
        );
        for entry in fs::read_dir(deliveries)? {
            let path = entry?.path();
            if let Err(e) = crate::transfer::verify_receipt(home, &path) {
                audit
                    .issues
                    .push(format!("delivery {:?}: {e}", path.file_name()));
            }
        }
    }
    if let Err(e) = crate::library::check(home) {
        audit.issues.push(format!("recipes: {e:#}"));
    }
    audit.issues.sort();
    Ok((json!(audit), audit.issues.is_empty()))
}
