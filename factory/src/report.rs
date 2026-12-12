use crate::{model::*, store::*};
use anyhow::Result;
use std::fmt::Write;
use std::path::Path;
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}
fn time(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        format!("{:.2} s", ms as f64 / 1000.)
    }
}
pub fn render(dir: &Path, r: &Run) -> Result<()> {
    let mut html = String::from(include_str!("report.html"));
    let duration = r
        .ended_ms
        .unwrap_or_else(now)
        .saturating_sub(r.created_ms)
        .max(1);
    let passed = r
        .results
        .values()
        .filter(|o| o.state == State::Passed)
        .count();
    write!(
        html,
        "<title>{}</title><main><header><b>Flowfield</b><span>Run {}</span></header><h1>{}</h1><p><strong class='{}'>{}</strong> &nbsp; {} of {} passed &nbsp; · &nbsp; {}</p><aside>Source <code>{}</code> &nbsp; Snapshot <code>{}</code> &nbsp; Owner {}</aside><h2>Execution</h2>",
        escape(&r.plan.title),
        &r.id[..10],
        escape(&r.plan.title),
        r.state,
        r.state,
        passed,
        r.plan.steps.len(),
        time(duration),
        escape(&r.source.chars().take(20).collect::<String>()),
        &r.snapshot[..12],
        escape(&r.actor)
    )?;
    let totals = crate::agent::totals(r);
    if totals["attempts"] != 0 {
        write!(
            html,
            "<p>Agent tokens {} · Metered {} of {} · Reported USD {}</p>",
            totals["tokens"]
                .as_u64()
                .map(|v| v.to_string())
                .unwrap_or_else(|| "unknown".into()),
            totals["measured"],
            totals["attempts"],
            totals["reported_usd"]
                .as_f64()
                .map(|v| format!("{v:.4}"))
                .unwrap_or_else(|| "unknown".into())
        )?
    }
    for step in &r.plan.steps {
        let Some(out) = r.results.get(&step.id) else {
            write!(html, "<p>{} · waiting</p>", escape(&step.id))?;
            continue;
        };
        let start = 100. * out.started_ms.saturating_sub(r.created_ms) as f64 / duration as f64;
        let width = 100. * out.elapsed_ms as f64 / duration as f64;
        write!(
            html,
            "<details {}><summary><b>{}</b><span class='{}'>{}</span><span class='track'><i style='margin-left:{:.2}%;width:{:.2}%'></i></span><time>{}</time></summary><section>",
            if matches!(out.state, State::Failed | State::Waiting) {
                "open"
            } else {
                ""
            },
            escape(&step.id),
            out.state,
            out.state,
            start.min(99.),
            width.min(100.),
            time(out.elapsed_ms)
        )?;
        write!(
            html,
            "<p>{} · Exit {}</p><code>{}</code>",
            escape(step.image.as_deref().unwrap_or("Local")),
            out.exit
                .map(|n| n.to_string())
                .unwrap_or_else(|| "—".into()),
            escape(&if let Some(a) = &step.agent {
                format!(
                    "{:?} · {}",
                    a.harness,
                    a.model.as_deref().unwrap_or("native default")
                )
            } else if let Some(q) = &step.question {
                q.clone()
            } else {
                format!("{:?}", step.command)
            })
        )?;
        if let Some(u) = &out.usage {
            write!(
                html,
                "<p>{} tokens · {} input · {} output</p>",
                u.total, u.input, u.output
            )?
        }
        if !out.note.is_empty() {
            write!(html, "<p>{}</p>", escape(&out.note))?
        }
        for (key, artifact) in &out.files {
            let file = dir.join("steps").join(&step.id).join("files").join(key);
            write!(
                html,
                "<h3>{} <small>{} bytes · {}</small></h3>",
                escape(key),
                artifact.bytes,
                &artifact.hash[..12]
            )?;
            if artifact.bytes > 0 {
                let content = if matches!(key.as_str(), "stdout" | "stderr") {
                    log_text(&file, 4000).unwrap_or_default()
                } else {
                    format!("steps/{}/files/{key}", step.id)
                };
                write!(html, "<pre>{}</pre>", escape(&content))?;
            }
        }
        html.push_str("</section></details>");
    }
    write!(
        html,
        "<footer>Elapsed time includes setup and parallel work. Expand a step for its outputs.<br>Run {}</footer></main>",
        r.id
    )?;
    atomic(&dir.join("report.html"), html.as_bytes())
}
