use crate::{engine, model::*, store::*};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    env::consts::{ARCH, OS},
    path::Path,
    process::Command,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Requirements {
    pub os: Option<String>,
    pub arch: Option<String>,
    #[serde(default)]
    pub gpu: bool,
}
fn gpu_runtime() -> bool {
    OS == "linux"
        && Command::new("docker")
            .args(["info", "--format", "{{json .Runtimes}}"])
            .output()
            .ok()
            .is_some_and(|o| {
                o.status.success()
                    && serde_json::from_slice::<Value>(&o.stdout)
                        .is_ok_and(|v| v.get("nvidia").is_some())
            })
}
pub fn capabilities() -> Value {
    json!({"os":OS,"arch":ARCH,"docker_gpu_runtime":gpu_runtime()})
}
impl Requirements {
    pub fn check(&self, s: &Step) -> Result<()> {
        ensure!(
            s.agent.is_some() || !s.command.is_empty(),
            "requires needs a command or native worker"
        );
        ensure!(
            self.os.is_some() || self.arch.is_some() || self.gpu,
            "empty requirements"
        );
        ensure!(
            self.os
                .as_deref()
                .is_none_or(|v| matches!(v, "linux" | "macos")),
            "invalid runner OS"
        );
        ensure!(
            self.arch
                .as_deref()
                .is_none_or(|v| matches!(v, "aarch64" | "x86_64")),
            "invalid runner architecture"
        );
        ensure!(
            !self.gpu || s.image.is_some(),
            "GPU execution needs a container image"
        );
        Ok(())
    }
}
pub fn preflight(plan: &Plan) -> Result<()> {
    for step in &plan.steps {
        if let Some(req) = &step.requires {
            ensure!(
                req.os.as_deref().is_none_or(|o| o == OS)
                    && req.arch.as_deref().is_none_or(|a| a == ARCH),
                "{} needs a different runner. Current host is {OS}/{ARCH}",
                step.id
            );
            ensure!(
                !req.gpu || gpu_runtime(),
                "{} needs a Linux Docker host with the NVIDIA runtime",
                step.id
            );
        }
    }
    Ok(())
}

pub fn queue(home: &Path) -> Result<Value> {
    let mut rows = vec![];
    let conn = crate::db::open(home)?;
    let tx = conn.unchecked_transaction()?;
    let p = crate::db::scope(home)?.1;
    for id in crate::db::strings(
        &tx,
        "SELECT id FROM runs WHERE project=? AND (state IN ('queued','running') OR (state='interrupted' AND NOT EXISTS(SELECT 1 FROM records WHERE project=runs.project AND kind='reconciled' AND key=runs.id))) ORDER BY created DESC,id",
        [p],
    )? {
        let r = crate::db::run(&tx, p, &id)?;
        let dir = engine::directory(home, &r);
        let live = lock(&dir.join("owner"))?.is_none();
        let mut leased = vec![];
        for step in &r.plan.steps {
            if worker_live(&dir, &step.id)? {
                leased.push(&step.id);
            }
        }
        let action = if live {
            "supervised"
        } else if r.state == State::Interrupted {
            "record_effects"
        } else if r.state == State::Queued && leased.is_empty() {
            "resume"
        } else {
            "reconcile"
        };
        let next = match action {
            "resume" => "Review the plan before resuming the queued run",
            _ if !leased.is_empty() => "Inspect live workers before taking further action",
            "record_effects" => "Record verified external effects with reconcile before retrying",
            "reconcile" => "Check processes, containers and external effects before recovery",
            _ => "Follow the running supervisor",
        };
        rows.push(json!({"id":r.id,"state":r.state,"action":action,"next":next,
            "check_external_effects":matches!(action,"reconcile"|"record_effects"),"live_workers":leased,
            "workers":r.results.iter().filter(|(_,o)|o.state==State::Running).map(|(k,_)|k).collect::<Vec<_>>()}));
    }
    Ok(json!(rows))
}

pub fn reconcile(home: &Path, id: &str, note: &str) -> Result<Value> {
    ensure!(
        !note.trim().is_empty() && note.len() <= 2048,
        "record a short account of the external effects"
    );
    let r = load(home, id)?;
    ensure!(
        r.state == State::Interrupted,
        "only interrupted work needs reconciliation"
    );
    let dir = engine::directory(home, &r);
    let _owner = lock(&dir.join("owner"))?.ok_or_else(|| anyhow::anyhow!("supervisor active"))?;
    ensure!(
        crate::db::get::<Value>(home, "reconciled", id)?.is_none(),
        "reconciliation already recorded"
    );
    for step in &r.plan.steps {
        ensure!(!worker_live(&dir, &step.id)?, "worker still active");
    }
    let receipt = json!({"run":id,"note":note,"at_ms":now()});
    crate::db::set(home, "reconciled", id, &receipt)?;
    Ok(receipt)
}

