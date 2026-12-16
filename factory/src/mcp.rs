//! A tool is callable only if this process advertises it. Never accept a second
//! project, an arbitrary CLI command, or an untyped list of flags.
use crate::{client::request, control::Action as Op, library::Find, model::*, store::*};
use anyhow::{Context, Result, ensure};
use clap::{ArgAction, CommandFactory, Parser};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};
fn tools(key: Option<&str>, allowed: &[String], all: bool) -> Result<Value> {
    let mut items = vec![];
    let mut add = |name: &str, description: &str, params: &[&str]| {
        let mut props = json!({});
        for p in params {
            props[p] = json!({"type":"string"});
        }
        items.push(json!({"name":name,"description":description,"annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":props,"required":params,"additionalProperties":false}}));
    };
    let scoped = key.is_some();
    add(
        "run_status",
        "Read run state, step timeouts, worker usage, questions and output names.",
        if scoped { &[] } else { &["id"] },
    );
    add(
        "read_output",
        "Read up to 8192 bytes of verified output.",
        if scoped {
            &["step", "file"]
        } else {
            &["id", "step", "file"]
        },
    );
    add(
        "read_logs",
        "Read stdout or stderr. Pass the returned byte cursor to follow until done.",
        if scoped {
            &["step", "file"]
        } else {
            &["id", "step", "file"]
        },
    );
    if !scoped {
        add(
            "list_runs",
            "List 50 runs per page, newest first. Page numbers start at 1.",
            &[],
        );
        add(
            "list_recipes",
            "List saved, repository and registered recipes.",
            &[],
        );
        add(
            "storage",
            "Measure allocated space for a run, its project and the store. Omit id for the largest runs.",
            &[],
        );
        add(
            "list_streams",
            "Summarize related runs and deliveries.",
            &[],
        );
    }
    for tool in &mut items {
        let name = tool["name"].as_str().unwrap().to_owned();
        let props = &mut tool["inputSchema"]["properties"];
        match name.as_str() {
            "storage" => {
                props["page"] = json!({"type":"integer","minimum":1,"maximum":u32::MAX});
                props["id"] = json!({"type":"string"});
            }
            "list_runs" => {
                props["page"] = json!({"type":"integer","minimum":1,"maximum":u32::MAX});
                props["query"] = json!({"type":"string"});
            }
            "list_recipes" => {
                props["query"] = json!({"type":"string"});
                props["registered"] = json!({"type":"boolean"});
            }
            "read_logs" => {
                props["cursor"] = json!({"type":"integer","minimum":0});
                props["bytes"] = json!({"type":"integer","minimum":1,"maximum":65536});
            }
            _ => {}
        }
    }
    let reads = items.len();
    if !scoped {
        let cli = crate::Cli::command();
        for &name in OPERATIONS {
            let cmd = cli.find_subcommand(name).context("unknown operation")?;
            let mut props = json!({});
            let mut required = vec![];
            for a in cmd.get_arguments().filter(|a| !a.is_global_set()) {
                let k = a.get_id().as_str();
                if k == "detach" {
                    continue;
                }
                let mut schema = match a.get_action() {
                    ArgAction::SetTrue => json!({"type":"boolean"}),
                    ArgAction::Append => json!({"type":"array","items":{"type":"string"}}),
                    _ if matches!(
                        k,
                        "agents"
                            | "page"
                            | "limit"
                            | "count"
                            | "log_bytes"
                            | "timeout"
                            | "resource_timeout"
                            | "expect_exit"
                            | "every"
                            | "wait"
                            | "seconds"
                    ) =>
                    {
                        json!({"type":"integer","minimum":0})
                    }
                    _ => json!({"type":"string"}),
                };
                if matches!(
                    k,
                    "log_bytes" | "timeout" | "resource_timeout" | "every" | "count" | "wait"
                ) {
                    schema["minimum"] = json!(1);
                }
                let values: Vec<_> = a
                    .get_possible_values()
                    .into_iter()
                    .map(|v| v.get_name().to_string())
                    .collect();
                if !values.is_empty() && schema["type"] == "string" {
                    schema["enum"] = json!(values);
                }
                if let Some(help) = a.get_help() {
                    schema["description"] = json!(help.to_string());
                }
                if a.is_required_set() || (name == "answer" && k == "decision") {
                    required.push(k);
                }
                props[k] = schema;
            }
            if name == "dispatch" {
                props["event"] = json!({"type":"object","description":"Event data matching the registered recipe schema."});
            }
            if name == "capture" {
                props["data"] = json!({"type":"string"});
                required.push("data");
            }
            let mut doc = cmd.get_about().map(ToString::to_string).unwrap_or_default();
            if cmd.get_arguments().any(|a| a.get_id() == "detach") {
                doc.push_str(". Returns a run ID without waiting for completion.");
            }
            items.push(json!({"name":name.replace('-',"_"),"description":doc,"annotations":{"readOnlyHint":false},"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}}));
        }
    }
    for name in allowed {
        ensure!(
            name == "read" || items.iter().any(|t| t["name"] == *name),
            "unavailable MCP tool: {name}"
        );
    }
    let read = allowed.is_empty() || allowed.iter().any(|s| s == "read");
    let items = items
        .into_iter()
        .enumerate()
        .filter_map(|(i, t)| {
            (all || (read && i < reads) || allowed.iter().any(|s| t["name"] == *s)).then_some(t)
        })
        .collect::<Vec<_>>();
    Ok(json!({"tools":items}))
}

// This is intentionally an allowlist, independent of the CLI's command count.
// Adding a new administrative command does not make it remotely callable.
const OPERATIONS: &[&str] = &[
    "plan",
    "validate",
    "schema",
    "save",
    "run",
    "agent",
    "apply",
    "capture",
    "matrix",
    "repeat",
    "register",
    "pause",
    "resume",
    "dispatch",
    "tick",
    "budget",
    "stream",
    "usage",
    "events",
    "context",
    "answer",
    "stop",
    "queue",
    "resume-queued",
    "reconcile",
    "recover",
    "capabilities",
    "route",
    "compare",
    "pin",
    "bundle",
    "export",
    "delivery",
    "pack",
    "import",
];
fn invoke(home: &Path, name: &str, args: &Value) -> Result<Value> {
    let name = name.replace('_', "-");
    ensure!(OPERATIONS.contains(&name.as_str()), "unknown operation");
    let cli = crate::Cli::command();
    let cmd = cli.find_subcommand(&name).context("command")?;
    let mut argv = vec!["flowfield".to_string(), name.clone()];
    for a in cmd.get_arguments().filter(|a| !a.is_global_set()) {
        let key = a.get_id().as_str();
        if key == "detach" && args["dry_run"] != true {
            argv.push("--detach".into());
        }
        let Some(value) = args.get(key) else { continue };
        if a.is_last_set() {
            argv.push("--".into());
        }
        let values = value
            .as_array()
            .map_or(std::slice::from_ref(value), Vec::as_slice);
        for item in values {
            let val = item
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| item.to_string());
            if let Some(flag) = a.get_long() {
                if let Some(set) = item.as_bool() {
                    if set {
                        argv.push(format!("--{flag}"))
                    }
                } else {
                    argv.push(format!("--{flag}={val}"));
                }
            } else {
                ensure!(
                    a.is_last_set() || !val.starts_with('-'),
                    "unexpected option for {key}"
                );
                argv.push(val);
            }
        }
    }
    let action = crate::Cli::try_parse_from(argv)?
        .action
        .context("missing tool operation")?;
    if let crate::Action::Capture { name, check_json } = action {
        let text = args["data"].as_str().context("missing data")?;
        ensure!(!text.is_empty(), "empty capture");
        if check_json {
            serde_json::from_str::<Value>(text)?;
        }
        return Ok(crate::launch(
            home,
            crate::engine::capture(home, name, text.as_bytes())?,
            true,
        )?
        .0);
    }
    Ok(crate::act(home, action)?.0)
}
fn call(home: &Path, key: Option<&str>, list: &Value, p: &Value) -> Result<String> {
    let tool = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == p["name"])
        .context("unknown tool")?;
    let args = &p["arguments"];
    let schema = &tool["inputSchema"];
    ensure!(
        args.is_null() || args.is_object(),
        "expected named arguments"
    );
    for arg in schema["required"].as_array().unwrap() {
        let k = arg.as_str().unwrap();
        ensure!(args.get(k).is_some(), "missing {k}");
    }
    for (k, v) in args.as_object().into_iter().flatten() {
        let prop = &schema["properties"][k];
        let valid = match prop["type"].as_str() {
            Some("boolean") => v.is_boolean(),
            Some("array") => v
                .as_array()
                .is_some_and(|vs| vs.iter().all(Value::is_string)),
            Some("integer") => v.as_u64().is_some_and(|n| {
                n >= prop["minimum"].as_u64().unwrap_or(0)
                    && n <= prop["maximum"].as_u64().unwrap_or(u64::MAX)
            }),
            Some("object") => v.is_object(),
            Some("string") => v.is_string(),
            _ => false,
        };
        ensure!(valid, "invalid argument: {k}");
    }
    let page = args["page"].as_u64().map(|n| n as u32);
    let query = args["query"].as_str().map(str::to_string);
    let id = || {
        key.or_else(|| args["id"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let v = match p["name"].as_str() {
        Some("dispatch") => Op::Dispatch {
            name: args["name"].as_str().context("registration")?.into(),
            key: args["key"].as_str().context("request key")?.into(),
            event: args.get("event").cloned(),
        },
        Some("storage") => {
            return Ok(crate::act(
                home,
                crate::Action::Storage {
                    id: args["id"].as_str().map(str::to_string),
                    page: page.unwrap_or(1),
                },
            )?
            .0
            .to_string());
        }
        Some("list_runs") => Op::List { page, query },
        Some("list_recipes")
            if crate::checkout::source(home).is_some() && args["registered"] != true =>
        {
            let find = Find {
                query,
                repo: crate::checkout::source(home),
                history: false,
                registered: false,
                examples: false,
                at: "HEAD".into(),
            };
            return Ok(serde_json::to_string(&crate::library::find(home, &find)?)?);
        }
        Some("list_recipes") => Op::Recipes {
            find: Find {
                query,
                repo: None,
                history: false,
                registered: args["registered"] == true,
                examples: false,
                at: "HEAD".into(),
            },
        },
        Some("list_streams") => Op::Streams,
        Some("run_status") => Op::Show { id: id() },
        Some("read_output") => Op::Output {
            id: id(),
            step: args["step"].as_str().unwrap().into(),
            file: args["file"].as_str().unwrap().into(),
        },
        Some("read_logs") => Op::LogTail {
            id: id(),
            step: args["step"].as_str().unwrap().into(),
            file: args["file"].as_str().unwrap().into(),
            cursor: args["cursor"].as_u64(),
            bytes: args["bytes"].as_u64().unwrap_or(8192),
        },
        Some(name) => return Ok(crate::shared_status(invoke(home, name, args)?).to_string()),
        None => anyhow::bail!("unknown tool"),
    };
    let v = request(home, v)?;
    if let Some(s) = v.as_str() {
        return Ok(s.into());
    }
    Ok(crate::shared_status(v).to_string())
}
fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})
}
fn respond(
    home: &Path,
    key: Option<&str>,
    list: &Value,
    q: Value,
    state: &mut u8,
) -> Option<Value> {
    let id = &q["id"];
    let method = q["method"].as_str().unwrap_or("");
    if q["jsonrpc"] != "2.0" || method.is_empty() {
        return Some(error(id, -32600, "Invalid request"));
    }
    if q.get("id").is_none() {
        if method == "notifications/initialized" && *state == 1 {
            *state = 2;
        }
        return None;
    }
    let result = match method {
        "initialize" if *state == 0 => {
            *state = 1;
            let requested = q["params"]["protocolVersion"].as_str().unwrap_or("");
            let v = match requested {
                "2025-03-26" | "2025-06-18" => requested,
                _ => "2025-11-25",
            };
            json!({"protocolVersion":v,"capabilities":{"tools":{}},"serverInfo":{"name":"flowfield","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if *state != 2 => return Some(error(id, -32600, "Initialize first")),
        "tools/list" => list.clone(),
        "tools/call" => {
            let answer = call(home, key, list, &q["params"]);
            let bad = answer.is_err();
            json!({"content":[{"type":"text","text":answer.unwrap_or_else(|e|e.to_string())}],"isError":bad})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn serve(
    home: &Path,
    key: Option<&str>,
    allowed: &[String],
    all: bool,
    as_json: bool,
) -> Result<()> {
    let list = tools(key, allowed, all)?;
    if all {
        if as_json {
            println!("{list}")
        } else {
            for t in list["tools"].as_array().unwrap() {
                println!(
                    "{:20} {}",
                    t["name"].as_str().unwrap(),
                    t["description"].as_str().unwrap()
                );
            }
        }
        return Ok(());
    }
    if let Some(key) = key {
        name(key)?;
        load(home, key)?;
    }
    let mut state = 0;
    let mut stdin = io::stdin().lock();
    loop {
        let mut line = String::new();
        if std::io::Read::take(&mut stdin, 65537).read_line(&mut line)? == 0 {
            break;
        }
        ensure!(line.len() <= 65536, "oversized message");
        let r = match serde_json::from_str(&line) {
            Ok(q) => respond(home, key, &list, q, &mut state),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(v) = r {
            println!("{v}");
            io::stdout().flush()?;
        }
    }
    Ok(())
}
