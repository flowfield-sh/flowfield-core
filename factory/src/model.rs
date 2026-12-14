use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
pub fn id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
pub fn name(key: &str) -> Result<()> {
    ensure!(
        !key.is_empty()
            && key.len() <= 80
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid identifier {key:?}"
    );
    Ok(())
}
pub fn relative(p: &Path) -> Result<()> {
    ensure!(
        p.components().next().is_some()
            && p.components().all(|c| matches!(c, Component::Normal(_))),
        "expected a relative file path: {}",
        p.display()
    );
    Ok(())
}
fn concurrency() -> usize {
    2
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub version: u32,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default = "concurrency")]
    pub parallel: usize,
    pub steps: Vec<Step>,
}
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct Step {
    pub id: String,
    #[serde(default)]
    pub needs: Vec<String>,
    /// Absent keeps the original transfer behavior. An empty map orders work only.
    #[serde(
        default,
        deserialize_with = "input_selection",
        skip_serializing_if = "Option::is_none"
    )]
    pub inputs: Option<Inputs>,
    #[serde(default)]
    pub command: Vec<String>,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub outputs: Vec<PathBuf>,
    /// Source files that must be absent when this step finishes.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removals: Vec<PathBuf>,
    /// Optional evidence kept even when a check fails.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<PathBuf>,
    /// Apply a predecessor's declared files to the private snapshot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_from: Option<String>,
    /// Refuse any overlay which would replace an existing file in this step.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub protect_snapshot: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "timeout")]
    pub timeout_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_bytes: Option<u64>,
    #[serde(default)]
    pub resource: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[serde(alias = "resource_timeout")]
    pub resource_timeout_s: Option<u64>,
    #[serde(default)]
    pub agent: Option<crate::agent::Agent>,
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub expect: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_exit: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unless: Option<Match>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved: Option<Saved>,
    /// Retain declared files directly from the source snapshot.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capture: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event: Option<crate::intake::Schema>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires: Option<crate::runner::Requirements>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Saved {
    pub run: String,
    pub step: String,
    pub hashes: BTreeMap<String, String>,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Match {
    pub step: String,
    pub stdout: String,
}
type Inputs = BTreeMap<String, Vec<String>>;

// A generated recipe containing explicit null must never silently widen access.
fn input_selection<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Inputs>, D::Error> {
    Inputs::deserialize(d).map(Some)
}

impl Plan {
    /// Keep persisted v1 field names stable for existing recipe and registration hashes.
    /// Public definitions always use the same names as the CLI and settings.
    pub fn definition(&self) -> serde_json::Value {
        let mut plan = serde_json::json!(self);
        for s in plan["steps"].as_array_mut().expect("serialized steps") {
            let map = s.as_object_mut().expect("serialized step");
            for (old, current) in [
                ("timeout_s", "timeout"),
                ("resource_timeout_s", "resource_timeout"),
            ] {
                if let Some(v) = map.remove(old) {
                    map.insert(current.into(), v);
                }
            }
        }
        plan
    }
}
impl Step {
    fn provides(&self, key: &str) -> bool {
        if self.event.is_some() {
            return key == crate::intake::KEY;
        }
        if let Some(saved) = &self.saved {
            return saved.hashes.contains_key(key);
        }
        match key.split_once('/') {
            Some(("removals", rel)) => self.removals.iter().any(|p| p.to_str() == Some(rel)),
            Some(("artifacts", rel)) => self.outputs.iter().any(|p| p.to_str() == Some(rel)),
            Some(("diagnostics", rel)) => self.diagnostics.iter().any(|p| p.to_str() == Some(rel)),
            _ => !self.capture && (key == "stdout" || (key == "stderr" && self.question.is_none())),
        }
    }
    fn check_inputs(&self, plan: &Plan) -> Result<()> {
        let mut deps = std::collections::HashSet::new();
        ensure!(
            self.needs.iter().all(|d| deps.insert(d)),
            "duplicate dependency for {}",
            self.id
        );
        let Some(inputs) = &self.inputs else {
            return Ok(());
        };
        ensure!(
            self.saved.is_none() && self.question.is_none(),
            "inputs require an executable step"
        );
        for (dep, keys) in inputs {
            ensure!(
                deps.contains(dep),
                "inputs require a direct dependency: {dep}"
            );
            let producer = plan
                .steps
                .iter()
                .find(|p| p.id == *dep)
                .context("unknown input step")?;
            let mut seen = std::collections::HashSet::new();
            for key in keys {
                ensure!(seen.insert(key), "duplicate input {dep}/{key}");
                if !producer.provides(key) {
                    if producer.saved.is_some() {
                        bail!(
                            "missing saved input {dep}/{key}. Rerun the producer or select a different result"
                        );
                    }
                    bail!("unknown input {dep}/{key}");
                }
            }
        }
        if let Some(w) = &self.workspace_from {
            ensure!(
                inputs.get(w).is_some_and(|keys| keys
                    .iter()
                    .any(|k| k.starts_with("artifacts/") || k.starts_with("removals/"))),
                "workspace_from needs a selected artifact or removal"
            );
        }
        if let Some(cond) = &self.unless {
            ensure!(
                inputs
                    .get(&cond.step)
                    .is_some_and(|keys| keys.iter().any(|k| k == "stdout")),
                "unless needs selected stdout"
            );
        }
        Ok(())
    }
}

