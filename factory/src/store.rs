use crate::model::*;
use anyhow::{Context, Result, bail, ensure};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};
pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    serde_json::from_reader(File::open(path).with_context(|| format!("open {}", path.display()))?)
        .with_context(|| format!("parse {}", path.display()))
}
pub fn atomic(path: &Path, data: &[u8]) -> Result<()> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("parent")?)?;
    tmp.write_all(data)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)?;
    Ok(())
}
pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    atomic(path, &serde_json::to_vec_pretty(value)?)
}
pub fn hash(p: &Path) -> Result<Artifact> {
    let mut h = blake3::Hasher::new();
    let bytes = std::io::copy(&mut File::open(p)?, &mut h)?;
    Ok(Artifact {
        hash: h.finalize().to_hex().to_string(),
        bytes,
    })
}
pub fn file(base: &Path, rel: &Path) -> Result<PathBuf> {
    relative(rel)?;
    let mut path = base.to_owned();
    ensure!(base.symlink_metadata()?.is_dir(), "invalid root");
    for part in rel.components() {
        path.push(part);
        ensure!(
            !path.symlink_metadata()?.is_symlink(),
            "symlink in {}",
            rel.display()
        )
    }
    ensure!(path.is_file(), "expected regular file {}", rel.display());
    Ok(path)
}
/// Test the spelling on disk, even when an alias resolves on this filesystem.
/// Check each directory component without following a link outside the copy.
pub fn exact_entry(root: &Path, rel: &Path) -> Result<bool> {
    relative(rel)?;
    let mut parent = root.to_owned();
    for component in rel.iter() {
        ensure!(
            parent.symlink_metadata()?.is_dir(),
            "invalid parent: {}",
            rel.display()
        );
        let mut found = false;
        for entry in fs::read_dir(&parent)? {
            if entry?.file_name() == component {
                found = true;
                break;
            }
        }
        if !found {
            return Ok(false);
        }
        parent.push(component);
    }
    Ok(true)
}

/// Reject a Git tree that would silently drop a file or merge directories
/// when archived onto a case-insensitive volume.
fn check_git_names(dir: &Path, listing: &[u8]) -> Result<()> {
    // The freshly created source directory doubles as a probe of the store volume.
    if !dir.join("SOURCE").try_exists()? {
        return Ok(());
    }
    let mut names = std::collections::HashMap::new();
    for entry in listing.split(|b| *b == 0).filter(|v| !v.is_empty()) {
        let tab = entry
            .iter()
            .position(|b| *b == b'\t')
            .context("invalid Git listing")?;
        let path = &entry[tab + 1..];
        for len in path
            .iter()
            .enumerate()
            .filter_map(|(i, c)| (*c == b'/').then_some(i))
            .chain(std::iter::once(path.len()))
        {
            let part = &path[..len];
            let existing = names.entry(part.to_ascii_lowercase()).or_insert(part);
            ensure!(
                *existing == part,
                "snapshot paths differ only in case: {} and {}",
                String::from_utf8_lossy(existing),
                String::from_utf8_lossy(part)
            );
        }
    }
    Ok(())
}

fn each(dir: &Path, base: &Path, f: &mut impl FnMut(&Path, &Path) -> Result<()>) -> Result<()> {
    let mut entries = fs::read_dir(dir)?.collect::<std::io::Result<Vec<_>>>()?;
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let path = entry.path();
        let ty = entry.file_type()?;
        if ty.is_dir() {
            each(&path, base, f)?;
        } else {
            ensure!(
                ty.is_file(),
                "unsupported file (links and devices are excluded): {}",
                path.display()
            );
            f(&path, path.strip_prefix(base)?)?;
        }
    }
    Ok(())
}
pub fn copy(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest)?;
    each(src, src, &mut |path, rel| {
        let p = dest.join(rel);
        fs::create_dir_all(p.parent().unwrap())?;
        private_copy(path, &p)
    })
}

