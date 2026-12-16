//! A library entry preserves a plan. It grants no authority to start work.
use crate::{model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

#[derive(clap::Args)]
pub struct Save {
    name: String,
    /// A recipe file, or a saved reference.
    #[arg(required_unless_present = "from", conflicts_with = "from")]
    recipe: Option<PathBuf>,
    /// Preserve the expanded plan from a completed run, without its inputs or results.
    #[arg(long)]
    from: Option<String>,
    #[arg(long, requires = "recipe")]
    settings: Option<PathBuf>,
    /// Copy a team recipe into the selected store.
    #[arg(long, requires = "recipe")]
    repo: Option<PathBuf>,
    #[arg(long, requires = "repo")]
    at: Option<String>,
    /// Current revision required when replacing an existing name.
    #[arg(long)]
    replace: Option<String>,
}
#[derive(clap::Args, Serialize, Deserialize, Clone)]
pub struct Find {
    /// Search names, titles, descriptions, tags and step IDs.
    pub query: Option<String>,
    /// Include older versions of stored recipes.
    #[arg(long)]
    pub history: bool,
    /// Show only registered recipes and their schedules.
    #[arg(long)]
    #[serde(default)]
    pub registered: bool,
    /// Include the example recipes bundled with this installation.
    #[arg(long)]
    pub examples: bool,
    /// Include .flowfield/recipes/*.json from this Git root.
    #[arg(long)]
    pub repo: Option<PathBuf>,
    #[arg(long, default_value = "HEAD")]
    pub at: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    name: String,
    revisions: Vec<Revision>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Revision {
    hash: String,
    plan: Plan,
}
pub fn hash_plan(p: &Plan) -> Result<String> {
    crate::format::digest(p, None)
}
const EXAMPLES: &[(&str, &str)] = &[
    ("site", include_str!("../examples/site.json")),
    (
        "issue-review",
        include_str!("../examples/issue-review.json"),
    ),
];
fn example(key: &str) -> Result<Plan> {
    let raw = EXAMPLES
        .iter()
        .find(|(name, _)| *name == key)
        .context("unknown example. See flowfield recipes --examples")?
        .1;
    let plan: Plan = serde_json::from_str(raw)?;
    portable(&plan)?;
    Ok(plan)
}
fn portable(p: &Plan) -> Result<()> {
    p.check(true)?;
    ensure!(
        p.steps.iter().all(|s| s.saved.is_none() && !s.capture),
        "pins and captures refer to retained data. Use a fresh event or repeat the original run"
    );
    Ok(())
}
fn entry(home: &Path, key: &str) -> Result<Entry> {
    name(key)?;
    let e: Entry = crate::db::get(home, "recipes", key)?
        .with_context(|| format!("unknown recipe {key} in this store. Use flowfield recipes"))?;
    validate_entry(key, &e)?;
    Ok(e)
}
fn validate_entry(key: &str, e: &Entry) -> Result<()> {
    ensure!(
        e.name == key && !e.revisions.is_empty(),
        "invalid recipe or name case"
    );
    for v in &e.revisions {
        portable(&v.plan)?;
        ensure!(
            hash_plan(&v.plan)? == v.hash,
            "recipe {key} revision mismatch"
        );
    }
    Ok(())
}
fn describe(p: &Plan, key: &str, source: &str) -> Result<Value> {
    let revision = hash_plan(p)?;
    let steps: Vec<_> = p
        .steps
        .iter()
        .map(|s| {
            let kind = if s.event.is_some() {
                "event"
            } else if s.question.is_some() {
                "review"
            } else if s.saved.is_some() {
                "pin"
            } else if s.capture {
                "capture"
            } else if s.agent.is_some() {
                "worker"
            } else if s.image.is_some() {
                "container"
            } else {
                "host"
            };
            json!({"id":s.id,"kind":kind,"needs":s.needs,"image":s.image,
            "harness":s.agent.as_ref().map(|a|a.harness),"write":s.agent.as_ref().map(|a|a.write),
            "outputs":s.outputs.len(),"removals":s.removals.len()})
        })
        .collect();
    Ok(
        json!({"source":source,"name":key,"title":p.title,"description":p.description,"tags":p.tags,
        "valid":true,"version":p.version,"hash":revision,"steps":steps,"event":crate::intake::schema(p),
        "agents":p.steps.iter().filter(|s|s.agent.is_some()).count(),
        "host":p.steps.iter().any(|s| !s.command.is_empty()&&s.image.is_none())}),
    )
}
fn stored(e: &Entry, i: usize) -> Result<Value> {
    let v = &e.revisions[i];
    let mut row = describe(&v.plan, &e.name, "store")?;
    row["current"] = json!(i + 1 == e.revisions.len());
    row["revision"] = json!(i + 1);
    row["reference"] = json!(format!("@{}:{}", e.name, v.hash));
    Ok(row)
}
pub fn preserve(home: &Path, a: Save) -> Result<Value> {
    name(&a.name)?;
    let plan = if let Some(from) = a.from {
        let run = load(home, &from)?;
        ensure!(
            !run.state.active() && run.state != State::Waiting,
            "finish the run before saving"
        );
        run.plan
    } else {
        resolve(
            home,
            a.recipe.as_deref().context("missing recipe")?,
            a.settings.as_deref(),
            a.repo.as_deref(),
            a.at.as_deref().unwrap_or("HEAD"),
        )?
        .0
    };
    portable(&plan)?;
    let hash = hash_plan(&plan)?;
    let _lock = lock(
        &home
            .join("locks")
            .join(format!("recipe.{}", a.name.to_ascii_lowercase())),
    )?
    .context("recipe busy")?;
    let mut e = if let Some(e) = crate::db::get::<Entry>(home, "recipes", &a.name)? {
        validate_entry(&a.name, &e)?;
        let current = &e.revisions.last().context("empty library entry")?.hash;
        if a.replace.is_none() && current == &hash {
            return stored(&e, e.revisions.len() - 1);
        }
        ensure!(
            Some(current) == a.replace.as_ref(),
            "recipe already saved or changed. Review it before using --replace {current}"
        );
        if current == &hash {
            return stored(&e, e.revisions.len() - 1);
        }
        e
    } else {
        ensure!(a.replace.is_none(), "cannot replace a missing recipe");
        Entry {
            name: a.name,
            revisions: vec![],
        }
    };
    e.revisions.push(Revision { hash, plan });
    crate::db::set(home, "recipes", &e.name, &e)?;
    stored(&e, e.revisions.len() - 1)
}

// Resolve a branch only once. The recipe and its source must use the same commit.
fn commit(repo: &Path, at: &str) -> Result<String> {
    ensure!(
        at != "working",
        "repository recipes need a commit. Use a file path to try local edits"
    );
    ensure!(
        git(repo, &["rev-parse", "--show-prefix"])?
            .trim_ascii()
            .is_empty(),
        "choose a Git root"
    );
    Ok(String::from_utf8(git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{at}^{{commit}}"),
        ],
    )?)?
    .trim()
    .into())
}
fn tree_entries(repo: &Path, sha: &str) -> Result<Vec<(String, String)>> {
    let records = git(repo, &["ls-tree", "-z", sha, "--", ".flowfield/recipes/"])?;
    let mut entries = vec![];
    for line in records.split(|b| *b == 0).filter(|b| !b.is_empty()) {
        let text = String::from_utf8_lossy(line);
        let (meta, path) = text.split_once('\t').context("invalid tree")?;
        if let Some(k) = path
            .strip_prefix(".flowfield/recipes/")
            .and_then(|s| s.strip_suffix(".json"))
        {
            if name(k).is_err()
                || !(meta.starts_with("100644 blob ") || meta.starts_with("100755 blob "))
            {
                entries.push((k.to_owned(), String::new()));
                continue;
            }
            entries.push((
                k.to_string(),
                meta.split_whitespace().last().context("blob id")?.into(),
            ));
        }
    }
    Ok(entries)
}
fn blob(repo: &Path, oid: &str) -> Result<Plan> {
    ensure!(
        !oid.is_empty(),
        "expected a regular recipe with a valid name"
    );
    let size = String::from_utf8(git(repo, &["cat-file", "-s", oid])?)?
        .trim()
        .parse::<u64>()?;
    ensure!(size <= 1_048_576, "repository recipe exceeds 1 MiB");
    decode(&git(repo, &["cat-file", "blob", oid])?)
}
pub fn decode(bytes: &[u8]) -> Result<Plan> {
    let doc: Value = serde_json::from_slice(bytes)?;
    crate::format::check_version(&doc)?;
    let plan: Plan = serde_json::from_value(doc)?;
    portable(&plan)?;
    Ok(plan)
}
pub fn resolve(
    home: &Path,
    path: &Path,
    settings: Option<&Path>,
    repo: Option<&Path>,
    at: &str,
) -> Result<(Plan, String)> {
    let Some(reference) = path.to_str().and_then(|s| s.strip_prefix('@')) else {
        return Ok((crate::recipe::load(path, settings)?, at.into()));
    };
    ensure!(
        settings.is_none(),
        "named recipes already include settings. Use a file to change them"
    );
    if let Some(key) = reference.strip_prefix("example/") {
        return Ok((example(key)?, at.into()));
    }
    if let Some(key) = reference.strip_prefix("repo/") {
        name(key)?;
        let local = crate::checkout::source(home);
        let repo = repo
            .or(local.as_deref())
            .context("@repo/ needs --repo PATH or a local store")?;
        let sha = commit(repo, at)?;
        let (_, oid) = tree_entries(repo, &sha)?
            .into_iter()
            .find(|(k, _)| k == key)
            .context("recipe missing at the selected commit")?;
        return Ok((blob(repo, &oid)?, sha));
    }
    let (key, hash) = reference
        .split_once(':')
        .map_or((reference, None), |(k, h)| (k, Some(h)));
    let e = entry(home, key)?;
    let v = e
        .revisions
        .into_iter()
        .rev()
        .find(|v| hash.is_none_or(|h| v.hash == h))
        .context("unknown revision, use recipes --history")?;
    Ok((v.plan, at.into()))
}
fn keys(home: &Path) -> Result<Vec<String>> {
    crate::db::keys(home, "recipes")
}
pub fn check(home: &Path) -> Result<()> {
    for key in keys(home)? {
        entry(home, &key)?;
    }
    Ok(())
}
pub fn find(home: &Path, f: &Find) -> Result<Vec<Value>> {
    let mut out = vec![];
    for key in keys(home)? {
        let e = match entry(home, &key) {
            Ok(v) => v,
            Err(e) => {
                out.push(
                    json!({"source":"store","name":key,"error":format!("{e:#}"),"valid":false}),
                );
                continue;
            }
        };
        for i in (0..e.revisions.len()).rev() {
            out.push(stored(&e, i)?);
            if !f.history {
                break;
            }
        }
    }
    if let Some(repo) = &f.repo {
        let sha = if f.at == "HEAD"
            && git(repo, &["rev-parse", "--verify", "HEAD"]).is_err()
            && git(repo, &["rev-parse", "--is-inside-work-tree"]).is_ok()
        {
            None
        } else {
            Some(commit(repo, &f.at)?)
        };
        if let Some(sha) = sha {
            for (key, oid) in tree_entries(repo, &sha)? {
                let mut row = match blob(repo, &oid) {
                    Ok(plan) => describe(&plan, &key, "repository")?,
                    Err(e) => {
                        json!({"source":"repository","name":key,"error":format!("{e:#}"),"valid":false})
                    }
                };
                row["reference"] = json!(format!("@repo/{key}"));
                row["commit"] = json!(sha);
                out.push(row);
            }
        }
    }
    for workflow in crate::catalog::list(home)?
        .as_array()
        .context("workflow list")?
    {
        let r = load(
            home,
            workflow["origin"].as_str().context("workflow origin")?,
        )?;
        let mut row = describe(
            &r.plan,
            workflow["name"].as_str().context("workflow name")?,
            "registered",
        )?;
        for key in ["origin", "paused", "last", "definition", "remaining"] {
            row[key] = workflow[key].clone();
        }
        row["snapshot"] = json!(r.snapshot);
        row["every"] = workflow["interval_s"].clone();
        row["next_ms"] = workflow["next_ms"].clone();
        out.push(row);
    }
    if f.examples {
        for (key, _) in EXAMPLES {
            let mut row = describe(&example(key)?, key, "example")?;
            row["reference"] = json!(format!("@example/{key}"));
            out.push(row);
        }
    }
    if f.registered {
        out.retain(|v| v["source"] == "registered");
    }
    if let Some(query) = &f.query {
        let words = query.to_lowercase();
        out.retain(|v| {
            let fields = json!([
                v["name"],
                v["title"],
                v["tags"],
                v["description"],
                v["source"],
                v["steps"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| &s["id"])
                    .collect::<Vec<_>>()
            ])
            .to_string()
            .to_lowercase();
            words.split_whitespace().all(|w| fields.contains(w))
        });
    }
    Ok(out)
}
