use crate::{model::*, store::*};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, Instant},
};

pub fn resolve_images(plan: &mut Plan) -> Result<()> {
    for step in &mut plan.steps {
        if let Some(image) = &mut step.image {
            let res = Command::new("docker")
                .args(["image", "inspect", "--format", "{{.Id}}", image])
                .output()
                .context("Docker is required for this step")?;
            ensure!(
                res.status.success(),
                "cannot resolve local image {image}: {}",
                String::from_utf8_lossy(&res.stderr)
            );
            *image = String::from_utf8(res.stdout)?.trim().into();
            ensure!(image.starts_with("sha256:"), "expected Docker image ID");
        }
    }
    Ok(())
}
// A store may live in a checkout. If Git discovers that enclosing repository,
// git apply can report success while silently skipping every file in a patch.
fn limit_git_discovery(cmd: &mut Command, work: &Path) -> Result<()> {
    let parent = work.parent().context("missing work parent")?;
    let ceiling = std::env::join_paths([parent]).context("invalid Git discovery boundary")?;
    cmd.env("GIT_CEILING_DIRECTORIES", ceiling);
    Ok(())
}
fn command(step: &Step, work: &Path, container: &str) -> Result<Command> {
    if let Some(agent) = &step.agent {
        let mut c = crate::agent::command(agent, work);
        for key in [
            "GIT_DIR",
            "GIT_WORK_TREE",
            "GIT_INDEX_FILE",
            "GIT_COMMON_DIR",
        ] {
            c.env_remove(key);
        }
        limit_git_discovery(&mut c, work)?;
        return Ok(c);
    }
    let mut c = if let Some(image) = &step.image {
        let mut c = Command::new("docker");
        let path = work.to_str().context("non-UTF8 Docker path")?;
        ensure!(!path.contains(','), "unsupported comma in Docker mount");
        c.arg("run");
        if step.requires.as_ref().is_some_and(|r| r.gpu) {
            c.args(["--gpus", "all"]);
        }
        c.args([
            "--rm",
            "--init",
            "--pull=never",
            "--network=none",
            "--read-only",
            "--cap-drop=ALL",
            "--security-opt=no-new-privileges",
            "--pids-limit=128",
            "--cpus=2",
            "--memory=1g",
            "--tmpfs",
            "/tmp:rw,nosuid,nodev,size=128m",
            "-e",
            "HOME=/tmp",
            "--name",
            container,
            "--user",
            &format!("{}:{}", unsafe { libc::getuid() }, unsafe {
                libc::getgid()
            }),
            "--mount",
            &format!("type=bind,src={path},dst=/work"),
            "-w",
            "/work",
            image,
            &step.command[0],
        ]);
        c
    } else {
        let mut c = Command::new(&step.command[0]);
        let scratch = work.parent().unwrap().join("scratch");
        fs::create_dir(&scratch)?;
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &scratch)
            .env("TMPDIR", &scratch)
            .env("LANG", "en_US.UTF-8")
            .env("CI", "1")
            .env("GIT_TERMINAL_PROMPT", "0");
        limit_git_discovery(&mut c, work)?;
        c
    };
    c.args(&step.command[1..])
        .current_dir(work)
        .stdin(Stdio::null())
        .process_group(0);
    Ok(c)
}
fn kill_group(pid: u32, signal: i32) {
    // A new process group belongs exclusively to this command.
    unsafe {
        libc::kill(-(pid as i32), signal);
    }
}
struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        kill_group(self.0.id(), libc::SIGKILL);
        let _ = self.0.wait();
    }
}
fn collect(path: &Path, work: &Path, step: &Step, out: &mut Outcome) -> Result<()> {
    for p in &step.outputs {
        let source = file(work, p)
            .with_context(|| format!("required output {} missing or unsafe", p.display()))?;
        ensure!(
            exact_entry(work, p)?,
            "output spelling differs from declaration: {}",
            p.display()
        );
        let key = format!("artifacts/{}", p.display());
        let dest = path.join(&key);
        fs::create_dir_all(dest.parent().unwrap())?;
        fs::copy(source, &dest)?;
        out.files.insert(key, hash(&dest)?);
    }
    Ok(())
}
fn overlay(work: &Path, from: &Path, rel: &str, expected: &str, protect: bool) -> Result<()> {
    relative(Path::new(rel))?;
    ensure!(
        !rel.split('/')
            .any(|p| p.eq_ignore_ascii_case(".git") || p.eq_ignore_ascii_case(".inputs")),
        "reserved workspace path"
    );

    let target = work.join(rel);
    fs::create_dir_all(target.parent().context("overlay parent")?)?;
    let parent = target.parent().context("overlay parent")?;
    let name = target.file_name().context("overlay file")?;
    for item in fs::read_dir(parent)? {
        let found = item?.file_name();
        ensure!(
            found == name || !found.eq_ignore_ascii_case(name),
            "overlay conflicts by case: {rel}. Include the original removal"
        );
    }
    if protect {
        let mut target_file = File::options()
            .write(true)
            .create_new(true)
            .open(&target)
            .with_context(|| format!("protected workspace requires a new file: {rel}"))?;
        std::io::copy(&mut File::open(from)?, &mut target_file)?;
    } else {
        fs::copy(from, &target)?;
    }
    ensure!(hash(&target)?.hash == expected, "workspace input changed");

    Ok(())
}