// A worker may overwrite or chmod anything in its workspace. Only the immutable
// snapshot side shares inodes. Let APFS clone via std::fs::copy and request a
// filesystem clone explicitly on Linux. Other volumes get an independent copy.
fn private_copy(path: &Path, dest: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    #[cfg(target_os = "linux")]
    let cloned = {
        let to = File::create_new(dest)?;
        let cloned = rustix::fs::ioctl_ficlone(&to, File::open(path)?).is_ok();
        if !cloned {
            fs::remove_file(dest)?;
        }
        cloned
    };
    #[cfg(not(target_os = "linux"))]
    let cloned = false;
    if !cloned {
        fs::copy(path, dest)?;
    }
    let mode = path.metadata()?.permissions().mode() & 0o777;
    fs::set_permissions(dest, fs::Permissions::from_mode(mode | 0o600))?;
    Ok(())
}

/// Share only read-only files. Freezing a linked writable file would also
/// change the permissions of the source run.
pub fn repeat_source(src: &Path, dest: &Path) -> Result<()> {
    fs::create_dir(dest)?;
    each(src, src, &mut |path, rel| {
        let to = dest.join(rel);
        fs::create_dir_all(to.parent().unwrap())?;
        if !path.metadata()?.permissions().readonly() || fs::hard_link(path, &to).is_err() {
            fs::copy(path, to)?;
        }
        Ok(())
    })
}

fn digest_entry(h: &mut blake3::Hasher, rel: &Path, mode: u32, hash: &str) {
    h.update(rel.as_os_str().as_encoded_bytes());
    h.update(&[0]);
    h.update(&(mode & 0o111).to_le_bytes());
    h.update(hash.as_bytes());
}

pub fn tree(base: &Path) -> Result<String> {
    fingerprint(base, None)
}
pub fn freeze(home: &Path, base: &Path) -> Result<String> {
    fingerprint(base, Some(home))
}

fn fingerprint(base: &Path, home: Option<&Path>) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    ensure!(
        base.symlink_metadata()?.is_dir(),
        "invalid source directory"
    );
    let mut h = blake3::Hasher::new();
    each(base, base, &mut |path, rel| {
        let mode = path.metadata()?.permissions().mode();
        let digest = hash(path)?.hash;
        digest_entry(&mut h, rel, mode, &digest);
        if let Some(home) = home {
            let mode = mode & 0o555;
            if path.metadata()?.permissions().mode() & 0o7777 != mode {
                fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
            }
            // Link only complete files, scoped to this project. Racing writers
            // either install one object or validate the winning object's bytes.
            let pool = home.join("objects");
            let bucket = pool.join(&digest[..2]);
            for dir in [&pool, &bucket] {
                if !dir.try_exists()? {
                    fs::create_dir_all(dir)?;
                }
                ensure!(dir.symlink_metadata()?.is_dir(), "invalid object directory");
            }
            let object = bucket.join(format!("{digest}-{mode:o}"));
            match fs::hard_link(path, &object) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let meta = object.symlink_metadata()?;
                    use std::os::unix::fs::MetadataExt;
                    let origin = path.metadata()?;
                    if meta.dev() == origin.dev() && meta.ino() == origin.ino() {
                        return Ok(());
                    }
                    ensure!(
                        meta.is_file()
                            && meta.permissions().mode() & 0o7777 == mode
                            && hash(&object)?.hash == digest,
                        "changed snapshot object {digest}"
                    );
                    // Only the private staging directory is changed. A link count
                    // limit must not prevent another run.
                    let link = bucket.join(format!(".{}.tmp", uuid::Uuid::new_v4().simple()));
                    if fs::hard_link(&object, &link).is_ok()
                        && let Err(e) = fs::rename(&link, path)
                    {
                        let _ = fs::remove_file(&link);
                        return Err(e.into());
                    }
                }
                Err(e)
                    if matches!(
                        e.raw_os_error(),
                        Some(libc::EOPNOTSUPP | libc::EPERM | libc::EMLINK | libc::EXDEV)
                    ) => {}
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    })?;
    Ok(h.finalize().to_hex().to_string())
}

