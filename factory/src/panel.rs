//! Bounded page responses for the live panel. Static exports retain the whole history.
use crate::{
    control::{self, Action},
    history,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path, sync::Mutex};

pub struct Cache(Mutex<rusqlite::Connection>);
#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub struct Query {
    view: String,
    project: String,
    scope: String,
    id: String,
    step: String,
    q: String,
    filter: String,
    page: usize,
    size: usize,
    files: usize,
    steps: usize,
    usage: usize,
}

fn project(v: &Value) -> &str {
    v["project"].as_str().unwrap_or("")
}
fn recipe_id(v: &Value) -> String {
    format!(
        "{}:{}:{}",
        v["source"].as_str().unwrap_or_default(),
        v["name"].as_str().unwrap_or_default(),
        v["hash"].as_str().unwrap_or_default()
    )
}
pub fn brief(v: &Value) -> Value {
    json!({"id":v["id"],"pruned":v["pruned"]==true,"title":v["title"],"state":v["state"],"project":v["project"],"steps":v["steps"],"passed":v["passed"],"created":v["created"],"elapsed":v["elapsed"],"questions":v["questions"],"streams":v["streams"]})
}
fn page<T>(items: &[T], number: usize, size: usize, render: impl Fn(&T) -> Value) -> Value {
    let total = items.len();
    let n = number.clamp(1, total.div_ceil(size).max(1));
    let start = (n - 1) * size;
    let rows: Vec<_> = items[start..].iter().take(size).map(render).collect();
    json!({"rows":rows,"page":n,"size":size,"total":total})
}
fn search(words: &[&str], v: impl FnOnce() -> Value) -> bool {
    if words.is_empty() {
        return true;
    }
    let text = v().to_string().to_lowercase();
    words.iter().all(|w| text.contains(w))
}
fn label(r: &Value) -> &str {
    r["project"].as_str().unwrap_or("Default")
}
fn usage(runs: &[&Value], n: usize, size: usize) -> Value {
    let mut attempts = vec![];
    let (mut tokens, mut measured, mut estimated, mut priced, mut cached) = (0u128, 0, 0, 0, 0u128);
    let (mut cost, mut api) = (0., 0.);
    for r in runs {
        for a in r["attempts"].as_array().into_iter().flatten() {
            attempts.push((r, a));
            if let Some(v) = a["usage"]["total"].as_u64() {
                tokens += u128::from(v);
                measured += 1;
            }
            if let Some(v) = a["usage"]["cached"].as_u64() {
                cached += u128::from(v);
            }
            if let Some(v) = a["session"]["reported_usd"].as_f64() {
                cost += v;
                priced += 1;
            }
            if let Some(v) = a["session"]["api_estimate"]["usd"].as_f64() {
                api += v;
                estimated += 1;
            }
        }
    }
    let mut data = page(
        &attempts,
        n,
        size,
        |(r, a)| json!({"run":brief(r),"attempt":a}),
    );
    data["stats"] = json!({"runs":runs.len(),"waiting":runs.iter().filter(|r|r["state"]=="waiting").count(),
        "measured":measured,"tokens":(measured>0).then_some(tokens as f64),"cached":cached as f64,
        "estimated":estimated,"api":(estimated>0).then_some(api),"priced":priced,"cost":(priced>0).then_some(cost)});
    data
}