fn stage_inputs(dir: &Path, work: &Path, run: &Run, s: &Step) -> Result<()> {
    let mut overlaid = false;
    for dep in &s.needs {
        let base = work.join(".inputs").join(dep);
        let mut keys: Vec<_> = match &s.inputs {
            None => run.results[dep].files.keys().collect(),
            Some(inputs) => inputs.get(dep).into_iter().flatten().collect(),
        };
        // Apply verified removals first so an old spelling cannot alias its replacement.
        keys.sort_by_key(|key| !key.starts_with("removals/"));
        for key in keys {
            if run.results[dep].discarded_bytes.contains_key(key) {
                ensure!(
                    s.inputs.is_none()
                        && !(key == "stdout" && s.unless.as_ref().is_some_and(|c| c.step == *dep)),
                    "incomplete log {dep}/{key}. Declare a file output or increase log_bytes"
                );
                continue;
            }
            let src = artifact_path(dir, run, dep, key)?;
            let dest = base.join(key);
            fs::create_dir_all(dest.parent().context("input directory")?)?;
            fs::copy(src, &dest)?;
            let expected = &run.results[dep].files[key].hash;
            ensure!(hash(&dest)?.hash == *expected, "input changed: {dep}/{key}");
            if s.workspace_from.as_ref() == Some(dep) {
                if let Some(rel) = key.strip_prefix("artifacts/") {
                    overlay(work, &dest, rel, expected, s.protect_snapshot)?;
                    overlaid = true;
                } else if let Some(rel) = key.strip_prefix("removals/") {
                    ensure!(
                        !s.protect_snapshot,
                        "protected workspace refuses removal: {rel}"
                    );
                    ensure!(
                        exact_entry(work, Path::new(rel))?,
                        "missing removal target: {rel}"
                    );
                    let target = file(work, Path::new(rel))
                        .with_context(|| format!("missing removal target: {rel}"))?;
                    ensure!(
                        hash(&target)?.hash == fs::read_to_string(&dest)?,
                        "removal target changed: {rel}"
                    );
                    // Only the new private copy is modified. Never follow links or remove a directory.
                    fs::remove_file(target)?;
                    overlaid = true;
                }
            }
        }
    }
    ensure!(
        s.workspace_from.is_none() || overlaid,
        "workspace_from step has no declared artifacts or removals"
    );
    Ok(())
}
fn execute(dir: &Path, run: &Run, s: &Step, cancel: &AtomicBool, out: &mut Outcome) -> Result<()> {
    let d = dir.join("steps").join(&s.id);
    fs::create_dir_all(&d)?;
    let files = d.join("files");
    fs::create_dir(&files)?;
    if s.event.is_some() {
        let event = run.input.as_ref().context("missing event")?;
        let dest = files.join(crate::intake::KEY);
        fs::create_dir(files.join("artifacts"))?;
        fs::write(&dest, serde_json::to_vec(&event.data)?)?;
        let receipt = hash(&dest)?;
        ensure!(receipt.hash == event.hash, "event content changed");
        out.files.insert(crate::intake::KEY.into(), receipt);
        out.note = "Received event.json".into();
        out.state = State::Passed;
        return Ok(());
    }
    if s.capture && run.source.starts_with("package ") {
        let source = dir.join("source");
        for group in ["artifacts", "removals"] {
            let paths = if group == "artifacts" {
                &s.outputs
            } else {
                &s.removals
            };
            for rel in paths {
                let key = format!("{group}/{}", rel.display());
                let from = file(&source, Path::new(&key))?;
                let to = files.join(&key);
                fs::create_dir_all(to.parent().context("package output")?)?;
                fs::copy(from, &to)?;
                out.files.insert(key, hash(&to)?);
            }
        }
        out.state = State::Passed;
        out.note = "Imported verified file set".into();
        return Ok(());
    }
    if s.capture {
        collect(&files, &dir.join("source"), s, out)?;
        out.note = match s.outputs.as_slice() {
            [path] => format!("Captured {}", path.display()),
            files => format!("Captured {} files", files.len()),
        };
        out.state = State::Passed;
        return Ok(());
    }
    if let Some(saved) = &s.saved {
        let home = dir.parent().and_then(Path::parent).context("run store")?;
        let source = load(home, &saved.run)?;
        ensure!(
            source
                .results
                .get(&saved.step)
                .is_some_and(|o| o.state == State::Passed),
            "source step did not pass"
        );
        for (key, expected) in &saved.hashes {
            if let Some(n) = source.results[&saved.step].discarded_bytes.get(key) {
                out.discarded_bytes.insert(key.clone(), *n);
            }
            let src = artifact_path(
                &crate::engine::directory(home, &source),
                &source,
                &saved.step,
                key,
            )?;
            let dest = files.join(key);
            fs::create_dir_all(dest.parent().context("destination")?)?;
            fs::copy(src, &dest)?;
            let a = hash(&dest)?;
            ensure!(a.hash == *expected, "changed saved output {key}");
            out.files.insert(key.clone(), a);
        }
        out.reused = true;
        out.note = format!(
            "Verified {} retained outputs. No new agent call.",
            out.files.len()
        );
        out.state = State::Passed;
        return Ok(());
    }
    let work = d.join("work");
    copy(&dir.join("source"), &work)?;
    stage_inputs(dir, &work, run, s)?;
    if let Some(cond) = &s.unless {
        let path = file(&work.join(".inputs").join(&cond.step), Path::new("stdout"))?;
        ensure!(
            path.metadata()?.len() <= 32 * 1024 * 1024,
            "condition input too large"
        );
        if fs::read_to_string(path)?.trim_end_matches(['\r', '\n']) == cond.stdout {
            out.reused = true;
            collect(&files, &work, s, out)?;
            out.note = format!(
                "{} already matched. Used snapshot files without an agent call.",
                cond.step
            );
            out.state = State::Passed;
            return Ok(());
        }
    }
    // Bind declarations to the frozen source before executing any user code.
    let mut removals = Vec::new();
    for path in &s.removals {
        let original = file(&dir.join("source"), path)
            .with_context(|| format!("missing removal source: {}", path.display()))?;
        ensure!(
            exact_entry(&dir.join("source"), path)?,
            "removal source spelling differs: {}",
            path.display()
        );
        removals.push((path, hash(&original)?.hash));
    }
    let container = format!("ff-{}-{}", run.id, s.id);
    if let Some(agent) = &s.agent {
        agent.verify_context(&dir.join("source"), Some(&work))?;
        out.session = Some(crate::session::Session::probe(agent.harness));
    }
    let mut cmd = command(s, &work, &container)?;
    let answer = files.join("stdout");
    let cap = match s.log_bytes {
        Some(n) => n,
        None => {
            crate::project::log_bytes(dir.parent().and_then(Path::parent).context("run store")?)?
        }
    };
    cmd.stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::null());
    let stopping = || cancel.load(Ordering::Relaxed) || dir.join("stop").exists();
    if stopping() {
        out.state = State::Stopped;
        return Ok(());
    }
    let mut child = ChildGuard(cmd.spawn().with_context(|| format!("launch {}", s.id))?);
    let _lease = crate::runner::WorkerLease::start(&d, child.0.id())?;
    out.worker_started = s.agent.as_ref().map(|_| true);
    let err = child.0.stderr.take().context("stderr")?;
    let output = child.0.stdout.take().context("stdout")?;
    let mut errors = crate::logs::start(&d, "stderr", cap, None, err)?;
    let mut results = crate::logs::start(
        &d,
        "stdout",
        cap,
        s.agent.as_ref().map(|a| a.harness),
        output,
    )?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.0.try_wait()? {
            break status;
        }
        let reason = if stopping() {
            Some("stopped by request")
        } else if s
            .timeout_s
            .is_some_and(|limit| start.elapsed() >= Duration::from_secs(limit))
        {
            Some("timeout")
        } else {
            None
        };
        if let Some(reason) = reason {
            out.note = reason.to_owned();
            if s.image.is_some() {
                let _ = Command::new("docker")
                    .args(["rm", "-f", &container])
                    .output();
            }
            kill_group(child.0.id(), libc::SIGTERM);
            thread::sleep(Duration::from_millis(120));
            kill_group(child.0.id(), libc::SIGKILL);
            break child.0.wait()?;
        }
        thread::sleep(Duration::from_millis(35));
    };
    drop(child);
    out.exit = status.code();
    let stdout_ok = results.wait()?.success();
    let stderr_ok = errors.wait()?.success();
    ensure!(stdout_ok && stderr_ok, "could not retain step logs");
    crate::logs::collect(&d, "stderr", out)?;
    crate::logs::collect(&d, "stdout", out)?;
    if out.note == "stopped by request" {
        out.state = State::Stopped;
    } else if out.exit == Some(i32::from(s.expect_exit.unwrap_or(0))) && out.note.is_empty() {
        if let Some(expected) = &s.expect {
            ensure!(
                !out.discarded_bytes.contains_key("stdout"),
                "incomplete stdout. Increase log_bytes to check an exact match"
            );
            let actual = fs::read_to_string(&answer)?;
            ensure!(
                actual.trim_end_matches(['\r', '\n']) == expected,
                "stdout mismatch. Expected {expected:?}. Inspect logs for the observed result."
            );
        }
        if let Some(code) = s.expect_exit.filter(|code| *code != 0) {
            out.note = format!("Matched expected exit {code} and stdout");
        }
        collect(&files, &work, s, out)?;
        for (path, original) in removals {
            ensure!(
                !exact_entry(&work, path)?,
                "declared removal still present or inaccessible: {}",
                path.display()
            );
            let key = format!("removals/{}", path.display());
            let dest = files.join(&key);
            fs::create_dir_all(dest.parent().context("removal directory")?)?;
            atomic(&dest, original.as_bytes())?;
            out.files.insert(key, hash(&dest)?);
        }
        out.state = State::Passed;
    } else if out.note.is_empty() {
        out.note = match s.expect_exit {
            Some(code) => format!("Expected exit {code}, observed {status}"),
            None => format!("{status}"),
        };
    }
    Ok(())
}
pub fn perform(dir: &Path, run: &Run, s: &Step, cancel: &AtomicBool) -> Outcome {
    let mut out = Outcome::new(State::Failed);
    out.worker_started = s.agent.as_ref().map(|_| false);
    let start = Instant::now();
    if let Err(e) = execute(dir, run, s, cancel, &mut out) {
        out.note = format!("{e:#}");
        out.state = State::Failed;
    }
    if out.usage.as_ref().is_some_and(|u| u.invalid_fields) {
        if !out.note.is_empty() {
            out.note.push(' ');
        }
        out.note
            .push_str("Invalid worker cache count or price omitted from usage.");
    }
    // Diagnostics are optional and kept separate from transferable outputs. Failure of
    // a diagnostic must never hide the actual command's status.
    for path in &s.diagnostics {
        let capture = || -> Result<(String, Artifact)> {
            let step = dir.join("steps").join(&s.id);
            let src = file(&step.join("work"), path)?;
            ensure!(
                src.metadata()?.len() <= 16 * 1024 * 1024,
                "diagnostic too large"
            );
            let key = format!("diagnostics/{}", path.display());
            let dest = step.join("files").join(&key);
            fs::create_dir_all(dest.parent().context("parent")?)?;
            fs::copy(src, &dest)?;
            Ok((key, hash(&dest)?))
        };
        match capture() {
            Ok((key, a)) => {
                out.files.insert(key, a);
            }
            Err(_) => out
                .note
                .push_str(&format!(" Diagnostic unavailable: {}.", path.display())),
        }
    }
    out.elapsed_ms = start.elapsed().as_millis() as u64;
    out
}
