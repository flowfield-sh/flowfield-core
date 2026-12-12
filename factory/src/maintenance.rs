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
        if o.state.active() {
            o.state = State::Interrupted;
            o.note =
                "Supervisor lost. Outcome unknown. Inspect side effects before repeating.".into();
        }
    }
    r.state = State::Interrupted;
    r.ended_ms = Some(now());
    checkpoint(&dir.join("run.json"), &mut r)?;
    report::render(&dir, &r)?;
    Ok(r)
}
