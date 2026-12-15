//! Local service discovery and CLI transport. Only an explicit project selects a parent home.
use crate::{
    control::{Action, Request},
    model::*,
    store::*,
};
use anyhow::{Context, Result, ensure};
use http_body_util::{BodyExt, Full};
use hyper::{Request as Http, body::Bytes};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::{fs::OpenOptionsExt, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};

#[derive(Serialize, Deserialize)]
pub struct Endpoint {
    pub port: u16,
}
impl Endpoint {
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/", self.port)
    }
    async fn send(&self, req: Request) -> Result<Value> {
        let socket = tokio::net::TcpStream::connect(("127.0.0.1", self.port)).await?;
        let (mut tx, conn) =
            hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(socket)).await?;
        tokio::spawn(conn);
        let body = Full::new(Bytes::from(serde_json::to_vec(&req)?));
        let request = Http::post("/api")
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("content-type", "application/json")
            .body(body)?;
        let result = tx.send_request(request).await?;
        let status = result.status();
        let data = result.into_body().collect().await?.to_bytes();
        let value: Value =
            serde_json::from_slice(&data).context("invalid response from Flowfield")?;
        ensure!(
            status.is_success(),
            "{}",
            value["error"].as_str().unwrap_or("service request failed")
        );
        Ok(value)
    }
    fn call(&self, project: Option<String>, action: Action) -> Result<Value> {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(30),
                self.send(Request { project, action }),
            )
            .await
            .context("service timeout. Inspect the run before retrying")?
        })
    }
}
pub fn active(root: &Path) -> Result<Option<Endpoint>> {
    let f = root.join("service.json");
    if !f.try_exists()? || lock(&root.join("locks/service"))?.is_some() {
        return Ok(None);
    }
    read_endpoint(&f)
}

fn read_endpoint(path: &Path) -> Result<Option<Endpoint>> {
    // Shutdown unlinks the endpoint before releasing the service lock. Inspect
    // and parse one open file so a concurrent unlink is a normal stop.
    let file = match fs::File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("open service file"),
    };
    ensure!(file.metadata()?.is_file(), "invalid service file");
    Ok(Some(
        serde_json::from_reader(file).context("parse service file")?,
    ))
}
pub fn connected(home: &Path) -> Result<bool> {
    Ok(active(crate::db::scope(home)?.0)?.is_some())
}
pub fn request(home: &Path, action: Action) -> Result<Value> {
    let (root, project) = crate::db::scope(home)?;
    if let Some(server) = active(root)? {
        server.call((!project.is_empty()).then(|| project.to_owned()), action)
    } else {
        action.execute(home)
    }
}
#[derive(clap::Subcommand)]
pub enum Service {
    /// Run in the background.
    Start {
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
    Status,
    /// Stop serving requests. Existing run supervisors continue independently.
    Stop,
    /// Stay in the foreground for a system service manager.
    Serve {
        #[arg(long, default_value_t = 0)]
        port: u16,
    },
}
fn start(root: &Path, port: u16) -> Result<Endpoint> {
    for _ in 0..100 {
        if let Some(_guard) = lock(&root.join("locks/start"))? {
            if let Some(ep) = active(root)? {
                ensure!(
                    port == 0 || ep.port == port,
                    "already running at {}",
                    ep.url()
                );
                return Ok(ep);
            }
            let log = fs::File::create(root.join("service.log"))?;
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.arg("--home")
                .arg(root)
                .args(["service", "serve", "--port", &port.to_string()])
                .current_dir(root)
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log);
            // setsid is async-signal-safe. Detach from the caller's controlling terminal.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() < 0 {
                        Err(std::io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
            let mut child = cmd.spawn()?;
            for _ in 0..150 {
                std::thread::sleep(Duration::from_millis(30));
                ensure!(
                    child.try_wait()?.is_none(),
                    "service failed to start. Inspect {}",
                    root.join("service.log").display()
                );
                if let Ok(Some(ep)) = active(root)
                    && ep.call(None, Action::Status).is_ok()
                {
                    return Ok(ep);
                }
            }
            anyhow::bail!("startup timed out. Check flowfield service status")
        }
        std::thread::sleep(Duration::from_millis(60));
    }
    anyhow::bail!("service busy")
}
pub fn open_browser(url: &str) {
    use std::io::{self, IsTerminal};
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        return;
    }
    let launcher = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    // Leave startup independent of the desktop session and any browser lifetime.
    if let Err(e) = Command::new(launcher)
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
    {
        eprintln!("Could not launch {launcher}: {e}. Open {url} in your browser.");
    }
}

pub fn dashboard(root: &Path, project: Option<&str>, run: Option<&str>) -> Result<String> {
    for dir in ["locks", "runs"] {
        fs::create_dir_all(root.join(dir))?
    }
    let mut url = start(root, 0)?.url();
    if let Some(name) = project {
        url.push_str(&format!("projects/{name}/"));
    }
    if project.is_some() || run.is_some() {
        url.push_str("runs");
    }
    if let Some(id) = run {
        url.push_str(&format!("/{id}"));
    }
    Ok(url)
}
pub fn manage(root: &Path, action: &Service) -> Result<Value> {
    match *action {
        Service::Serve { port } => {
            crate::service::serve(root, port)?;
            Ok(Value::Null)
        }
        Service::Start { port } => start(root, port)?.call(None, Action::Status),
        Service::Status | Service::Stop => {
            if let Some(ep) = active(root)? {
                if matches!(action, Service::Status) {
                    return ep.call(None, Action::Status);
                }
                ep.call(None, Action::Shutdown)?;
                for _ in 0..100 {
                    if lock(&root.join("locks/service"))?.is_some() {
                        return Ok(json!({"running":false}));
                    }
                    std::thread::sleep(Duration::from_millis(30));
                }
                ensure!(
                    lock(&root.join("locks/service"))?.is_some(),
                    "service still finishing requests"
                );
            }
            Ok(json!({"running":false}))
        }
    }
}
pub fn finish(home: &Path, v: Value, detach: bool) -> Result<(Value, bool)> {
    if v["state"] == "waiting" {
        return Ok((v, false));
    }
    if detach {
        return Ok((v, true));
    }
    let id = v["id"].as_str().context("run ID")?;
    eprintln!("Run {id}");
    let mut idle = 0;
    loop {
        let r = load(home, id)?;
        if !r.state.active() {
            return Ok((crate::summary(home, &r), r.state == State::Passed));
        }
        let dir = crate::engine::directory(home, &r);
        if dir.join("owner").exists() && lock(&dir.join("owner"))?.is_none() {
            idle = 0
        } else {
            idle += 1
        }
        ensure!(
            idle < 60,
            "no supervisor for {id}. Inspect queue and supervisor.log before recovery"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disappearing_endpoint_is_stopped_but_invalid_endpoints_fail() -> Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("service.json");
        save(&path, &Endpoint { port: 1234 })?;
        assert_eq!(read_endpoint(&path)?.unwrap().port, 1234);
        fs::remove_file(&path)?;
        assert!(read_endpoint(&path)?.is_none());
        fs::write(&path, "{")?;
        assert!(read_endpoint(&path).is_err());
        let link = root.path().join("link");
        std::os::unix::fs::symlink(&path, &link)?;
        assert!(read_endpoint(&link).is_err());
        assert!(read_endpoint(root.path()).is_err());
        Ok(())
    }
}
