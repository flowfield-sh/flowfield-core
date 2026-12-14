//! Live history and portable exports. Only summary fields cross the boundary into the dashboard.
use crate::{agent, model::*, report, session, store::*, stream};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub fn summarize(r: &Run, at: u64) -> Result<Value> {
    let attempts:Vec<_>=agent::attempts(r).map(|(s,o)|{
            let facts=session::fields(s.agent.as_ref().unwrap(),o);
            json!({"worker":s.id,"state":o.state,"elapsed":o.elapsed_ms,"usage":o.usage,"session":facts})
        }).collect();
    let mut files = 0;
    let mut answer_only = false;
    let mut reused = 0;
    let mut failed = vec![];
    let mut questions = vec![];
    let mut passed = 0;
    let mut checks = 0;
    for s in &r.plan.steps {
        let Some(o) = r.results.get(&s.id) else {
            continue;
        };
        if o.state == State::Passed {
            passed += 1;
            if s.agent.is_some() && !o.reused && s.outputs.is_empty() && s.removals.is_empty() {
                answer_only = true;
            }
            files += o
                .files
                .keys()
                .filter(|k| k.starts_with("artifacts/"))
                .count();
        }
        if !s.command.is_empty() && !o.reused && matches!(o.state, State::Passed | State::Failed) {
            checks += 1
        }
        if o.reused {
            reused += 1
        }
        if matches!(o.state, State::Failed | State::Interrupted) {
            failed.push(&s.id)
        }
        if o.state == State::Waiting
            && let Some(q) = &s.question
        {
            questions.push(q)
        }
    }
    Ok(
        json!({"id":r.id,"parent":r.parent,"reviewMs":stream::review_ms(r,at),
            "approvalMs":stream::approval_ms(r),"decision":stream::decision(r).map(|d|d.verdict.label()),
            "recipeHash":r.recipe_hash,"resolvedHash":crate::library::hash_plan(&r.plan)?,
            "title":r.plan.title,"created":r.created_ms,"elapsed":r.ended_ms.unwrap_or(at).saturating_sub(r.created_ms),
            "answerOnly":answer_only && checks==0 && !r.plan.steps.iter().any(|s|s.question.is_some()),"state":r.state,"steps":r.plan.steps.len(),"passed":passed,"files":files,"reused":reused,"commands":checks,
            "activeWorkers":r.plan.steps.iter().any(|s|s.agent.is_some() && r.results.get(&s.id).is_some_and(|o|o.state==State::Running)),"failed":failed,"questions":questions,"attempts":attempts}),
    )
}
fn collect(root: &Path, project: Option<&str>, rows: &mut Vec<Value>, at: u64) -> Result<()> {
    let prefix = project
        .map(|n| format!("projects/{n}/"))
        .unwrap_or_default();
    let mut streams: HashMap<String, Vec<String>> = HashMap::new();
    if root.join("streams").try_exists()? {
        for k in stream::names(root)? {
            let ids: Vec<String> = read(&root.join("streams").join(format!("{k}.json")))?;
            for id in ids {
                streams.entry(id).or_default().push(k.clone())
            }
        }
    }
    let deliveries = stream::deliveries(root)?;
    for entry in fs::read_dir(root.join("runs"))? {
        let entry = entry?;
        if !entry.file_type()?.is_dir() {
            continue;
        }
        let path = entry.path().join("run.json");
        let meta = match fs::symlink_metadata(&path) {
            Ok(m) => m,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e.into()),
        };
        ensure!(meta.is_file(), "Invalid run record");
        let key = entry.file_name();
        let id = key.to_str().context("run ID")?;
        let r = load(root, id)?;
        let mut row = summarize(&r, at)?;
        row["streams"] = json!(streams.remove(id).unwrap_or_default());
        row["project"] = json!(project);
        row["deliveries"] = json!(deliveries.get(id));
        let dir = crate::engine::directory(root, &r);
        row["report"] = json!(
            (!r.state.active() && dir.join("report.html").try_exists()?)
                .then(|| format!("{prefix}runs/{id}/report.html"))
        );
        rows.push(row);
    }
    Ok(())
}
pub fn recipes(
    home: &Path,
    project: Option<&str>,
    repo: Option<&Path>,
    items: &mut Vec<Value>,
) -> Result<()> {
    let search = crate::library::Find {
        query: None,
        history: true,
        registered: false,
        examples: project.is_none(),
        repo: repo.map(Path::to_path_buf),
        at: "HEAD".into(),
    };
    for mut row in crate::library::find(home, &search)? {
        row["project"] = json!(project);
        items.push(row);
    }
    Ok(())
}
pub fn data(
    home: &Path,
    projects: bool,
    refresh: bool,
    repo: Option<&Path>,
    scope: Option<&str>,
) -> Result<Value> {
    let mut names = vec![];
    let mut library = vec![];
    recipes(home, None, repo, &mut library)?;
    let at = now();
    let mut rows = vec![];
    if refresh {
        report::board(home, true)?;
    }
    collect(home, None, &mut rows, at)?;
    let projects_dir = home.join("projects");
    if projects && projects_dir.try_exists()? {
        ensure!(
            projects_dir.symlink_metadata()?.is_dir(),
            "invalid projects directory"
        );
        for e in fs::read_dir(projects_dir)? {
            let e = e?;
            if !e.file_type()?.is_dir() {
                continue;
            }
            let p = e.path();
            if !p.join("runs").try_exists()? {
                continue;
            }
            ensure!(
                p.join("runs").symlink_metadata()?.is_dir(),
                "invalid project runs directory"
            );
            let k = e.file_name();
            let k = k.to_str().context("project name")?;
            name(k)?;
            names.push(k.to_string());
            if refresh {
                report::board(&p, true)?;
            }
            recipes(&p, Some(k), None, &mut library)?;
            collect(&p, Some(k), &mut rows, at)?;
        }
    }
    rows.sort_by(|a, b| {
        b["created"]
            .as_u64()
            .cmp(&a["created"].as_u64())
            .then(a["id"].as_str().cmp(&b["id"].as_str()))
    });
    names.sort();
    Ok(
        json!({"names":names,"at":at,"runs":rows,"projects":projects,"recipes":library,"repository":repo.is_some(),"scope":scope}),
    )
}
pub fn build(
    home: &Path,
    projects: bool,
    refresh: bool,
    repo: Option<&Path>,
    scope: Option<&str>,
) -> Result<PathBuf> {
    let data = data(home, projects, refresh, repo, scope)?;
    let at = now();
    let mut html = report::start("Work history", &format!("Snapshot · {}", report::date(at)));
    // One fixed program. The only variable input is HTML-escaped text inside a template.
    html = html.replacen(
        "default-src 'none';",
        "default-src 'none';script-src 'sha256-v0illXAOopaQLmhkWwjAMGWyCwNvJ5nhFUCarTYb2PQ=';",
        1,
    );
    html.push_str(include_str!("dashboard.html"));
    html.push_str("<template id='history-data'>");
    html.push_str(&report::escape(&data.to_string()));
    html.push_str("</template><script>");
    html.push_str(include_str!("dashboard.js"));
    html.push_str("</script></main></html>");
    let dest = home.join("dashboard.html");
    atomic(&dest, html.as_bytes())?;
    Ok(dest)
}
