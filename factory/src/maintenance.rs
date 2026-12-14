//! Explicit operator actions. Interrupted work never runs again implicitly.
use crate::{engine::directory, model::*, report, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::Path,
};

pub fn export(
    home: &Path,
    id: &str,
    step: &str,
    key: &str,
    hash_expected: &str,
    dest: &Path,
) -> Result<Value> {
    let r = load(home, id)?;
    ensure!(
        r.state == State::Passed,
        "only passed runs can deliver files"
    );
    crate::project::current(home, &r)?;
    ensure!(key.starts_with("artifacts/"), "choose a declared artifact");
    let src = artifact_path(&directory(home, &r), &r, step, key)?;
    ensure!(
        r.results[step].files[key].hash == hash_expected,
        "hash mismatch. Review the selected output"
    );
    let artifact = write_new(dest, hash_expected, File::open(src)?)?;
    Ok(json!({"run":id,"step":step,"file":key,"path":dest,"artifact":artifact}))
}
pub fn write_new(
    dest: &Path,
    hash_expected: &str,
    mut data: impl std::io::Read,
) -> Result<Artifact> {
    let parent = dest.parent().context("destination")?;
    let mut temp = tempfile::NamedTempFile::new_in(if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    })?;
    std::io::copy(&mut data, temp.as_file_mut())?;
    temp.as_file().sync_all()?;
    let snapshot = hash(temp.path())?;
    ensure!(
        snapshot.hash == hash_expected,
        "hash mismatch. Review the selected output"
    );
    temp.persist_noclobber(dest)
        .context("export needs a new destination")?;
    Ok(snapshot)
}

pub fn clean(home: &Path, id: &str) -> Result<Value> {
    let r = load(home, id)?;
    let dir = directory(home, &r);
    let _owner = lock(&dir.join("owner"))?.context("supervisor active")?;
    ensure!(r.ended_ms.is_some(), "run unfinished");
    let mut removed = 0;
    for step in &r.plan.steps {
        name(&step.id)?;
        let base = dir.join("steps").join(&step.id);
        if !base.try_exists()? {
            continue;
        }
        ensure!(base.symlink_metadata()?.is_dir(), "invalid step");
        for k in ["work", "scratch"] {
            let p = base.join(k);
            if p.try_exists()? {
                ensure!(p.symlink_metadata()?.is_dir(), "invalid scratch path");
                fs::remove_dir_all(p)?;
                removed += 1;
            }
        }
    }
    Ok(json!({"id":id,"directories_removed":removed}))
}

pub struct Lease {
    _lock: File,
    record: std::path::PathBuf,
}
impl Lease {
    pub fn holder(home: &Path, key: &str) -> Option<String> {
        // The lock may have just changed hands while its marker is being written.
        read::<String>(&home.join("locks").join(format!("{key}.claim"))).ok()
    }
    pub fn claim(home: &Path, key: &str, owner: &str) -> Result<Option<Self>> {
        name(key)?;
        let Some(f) = lock(&home.join("locks").join(key))? else {
            return Ok(None);
        };
        let record = home.join("locks").join(format!("{key}.claim"));
        if record.try_exists()? {
            let old: String = read(&record)?;
            anyhow::bail!(
                "resource {key} still reserved by interrupted run {old}. Check its workers before recovery"
            );
        }
        save(&record, &owner)?;
        Ok(Some(Self { _lock: f, record }))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.record);
    }
}

pub fn recover(home: &Path, id: &str, confirmed: bool) -> Result<Run> {
    name(id)?;
    let dir = home.join("runs").join(id);
    let _owner = lock(&dir.join("owner"))?.context("supervisor active")?;
    let mut r = load(home, id)?;
    ensure!(
        r.state.active(),
        "only queued or running records can be interrupted"
    );
    ensure!(
        confirmed,
        "first verify all workers and ff-{id}-* containers have exited, then pass --confirm-clean"
    );
    for step in &r.plan.steps {
        ensure!(
            !crate::runner::worker_live(&dir, &step.id)?,
            "worker process still active. Wait before recovery"
        );
    }
    for step in &r.plan.steps {
        if let Some(resource) = &step.resource {
            name(resource)?;
            if let Some(_guard) = lock(&home.join("locks").join(resource))? {
                let marker = home.join("locks").join(format!("{resource}.claim"));
                if marker.try_exists()? && read::<String>(&marker)? == id {
                    fs::remove_file(marker)?;
                }
            }
        }
        let o = r
            .results
            .entry(step.id.clone())
            .or_insert_with(|| Outcome::new(State::Skipped));
        if o.state == State::Queued {
            o.state = State::Skipped;
            o.note = "Supervisor lost before resource acquisition".into();
            if let Some(wait) = &mut o.resource_wait {
                wait.position = None;
                wait.elapsed_ms = now().saturating_sub(wait.since_ms);
            }
        } else if o.state.active() {
            let step_dir = dir.join("steps").join(&step.id);
            for key in ["stdout", "stderr"] {
                if step_dir.join(format!("log-{key}.json")).try_exists()? {
                    crate::logs::collect(&step_dir, key, o)?;
                }
            }
            o.state = State::Interrupted;
            o.note =
                "Supervisor lost. Outcome unknown. Inspect side effects before repeating.".into();
        }
    }
    r.state = State::Interrupted;
    r.ended_ms = Some(now());
    checkpoint(&dir.join("run.json"), &mut r)?;
    for id in r.results.keys() {
        name(id)?;
        crate::logs::cleanup(&dir.join("steps").join(id));
    }
    report::render(&dir, &r)?;
    Ok(r)
}

