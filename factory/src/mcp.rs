//! Read-only MCP for an explicitly selected project or a single run.
use crate::{client::request, control::Action as Op, library::Find, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};
fn tools(key: Option<&str>) -> Value {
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
    if !scoped {
        add(
            "list_runs",
            "List 50 runs per page, newest first. Page numbers start at 1.",
            &[],
        );
        add("list_recipes", "List saved recipes and registrations.", &[]);
        add(
            "list_streams",
            "Summarize related runs and deliveries.",
            &[],
        );
    }
    if let Some(tool) = items.iter_mut().find(|item| item["name"] == "list_runs") {
        tool["inputSchema"]["properties"]["page"] =
            json!({"type":"integer","minimum":1,"maximum":u32::MAX});
    }
    json!({"tools":items})
}
fn call(home: &Path, key: Option<&str>, p: &Value) -> Result<String> {
    let list = tools(key);
    let tool = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == p["name"])
        .context("unknown tool")?;
    let args = &p["arguments"];
    let page = if p["name"] == "list_runs" && args.get("page").is_some() {
        Some(
            args["page"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| *n > 0)
                .context("invalid page")?,
        )
    } else {
        None
    };
    let required = tool["inputSchema"]["required"].as_array().unwrap();
    ensure!(
        (args.is_null() && required.is_empty())
            || args.as_object().is_some_and(|a| a.len()
                == required.len() + usize::from(page.is_some())
                && required
                    .iter()
                    .all(|k| args[k.as_str().unwrap()].is_string())),
        "invalid arguments"
    );
    let id = || {
        key.or_else(|| args["id"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let op = match p["name"].as_str() {
        Some("list_runs") => Op::List { page },
        Some("list_recipes") => Op::Recipes {
            find: Find {
                query: None,
                repo: None,
                history: false,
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
        _ => anyhow::bail!("unknown tool"),
    };
    let v = request(home, op)?;
    if let Some(s) = v.as_str() {
        return Ok(s.into());
    }
    Ok(crate::shared_status(v).to_string())
}
fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})
}
fn respond(home: &Path, key: Option<&str>, q: Value, state: &mut u8) -> Option<Value> {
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
        "tools/list" => tools(key),
        "tools/call" => {
            let answer = call(home, key, &q["params"]);
            let bad = answer.is_err();
            json!({"content":[{"type":"text","text":answer.unwrap_or_else(|e|e.to_string())}],"isError":bad})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn serve(home: &Path, key: Option<&str>) -> Result<()> {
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
            Ok(q) => respond(home, key, q, &mut state),
            Err(_) => Some(error(&Value::Null, -32700, "Parse error")),
        };
        if let Some(v) = r {
            println!("{v}");
            io::stdout().flush()?;
        }
    }
    Ok(())
}