pub struct WorkerLease(std::path::PathBuf);
impl WorkerLease {
    pub fn start(dir: &Path, pid: u32) -> Result<Self> {
        let path = dir.join("worker.json");
        save(&path, &pid)?;
        Ok(Self(path))
    }
}
impl Drop for WorkerLease {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
pub fn worker_live(dir: &Path, step: &str) -> Result<bool> {
    name(step)?;
    let file = dir.join("steps").join(step).join("worker.json");
    if !file.try_exists()? {
        return Ok(false);
    }
    let pid: i32 = read(&file)?;
    ensure!(pid > 1, "invalid worker record");
    // Signal zero checks liveness only. Err on the side of retaining an
    // uncertain lease if the controller no longer owns this process group.
    Ok(unsafe { libc::kill(-pid, 0) } == 0
        || std::io::Error::last_os_error().raw_os_error() != Some(libc::ESRCH))
}

#[derive(clap::Args)]
pub struct Route {
    name: String,
    #[arg(long, required = true)]
    host: Vec<String>,
    #[arg(long)]
    key: String,
    #[arg(long)]
    os: Option<String>,
    #[arg(long)]
    arch: Option<String>,
    #[arg(long)]
    gpu: bool,
    #[arg(long)]
    event: Option<std::path::PathBuf>,
    #[arg(long)]
    ssh_config: Option<std::path::PathBuf>,
    /// Wait for a pass before allowing a dependent step to start.
    #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..=86400))]
    wait: Option<u64>,
}

pub fn route(home: &Path, a: Route) -> Result<(Value, bool)> {
    use crate::gateway::{Request, remote};
    use anyhow::Context;
    name(&a.name)?;
    name(&a.key)?;
    let data = crate::intake::read(a.event.as_deref())?;
    let id = blake3::hash(&serde_json::to_vec(&(&a.name, &a.key))?).to_hex();
    let _guard =
        lock(&home.join("locks").join(format!("route.{id}")))?.context("routing in progress")?;
    let binding = blake3::hash(&serde_json::to_vec(&(&a.os, &a.arch, a.gpu, &data))?)
        .to_hex()
        .to_string();
    let cfg = a.ssh_config.as_deref();
    let host = if let Some(receipt) = crate::db::get::<Value>(home, "routes", &id)? {
        ensure!(
            receipt["binding"] == binding,
            "route key belongs to another request"
        );
        let host = receipt["host"].as_str().context("missing route")?;
        ensure!(
            a.host.iter().any(|h| h == host),
            "include the original controller to resume this route"
        );
        host.to_owned()
    } else {
        let mut selected = None;
        for host in &a.host {
            let Ok(caps) = remote(host, cfg, Request::Capabilities) else {
                continue;
            };
            if a.os.as_ref().is_some_and(|s| caps["os"] != *s)
                || a.arch.as_ref().is_some_and(|s| caps["arch"] != *s)
                || a.gpu && caps["docker_gpu_runtime"] != true
            {
                continue;
            }
            let Ok(workflows) = remote(
                host,
                cfg,
                Request::Recipes {
                    query: None,
                    registered: true,
                },
            ) else {
                continue;
            };
            if workflows.as_array().is_some_and(|items| {
                items
                    .iter()
                    .any(|w| w["name"] == a.name && w["paused"] == false)
            }) {
                selected = Some(host.clone());
                break;
            }
        }
        let host =
            selected.context("no available controller matched the workflow and requirements")?;
        // Persist before the one side-effecting call. Lost replies never cause a
        // second controller to pick up the job after a retry from this store.
        crate::db::set(home, "routes", &id, &json!({"host":host,"binding":binding}))?;
        host
    };
    let mut result = remote(
        &host,
        cfg,
        Request::Dispatch {
            workflow: a.name,
            key: a.key,
            event: None,
            payload: data,
        },
    )?;
    let passed = if let Some(seconds) = a.wait {
        use std::time::{Duration, Instant};
        let id = result["id"]
            .as_str()
            .context("missing routed run ID")?
            .to_owned();
        name(&id)?;
        let started = Instant::now();
        let limit = Duration::from_secs(seconds);
        let mut delay = Duration::from_millis(250);
        loop {
            let state: State = serde_json::from_value(result["state"].clone())?;
            if !state.active() || started.elapsed() >= limit {
                break state == State::Passed;
            }
            std::thread::sleep(delay.min(limit.saturating_sub(started.elapsed())));
            result = remote(&host, cfg, Request::Show { id: id.clone() })?;
            ensure!(result["id"] == id, "routed run changed");
            delay = (delay * 2).min(Duration::from_secs(5));
        }
    } else {
        true
    };
    Ok((json!({"host":host,"run":result}), passed))
}
