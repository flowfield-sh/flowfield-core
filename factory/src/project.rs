//! Optional controller settings. Projects have separate row and lock namespaces.
use crate::{maintenance, model::*, store::*};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    owner: Option<String>,
    keep_days: Option<u64>,
    policy: Option<PathBuf>,
    #[serde(default)]
    containers_only: bool,
    parallel: Option<u32>,
    log_bytes: Option<u64>,
}

fn config(home: &Path) -> Result<Project> {
    Ok(crate::db::get(home, "project", "")?.unwrap_or_default())
}

pub fn configure(
    home: &Path,
    owner: Option<String>,
    days: Option<u64>,
    policy: Option<PathBuf>,
    containers_only: Option<bool>,
    parallel: Option<u32>,
    log_bytes: Option<u64>,
) -> Result<Value> {
    let _guard = lock(&home.join("locks/project.config"))?.context("project busy")?;
    let mut cfg = config(home)?;
    if let Some(n) = parallel {
        cfg.parallel = (n > 0).then_some(n);
    }
    if let Some(n) = log_bytes {
        ensure!(n > 0, "log_bytes must be positive");
        cfg.log_bytes = Some(n);
    }
    let update = parallel.is_some()
        || log_bytes.is_some()
        || owner.is_some()
        || days.is_some()
        || policy.is_some()
        || containers_only.is_some();
    if let Some(flag) = containers_only {
        cfg.containers_only = flag;
    }
    if let Some(o) = owner {
        name(&o)?;
        cfg.owner = Some(o);
    }
    if let Some(n) = days {
        ensure!((1..=36500).contains(&n), "keep days must be 1 to 36500");
        cfg.keep_days = Some(n);
    }
    if let Some(p) = policy {
        ensure!(
            p.symlink_metadata()?.is_file(),
            "choose a regular policy file"
        );
        cfg.policy = Some(p.canonicalize()?);
    }
    if update {
        crate::db::set(home, "project", "", &cfg)?;
    }
    Ok(
        json!({"parallel":cfg.parallel,"log_bytes":cfg.log_bytes,"owner":cfg.owner,"containers_only":cfg.containers_only,"keep_days":cfg.keep_days,"policy":cfg.policy,"policy_hash":fingerprint(home)?}),
    )
}

pub fn log_bytes(home: &Path) -> Result<u64> {
    let n = config(home)?.log_bytes.unwrap_or(4 * 1024 * 1024);
    ensure!(n > 0, "log_bytes must be positive");
    Ok(n)
}
pub fn parallel(home: &Path) -> Result<Option<u32>> {
    let limit = config(home)?.parallel;
    ensure!(limit != Some(0), "invalid project parallel limit");
    Ok(limit)
}
pub fn execution(home: &Path, plan: &Plan) -> Result<()> {
    if config(home)?.containers_only {
        ensure!(
            plan.steps
                .iter()
                .all(|s| s.agent.is_none() && (s.command.is_empty() || s.image.is_some())),
            "project requires Docker commands only. Host commands and native workers are disabled"
        );
    }
    Ok(())
}

pub fn fingerprint(home: &Path) -> Result<Option<String>> {
    config(home)?
        .policy
        .map(|p| {
            ensure!(
                p.symlink_metadata()?.is_file(),
                "project policy must be a regular file"
            );
            Ok(hash(&p)?.hash)
        })
        .transpose()
}

pub fn current(home: &Path, r: &Run) -> Result<()> {
    ensure!(
        fingerprint(home)? == r.policy,
        "project policy changed. Review the new policy and start a fresh run"
    );
    Ok(())
}

pub fn retention(home: &Path, apply: bool, prune: bool, plan_hash: Option<&str>) -> Result<Value> {
    let days = config(home)?
        .keep_days
        .context("set project --keep-days first")?;
    if prune {
        return crate::storage::prune(home, days, apply, plan_hash);
    }
    let cutoff = now().saturating_sub(days * 86_400_000);
    let expired=crate::db::strings(&crate::db::open(home)?,
        "SELECT id FROM runs WHERE project=? AND ended<=? AND state NOT IN ('queued','running','waiting','interrupted') AND NOT EXISTS(SELECT 1 FROM records WHERE project=runs.project AND kind='pruned' AND key=runs.id)
         ORDER BY created DESC,id", rusqlite::params![crate::db::scope(home)?.1,cutoff])?;
    if apply {
        for id in &expired {
            maintenance::clean(home, id)?;
        }
    }
    Ok(json!({"keep_days":days,"expired":expired,"cleaned_scratch":apply}))
}

#[derive(Serialize, Deserialize)]
struct Budget {
    limit: u32,
    attempts: BTreeMap<String, String>,
}
pub fn budget(
    home: &Path,
    key: &str,
    limit: Option<u32>,
    claim: Option<(&str, &str)>,
) -> Result<Value> {
    name(key)?;
    crate::db::write(home, |tx, p| budget_in(tx, p, key, limit, claim))
}
fn budget_in(
    tx: &rusqlite::Connection,
    p: &str,
    key: &str,
    limit: Option<u32>,
    claim: Option<(&str, &str)>,
) -> Result<Value> {
    let mut b = if let Some(b) = crate::db::record::<Budget>(tx, p, "budgets", key)? {
        ensure!(
            limit.is_none_or(|n| n == b.limit),
            "budget limit is fixed. Use a new name"
        );
        ensure!(
            (1..=10000).contains(&b.limit) && b.attempts.len() <= b.limit as usize,
            "invalid attempt budget"
        );
        b
    } else {
        let n = limit.context("unknown budget. Create it with budget NAME --limit N")?;
        ensure!((1..=10000).contains(&n), "budget limit must be 1 to 10000");
        Budget {
            limit: n,
            attempts: BTreeMap::new(),
        }
    };
    let mut fresh = false;
    if let Some((id, kind)) = claim {
        name(id)?;
        name(kind)?;
        if let Some(prior) = b.attempts.get(id) {
            ensure!(prior == kind, "attempt key already used by another kind");
        } else {
            ensure!(
                b.attempts.len() < b.limit as usize,
                "attempt budget {key} exhausted"
            );
            b.attempts.insert(id.into(), kind.into());
            fresh = true;
        }
    }
    if fresh || limit.is_some() {
        crate::db::put(tx, p, "budgets", key, &b)?;
    }
    Ok(
        json!({"budget":key,"limit":b.limit,"attempts":b.attempts,"remaining":b.limit as usize-b.attempts.len(),"reserved":fresh}),
    )
}

pub fn reserve(tx: &rusqlite::Connection, p: &str, key: &str, id: &str) -> Result<()> {
    ensure!(
        budget_in(tx, p, key, None, Some((id, "run")))?["reserved"] == true,
        "attempt already reserved"
    );
    Ok(())
}

pub fn verify_budget(home: &Path, r: &Run) -> Result<()> {
    if let Some(key) = &r.budget {
        name(key)?;
        let b: Budget = crate::db::get(home, "budgets", key)?.context("missing budget")?;
        ensure!(
            (1..=10000).contains(&b.limit)
                && b.attempts.len() <= b.limit as usize
                && b.attempts.get(&r.id).is_some_and(|k| k == "run"),
            "missing or invalid attempt reservation"
        );
    }
    Ok(())
}