impl Plan {
    pub fn check(&self, local: bool) -> Result<()> {
        ensure!(
            self.version == 1 && !self.title.trim().is_empty(),
            "expected version 1 and title"
        );
        ensure!(
            self.description.len() <= 512 && self.tags.len() <= 24,
            "use a short recipe description and up to 24 tags"
        );
        for tag in &self.tags {
            name(tag)?;
        }
        ensure!(
            (1..=128).contains(&self.steps.len()) && (1..=16).contains(&self.parallel),
            "expected 1–128 steps and 1–16 parallel slots"
        );
        ensure!(
            self.steps.iter().filter(|s| s.event.is_some()).count() <= 1,
            "expected at most one event step"
        );
        let mut keys = std::collections::HashSet::new();
        for s in &self.steps {
            name(&s.id)?;
            s.check_inputs(self)?;
            ensure!(
                keys.insert(s.id.to_ascii_lowercase()),
                "duplicate step {}",
                s.id
            );
            ensure!(
                s.timeout_s != Some(0),
                "timeout must be a positive number of seconds for {}",
                s.id
            );
            ensure!(
                s.agent.is_some() as u8
                    + s.capture as u8
                    + s.event.is_some() as u8
                    + s.saved.is_some() as u8
                    + s.question.is_some() as u8
                    + (!s.command.is_empty()) as u8
                    == 1,
                "{} needs exactly one of command, agent, event, capture, saved or question",
                s.id
            );
            ensure!(s.log_bytes != Some(0), "log_bytes must be positive");
            if let Some(req) = &s.requires {
                req.check(s)?;
            }
            if let Some(fields) = &s.event {
                crate::intake::check(fields)?;
                ensure!(
                    s.outputs.is_empty()
                        && s.needs.is_empty()
                        && s.inputs.is_none()
                        && s.image.is_none()
                        && s.expect.is_none()
                        && s.resource.is_none(),
                    "event step only accepts a field schema"
                );
            }
            if s.capture {
                ensure!(
                    (!s.outputs.is_empty() || !s.removals.is_empty())
                        && s.needs.is_empty()
                        && s.inputs.is_none()
                        && s.image.is_none()
                        && s.expect.is_none()
                        && s.resource.is_none(),
                    "capture needs source outputs only"
                );
            }
            if let Some(saved) = &s.saved {
                name(&saved.step)?;
                name(&saved.run)?;
                ensure!(
                    !saved.hashes.is_empty()
                        && s.image.is_none()
                        && s.expect.is_none()
                        && s.outputs.is_empty(),
                    "saved step requires run, step and an output hash map"
                );
                for k in saved.hashes.keys() {
                    relative(Path::new(k))?;
                }
            }
            if let Some(cond) = &s.unless {
                ensure!(
                    s.agent.is_some()
                        && s.needs.contains(&cond.step)
                        && !s.outputs.is_empty()
                        && s.expect.is_none(),
                    "unless requires an agent producing files and a direct dependency"
                );
            }
            if let Some(a) = &s.agent {
                a.validate_context()?;
                if let Some(e) = &a.effort {
                    ensure!(
                        matches!(a.harness, crate::agent::Harness::Codex)
                            && matches!(
                                e.as_str(),
                                "none"
                                    | "minimal"
                                    | "low"
                                    | "medium"
                                    | "high"
                                    | "xhigh"
                                    | "max"
                                    | "ultra"
                            ),
                        "choose a supported Codex reasoning effort"
                    );
                }
                if let Some(m) = &a.model {
                    ensure!(
                        !m.trim().is_empty()
                            && m.len() <= 256
                            && !m.starts_with('-')
                            && !m.chars().any(char::is_control),
                        "invalid model"
                    );
                }
                ensure!(
                    !a.prompt.trim().is_empty() && s.image.is_none(),
                    "agents use the local harness and require a prompt"
                );
            }
            if let Some(q) = &s.question {
                ensure!(
                    !q.trim().is_empty()
                        && s.image.is_none()
                        && s.outputs.is_empty()
                        && s.expect.is_none(),
                    "invalid question step"
                );
            }
            if let Some(code) = s.expect_exit {
                ensure!(
                    !s.command.is_empty()
                        && (code == 0
                            || (code < 125
                                && s.expect
                                    .as_ref()
                                    .is_some_and(|text| !text.trim().is_empty()))),
                    "expect_exit requires a command and an exit code from 0 to 124. Nonzero codes require nonempty expected stdout"
                );
            }
            if let Some(c) = s.command.first() {
                ensure!(!c.is_empty(), "empty executable");
            }
            if let Some(limit) = s.resource_timeout_s {
                ensure!(
                    s.resource.is_some() && limit > 0,
                    "resource_timeout requires a resource and positive seconds"
                );
            }
            if let Some(r) = &s.resource {
                ensure!(s.question.is_none(), "questions cannot reserve resources");
                name(r)?;
            }
            ensure!(
                !s.protect_snapshot || s.workspace_from.is_some(),
                "protect_snapshot requires workspace_from"
            );
            if let Some(parent) = &s.workspace_from {
                ensure!(
                    s.needs.contains(parent) && s.saved.is_none() && s.question.is_none(),
                    "workspace_from requires a direct dependency and executable step"
                );
            }
            ensure!(
                s.diagnostics.is_empty() || (!s.command.is_empty() || s.agent.is_some()),
                "diagnostics require an executable step"
            );
            ensure!(
                s.removals.is_empty()
                    || s.capture
                    || (s.unless.is_none() && (!s.command.is_empty() || s.agent.is_some())),
                "removals require an unconditional command or worker"
            );
            // A case-only file move has two distinct names in different namespaces.
            // Two simultaneous outputs still cannot alias one another.
            let mut outputs = std::collections::HashMap::new();
            for f in s.outputs.iter().chain(&s.diagnostics) {
                ensure!(
                    outputs
                        .insert(f.as_os_str().as_encoded_bytes().to_ascii_lowercase(), f)
                        .is_none(),
                    "duplicate output"
                );
            }
            let mut removed = std::collections::HashSet::new();
            for f in &s.removals {
                let key = f.as_os_str().as_encoded_bytes().to_ascii_lowercase();
                if let Some(new) = outputs.get(&key) {
                    ensure!(
                        *new != f && new.parent() == f.parent() && s.outputs.contains(new),
                        "duplicate output or ambiguous rename"
                    );
                }
                ensure!(removed.insert(key), "duplicate removal");
            }
            for f in s.outputs.iter().chain(&s.diagnostics).chain(&s.removals) {
                relative(f)?;
                ensure!(
                    f.to_string_lossy().split('/').all(|part| !part.is_empty()
                        && part != "."
                        && !part.eq_ignore_ascii_case(".inputs")
                        && !part.eq_ignore_ascii_case(".git")),
                    "reserved or ambiguous output path"
                );
            }
            if let Some(image) = &s.image {
                ensure!(
                    !image.starts_with('-')
                        && !image.is_empty()
                        && !image.contains(char::is_whitespace),
                    "invalid image"
                );
            } else if !s.command.is_empty() {
                ensure!(
                    local,
                    "{} would execute on the host. Select a Docker image or explicitly pass --allow-local for trusted work",
                    s.id
                );
            }
        }
        let mut seen = std::collections::HashSet::new();
        while seen.len() < keys.len() {
            let n = seen.len();
            for s in &self.steps {
                if s.needs.iter().all(|k| seen.contains(k)) {
                    seen.insert(s.id.clone());
                }
            }
            if n == seen.len() {
                bail!(
                    "cycle or missing dependency at {}",
                    self.steps
                        .iter()
                        .find(|s| !seen.contains(&s.id))
                        .context("dependency")?
                        .id
                )
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Copy)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Queued,
    Running,
    Passed,
    Failed,
    Declined,
    Stopped,
    Interrupted,
    Skipped,
}
impl State {
    pub fn active(self) -> bool {
        matches!(self, Self::Running | Self::Queued)
    }
}
impl std::fmt::Display for State {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", format!("{self:?}").to_lowercase())
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Artifact {
    pub hash: String,
    pub bytes: u64,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ResourceWait {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<usize>,
    pub since_ms: u64,
    pub holder: Option<String>,
    pub elapsed_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Outcome {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_wait: Option<ResourceWait>,
    pub state: State,
    pub started_ms: u64,
    pub elapsed_ms: u64,
    pub exit: Option<i32>,
    pub note: String,
    #[serde(default)]
    pub usage: Option<crate::agent::Usage>,
    #[serde(default)]
    pub reused: bool,
    /// Absent on older records and non-worker steps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_started: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<crate::session::Session>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub discarded_bytes: BTreeMap<String, u64>,
    pub files: BTreeMap<String, Artifact>,
}
impl Outcome {
    pub fn new(state: State) -> Self {
        Self {
            state,
            resource_wait: None,
            started_ms: now(),
            elapsed_ms: 0,
            exit: None,
            note: String::new(),
            usage: None,
            reused: false,
            worker_started: None,
            session: None,
            discarded_bytes: Default::default(),
            files: BTreeMap::new(),
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Run {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<Decision>,
    pub id: String,
    pub actor: String,
    pub created_ms: u64,
    pub ended_ms: Option<u64>,
    pub state: State,
    pub source: String,
    pub snapshot: String,
    pub plan: Plan,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe_hash: Option<String>,
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<crate::intake::Input>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<String>,
    pub results: BTreeMap<String, Outcome>,
    #[serde(default)]
    pub events: Vec<Event>,
}
#[derive(Serialize, Deserialize, Clone, Copy, Debug, clap::ValueEnum, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Approve,
    ChangesRequested,
    Hold,
    Decline,
}
impl Verdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Approve => "Approved",
            Self::ChangesRequested => "Changes requested",
            Self::Hold => "On hold",
            Self::Decline => "Declined",
        }
    }
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Decision {
    pub step: String,
    pub verdict: Verdict,
    pub at_ms: u64,
    pub reason: String,
    pub actor: String,
}
#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Event {
    pub at_ms: u64,
    pub step: Option<String>,
    pub state: State,
    pub actor: String,
}