/// Only a complete, passed run may supply an automatically generated handoff.
pub fn pin(home: &Path, id: &str, step: &str, alias: Option<&str>) -> Result<Value> {
    let alias = alias.unwrap_or(step);
    name(alias)?;
    let run = load(home, id)?;
    let hashes = declared_files(home, &run, step, false)?.hashes;
    let saved = Saved {
        run: id.to_string(),
        step: step.to_string(),
        hashes,
    };
    Ok(json!({"id":alias,"saved":saved}))
}

#[derive(Default)]
struct Changes<'a> {
    files: std::collections::BTreeMap<&'a str, &'a Artifact>,
    removals: std::collections::BTreeMap<&'a str, String>,
    hashes: std::collections::BTreeMap<String, String>,
}

fn declared_files<'a>(home: &Path, run: &'a Run, step: &str, review: bool) -> Result<Changes<'a>> {
    ensure!(
        run.state == State::Passed || (review && run.state == State::Waiting),
        "only passed runs can supply a bundle or pin"
    );
    let outcome = run.results.get(step).context("unknown producer")?;
    ensure!(outcome.state == State::Passed, "step did not pass");
    let dir = directory(home, run);
    let mut changes = Changes::default();
    for (key, a) in &outcome.files {
        let Some((kind @ ("artifacts" | "removals"), rel)) = key.split_once('/') else {
            continue;
        };
        relative(Path::new(rel))?;
        ensure!(
            !rel.split('/')
                .any(|s| s.eq_ignore_ascii_case(".git") || s.eq_ignore_ascii_case(".inputs")),
            "reserved path"
        );
        let path = artifact_path(&dir, run, step, key)?;
        if kind == "artifacts" {
            changes.files.insert(rel, a);
        } else {
            changes.removals.insert(rel, fs::read_to_string(path)?);
        }
        changes.hashes.insert(key.clone(), a.hash.clone());
    }
    ensure!(!changes.hashes.is_empty(), "step has no declared changes");
    Ok(changes)
}

/// Bind review to the run, producer, file names and contents. Never partially publish a tree.
pub fn bundle(
    home: &Path,
    id: &str,
    step: &str,
    to: Option<&Path>,
    expected: Option<&str>,
) -> Result<Value> {
    manifest(home, id, step, to, expected, false)
}

/// Read-only review can precede an answer. All transfer paths still require a passed run.
pub fn inspect(home: &Path, id: &str, step: &str) -> Result<Value> {
    manifest(home, id, step, None, None, true)
}
fn manifest(
    home: &Path,
    id: &str,
    step: &str,
    to: Option<&Path>,
    expected: Option<&str>,
    review: bool,
) -> Result<Value> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    let run = load(home, id)?;
    let Changes {
        files, removals, ..
    } = declared_files(home, &run, step, review && to.is_none())?;
    let dir = directory(home, &run);
    let reviewed = if removals.is_empty() {
        serde_json::to_vec(&("bundle-v1", id, step, &files))?
    } else {
        serde_json::to_vec(&("bundle-v2", id, step, &files, &removals))?
    };
    // Equal content across runs is useful for comparison. Delivery still requires
    // the run-specific review digest, including the producer's identity.
    let content = serde_json::to_vec(&("bundle-content-v1", &files, &removals))?;
    let content_hash = blake3::hash(&content).to_hex().to_string();
    let digest = blake3::hash(&reviewed).to_hex().to_string();
    if let Some(dest) = to {
        crate::project::current(home, &run)?;
        ensure!(
            !files.is_empty(),
            "a removal-only change has no files to copy"
        );
        ensure!(
            expected == Some(&digest),
            "reviewed bundle hash does not match"
        );
        let parent = dest
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let stage = tempfile::Builder::new()
            .prefix(".bundle-")
            .tempdir_in(parent)?;
        for (rel, a) in &files {
            let target = stage.path().join(rel);
            fs::create_dir_all(target.parent().context("parent")?)?;
            let path = artifact_path(&dir, &run, step, &format!("artifacts/{rel}"))?;
            write_new(&target, &a.hash, File::open(path)?)?;
        }
        renameat_with(CWD, stage.path(), CWD, dest, RenameFlags::NOREPLACE)
            .context("bundle needs a new directory on a filesystem supporting exclusive rename")?;
        let _ = stage.keep();
    }
    Ok(
        json!({"run":id,"step":step,"files":files,"removals":removals,"hash":digest,"content_hash":content_hash,"directory":to,"state":run.state}),
    )
}
