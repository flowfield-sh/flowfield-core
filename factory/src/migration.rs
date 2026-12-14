//! One-time migrations. Only pre-database stores import run records from files.
use crate::{db, model::*, store};
use anyhow::{Context, Result, ensure};
use rusqlite::{Connection, params};
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
};

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(vec![]);
    }
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "invalid legacy directory {}",
        dir.display()
    );
    Ok(fs::read_dir(dir)?
        .map(|e| e.map(|e| e.path()))
        .collect::<std::io::Result<_>>()?)
}
fn regular(path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "invalid legacy record {}",
        path.display()
    );
    Ok(())
}
fn key(path: &Path) -> Result<&str> {
    let k = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("invalid record name")?;
    name(k)?;
    Ok(k)
}

pub fn upgrade(tx: &Connection, root: &Path, version: u32) -> Result<()> {
    if version == 2 {
        tx.execute_batch(include_str!("v3.sql"))?;
        for project in db::strings(tx, "SELECT project FROM projects", [])? {
            let home = if project.is_empty() {
                root.to_owned()
            } else {
                name(&project)?;
                root.join("projects").join(&project)
            };
            check_resources(tx, &home, &project)?;
        }
        return Ok(());
    }
    // v1 was a disposable cache. Import from its actual source, including runs the
    // dashboard never saw. All DDL rolls back if any record fails to import.
    if version == 1 {
        let columns = db::strings(
            tx,
            "SELECT name FROM pragma_table_info('runs') ORDER BY cid",
            [],
        )?;
        ensure!(
            columns
                == [
                    "project", "id", "stamp", "created", "state", "search", "summary"
                ],
            "unrecognized legacy database"
        );
        tx.execute_batch(
            "CREATE TEMP TABLE indexed_runs AS SELECT project,id FROM runs;
                          DROP TABLE attempts; DROP TABLE runs;",
        )?;
    } else {
        ensure!(
            version == 0
                && !tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')",
                    [],
                    |r| r.get::<_, bool>(0)
                )?,
            "unknown history database"
        );
    }
    tx.execute_batch(include_str!("schema.sql"))?;
    tx.execute_batch(include_str!("v3.sql"))?;
    import(tx, root, "")?;
    for dir in entries(&root.join("projects"))? {
        if !dir.join("runs").try_exists()? {
            continue;
        }
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "invalid project directory"
        );
        let project = dir
            .file_name()
            .and_then(|s| s.to_str())
            .context("project name")?;
        name(project)?;
        ensure!(
            !dir.join(".store-version").try_exists()?,
            "project {project} is a separate controller"
        );
        import(tx, &dir, project).with_context(|| format!("migrate project {project}"))?;
    }
    if version == 1 {
        let lost: bool = tx.query_row(
            "SELECT EXISTS(SELECT project,id FROM indexed_runs EXCEPT SELECT project,id FROM runs)",
            [],
            |r| r.get(0),
        )?;
        ensure!(
            !lost,
            "legacy run records missing. Restore the complete store before migration"
        );
        tx.execute_batch("DROP TABLE indexed_runs;")?;
    }
    crate::history::save_rates(tx)?;
    Ok(())
}
fn check_resources(tx: &Connection, home: &Path, project: &str) -> Result<()> {
    for id in db::strings(
        tx,
        "SELECT id FROM runs WHERE project=? AND state IN ('queued','running')",
        [project],
    )? {
        name(&id)?;
        let owner = home.join("runs").join(&id).join("owner");
        if owner.try_exists()? {
            regular(&owner)?;
            ensure!(
                store::lock(&owner)?.is_some(),
                "wait for supervisor {id} before migration"
            );
        }
    }
    for path in entries(&home.join("locks"))? {
        ensure!(
            path.extension().is_none_or(|ext| ext != "claim"),
            "resolve outstanding resource reservations with the previous Flowfield before migration"
        );
    }
    Ok(())
}
fn import(tx: &Connection, home: &Path, p: &str) -> Result<()> {
    tx.execute("INSERT INTO projects VALUES (?)", [p])?;
    check_resources(tx, home, p)?;
    let config = home.join("project.json");
    if config.try_exists()? {
        regular(&config)?;
        db::put(tx, p, "project", "", &store::read::<Value>(&config)?)?;
    }
    for dir in entries(&home.join("runs"))? {
        if dir.file_name().is_some_and(|s| s == ".DS_Store") {
            continue;
        }
        ensure!(
            dir.symlink_metadata()?.is_dir(),
            "invalid legacy run directory"
        );
        let id = dir.file_name().and_then(|s| s.to_str()).context("run ID")?;
        let path = dir.join("run.json");
        regular(&path).with_context(|| format!("incomplete run {id}"))?;
        let r: Run = store::read(&path)?;
        store::validate(id, &r)?;
        if r.state.active() {
            let owner = dir.join("owner");
            if owner.try_exists()? {
                regular(&owner)?;
                ensure!(
                    store::lock(&owner)?.is_some(),
                    "wait for supervisor {id} before migration"
                );
            }
        }
        ensure!(
            r.results
                .keys()
                .all(|k| r.plan.steps.iter().any(|s| s.id == *k)),
            "unknown result in {id}"
        );
        db::insert(tx, p, &r)?;
        let path = dir.join("reconciled.json");
        if path.try_exists()? {
            regular(&path)?;
            db::put(tx, p, "reconciled", id, &store::read::<Value>(&path)?)?;
        }
    }
    for kind in [
        "catalog",
        "budgets",
        "routes",
        "recipes",
        "deliveries",
        "streams",
        "requests",
    ] {
        for path in entries(&home.join(kind))? {
            if path.file_name().is_some_and(|s| s == ".DS_Store") {
                continue;
            }
            regular(&path)?;
            let k = key(&path)?;
            if kind == "requests" {
                ensure!(
                    k.len() == 64 && k.bytes().all(|b| b.is_ascii_hexdigit()),
                    "invalid dispatch receipt"
                );
                tx.execute(
                    "INSERT INTO requests VALUES(?,?,?)",
                    params![p, k, store::read::<String>(&path)?],
                )?;
                continue;
            }
            ensure!(
                path.extension().is_some_and(|s| s == "json"),
                "unexpected legacy file in {kind}"
            );
            if kind == "streams" {
                for id in store::read::<Vec<String>>(&path)? {
                    tx.execute("INSERT INTO streams VALUES(?,?,?)", [p, k, &id])?;
                }
            } else {
                db::put(tx, p, kind, k, &store::read::<Value>(&path)?)?;
            }
        }
    }
    for id in db::strings(tx, "SELECT DISTINCT id FROM streams WHERE project=?", [p])? {
        crate::history::project(tx, p, &db::run(tx, p, &id)?)?;
    }
    Ok(())
}
