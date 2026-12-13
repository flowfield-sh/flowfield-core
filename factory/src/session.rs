//! Metadata reported by a native session. Keep it separate from the recipe's requests.
use crate::agent::{Agent, Harness};
use crate::model::Outcome;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    io::Read,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub version: Option<String>,
    pub models: Vec<String>,
    pub efforts: Vec<String>,
    pub reasoning_tokens: Option<u64>,
    pub cost: Option<f64>,
}

fn label(s: &str) -> bool {
    (1..=160).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./:@+".contains(&b))
}
fn push(list: &mut Vec<String>, s: &str) {
    if label(s) && list.len() < 64 && !list.iter().any(|v| v == s) {
        list.push(s.into());
    }
}

// Work outside the source tree. A missing or slow version probe must not block a worker.
fn version(h: Harness) -> Option<String> {
    let bin = match h {
        Harness::Codex => "codex",
        Harness::Pi => "pi",
        Harness::Claude => "claude",
    };
    let temp = tempfile::tempdir().ok()?;
    let mut child = Command::new(bin)
        .arg("--version")
        .current_dir(temp.path())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(s)) if s.success() => break,
            Ok(Some(_)) => return None,
            Ok(None) if start.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(15))
            }
            _ => {
                // The probe has its own process group and cannot own the worker.
                unsafe {
                    libc::kill(-(child.id() as i32), libc::SIGKILL);
                }
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut raw = String::new();
    let pipe = child.stdout.take()?;
    rustix::fs::fcntl_setfl(&pipe, rustix::fs::OFlags::NONBLOCK).ok()?;
    pipe.take(256).read_to_string(&mut raw).ok()?;
    raw.lines()
        .next()?
        .split_whitespace()
        .find(|s| {
            let v = s.trim_start_matches('v');
            label(s)
                && v.split('.')
                    .take(2)
                    .filter(|p| p.parse::<u32>().is_ok())
                    .count()
                    == 2
        })
        .map(str::to_owned)
}

impl Session {
    pub fn probe(h: Harness) -> Self {
        Self {
            version: version(h),
            ..Self::default()
        }
    }
    fn observe(&mut self, v: &Value) {
        if let Some(model) = v["model"].as_str() {
            push(&mut self.models, model)
        }
        for effort in [
            &v["reasoning_effort"],
            &v["reasoningEffort"],
            &v["reasoning"]["effort"],
            &v["thinkingLevel"],
        ] {
            if let Some(s) = effort.as_str() {
                push(&mut self.efforts, s)
            }
        }
    }
    pub fn record(&mut self, h: Harness, v: &Value) {
        let kind = v["type"].as_str().unwrap_or("");
        match h {
            Harness::Codex
                if matches!(
                    kind,
                    "thread.started"
                        | "turn.started"
                        | "turn.completed"
                        | "turn.failed"
                        | "model.rerouted"
                ) =>
            {
                self.observe(v);
                self.observe(&v["turn"]);
                if kind == "model.rerouted"
                    && let Some(s) = v["to_model"].as_str()
                {
                    push(&mut self.models, s)
                }
                if let Some(n) = v["usage"]["reasoning_output_tokens"].as_u64().filter(|n| {
                    v["usage"]["output_tokens"]
                        .as_u64()
                        .is_some_and(|t| *n <= t)
                }) {
                    self.reasoning_tokens = Some(n)
                }
                if let Some(n) = v["usage"]["total_cost_usd"].as_f64().filter(|n| *n >= 0.0) {
                    self.cost = Some(n)
                }
            }
            Harness::Claude if kind == "result" => {
                self.observe(v);
                if let Some(table) = v["modelUsage"].as_object() {
                    for k in table.keys() {
                        push(&mut self.models, k)
                    }
                }
                self.cost = v["total_cost_usd"].as_f64().filter(|n| *n >= 0.0);
            }
            Harness::Pi if kind == "message_end" && v["message"]["role"] == "assistant" => {
                self.observe(&v["message"])
            }
            _ => {}
        }
    }
}

pub fn cost(o: &Outcome) -> Option<f64> {
    o.usage
        .as_ref()
        .and_then(|u| u.reported_usd)
        .or_else(|| o.session.as_ref().and_then(|s| s.cost))
}
pub fn fields(a: &Agent, o: &Outcome) -> Value {
    let s = o.session.as_ref();
    let estimate = crate::pricing::estimate(a, o);
    json!({"api_estimate":estimate,"harness":a.harness,"harness_version":s.and_then(|v|v.version.as_ref()),
        "requested_model":a.model,"requested_effort":a.effort,
        "reported_models":s.map(|v|&v.models).filter(|v|!v.is_empty()),
        "reported_efforts":s.map(|v|&v.efforts).filter(|v|!v.is_empty()),
        "reasoning_output_tokens":s.and_then(|v|v.reasoning_tokens),"reported_usd":cost(o)})
}
