//! Live history and portable exports. Only summary fields cross the boundary into the dashboard.
use crate::{agent, model::*, report, session, store::*, stream};
use anyhow::Result;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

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
        json!({"id":r.id,"pruned":r.pruned_ms.is_some(),"parent":r.parent,"reviewMs":stream::review_ms(r,at),
            "approvalMs":stream::approval_ms(r),"decision":stream::decision(r).map(|d|d.verdict.label()),
            "recipeHash":r.recipe_hash,"resolvedHash":crate::library::hash_plan(&r.plan)?,
            "title":r.plan.title,"created":r.created_ms,"elapsed":r.ended_ms.unwrap_or(at).saturating_sub(r.created_ms),
            "answerOnly":answer_only && checks==0 && !r.plan.steps.iter().any(|s|s.question.is_some()),"state":r.state,"steps":r.plan.steps.len(),"passed":passed,"files":if r.pruned_ms.is_some(){0}else{files},"reused":reused,"commands":checks,
            "activeWorkers":r.plan.steps.iter().any(|s|s.agent.is_some() && r.results.get(&s.id).is_some_and(|o|o.state==State::Running)),"failed":failed,"questions":questions,"attempts":attempts}),
    )
}
fn collect(root: &Path, project: Option<&str>, rows: &mut Vec<Value>) -> Result<()> {
    let prefix = project
        .map(|n| format!("projects/{n}/"))
        .unwrap_or_default();
    let conn = crate::db::open(root)?;
    let tx = conn.unchecked_transaction()?;
    let p = crate::db::scope(root)?.1;
    let deliveries = stream::deliveries(root)?;
    let mut items = crate::history::rows(&tx, p, "", "", 0, -1)?;
    crate::history::with_attempts(&tx, p, &mut items)?;
    for mut row in items {
        let id = row["id"].as_str().unwrap().to_owned();
        row["project"] = json!(project);
        row["deliveries"] = json!(deliveries.get(&id));
        let dir = root.join("runs").join(&id);
        row["report"] = json!(
            (!matches!(row["state"].as_str(), Some("queued" | "running"))
                && dir.join("report.html").try_exists()?)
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
        repo: repo.map(Path::to_path_buf).or_else(|| {
            if project.is_none() {
                crate::checkout::source(home)
            } else {
                None
            }
        }),
        at: "HEAD".into(),
    };
    for mut row in crate::library::find(home, &search)? {
        row["project"] = json!(project);
        items.push(row);
    }
    Ok(())
}
fn data(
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
    report::indexes(home, refresh)?;
    collect(home, None, &mut rows)?;
    if projects && crate::db::scope(home)?.1.is_empty() {
        for project in crate::db::projects(&crate::db::open(home)?)? {
            let k = &project;
            name(k)?;
            let p = home.join("projects").join(k);
            names.push(k.to_string());
            report::indexes(&p, refresh)?;
            recipes(&p, Some(k), None, &mut library)?;
            collect(&p, Some(k), &mut rows)?;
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
        json!({"names":names,"at":at,"runs":rows,"projects":projects,"recipes":library,"repository":repo.is_some() || crate::checkout::source(home).is_some(),"scope":scope}),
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
        "default-src 'none';script-src 'sha256-n5sxLfate0EIPlg3Qd6ucyGI4XiIRGMckyZ06dfLunw=';",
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