pub fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let r = Command::new("git").current_dir(repo).args(args).output()?;
    ensure!(
        r.status.success(),
        "git: {}",
        String::from_utf8_lossy(&r.stderr)
    );
    Ok(r.stdout)
}
fn tracked(
    base: &Path,
    probe: Option<&Path>,
    mut visit: impl FnMut(&Path, &Path) -> Result<()>,
) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    // Read modes, merge stages and paths from a single view of the index.
    let paths = git(base, &["ls-files", "--stage", "-z"])?;
    if let Some(dir) = probe {
        check_git_names(dir, &paths)?;
    }
    let mut spellings = std::collections::HashMap::new();
    for p in paths.split(|b| *b == 0).filter(|p| !p.is_empty()) {
        let tab = p
            .iter()
            .position(|&b| b == b'\t')
            .context("invalid index entry")?;
        let entry = &p[..tab];
        ensure!(
            entry.ends_with(b" 0"),
            "unmerged index entries. Resolve the merge or select a commit with --at"
        );
        ensure!(
            entry.starts_with(b"100644 ") || entry.starts_with(b"100755 "),
            "submodules and symlinks are unsupported"
        );
        let rel = Path::new(std::ffi::OsStr::from_bytes(&p[tab + 1..]));
        // A missing tracked file is a deletion. A dangling link is still a link.
        match base.join(rel).symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
            Ok(_) => {
                let path = file(base, rel)?;
                // A case-only rename may still resolve under the old index spelling.
                // Read each directory at most once, even for large flat repositories.
                let mut parent = base.to_path_buf();
                for part in rel.iter() {
                    let names = match spellings.entry(parent.clone()) {
                        std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                        std::collections::hash_map::Entry::Vacant(e) => e.insert(
                            fs::read_dir(&parent)?
                                .map(|e| e.map(|f| f.file_name()))
                                .collect::<std::io::Result<std::collections::HashSet<_>>>()?,
                        ),
                    };
                    ensure!(
                        names.contains(part),
                        "tracked spelling differs on disk: {}. Stage the rename first",
                        rel.display()
                    );
                    parent.push(part);
                }
                visit(&path, rel)?;
            }
        }
    }
    Ok(())
}

// Match the sorted depth-first traversal of tree() without writing a second
// snapshot or relying on Git's index timestamps.
pub fn working_tree(base: &Path) -> Result<String> {
    use std::os::unix::fs::PermissionsExt;
    let mut entries = std::collections::BTreeMap::new();
    tracked(base, None, |path, rel| {
        entries.insert(
            rel.to_owned(),
            (path.metadata()?.permissions().mode(), hash(path)?.hash),
        );
        Ok(())
    })?;
    let mut h = blake3::Hasher::new();
    for (rel, (mode, hash)) in entries {
        digest_entry(&mut h, &rel, mode, &hash);
    }
    Ok(h.finalize().to_hex().to_string())
}

