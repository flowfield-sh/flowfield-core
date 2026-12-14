//! The local control plane. Paths and executable requests are never accepted from browsers.
use crate::{engine, library, model::*, store::*, summary};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub project: Option<String>,
    pub action: Action,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Status,
    Shutdown,
    Overview,
    List {
        #[serde(default)]
        page: Option<u32>,
        query: Option<String>,
    },
    Streams,
    Show {
        id: String,
    },
    Detail {
        id: String,
    },
    Recipes {
        find: library::Find,
    },
    Plan {
        reference: String,
    },
    LogTail {
        id: String,
        step: String,
        file: String,
        cursor: Option<u64>,
        bytes: u64,
    },
    Output {
        id: String,
        step: String,
        file: String,
    },
    Download {
        id: String,
        step: String,
        file: String,
    },
    Report {
        id: String,
    },
    Stop {
        id: String,
    },
    Launch {
        id: String,
    },
    Answer {
        id: String,
        step: String,
        reason: String,
        decision: Option<Verdict>,
        revision: Option<String>,
    },
    Dispatch {
        name: String,
        key: String,
        event: Option<Value>,
    },
    Pause {
        name: String,
        paused: bool,
    },
}
pub fn project(root: &Path, project: Option<&str>) -> Result<PathBuf> {
    let Some(p) = project else {
        return Ok(root.into());
    };
    name(p)?;
    ensure!(p == p.to_ascii_lowercase(), "invalid project");
    let base = root.join("projects");
    let home = base.join(p);
    ensure!(
        base.symlink_metadata()?.is_dir()
            && home.symlink_metadata()?.is_dir()
            && home.join("runs").symlink_metadata()?.is_dir(),
        "invalid project directory"
    );
    Ok(home)
}
pub fn revision(r: &Run) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(r)?).to_hex().to_string())
}
pub fn output(home: &Path, id: &str, step: &str, file: &str) -> Result<PathBuf> {
    let r = load(home, id)?;
    artifact_path(&engine::directory(home, &r), &r, step, file)
}
impl Action {
    pub fn browser(&self) -> bool {
        matches!(
            self,
            Self::Overview
                | Self::Detail { .. }
                | Self::Plan { .. }
                | Self::Output { .. }
                | Self::LogTail { .. }
                | Self::Download { .. }
                | Self::Report { .. }
                | Self::Stop { .. }
                | Self::Answer {
                    decision: Some(_),
                    revision: Some(_),
                    ..
                }
                | Self::Pause { .. }
        )
    }
    pub fn execute(self, home: &Path) -> Result<Value> {
        self.execute_in(home, home, None)
    }
    pub fn execute_in(self, home: &Path, root: &Path, project: Option<&str>) -> Result<Value> {
        Ok(match self {
            Self::Overview => crate::dashboard::data(home, true, false, None, None)?,
            Self::List { page, query } => crate::history::list(
                root,
                home,
                project.unwrap_or_default(),
                page.unwrap_or(1),
                query.as_deref().unwrap_or(""),
            )?,
            Self::Streams => crate::stream::summaries(home)?,
            Self::Show { id } => summary(home, &load(home, &id)?),
            Self::Detail { id } => {
                let r = load(home, &id)?;
                let mut v = summary(home, &r);
                v["revision"] = json!(revision(&r)?);
                v["plan"] = r.plan.definition();
                v["resolvedHash"] = json!(library::hash_plan(&r.plan)?);
                v
            }
            Self::Plan { reference } => {
                ensure!(reference.starts_with('@'), "use a saved recipe reference");
                library::resolve(home, Path::new(&reference), None, None, "HEAD")?
                    .0
                    .definition()
            }
            Self::Recipes { find } => {
                ensure!(
                    find.repo.is_none(),
                    "resolve Git recipes in the calling checkout"
                );
                json!(library::find(home, &find)?)
            }
            Self::LogTail {
                id,
                step,
                file,
                cursor,
                bytes,
            } => crate::logs::tail(home, &id, &step, &file, cursor, bytes)?,
            Self::Output { id, step, file } => {
                json!(log_text(&output(home, &id, &step, &file)?, 8192)?)
            }
            Self::Stop { id } => engine::stop(
                home,
                &id,
                &std::env::var("USER").unwrap_or_else(|_| "local".into()),
            )?,
            Self::Launch { id } => {
                let r = load(home, &id)?;
                ensure!(r.state == State::Queued, "run is no longer queued");
                engine::spawn(home, &r)?;
                summary(home, &r)
            }
            Self::Answer {
                id,
                step,
                reason,
                decision,
                revision,
            } => {
                let r = engine::answer(home, &id, &step, &reason, decision, revision.as_deref())?;
                if r.state == State::Queued {
                    engine::spawn(home, &r)?;
                }
                summary(home, &r)
            }
            Self::Dispatch { name, key, event } => {
                crate::catalog::dispatch(home, &name, "local", &key, event)?
            }
            Self::Pause { name, paused } => crate::catalog::pause(home, &name, paused)?,
            _ => anyhow::bail!("operation requires a running service"),
        })
    }
}
