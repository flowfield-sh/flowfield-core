//! A workstream is an ordered, deduplicated set of run references, never a second owner.
use crate::{model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{fs, path::Path};

pub fn names(home: &Path) -> Result<Vec<String>> {
    let mut names = vec![];
    for f in fs::read_dir(home.join("streams"))? {
        let path = f?.path();
        if path.extension().is_some_and(|s| s == "json") {
            let k = path
                .file_stem()
                .and_then(|k| k.to_str())
                .context("stream name")?;
            name(k)?;
            names.push(k.to_string());
        }
    }
    names.sort();
    Ok(names)
}
pub fn group(home: &Path, key: &str, add: &[String]) -> Result<Vec<Run>> {
    name(key)?;
    let _lock = lock(&home.join("locks").join(format!("stream.{key}")))?.context("stream busy")?;
    let path = home.join("streams").join(format!("{key}.json"));
    let mut ids: Vec<String> = if path.try_exists()? {
        ensure!(
            names(home)?.iter().any(|k| k == key),
            "stream name must match case"
        );
        read(&path)?
    } else {
        ensure!(!add.is_empty(), "new stream requires a run ID");
        vec![]
    };
    for id in add {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    let mut items: Vec<_> = ids.iter().map(|id| load(home, id)).collect::<Result<_>>()?;
    if !add.is_empty() {
        save(&path, &ids)?;
    }
    items.sort_by_key(|r| std::cmp::Reverse(r.created_ms));
    Ok(items)
}
pub fn usage(items: &[Run]) -> Value {
    let metrics: Vec<_> = items.iter().map(crate::agent::totals).collect();
    let sum = |k: &str| metrics.iter().filter_map(|u| u[k].as_u64()).sum::<u64>();
    let measured = sum("measured");
    let priced = sum("priced");
    json!({"attempts":sum("attempts"), "measured":measured, "priced":priced,
        "tokens":(measured>0).then(||sum("tokens")),
        "reported_usd":(priced>0).then(||metrics.iter().filter_map(|u|u["reported_usd"].as_f64()).sum::<f64>())})
}
pub fn show(home: &Path, key: &str, add: &[String]) -> Result<Value> {
    let items = group(home, key, add)?;
    let rows:Vec<_>=items.iter().map(|r|json!({"id":r.id,"title":r.plan.title,"state":r.state,"created_ms":r.created_ms,"parent":r.parent})).collect();
    Ok(json!({"name":key,"usage":usage(&items),"runs":rows}))
}

/// Export only finalized attempts. The identity stays stable across collections and imports.
pub fn ledger(home: &Path, key: &str) -> Result<Value> {
    let runs = group(home, key, &[])?;
    let mut events = vec![];
    for r in &runs {
        for (s, o) in crate::agent::attempts(r) {
            if o.state.active() {
                continue;
            }
            let u = o.usage.as_ref();
            let agent = s.agent.as_ref().context("unknown agent")?;
            events.push(json!({
                "id":format!("{}/{}",r.id,s.id), "state":o.state,
                "started_ms":o.started_ms, "elapsed_ms":o.elapsed_ms,
                "harness":agent.harness, "model":agent.model,
                "input_tokens":u.map(|v|v.input), "output_tokens":u.map(|v|v.output),
                "cached_input_tokens":u.and_then(|v|v.cached),
                "reported_usd":u.and_then(|v|v.reported_usd)
            }));
        }
    }
    events.sort_by_key(|e| e["started_ms"].as_u64());
    Ok(json!({"version":1,"kind":"flowfield.usage","stream":key,"events":events}))
}