impl Cache {
    pub fn new(home: &Path) -> Result<Self> {
        Ok(Self(Mutex::new(crate::db::open(home)?)))
    }
    pub fn query(&self, home: &Path, mut q: Query) -> Result<Value> {
        let size = match q.size {
            0 => 25,
            10 | 25 | 50 | 100 => q.size,
            _ => anyhow::bail!("Invalid page size"),
        };
        let mut cache = self
            .0
            .lock()
            .map_err(|_| anyhow::anyhow!("History unavailable"))?;
        let db = &cache.transaction()?;
        let names = crate::db::projects(db)?;
        let recipes = if q.view == "recipes" || (q.view == "runs" && !q.id.is_empty()) {
            history::recipes(home, &names)?
        } else {
            json!([])
        };
        let count = history::count(db, &q.project, "", "")?;
        let waiting = history::count(db, &q.project, "waiting", "")?;
        let recent = history::rows(db, &q.project, "", "", 0, 5)?;
        let mut out = json!({"names":names,"at":crate::now(),"count":count,"recent":recent.iter().map(brief).collect::<Vec<_>>(),"waiting":waiting});
        if q.id.is_empty() && matches!(q.view.as_str(), "runs" | "inbox") {
            let state = if q.view == "inbox" {
                "waiting"
            } else {
                q.filter.as_str()
            };
            let total = history::count(db, &q.project, state, &q.q)?;
            let page = q.page.clamp(1, total.div_ceil(size).max(1));
            let rows = history::rows(db, &q.project, state, &q.q, (page - 1) * size, size as i64)?;
            out["list"] = json!({"rows":rows.iter().map(brief).collect::<Vec<_>>(),"page":page,"size":size,"total":total});
            return Ok(out);
        }
        if q.id.is_empty() && q.view == "usage" {
            out["list"] = history::usage(db, &q.project, q.page, size, count, waiting)?;
            return Ok(out);
        }
        let mut rows = if q.view == "streams" {
            history::stream_rows(
                db,
                if q.id.is_empty() {
                    &q.project
                } else {
                    &q.scope
                },
                &q.id,
            )?
        } else if !q.id.is_empty() && q.view == "runs" {
            vec![history::get(db, &q.scope, &q.id)?]
        } else if !q.id.is_empty() && q.view == "recipes" {
            // Links use a short revision. Never guess if two revisions share it.
            let (_, revision) = q.id.rsplit_once(':').context("Missing recipe revision")?;
            ensure!(
                matches!(revision.len(), 12 | 64)
                    && revision.bytes().all(|c| c.is_ascii_hexdigit()),
                "Invalid recipe revision"
            );
            let mut candidates = recipes
                .as_array()
                .context("recipes")?
                .iter()
                .filter(|r| project(r) == q.scope && recipe_id(r).starts_with(&q.id));
            let recipe = candidates.next().context("Recipe unavailable")?;
            ensure!(candidates.next().is_none(), "Ambiguous recipe revision");
            let hash = recipe["hash"].as_str().context("Missing recipe revision")?;
            q.id = recipe_id(recipe);
            history::matching(db, &q.scope, hash)?
        } else {
            vec![]
        };
        if !q.id.is_empty() && q.view == "streams" {
            history::with_attempts(db, &q.scope, &mut rows)?;
        }
        let runs: Vec<_> = rows.iter().collect();
        let all = |r: &&Value| q.project == "*" || project(r) == q.project;
        let recipes: Vec<_> = recipes
            .as_array()
            .context("recipes")?
            .iter()
            .filter(all)
            .collect();
        let lower = q.q.to_lowercase();
        let words = lower.split_whitespace().collect::<Vec<_>>();
        if q.id.is_empty() {
            out["list"] = match q.view.as_str() {
                "recipes" => {
                    let rows: Vec<_> = recipes
                        .iter()
                        .filter(|r| {
                            (q.filter == "history"
                                || ((q.filter.is_empty() || r["source"] == q.filter)
                                    && r["current"] != false))
                                && search(&words, || {
                                    json!([
                                        r["name"],
                                        r["title"],
                                        r["description"],
                                        r["tags"],
                                        r["steps"],
                                        label(r)
                                    ])
                                })
                        })
                        .collect();
                    page(&rows, q.page, size, |r| (**r).clone())
                }
                "streams" => {
                    let mut streams: BTreeMap<(&str, &str), Vec<&Value>> = BTreeMap::new();
                    for r in runs {
                        for name in r["streams"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(Value::as_str)
                        {
                            streams.entry((project(r), name)).or_default().push(r);
                        }
                    }
                    let mut rows: Vec<_> = streams
                        .into_iter()
                        .filter(|((_, name), rs)| {
                            search(&words, || {
                                json!([
                                    name,
                                    label(rs[0]),
                                    rs.iter().map(|r| &r["title"]).collect::<Vec<_>>()
                                ])
                            })
                        })
                        .collect();
                    rows.sort_by_key(|(_, rs)| std::cmp::Reverse(rs[0]["created"].as_u64()));
                    page(
                        &rows,
                        q.page,
                        size,
                        |((p, name), rs)| json!({"name":name,"project":p,"count":rs.len(),"waiting":rs.iter().filter(|r|r["state"]=="waiting").count(),"state":rs[0]["state"]}),
                    )
                }

                _ => anyhow::bail!("Unknown view"),
            };
            return Ok(out);
        }
        ensure!(q.project == "*" || q.project == q.scope, "Wrong project");
        let dir = control::project(home, (!q.scope.is_empty()).then_some(q.scope.as_str()))?;
        let scoped: Vec<_> = runs.into_iter().filter(|r| project(r) == q.scope).collect();
        let recipes: Vec<_> = recipes
            .into_iter()
            .filter(|r| project(r) == q.scope)
            .collect();
        let mut detail = Value::Null;
        let plan = match q.view.as_str() {
            "runs" => {
                let row = scoped
                    .iter()
                    .find(|r| r["id"] == q.id)
                    .context("Run unavailable")?;
                out["row"] = brief(row);
                out["related"] = json!(
                    recipes
                        .iter()
                        .filter(|t| t["hash"].is_string()
                            && (t["hash"] == row["resolvedHash"] || t["hash"] == row["recipeHash"]))
                        .collect::<Vec<_>>()
                );
                detail = control::detail(&dir, &crate::db::run(db, &q.scope, &q.id)?)?;
                detail["plan"].take()
            }
            "recipes" => {
                let rec = recipes
                    .iter()
                    .find(|r| recipe_id(r) == q.id)
                    .context("Recipe unavailable")?;
                out["row"] = json!(rec);
                out["related"] = json!(
                    recipes
                        .iter()
                        .filter(|t| t["source"] == "store" && t["name"] == rec["name"])
                        .collect::<Vec<_>>()
                );
                let matching: Vec<_> = scoped
                    .iter()
                    .filter(|r| rec["hash"] == r["recipeHash"] || rec["hash"] == r["resolvedHash"])
                    .collect();
                out["list"] = page(&matching, q.page, size, |r| brief(r));
                if let Some(id) = rec["origin"].as_str() {
                    out["origin"] = json!(scoped.iter().find(|r| r["id"] == id).map(|r| brief(r)));
                    json!(crate::db::run(db, &q.scope, id)?.plan)
                } else if let Some(commit) = rec["commit"].as_str() {
                    let reference = rec["reference"].as_str().context("Recipe reference")?;
                    json!(
                        crate::library::resolve(&dir, Path::new(reference), None, None, commit)?.0
                    )
                } else {
                    Action::Plan {
                        reference: rec["reference"]
                            .as_str()
                            .context("Recipe reference")?
                            .to_owned(),
                    }
                    .execute(&dir)?
                }
            }
            "streams" => {
                let rows: Vec<_> = scoped
                    .into_iter()
                    .filter(|r| {
                        r["streams"]
                            .as_array()
                            .is_some_and(|a| a.iter().any(|v| v == &q.id))
                    })
                    .collect();
                out["list"] = page(&rows, q.page, size, |r| brief(r));
                out["usage"] = usage(&rows, q.usage, size);
                return Ok(out);
            }
            _ => anyhow::bail!("Unknown detail view"),
        };
        let defs = plan["steps"].as_array().context("Missing steps")?;
        let results = detail.get_mut("steps").map(Value::take).unwrap_or_default();
        let steps: Vec<_> = defs
            .iter()
            .enumerate()
            .filter(|(_, d)| q.step.is_empty() || d["id"] == q.step)
            .collect();
        ensure!(!steps.is_empty(), "Unknown step");
        let mut files = vec![];
        for (i, d) in &steps {
            if let Some(evidence) = results[*i]["evidence"].as_object() {
                for (file, f) in evidence {
                    if !q.step.is_empty() || file.starts_with("artifacts/") {
                        files.push(
                            json!({"step":d["id"],"name":file,"bytes":f["bytes"],"discarded":results[*i]["discarded_bytes"][file],"hash":f["hash"]}),
                        );
                    }
                }
            }
        }
        out["files"] = page(&files, q.files, size, Clone::clone);
        out["steps"] = page(&steps, q.steps, size, |(i, d)| {
            let mut result = results[*i].clone();
            if let Some(r) = result.as_object_mut() {
                r.remove("evidence");
                r.remove("files");
            }
            json!({"definition":d,"result":result})
        });
        out["question"] = json!(
            results
                .as_array()
                .and_then(|rs| rs.iter().find(|s| s["state"] == "waiting"))
                .map(|s| json!({"id":s["id"],"question":s["question"]}))
        );
        out["run"] = detail;
        Ok(out)
    }
}
