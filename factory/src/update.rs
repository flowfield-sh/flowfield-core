//! Explicit upgrades share the standalone installer. Ordinary invocations
//! only consult cached metadata and never wait for a release server.
use crate::{
    model::now,
    store::{read, save},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::IsTerminal,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Command, Stdio},
};

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const DAY: u64 = 86_400_000;
const INSTALLER: &str = include_str!("../install.sh");

#[derive(Serialize, Deserialize)]
struct Release {
    version: String,
    checked_ms: u64,
}
fn version(s: &str) -> Option<[u32; 3]> {
    let mut parts = s.split('.');
    let mut next = || {
        let p = parts.next()?;
        if p.len() > 9 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let result = [next()?, next()?, next()?];
    parts.next().is_none().then_some(result)
}
fn cache() -> Option<PathBuf> {
    let root = env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(env::var_os("HOME")?).join(".cache")))?;
    Some(root.join("flowfield-cli"))
}
fn managed() -> Option<PathBuf> {
    let bin = env::current_exe().ok()?;
    let dir = bin.parent()?;
    (bin.file_name()? == "flowfield" && dir.join(".flowfield-install").is_file())
        .then(|| dir.to_owned())
}
// Every managed invocation, including a supervisor or an MCP server in a
// different store, holds the receipt open. An updater must be its sole user.
pub fn lease(exclusive: bool) -> Result<Option<fs::File>> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let Some(dir) = managed() else {
        return Ok(None);
    };
    let path = dir.join(".flowfield-install");
    let file = fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)?;
    if exclusive {
        file.try_lock().context("installation in use. Let jobs finish and close services and MCP clients before updating")?;
    } else {
        file.try_lock_shared()
            .context("update in progress. Retry after installation finishes")?;
    }
    let held = file.metadata()?;
    let current = path.symlink_metadata()?;
    ensure!(
        current.is_file() && current.dev() == held.dev() && current.ino() == held.ino(),
        "installation changed. Retry the command"
    );
    Ok(Some(file))
}
fn latest() -> Option<Release> {
    let r: Release = read(&cache()?.join("release.json")).ok()?;
    version(&r.version)?;
    Some(r)
}
pub fn cached() -> Value {
    let release = latest();
    json!({"managed":managed().is_some(),"latest":release.as_ref().map(|r|&r.version),
          "available":release.as_ref().map(|r|version(&r.version)>version(CURRENT)),
          "checked_ms":release.map(|r|r.checked_ms)})
}
pub fn run(check: bool, machine: bool) -> Result<()> {
    // Only the embedded installer may upgrade. It runs while we hold the receipt lease.
    let installer = INSTALLER
        .trim_end()
        .strip_suffix("install_flowfield install")
        .context("invalid embedded installer")?;
    let installer = format!(
        "{installer}install_flowfield {}",
        if check { "check" } else { "update" }
    );
    let mut command = Command::new("/bin/sh");
    command
        .args(["-c", &installer, "flowfield"])
        .stdin(Stdio::null());
    if !check {
        let dir =
            managed().context("use the original package manager to update this installation")?;
        command.env("FLOWFIELD_INSTALL_DIR", dir);
    }
    let out = command
        .output()
        .context("running the standalone installer")?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr).trim()
    );
    let value = String::from_utf8(out.stdout)?;
    let latest = value.trim();
    ensure!(version(latest).is_some(), "malformed release version");
    let newer = version(latest) > version(CURRENT);
    if let Some(root) = cache()
        && fs::create_dir_all(&root).is_ok()
    {
        let _ = save(
            &root.join("release.json"),
            &Release {
                version: latest.into(),
                checked_ms: now(),
            },
        );
    }
    if machine {
        println!(
            "{}",
            json!({"current":if check {CURRENT}else{latest},"latest":latest,
            "available":check&&newer,"updated":!check&&newer,"managed":managed().is_some()})
        );
    } else if !check && newer {
        println!("Updated Flowfield from {CURRENT} to {latest}.");
    } else if newer {
        let hint = if managed().is_some() {
            "Run flowfield update."
        } else {
            "Use your package manager to update."
        };
        println!("Flowfield {latest} is available. {hint}");
    } else {
        println!("Flowfield {CURRENT} is up to date.");
    }
    Ok(())
}
pub fn notify() {
    if !std::io::stderr().is_terminal()
        || env::var_os("CI").is_some()
        || env::var("FLOWFIELD_UPDATE_CHECKS").as_deref() == Ok("0")
        || managed().is_none()
    {
        return;
    }
    let Some(root) = cache() else { return };
    if let Some(release) = latest() {
        if version(&release.version) > version(CURRENT) {
            eprintln!(
                "Flowfield {} is available. Run flowfield update.",
                release.version
            );
        }
        if now().saturating_sub(release.checked_ms) < DAY {
            return;
        }
    }
    if fs::create_dir_all(&root).is_err() {
        return;
    }
    let Ok(Some(_guard)) = crate::store::lock(&root.join("notify.lock")) else {
        return;
    };
    let attempt = root.join("last-attempt.json");
    if read::<u64>(&attempt).is_ok_and(|t| now().saturating_sub(t) < DAY)
        || save(&attempt, &now()).is_err()
    {
        return;
    }
    if let Ok(exe) = env::current_exe() {
        let _ = Command::new(exe)
            .args(["--json", "update", "--check"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn();
    }
}

#[cfg(test)]
mod tests {
    use super::version;
    #[test]
    fn compare_release_components_numerically() {
        assert!(version("0.10.0") > version("0.9.9"));
        for bad in ["1.2", "1.2.3.4", "1.2.-3", "latest", "1.2.3\n"] {
            assert_eq!(version(bad), None)
        }
    }
}