pub fn snapshot(
    home: &Path,
    dir: &Path,
    repo: Option<&Path>,
    rev: &str,
) -> Result<(String, String)> {
    let src = dir.join("source");
    fs::create_dir(&src)?;
    let source = if let Some(base) = repo {
        ensure!(
            git(base, &["rev-parse", "--show-prefix"])?
                .trim_ascii()
                .is_empty(),
            "--repo must point at the Git root"
        );
        if rev == "working" {
            tracked(base, Some(dir), |path, rel| {
                let dest = src.join(rel);
                fs::create_dir_all(dest.parent().unwrap())?;
                fs::copy(path, &dest)?;
                ensure!(
                    hash(path)?.hash == hash(&dest)?.hash,
                    "source changed while copying"
                );
                Ok(())
            })?;
            "working (tracked only)".to_owned()
        } else {
            let sha = String::from_utf8(git(
                base,
                &[
                    "rev-parse",
                    "--verify",
                    "--end-of-options",
                    &format!("{rev}^{{commit}}"),
                ],
            )?)?
            .trim()
            .to_owned();
            let listing = git(base, &["ls-tree", "-r", "-z", &sha])?;
            ensure!(
                !listing
                    .split(|b| *b == 0)
                    .any(|p| p.starts_with(b"160000 ") || p.starts_with(b"120000 ")),
                "submodules and symlinks are unsupported"
            );
            check_git_names(dir, &listing)?;
            let mut child = Command::new("git")
                .args(["archive", "--format=tar", &sha])
                .current_dir(base)
                .stdout(Stdio::piped())
                .spawn()?;
            let unpack = Command::new("tar")
                .args(["-xf", "-"])
                .current_dir(&src)
                .stdin(child.stdout.take().unwrap())
                .status();
            ensure!(
                child.wait()?.success() && unpack?.success(),
                "snapshot extraction failed"
            );
            sha
        }
    } else {
        ensure!(rev == "HEAD", "--at requires --repo");
        "empty".to_owned()
    };
    ensure!(
        !src.join(".inputs").exists(),
        "snapshot contains reserved .inputs"
    );
    Ok((source, freeze(home, &src)?))
}
pub fn load(home: &Path, key: &str) -> Result<Run> {
    crate::db::load(home, key)
}
pub fn validate(key: &str, r: &Run) -> Result<()> {
    ensure!(
        key.len() == 32 && key.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid run ID"
    );
    ensure!(
        r.snapshot.len() == 64 && r.snapshot.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid source hash"
    );
    ensure!(r.id == key, "run ID mismatch");
    crate::intake::verify(&r.plan, r.input.as_ref())?;
    Ok(())
}
pub fn runs(home: &Path) -> Result<Vec<Run>> {
    use crate::db;
    let conn = db::open(home)?;
    let tx = conn.unchecked_transaction()?;
    let p = db::scope(home)?.1;
    db::strings(
        &tx,
        "SELECT id FROM runs WHERE project=? ORDER BY created DESC,id",
        [p],
    )?
    .iter()
    .map(|id| db::run(&tx, p, id))
    .collect()
}
pub fn lock(p: &Path) -> Result<Option<File>> {
    let f = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(p)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(e) => Err(e.into()),
    }
}
pub fn log_text(path: &Path, limit: u64) -> Result<String> {
    use std::io::{Seek, SeekFrom};
    let mut f = File::open(path)?;
    let n = f.metadata()?.len();
    let mut b = vec![];
    if n > limit {
        f.seek(SeekFrom::Start(n - limit))?;
        b.extend_from_slice(b"... tail only ...\n");
    }
    f.take(limit).read_to_end(&mut b)?;
    Ok(String::from_utf8_lossy(&b).into_owned())
}
pub fn artifact_path(dir: &Path, r: &Run, step: &str, artifact: &str) -> Result<PathBuf> {
    name(step)?;
    r.require_files()?;
    let Some(saved) = r.results.get(step).and_then(|o| o.files.get(artifact)) else {
        bail!("unknown output {step}/{artifact}")
    };
    let p = file(
        &dir.join("steps").join(step).join("files"),
        Path::new(artifact),
    )?;
    ensure!(hash(&p)?.hash == saved.hash, "changed artifact {artifact}");
    Ok(p)
}

/// Persist transitions in the same atomic record as the state they describe.
pub fn checkpoint(home: &Path, r: &mut Run) -> Result<()> {
    transitions(home, r);
    crate::db::write(home, |tx, p| crate::db::checkpoint(tx, p, r))
}
pub fn transitions(home: &Path, r: &mut Run) {
    let at_ms = now();
    let stop_actor = fs::read_to_string(crate::engine::directory(home, r).join("stop")).ok();
    let mut latest = std::collections::HashMap::new();
    for e in &r.events {
        latest.insert(e.step.clone(), e.state);
    }
    let mut record = |step: Option<String>, state: State| {
        if latest.get(&step) != Some(&state) {
            r.events.push(Event {
                step,
                state,
                at_ms,
                actor: if state == State::Stopped {
                    stop_actor.clone().unwrap_or_else(|| r.actor.clone())
                } else {
                    r.actor.clone()
                },
            });
        }
    };
    for (k, o) in &r.results {
        record(Some(k.clone()), o.state)
    }
    record(None, r.state);
}
