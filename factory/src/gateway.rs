//! The SSH server chooses the principal and role. Clients can only name published workflows.
use crate::{Action, act, catalog, model::name};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Viewer,
    Operator,
}
#[derive(clap::Subcommand, Serialize, Deserialize, Debug)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    #[command(hide = true)]
    Catalog,
    Streams,
    /// List reusable plans and workflows without exposing command arguments or prompts.
    Recipes {
        query: Option<String>,
        #[arg(long)]
        #[serde(default)]
        registered: bool,
    },
    Capabilities,
    Queue,
    List,
    Events {
        id: String,
    },
    Show {
        id: String,
    },
    Logs {
        #[arg(long)]
        #[serde(default)]
        cursor: Option<u64>,
        id: String,
        step: String,
        #[arg(default_value = "stdout")]
        file: String,
    },
    /// Fetch up to 1 MiB of a declared artifact into a new local file.
    Fetch {
        id: String,
        step: String,
        file: String,
        #[arg(long)]
        hash: String,
        #[serde(skip)]
        destination: std::path::PathBuf,
    },
    Dispatch {
        #[arg(value_name = "NAME")]
        workflow: String,
        #[arg(long)]
        key: String,
        #[arg(long)]
        #[serde(skip)]
        event: Option<std::path::PathBuf>,
        #[arg(skip)]
        #[serde(default, skip_serializing_if = "Option::is_none")]
        payload: Option<Value>,
    },
    Stop {
        id: String,
    },
}
fn handle(home: &Path, role: Role, actor: &str, q: Request) -> Result<Value> {
    name(actor)?;
    let action = match q {
        Request::Capabilities => Action::Capabilities,
        Request::Queue => Action::Queue,
        Request::Catalog => return catalog::list(home),
        Request::Streams => Action::Streams,
        Request::Recipes { query, registered } => Action::Recipes(crate::library::Find {
            query,
            history: false,
            registered,
            examples: false,
            repo: None,
            at: "HEAD".into(),
        }),
        Request::List => Action::List {
            page: None,
            query: None,
        },
        Request::Events { id } => Action::Events { id },
        Request::Show { id } => Action::Show { id, step: None },
        Request::Logs {
            id,
            step,
            file,
            cursor: Some(cursor),
        } => return crate::logs::tail(home, &id, &step, &file, Some(cursor), 8192),
        Request::Logs { id, step, file, .. } => Action::Logs {
            id,
            step,
            file,
            bytes: 8192,
            follow: false,
        },
        Request::Fetch {
            id,
            step,
            file,
            hash,
            ..
        } => {
            let r = crate::store::load(home, &id)?;
            crate::project::current(home, &r)?;
            ensure!(
                r.state == crate::model::State::Passed && file.starts_with("artifacts/"),
                "choose a passed run and declared file"
            );
            let p =
                crate::store::artifact_path(&crate::engine::directory(home, &r), &r, &step, &file)?;
            let a = &r.results[&step].files[&file];
            ensure!(
                a.hash == hash && a.bytes <= 1_048_576,
                "wrong hash or artifact over 1 MiB"
            );
            return Ok(json!(std::fs::read(p)?));
        }
        Request::Dispatch {
            workflow,
            key,
            payload,
            ..
        } => {
            ensure!(role == Role::Operator, "operator permission required");
            return catalog::dispatch(home, &workflow, actor, &key, payload);
        }
        Request::Stop { id } => {
            ensure!(role == Role::Operator, "operator permission required");
            return crate::engine::stop(home, &id, actor);
        }
    };
    Ok(act(home, action)?.0)
}
pub fn serve(home: &Path, role: Role, actor: &str) -> Result<()> {
    let mut buf = vec![];
    std::io::stdin().take(65_537).read_to_end(&mut buf)?;
    ensure!(buf.len() <= 65_536, "oversized request");
    let q = serde_json::from_slice(&buf)?;
    let status = matches!(
        q,
        Request::List | Request::Show { .. } | Request::Dispatch { .. } | Request::Stop { .. }
    );
    let response = match handle(home, role, actor, q) {
        Ok(v) if status => json!({"result":crate::shared_status(v)}),
        Ok(v) => json!({"result":v}),
        Err(e) => {
            json!({"error":format!("{e:#}").replace(home.to_string_lossy().as_ref(), "<store>")})
        }
    };
    println!("{response}");
    Ok(())
}
pub fn remote(host: &str, config: Option<&Path>, mut request: Request) -> Result<Value> {
    ensure!(
        !host.is_empty()
            && !host.starts_with('-')
            && host
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b".-_@:".contains(&c)),
        "use a host name or SSH config alias"
    );
    if let Request::Dispatch {
        event: Some(path),
        payload,
        ..
    } = &mut request
    {
        *payload = crate::intake::read(Some(path))?;
    }
    let message = serde_json::to_vec(&request)?;
    ensure!(message.len() <= 65_536, "oversized request");
    let mut client = Command::new("ssh");
    if let Some(config) = config {
        client.arg("-F").arg(config);
    }
    let mut ssh = client
        .args([
            "-T",
            "-a",
            "-oBatchMode=yes",
            "-oForwardX11=no",
            "-oClearAllForwardings=yes",
            "-oConnectTimeout=10",
            "-oServerAliveInterval=15",
            "-oServerAliveCountMax=2",
            "--",
            host,
            "flowfield gateway",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    ssh.stdin.take().unwrap().write_all(&message)?;
    let mut out = vec![];
    ssh.stdout
        .take()
        .context("stdout")?
        .take(16_777_217)
        .read_to_end(&mut out)?;
    if out.len() > 16_777_216 {
        let _ = ssh.kill();
        let _ = ssh.wait();
        anyhow::bail!("gateway response exceeded 16 MiB");
    }
    ensure!(
        ssh.wait()?.success(),
        "SSH failure. Check remote state before retrying with the same request key."
    );
    let v: Value = serde_json::from_slice(&out).context("invalid gateway response")?;
    if let Some(e) = v["error"].as_str() {
        anyhow::bail!("{e}")
    }
    let data = v.get("result").context("missing result")?.clone();
    if let Request::Fetch {
        destination, hash, ..
    } = request
    {
        let bytes: Vec<u8> = serde_json::from_value(data)?;
        let artifact = crate::maintenance::write_new(&destination, &hash, bytes.as_slice())?;
        return Ok(json!({"path":destination,"artifact":artifact}));
    }
    Ok(data)
}
