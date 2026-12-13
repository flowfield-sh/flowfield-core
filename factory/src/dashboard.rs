//! Offline history. Only summary fields cross the boundary into the dashboard.
use crate::{agent, model::*, report, session, store::*, stream};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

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
    for r in runs(root)? {
        name(&r.id)?;
        let attempts:Vec<_>=agent::attempts(&r).map(|(s,o)|{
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
            if !s.command.is_empty()
                && !o.reused
                && matches!(o.state, State::Passed | State::Failed)
            {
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
        let dir = crate::engine::directory(root, &r);
        let has_report = !r.state.active() && dir.join("report.html").try_exists()?;
        rows.push(json!({"project":project,"id":r.id,"parent":r.parent,"streams":streams.remove(&r.id).unwrap_or_default(),
            "title":r.plan.title,"created":r.created_ms,"elapsed":r.ended_ms.unwrap_or(at).saturating_sub(r.created_ms),
            "answerOnly":answer_only && checks==0 && !r.plan.steps.iter().any(|s|s.question.is_some()),"state":r.state,"steps":r.plan.steps.len(),"passed":passed,"files":files,"reused":reused,"commands":checks,
            "activeWorkers":r.plan.steps.iter().any(|s|s.agent.is_some() && r.results.get(&s.id).is_some_and(|o|o.state==State::Running)),"failed":failed,"questions":questions,"attempts":attempts,
            "report":has_report.then(||format!("{prefix}runs/{}/report.html",r.id))
        }));
    }
    Ok(())
}
pub fn build(home: &Path, projects: bool, refresh: bool) -> Result<PathBuf> {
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
            if refresh {
                report::board(&p, true)?;
            }
            collect(&p, Some(k), &mut rows, at)?;
        }
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["created"].as_u64()));
    let data = json!({"at":at,"runs":rows,"projects":projects});
    let mut html = report::start("Work history", &format!("Snapshot · {}", report::date(at)));
    // One fixed program. The only variable input is HTML-escaped text inside a template.
    html = html.replacen(
        "default-src 'none';",
        "default-src 'none';script-src 'sha256-AwvP2Vt/O3jGoq8SsA72AsaoulXNTqwN6JcGSPoLirg=';",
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
