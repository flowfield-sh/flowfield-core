//! Recipe version 1 is the public wire format, independent of the CLI and SQLite versions.
use crate::{library, model::*, recipe};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};
pub const VERSION: u32 = 1;

#[derive(Clone, Copy, clap::ValueEnum)]
pub enum Document {
    Recipe,
    Settings,
}
impl Document {
    pub fn schema(self) -> Result<Value> {
        Ok(serde_json::from_str(match self {
            Self::Recipe => include_str!("../schemas/recipe-v1.json"),
            Self::Settings => include_str!("../schemas/settings-v1.json"),
        })?)
    }
}

pub fn check_version(doc: &Value) -> Result<()> {
    let v = doc["version"]
        .as_u64()
        .context("expected integer recipe version 1")?;
    ensure!(
        v == u64::from(VERSION),
        "unsupported recipe version {v}. This build reads version {VERSION}"
    );
    Ok(())
}

// Freeze the v1 key order independently of Rust field order. Dictionaries like
// inputs, event fields and hashes are sorted. Arrays retain author order.
const PLAN: &str = "version title description tags parallel steps";
const STEP: &str = "id needs inputs command image outputs removals diagnostics workspace_from protect_snapshot timeout log_bytes resource resource_timeout agent question expect expect_exit unless saved capture event requires";
fn encode(value: &Value, fields: &str, out: &mut Vec<u8>) -> Result<()> {
    if !value.is_object() || fields.is_empty() {
        serde_json::to_writer(out, value)?;
        return Ok(());
    }
    let map = value.as_object().unwrap();
    out.push(b'{');
    let mut count = 0;
    for key in fields.split_whitespace() {
        if let Some(v) = map.get(key) {
            if count > 0 {
                out.push(b',');
            }
            count += 1;
            serde_json::to_writer(&mut *out, key)?;
            out.push(b':');
            if key == "steps" {
                out.push(b'[');
                for (i, s) in v.as_array().context("steps")?.iter().enumerate() {
                    if i > 0 {
                        out.push(b',')
                    }
                    encode(s, STEP, out)?;
                }
                out.push(b']');
            } else {
                let child = match key {
                    "agent" => "harness prompt model effort write guidance references",
                    "requires" => "os arch gpu",
                    "saved" => "run step hashes",
                    "unless" => "step stdout",
                    _ => "",
                };
                encode(v, child, out)?;
            }
        }
    }
    ensure!(count == map.len(), "unrecognized v1 identity field");
    out.push(b'}');
    Ok(())
}
pub fn digest(plan: &Plan, snapshot: Option<&str>) -> Result<String> {
    ensure!(
        plan.version == VERSION,
        "unsupported recipe identity version"
    );
    let mut buf = Vec::new();
    if snapshot.is_some() {
        buf.push(b'[')
    }
    encode(&serde_json::to_value(plan)?, PLAN, &mut buf)?;
    if let Some(source) = snapshot {
        buf.push(b',');
        serde_json::to_writer(&mut buf, source)?;
        buf.push(b']');
    }
    Ok(blake3::hash(&buf).to_hex().to_string())
}

#[derive(clap::Args)]
pub struct Validate {
    #[arg(conflicts_with = "repo")]
    file: Option<PathBuf>,
    /// Working tree to inspect. Defaults to the enclosing Git repository.
    #[arg(long)]
    repo: Option<PathBuf>,
    #[arg(long, requires = "file")]
    settings: Option<PathBuf>,
}

fn inspect(p: &Path, settings: Option<&Path>, team: bool) -> Result<Value> {
    ensure!(p.symlink_metadata()?.is_file(), "expected a regular file");
    let plan = if team {
        name(
            p.file_stem()
                .and_then(|s| s.to_str())
                .context("invalid recipe name")?,
        )?;
        ensure!(
            p.metadata()?.len() <= 1_048_576,
            "repository recipe exceeds 1 MiB"
        );
        library::decode(&fs::read(p)?)?
    } else {
        recipe::load(p, settings)?
    };
    Ok(json!({"file":p,"valid":true,"version":plan.version,"hash":library::hash_plan(&plan)?}))
}
pub fn validate(args: &Validate) -> Result<(Value, bool)> {
    let mut paths = Vec::new();
    if let Some(file) = &args.file {
        paths.push(file.clone())
    } else {
        let root = crate::checkout::root(args.repo.as_deref().unwrap_or(Path::new(".")))?
            .context("choose a Git checkout with --repo or pass a file")?;
        let base = root.join(".flowfield");
        let dir = base.join("recipes");
        if crate::checkout::directory(&base, false)? && crate::checkout::directory(&dir, false)? {
            for entry in fs::read_dir(dir)? {
                let p = entry?.path();
                if p.extension().is_some_and(|e| e == "json") {
                    paths.push(p)
                }
            }
        }
    }
    paths.sort();
    let rows: Vec<Value> = paths
        .iter()
        .map(|p| {
            inspect(p, args.settings.as_deref(), args.file.is_none())
                .unwrap_or_else(|e| json!({"file":p,"valid":false,"error":format!("{e:#}")}))
        })
        .collect();
    let valid = rows.iter().all(|r| r["valid"] == true);
    Ok((
        json!({"valid":valid,"recipes":rows,"supported_version":VERSION}),
        valid,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_identity_matches_original_recipe_and_registration_encoding() {
        let p:Plan=serde_json::from_value(json!({
            "version":1, "title":"Prepare notes", "steps":[
                {"id":"source","event":{"number":"integer","branch":"string"}},
                {"id":"edit","needs":["source"],"agent":{"harness":"codex","prompt":"Write notes","effort":"medium","guidance":["guide.md"],"references":["notes.md"]},"requires":{"arch":"aarch64","os":"macos"}},
                {"id":"check","command":["true"],"needs":["edit"],"unless":{"step":"edit","stdout":"ok"},"inputs":{"edit":["stdout"]}},
                {"id":"saved","saved":{"run":"00000000000000000000000000000000","step":"export","hashes":{}}}
            ]
        })).unwrap();
        let hash = |bytes: Vec<u8>| blake3::hash(&bytes).to_hex().to_string();
        assert_eq!(
            digest(&p, None).unwrap(),
            hash(serde_json::to_vec(&p).unwrap())
        );
        assert_eq!(
            digest(&p, Some("commit")).unwrap(),
            hash(serde_json::to_vec(&(&p, "commit")).unwrap())
        );
    }
}
