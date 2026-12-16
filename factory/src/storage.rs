//! The database selects runs. Only explicit accounting walks their files.
//! Count allocated blocks once per inode, including snapshot pool links.
use crate::{db, model::*};
use anyhow::{Context, Result, ensure};
use rusqlite::params;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fs,
    os::unix::fs::MetadataExt,
    path::Path,
};

fn free(home: &Path) -> Option<u64> {
    let v = rustix::fs::statvfs(home).ok()?;
    v.f_bavail.checked_mul(v.f_frsize)
}
pub fn hint(home: &Path, r: &Run) -> Value {
    let bytes: u64 = r
        .results
        .values()
        .flat_map(|o| o.files.values())
        .map(|a| a.bytes)
        .sum();
    json!({"output_bytes":if r.pruned_ms.is_some(){0}else{bytes},"available_bytes":free(home)})
}

#[derive(Default)]
struct Meter {
    allocated: u64,
    linked: HashSet<(u64, u64)>,
}
impl Meter {
    fn add(&mut self, m: &fs::Metadata) {
        if m.nlink() == 1 || self.linked.insert((m.dev(), m.ino())) {
            self.allocated += m.blocks() * 512;
        }
    }
}
fn walk(dir: &Path, visit: &mut impl FnMut(&Path, &fs::Metadata)) -> Result<()> {
    let meta = match dir.symlink_metadata() {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    if meta.is_dir() {
        let mut paths = fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?;
        paths.sort_unstable();
        for path in paths {
            walk(&path, visit)?
        }
    } else {
        visit(dir, &meta)
    }
    Ok(())
}
fn run_path(home: &Path, id: &str) -> Result<std::path::PathBuf> {
    ensure!(
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid run ID"
    );
    let base = home.join("runs");
    ensure!(base.symlink_metadata()?.is_dir(), "invalid runs directory");
    Ok(base.join(id))
}
fn usage(path: &Path, total: &mut Meter) -> Result<Value> {
    let mut files = Meter::default();
    let mut source = Meter::default();
    let mut scratch = Meter::default();
    walk(path, &mut |p, m| {
        total.add(m);
        files.add(m);
        let rel = p.strip_prefix(path).unwrap();
        if rel.starts_with("source") {
            source.add(m)
        } else if rel.starts_with("steps")
            && rel
                .iter()
                .nth(2)
                .is_some_and(|s| s == "work" || s == "scratch")
        {
            scratch.add(m)
        }
    })?;
    Ok(
        json!({"allocated_bytes":files.allocated,"snapshot_bytes":source.allocated,"scratch_bytes":scratch.allocated}),
    )
}

pub fn inspect(home: &Path, id: Option<&str>, page: u32) -> Result<Value> {
    let (root, p) = db::scope(home)?;
    let conn = db::open(home)?;
    let mut meter = Meter::default();
    let mut rows = Vec::new();
    let mut by_project = BTreeMap::new();
    for key in db::strings(&conn, "SELECT project FROM projects ORDER BY project", [])? {
        let base = crate::control::project(root, (!key.is_empty()).then_some(&key))?;
        let before = meter.allocated;
        for run in db::strings(
            &conn,
            "SELECT id FROM runs WHERE project=? ORDER BY created DESC,id",
            [&key],
        )? {
            let dir = run_path(&base, &run)?;
            let mut row = usage(&dir, &mut meter)?;
            if key == p && id.is_none_or(|s| s == run) {
                row["id"] = json!(run);
                rows.push(row);
            }
        }
        walk(&base.join("objects"), &mut |_, m| meter.add(m))?;
        by_project.insert(key, meter.allocated - before);
    }
    for file in fs::read_dir(root)? {
        let file = file?;
        let name = file.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("history-v")
            && name.ends_with(".sqlite3")
            && file.file_type()?.is_file()
        {
            meter.add(&file.metadata()?);
        }
    }
    for file in [
        "dashboard.html",
        "history.sqlite3",
        "history.sqlite3-wal",
        "history.sqlite3-shm",
        "service.log",
    ] {
        walk(&root.join(file), &mut |_, m| meter.add(m))?;
    }
    ensure!(id.is_none() || !rows.is_empty(), "unknown run");
    rows.sort_by_key(|v| std::cmp::Reverse(v["allocated_bytes"].as_u64()));
    let n = rows.len();
    let page = page.clamp(1, n.div_ceil(50).max(1) as u32);
    let rows = rows
        .into_iter()
        .skip((page as usize - 1) * 50)
        .take(50)
        .collect::<Vec<_>>();
    Ok(
        json!({"store_bytes":meter.allocated,"project_bytes":by_project[p],"available_bytes":free(root),
        "page":page,"total":n,"runs":rows}),
    )
}

pub fn display(v: &Value) {
    fn size(n: &Value) -> String {
        let Some(n) = n.as_u64() else {
            return "unknown".into();
        };
        let mut val = n as f64;
        for unit in ["B", "KiB", "MiB", "GiB", "TiB"] {
            if val < 1024. || unit == "TiB" {
                return format!("{val:.1} {unit}");
            }
            val /= 1024.;
        }
        unreachable!()
    }
    println!(
        "Store {}   Project {}   Free {}",
        size(&v["store_bytes"]),
        size(&v["project_bytes"]),
        size(&v["available_bytes"])
    );
    println!(
        "{:32} {:>13} {:>13} {:>13}",
        "Run", "Allocated", "Snapshot", "Scratch"
    );
    for row in v["runs"].as_array().unwrap() {
        println!(
            "{:32} {:>13} {:>13} {:>13}",
            row["id"].as_str().unwrap(),
            size(&row["allocated_bytes"]),
            size(&row["snapshot_bytes"]),
            size(&row["scratch_bytes"])
        );
    }
    if let (Some(n), Some(page)) = (v["total"].as_u64(), v["page"].as_u64())
        && n > page * 50
    {
        println!("Next page: flowfield storage --page {}", page + 1);
    }
}

// A retained run may require another run's source or evidence. Protect both
// explicit references and receipts that may be retried by another caller.
fn protected(home: &Path) -> Result<BTreeMap<String, String>> {
    let conn = db::open(home)?;
    let p = db::scope(home)?.1;
    let mut reasons = BTreeMap::new();
    for (kind, sql) in [
        ("workstream", "SELECT id FROM streams WHERE project=?"),
        (
            "repeat",
            "SELECT parent FROM runs WHERE project=? AND parent IS NOT NULL",
        ),
        (
            "input",
            "SELECT json_extract(definition,'$.saved.run') FROM steps WHERE project=? AND json_extract(definition,'$.saved.run') IS NOT NULL",
        ),
        (
            "pin",
            "SELECT key FROM records WHERE project=? AND kind='pins'",
        ),
        (
            "delivery",
            "SELECT json_extract(data,'$.binding.run') FROM records WHERE project=? AND kind='deliveries'",
        ),
        ("dispatch", "SELECT id FROM requests WHERE project=?"),
        (
            "registration",
            "SELECT json_extract(data,'$.origin') FROM records WHERE project=? AND kind='catalog'",
        ),
        ("decision", "SELECT id FROM decisions WHERE project=?"),
        (
            "unfinished",
            "SELECT id FROM runs WHERE project=? AND (ended IS NULL OR state IN ('waiting','running','queued','interrupted'))",
        ),
    ] {
        for key in db::strings(&conn, sql, [p])? {
            reasons.insert(key, kind.to_owned());
        }
    }
    Ok(reasons)
}

fn sweep(home: &Path) -> Result<()> {
    let pool = home.join("objects");
    if !pool.try_exists()? {
        return Ok(());
    }
    ensure!(pool.symlink_metadata()?.is_dir(), "invalid snapshot pool");
    for bucket in fs::read_dir(&pool)? {
        let bucket = bucket?;
        let prefix = bucket.file_name();
        let Some(prefix) = prefix
            .to_str()
            .filter(|k| k.len() == 2 && k.bytes().all(|b| b.is_ascii_hexdigit()))
        else {
            continue;
        };
        if !bucket.file_type()?.is_dir() {
            continue;
        }
        for file in fs::read_dir(bucket.path())? {
            let file = file?;
            let key = file.file_name();
            let Some((digest, mode)) = key.to_str().and_then(|s| s.split_once('-')) else {
                continue;
            };
            if digest.len() != 64
                || !digest.starts_with(prefix)
                || !digest.bytes().all(|b| b.is_ascii_hexdigit())
                || u32::from_str_radix(mode, 8).is_err()
            {
                continue;
            }
            let m = file.path().symlink_metadata()?;
            if m.is_file() && m.nlink() == 1 {
                fs::remove_file(file.path())?
            }
        }
    }
    Ok(())
}

pub fn prune(home: &Path, days: u64, apply: bool, expected: Option<&str>) -> Result<Value> {
    let p = db::scope(home)?.1;
    let conn = db::open(home)?;
    let protected = protected(home)?;
    let mut expired = Vec::new();
    let mut kept = BTreeMap::new();
    let mut bytes = Meter::default();
    // Subtract links held outside this selection. The immutable object pool
    // releases its last link only when there are no surviving snapshot users.
    let mut links = BTreeMap::new();
    let cutoff = now().saturating_sub(days * 86_400_000);
    let mut pending = BTreeSet::new();
    let mut selection = blake3::Hasher::new();
    for id in db::strings(
        &conn,
        "SELECT id FROM runs WHERE project=? AND (ended<=? OR state IN ('waiting','running','queued','interrupted') OR EXISTS (SELECT 1 FROM records WHERE project=runs.project AND kind='pruned' AND key=runs.id AND json_extract(data,'$.complete')=0)) ORDER BY id",
        params![p, cutoff],
    )? {
        let dir = run_path(home, &id)?;
        if let Some(reason) = protected.get(&id) {
            kept.insert(id, reason);
            continue;
        }
        if let Some(mark) = db::record::<Value>(&conn, p, "pruned", &id)? {
            if mark["complete"] == true {
                continue;
            }
            pending.insert(id.clone());
        } else {
            ensure!(
                dir.symlink_metadata()?.is_dir(),
                "missing run directory. Check verify-store"
            );
        }
        walk(&dir, &mut |path, m| {
            // Refuse stale approvals even when the IDs stayed the same.
            let name = path.as_os_str().as_encoded_bytes();
            selection.update(&(name.len() as u64).to_le_bytes());
            selection.update(name);
            for v in [
                m.dev(),
                m.ino(),
                m.size(),
                m.nlink(),
                m.ctime() as u64,
                m.ctime_nsec() as u64,
            ] {
                selection.update(&v.to_le_bytes());
            }
            bytes.add(m);
            if m.nlink() > 1 {
                let link = links
                    .entry((m.dev(), m.ino()))
                    .or_insert((m.nlink(), m.blocks() * 512));
                link.0 = link.0.saturating_sub(1);
            }
        })?;
        expired.push(id);
    }
    walk(&home.join("objects"), &mut |_, m| {
        if let Some(link) = links.get_mut(&(m.dev(), m.ino())) {
            link.0 = link.0.saturating_sub(1);
        }
    })?;
    let shared = links
        .values()
        .filter(|(n, _)| *n > 0)
        .map(|(_, size)| size)
        .sum::<u64>();
    selection.update(&serde_json::to_vec(&(
        home, p, days, &expired, &pending, shared,
    ))?);
    let token = selection.finalize().to_hex().to_string();
    let mut info = json!({"keep_days":days,"expired":expired,"protected":kept,"plan_hash":token,
        "selected_bytes":bytes.allocated,"reclaimable_bytes":bytes.allocated.saturating_sub(shared),"pending_cleanup":pending,"applied":false});
    if !apply {
        return Ok(info);
    }
    ensure!(
        expected == Some(&token),
        "selection changed or not reviewed. Run retention --prune and supply its --plan-hash"
    );
    if !expired.is_empty() {
        // Commit intent first. A later invocation can finish any interrupted removal.
        db::write(home, |tx, p| {
            for id in &expired {
                if !pending.contains(id) {
                    db::put(
                        tx,
                        p,
                        "pruned",
                        id,
                        &json!({"at_ms":now(),"complete":false}),
                    )?;
                }
                tx.execute("UPDATE summaries SET summary=json_set(summary,'$.pruned',json('true'),'$.files',0) WHERE project=? AND id=?",params![p,id])?;
            }
            Ok(())
        })?;
        for id in &expired {
            let dir = run_path(home, id)?;
            if dir.try_exists()? {
                ensure!(dir.symlink_metadata()?.is_dir(), "unexpected run path");
                fs::remove_dir_all(&dir)
                    .context("cleanup interrupted. Review retention --prune again")?;
            }
        }
        sweep(home)?;
        db::write(home, |tx, p| {
            for id in &expired {
                tx.execute("UPDATE records SET data=json_set(data,'$.complete',json('true')) WHERE project=? AND kind='pruned' AND key=?",params![p,id])?;
            }
            Ok(())
        })?;
    }
    info["applied"] = json!(true);
    info["pending_cleanup"] = json!([]);
    Ok(info)
}
