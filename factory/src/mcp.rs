//! Read-only stdio projection for one explicitly selected run.
use crate::{engine, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::{self, BufRead, Write},
    path::Path,
};
fn tools() -> Value {
    json!({"tools":[
     {"name":"run_status","description":"Read the selected Flowfield run, statuses and output names.","annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{},"additionalProperties":false}},
     {"name":"read_output","description":"Read a verified output from the selected run, up to 8192 bytes.","annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false},"inputSchema":{"type":"object","properties":{"step":{"type":"string"},"file":{"type":"string"}},"required":["step","file"],"additionalProperties":false}}
    ]})
}
fn call(home: &Path, key: &str, p: &Value) -> Result<String> {
    let r = load(home, key)?;
    let args = &p["arguments"];
    match p["name"].as_str() {
        Some("run_status") => {
            ensure!(
                args.is_null() || args.as_object().is_some_and(|m| m.is_empty()),
                "unexpected arguments"
            );
            Ok(crate::shared_status(crate::summary(home, &r)).to_string())
        }
        Some("read_output") => {
            ensure!(
                args.as_object().is_some_and(|m| m.len() == 2),
                "step and file required"
            );
            let step = args["step"].as_str().context("step")?;
            let file = args["file"].as_str().context("file")?;
            let path = artifact_path(&engine::directory(home, &r), &r, step, file)?;
            log_text(&path, 8192)
        }
        _ => anyhow::bail!("unknown tool"),
    }
}
fn error(id: &Value, code: i32, msg: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":msg}})
}
fn respond(home: &Path, key: &str, q: Value, state: &mut u8) -> Option<Value> {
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
            json!({"protocolVersion":v,"capabilities":{"tools":{}},"serverInfo":{"name":"flowfield-factory","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        _ if *state != 2 => return Some(error(id, -32600, "Initialize first")),
        "tools/list" => tools(),
        "tools/call" => {
            let answer = call(home, key, &q["params"]);
            let bad = answer.is_err();
            json!({"content":[{"type":"text","text":answer.unwrap_or_else(|e|e.to_string())}],"isError":bad})
        }
        _ => return Some(error(id, -32601, "Method not found")),
    };
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}
pub fn serve(home: &Path, key: &str) -> Result<()> {
    name(key)?;
    load(home, key)?;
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
