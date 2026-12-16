//! Resolve shared settings once, before validation. Replays use the expanded plan.
use crate::{model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Settings {
    version: u32,
    #[serde(default)]
    steps: BTreeMap<String, serde_json::Map<String, Value>>,
    #[serde(default)]
    environments: BTreeMap<String, Environment>,
    #[serde(default)]
    guidance: Vec<PathBuf>,
    #[serde(default)]
    references: Vec<PathBuf>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Environment {
    image: String,
    timeout: Option<u64>,
    log_bytes: Option<u64>,
    resource: Option<String>,
    resource_timeout: Option<u64>,
    requires: Option<crate::runner::Requirements>,
}

pub fn load(path: &Path, settings: Option<&Path>) -> Result<Plan> {
    let mut doc: Value = read(path)?;
    crate::format::check_version(&doc)?;
    let shared: Settings = match settings {
        Some(path) => {
            let cfg: Settings = read(path)?;
            ensure!(
                cfg.version == crate::format::VERSION,
                "unsupported settings version {}. This build reads version 1",
                cfg.version
            );
            cfg
        }
        None => Settings::default(),
    };
    for (key, env) in &shared.environments {
        name(key)?;
        ensure!(
            !env.image.is_empty()
                && !env.image.starts_with('-')
                && !env.image.contains(char::is_whitespace),
            "invalid image in environment {key}"
        );
        ensure!(env.log_bytes != Some(0), "log_bytes must be positive");
        if let Some(t) = env.timeout {
            ensure!(
                t > 0,
                "environment timeout must be a positive number of seconds"
            );
        }
        if let Some(n) = env.resource_timeout {
            ensure!(
                env.resource.is_some() && n > 0,
                "resource_timeout needs a resource and positive seconds"
            );
        }
        if let Some(r) = &env.resource {
            name(r)?
        }
    }
    let steps = doc
        .get_mut("steps")
        .and_then(Value::as_array_mut)
        .context("expected recipe steps")?;
    for step in steps {
        let obj = step.as_object_mut().context("expected a step object")?;
        if let Some(k) = obj.remove("uses") {
            let key = k.as_str().context("expected a step name")?;
            name(key)?;
            let template = shared
                .steps
                .get(key)
                .with_context(|| format!("unknown step {key}. Check --settings"))?;
            ensure!(
                obj.keys().all(|s| matches!(
                    s.as_str(),
                    "id" | "needs" | "inputs" | "workspace_from" | "protect_snapshot" | "unless"
                )),
                "only step identity, dependencies and input selection can accompany uses"
            );
            for (field, value) in template {
                ensure!(
                    !matches!(
                        field.as_str(),
                        "uses"
                            | "id"
                            | "needs"
                            | "inputs"
                            | "workspace_from"
                            | "protect_snapshot"
                            | "unless"
                    ),
                    "invalid field {field} in step template {key}"
                );
                obj.insert(field.clone(), value.clone());
            }
        }
        if let Some(k) = obj.remove("environment") {
            let key = k.as_str().context("expected environment name")?;
            let env = shared
                .environments
                .get(key)
                .with_context(|| format!("unknown environment {key}. Check --settings"))?;
            ensure!(
                obj.contains_key("command") && !obj.contains_key("image"),
                "environment needs a command without a separate image"
            );
            obj.insert("image".into(), json!(env.image));
            if let Some(requirements) = &env.requires {
                ensure!(
                    !obj.contains_key("requires"),
                    "environment already defines runner requirements"
                );
                obj.insert("requires".into(), json!(requirements));
            }
            if let Some(t) = env.timeout {
                obj.entry("timeout").or_insert(json!(t));
            }
            if let Some(n) = env.resource_timeout {
                obj.entry("resource_timeout").or_insert(json!(n));
            }
            if let Some(n) = env.log_bytes {
                obj.entry("log_bytes").or_insert(json!(n));
            }
            if let Some(r) = &env.resource {
                ensure!(
                    !obj.contains_key("resource"),
                    "environment already defines a resource"
                );
                obj.insert("resource".into(), json!(r));
            }
        }
    }
    let mut plan: Plan = serde_json::from_value(doc)?;
    for worker in plan.steps.iter_mut().filter_map(|s| s.agent.as_mut()) {
        worker
            .guidance
            .splice(0..0, shared.guidance.iter().cloned());
        worker
            .references
            .splice(0..0, shared.references.iter().cloned());
    }
    plan.check(true)?;
    Ok(plan)
}
