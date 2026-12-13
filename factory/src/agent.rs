//! One-shot native adapters. Raw protocol output never becomes another step's prompt.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader},
    os::unix::process::CommandExt,
    path::Path,
    process::Command,
};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Harness {
    Codex,
    Claude,
    Pi,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    pub harness: Harness,
    pub prompt: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(default)]
    pub write: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guidance: Vec<std::path::PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub references: Vec<std::path::PathBuf>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cached: Option<u64>,
    pub total: u64,
    pub reported_usd: Option<f64>,
    /// Report invalid optional counters without discarding valid token counts.
    #[serde(skip)]
    pub invalid_fields: bool,
}
pub fn command(a: &Agent, work: &Path) -> Command {
    let mut c = match a.harness {
        Harness::Codex => {
            let mut p = Command::new("codex");
            p.args([
                "exec",
                "--ephemeral",
                "--ignore-user-config",
                "--skip-git-repo-check",
                "--json",
                "--sandbox",
                if a.write {
                    "workspace-write"
                } else {
                    "read-only"
                },
            ]);
            p
        }
        Harness::Claude => {
            let mut p = Command::new("claude");
            p.args([
                "-p",
                "--output-format",
                "json",
                "--no-session-persistence",
                "--strict-mcp-config",
                "--setting-sources",
                "",
                "--permission-mode",
                if a.write { "acceptEdits" } else { "dontAsk" },
                "--tools",
                if a.write {
                    "Read,Write,Edit,Glob,Grep"
                } else {
                    "Read,Glob,Grep"
                },
            ]);
            p
        }
        Harness::Pi => {
            let mut p = Command::new("pi");
            p.args([
                "--print",
                "--mode",
                "json",
                "--no-session",
                "--no-extensions",
                "--no-mcp",
                "--no-skills",
                "--no-approve",
                "--offline",
                "--tools",
                if a.write {
                    "read,write,edit,grep,find,ls"
                } else {
                    "read,grep,find,ls"
                },
            ]);
            p
        }
    };
    if let Some(e) = &a.effort {
        c.args(["-c", &format!("model_reasoning_effort=\"{e}\"")]);
    }
    if let Some(m) = &a.model {
        c.args(["--model", m]);
    }
    c.arg("--")
        .arg(a.assignment())
        .current_dir(work)
        .process_group(0);
    c
}
fn usage(h: Harness, u: &Value, price: Option<f64>) -> Option<Usage> {
    let get = |k: &str| u[k].as_u64();
    let (input, output, cached) = match h {
        Harness::Codex => (
            get("input_tokens")?,
            get("output_tokens")?,
            get("cached_input_tokens"),
        ),
        Harness::Claude => {
            let cached = get("cache_read_input_tokens");
            (
                get("input_tokens")?
                    .checked_add(cached.unwrap_or(0))?
                    .checked_add(get("cache_creation_input_tokens").unwrap_or(0))?,
                get("output_tokens")?,
                cached,
            )
        }
        Harness::Pi => {
            let cached = get("cacheRead");
            (
                get("input")?
                    .checked_add(cached.unwrap_or(0))?
                    .checked_add(get("cacheWrite").unwrap_or(0))?,
                get("output")?,
                cached,
            )
        }
    };
    let valid_cached = cached.filter(|n| *n <= input);
    let valid_price = price.filter(|n| n.is_finite() && *n >= 0.);
    Some(Usage {
        input,
        output,
        cached: valid_cached,
        total: input.checked_add(output)?,
        reported_usd: valid_price,
        invalid_fields: valid_cached != cached || valid_price != price,
    })
}
#[cfg(test)]
fn parse(h: Harness, stream: impl BufRead) -> Result<(String, Option<Usage>)> {
    parse_session(h, stream, &mut Default::default())
}
fn parse_session(
    h: Harness,
    stream: impl BufRead,
    session: &mut crate::session::Session,
) -> Result<(String, Option<Usage>)> {
    let (mut text, mut done, mut tokens) = (String::new(), false, None);
    let mut pi_parts = vec![];
    let mut pi_seen = std::collections::HashSet::new();
    for line in stream.lines() {
        let l = line?;
        if l.trim().is_empty() {
            continue;
        }
        let v: Value = serde_json::from_str(&l).context("unexpected harness response")?;
        session.record(h, &v);
        let kind = v["type"].as_str().unwrap_or("");
        match h {
            Harness::Codex => match kind {
                "item.completed" if v["item"]["type"] == "agent_message" => {
                    text = v["item"]["text"].as_str().unwrap_or("").to_owned()
                }
                "turn.completed" => {
                    done = true;
                    tokens = usage(h, &v["usage"], session.cost);
                }
                "turn.failed" => bail!("Codex turn failed"),
                _ => {}
            },
            Harness::Claude => {
                if kind == "result" {
                    ensure!(
                        v["is_error"] == false && v["subtype"] == "success",
                        "Claude did not complete the request"
                    );
                    done = true;
                    tokens = usage(h, &v["usage"], v["total_cost_usd"].as_f64());
                    text = v["result"].as_str().unwrap_or("").to_owned();
                }
            }
            Harness::Pi => match kind {
                "message_end" if v["message"]["role"] == "assistant" => {
                    let m = &v["message"];
                    ensure!(
                        !matches!(
                            m["stopReason"].as_str(),
                            Some("error" | "aborted" | "length")
                        ),
                        "Pi stopped without completing"
                    );
                    if pi_seen.insert(m.to_string()) {
                        pi_parts.push(usage(h, &m["usage"], m["usage"]["cost"]["total"].as_f64()));
                    }
                    text = m["content"]
                        .as_array()
                        .context("missing Pi content")?
                        .iter()
                        .filter(|c| c["type"] == "text")
                        .filter_map(|c| c["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n");
                }
                "agent_end" => done = true,
                _ => {}
            },
        }
    }
    if !pi_parts.is_empty() {
        tokens = pi_parts.into_iter().try_fold(
            Usage {
                input: 0,
                output: 0,
                cached: Some(0),
                total: 0,
                reported_usd: Some(0.),
                invalid_fields: false,
            },
            |a, b| {
                let b = b?;
                let price = a.reported_usd.zip(b.reported_usd).map(|(x, y)| x + y);
                Some(Usage {
                    input: a.input.checked_add(b.input)?,
                    output: a.output.checked_add(b.output)?,
                    total: a.total.checked_add(b.total)?,
                    cached: a.cached.zip(b.cached).and_then(|(x, y)| x.checked_add(y)),
                    reported_usd: price.filter(|p| p.is_finite()),
                    invalid_fields: a.invalid_fields
                        || b.invalid_fields
                        || price.is_some_and(|p| !p.is_finite()),
                })
            },
        );
    }
    ensure!(
        done && !text.trim().is_empty(),
        "agent returned no completed answer"
    );
    Ok((text, tokens))
}
pub fn finish(
    h: Harness,
    wire: &Path,
    stdout: &Path,
    session: &mut crate::session::Session,
) -> Result<Option<Usage>> {
    let result = parse_session(h, BufReader::new(fs::File::open(wire)?), session);
    fs::remove_file(wire)?;
    let (text, tokens) = result?;
    fs::write(stdout, text)?;
    Ok(tokens)
}
/// A bounded status hint. Never expose raw provider diagnostics in summary or MCP responses.
pub fn retry_notice(log: &str) -> Option<&'static str> {
    let line = log
        .lines()
        .rev()
        .find(|s| s.contains("retrying sampling request"))?;
    if line.contains("429") {
        Some("Provider reported a rate limit. The harness requested a retry.")
    } else if line.contains("capacity") {
        Some("Provider reported capacity pressure. The harness requested a retry.")
    } else {
        Some("The harness reported a retry.")
    }
}
pub fn attempts(
    r: &crate::model::Run,
) -> impl Iterator<Item = (&crate::model::Step, &crate::model::Outcome)> {
    r.plan
        .steps
        .iter()
        .filter(|s| s.agent.is_some())
        .filter_map(|s| r.results.get(&s.id).map(|o| (s, o)))
        .filter(|(_, o)| {
            !o.reused
                && !(o.worker_started.is_none() && o.state.active())
                && o.worker_started != Some(false)
                && o.state != crate::model::State::Skipped
                && !(o.state == crate::model::State::Stopped && o.files.is_empty())
        })
}
pub fn totals(r: &crate::model::Run) -> Value {
    aggregate(std::iter::once(r))
}

