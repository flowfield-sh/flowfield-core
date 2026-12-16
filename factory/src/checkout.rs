//! A checked-in ignore rule selects a private store. Never interpret paths or
//! execute setup commands supplied by the checkout.
use crate::store::git;
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
};

pub fn root(dir: &Path) -> Result<Option<PathBuf>> {
    let dir = dir.canonicalize()?;
    Ok(dir
        .ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_owned))
}
pub fn directory(dir: &Path, create: bool) -> Result<bool> {
    if create && !dir.try_exists()? {
        match fs::create_dir(dir) {
            Ok(()) => (),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
            Err(e) => return Err(e.into()),
        }
    }
    match dir.symlink_metadata() {
        Ok(m) => {
            ensure!(m.is_dir(), "expected a real directory at {}", dir.display());
            Ok(true)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
    }
}
fn local(repo: &Path, create: bool) -> Result<Option<PathBuf>> {
    let config = repo.join(".flowfield");
    if !directory(&config, create)? {
        return Ok(None);
    }
    let ignore = config.join(".gitignore");
    let state = config.join("state");
    let has_rule = match ignore.symlink_metadata() {
        Ok(m) => {
            ensure!(m.is_file(), "expected a regular .flowfield/.gitignore");
            fs::read_to_string(&ignore)?.lines().any(|l| l == "/state/")
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => false,
        Err(e) => return Err(e.into()),
    };
    if !create && !has_rule {
        return Ok(None);
    }
    directory(&state, false)?;
    ensure!(
        git(repo, &["ls-files", "-z", "--", ".flowfield/state"])?.is_empty(),
        ".flowfield/state contains tracked files. Move private state out of Git first"
    );
    if create {
        directory(&config.join("recipes"), true)?;
        if !has_rule {
            let mut file = fs::OpenOptions::new()
                .append(true)
                .create(true)
                .custom_flags(libc::O_NOFOLLOW)
                .open(ignore)?;
            if file.metadata()?.len() > 0 {
                writeln!(file)?;
            }
            writeln!(file, "/state/")?;
        }
    }
    ensure!(
        Command::new("git")
            .current_dir(repo)
            .args([
                "check-ignore",
                "-q",
                "--",
                ".flowfield/state/history.sqlite3"
            ])
            .status()?
            .success(),
        "ensure .flowfield/.gitignore excludes /state/"
    );
    Ok(Some(state))
}

pub fn init(path: &Path) -> Result<Value> {
    let repo = root(path)?.context("run init inside an existing Git checkout")?;
    ensure!(
        git(&repo, &["rev-parse", "--is-inside-work-tree"])?.trim_ascii() == b"true",
        "expected a Git checkout"
    );
    let state = local(&repo, true)?.context("local setup failed")?;
    Ok(
        json!({"repo":repo,"home":state,"recipes":repo.join(".flowfield/recipes"),"commit":".flowfield/.gitignore"}),
    )
}

pub fn discover() -> Result<Option<PathBuf>> {
    match root(&std::env::current_dir()?)? {
        Some(repo) => local(&repo, false),
        None => Ok(None),
    }
}
pub fn source(home: &Path) -> Option<PathBuf> {
    let path = crate::db::scope(home).ok()?.0;
    if !path.ends_with(".flowfield/state") {
        return None;
    }
    let base = path.parent()?.parent()?;
    base.join(".git").exists().then(|| base.to_owned())
}