/// Run and workstream summaries use the same counters, including partial data.
pub fn aggregate<'a>(runs: impl Iterator<Item = &'a crate::model::Run>) -> Value {
    let (mut count, mut measured, mut priced) = (0usize, 0usize, 0usize);
    let mut tokens = Some(0u64);
    let mut cost = 0.0;
    let mut estimated = 0;
    let mut api = 0.;
    for (step, outcome) in runs.flat_map(attempts) {
        if let Some(estimate) = step
            .agent
            .as_ref()
            .and_then(|a| crate::pricing::estimate(a, outcome))
        {
            api += estimate.usd;
            estimated += 1;
        }
        count += 1;
        if let Some(u) = &outcome.usage {
            measured += 1;
            tokens = tokens.and_then(|n| n.checked_add(u.total));
        }
        if let Some(usd) = crate::session::cost(outcome) {
            cost += usd;
            priced += 1;
        }
    }
    json!({"attempts":count,"measured":measured,"tokens":tokens.filter(|_| measured > 0),
           "estimated":estimated,"api_estimate_usd":(estimated>0).then_some(api),
           "priced":priced,"reported_usd":(priced > 0 && cost.is_finite()).then_some(cost)})
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_optional_metrics_stay_unknown() {
        let bad = usage(
            Harness::Codex,
            &json!({"input_tokens":4,"output_tokens":1,"cached_input_tokens":5}),
            Some(-1.),
        )
        .unwrap();
        assert!(bad.invalid_fields && bad.cached.is_none() && bad.reported_usd.is_none());
        assert_eq!(bad.total, 5);
        let zero = usage(
            Harness::Claude,
            &json!({"input_tokens":2,"output_tokens":1}),
            Some(0.),
        )
        .unwrap();
        assert!(!zero.invalid_fields);
        assert_eq!(zero.reported_usd, Some(0.));
    }
    #[test]
    fn native_counters() {
        let codex=b"{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"ok\"}}\n{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":10,\"cached_input_tokens\":8,\"output_tokens\":3}}";
        assert_eq!(
            parse(Harness::Codex, &codex[..]).unwrap().1.unwrap().total,
            13
        );
        let claude=br#"{"type":"result","subtype":"success","is_error":false,"result":"ok","usage":{"input_tokens":5,"cache_read_input_tokens":2,"cache_creation_input_tokens":1,"output_tokens":4}}"#;
        assert_eq!(
            parse(Harness::Claude, &claude[..])
                .unwrap()
                .1
                .unwrap()
                .total,
            12
        );
        let pi=br#"{"type":"message_end","message":{"role":"assistant","content":[{"type":"text","text":"ok"}],"usage":{"input":6,"output":2,"cacheRead":1,"cacheWrite":2}}}
{"type":"agent_end"}"#;
        assert_eq!(parse(Harness::Pi, &pi[..]).unwrap().1.unwrap().total, 11);
        assert!(parse(Harness::Codex, &b"{}"[..]).is_err());
        assert_eq!(
            usage(Harness::Codex, &Value::Null, None).map(|u| u.total),
            None
        );
    }
}
