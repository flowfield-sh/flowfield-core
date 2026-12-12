use crate::{agent, model::*, store::*};
use anyhow::Result;
use std::fmt::Write;
use std::path::{Path, PathBuf};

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
    } else if ms < 60_000 {
        format!("{:.2} s", ms as f64 / 1000.)
    } else {
        format!("{}m {}s", ms / 60_000, ms / 1000 % 60)
    }
}
fn date(ms: u64) -> String {
    let seconds = (ms / 1000) as libc::time_t;
    let mut out = std::mem::MaybeUninit::<libc::tm>::uninit();
    // The pointer returned by gmtime_r references the output buffer on success.
    let Some(t) = (unsafe { libc::gmtime_r(&seconds, out.as_mut_ptr()).as_ref() }) else {
        return "Unknown date".into();
    };
    format!(
        "{:04}-{:02}-{:02}  {:02}:{:02} UTC",
        1900 + t.tm_year,
        1 + t.tm_mon,
        t.tm_mday,
        t.tm_hour,
        t.tm_min
    )
}
fn start(title: &str, badge: &str) -> String {
    format!(
        "{}<title>{} · Flowfield</title><main><header><b>Flowfield</b><span>{}</span></header><h1>{}</h1>",
        include_str!("report.html"),
        escape(title),
        escape(badge),
        escape(title)
    )
}
fn preview(dir: &Path, r: &Run, step: &str, key: &str) -> Result<String> {
    let file = artifact_path(dir, r, step, key)?;
    let text = log_text(&file, 4000)?;
    if text.contains(['\0', '\u{fffd}']) {
        Ok("Binary output. Use export to retrieve a declared file.".into())
    } else {
        Ok(escape(&text))
    }
}
fn elapsed(r: &Run) -> u64 {
    r.ended_ms.unwrap_or_else(now).saturating_sub(r.created_ms)
}
fn tokens(r: &Run) -> String {
    let u = agent::totals(r);
    let Some(n) = u["tokens"].as_u64() else {
        return "Unknown".into();
    };
    let mut digits = n.to_string();
    for i in (0..digits.len()).rev().step_by(3).skip(1) {
        digits.insert(i + 1, ',');
    }
    if u["measured"] != u["attempts"] {
        digits.push_str(" measured")
    }
    digits
}
fn passed(r: &Run) -> usize {
    r.results
        .values()
        .filter(|o| o.state == State::Passed)
        .count()
}
pub fn board(home: &Path) -> Result<PathBuf> {
    let runs = runs(home)?;
    let mut html = start("Runs", &format!("Snapshot · {}", date(now())));
    let open = runs.iter().filter(|r| r.state == State::Waiting).count();
    let running = runs.iter().filter(|r| r.state.active()).count();
    write!(
        html,
        "<p>{} total &nbsp; · &nbsp; {} active &nbsp; · &nbsp; {} awaiting a decision</p>",
        runs.len(),
        running,
        open
    )?;
    for (title, attention) in [("Needs attention", true), ("Recent runs", false)] {
        let mut first = true;
        for r in runs
            .iter()
            .filter(|r| matches!(r.state, State::Waiting | State::Interrupted) == attention)
        {
            if first {
                write!(html, "<h2>{title}</h2>")?;
                first = false;
            }
            let path = format!("runs/{}/report.html", r.id);
            let label = if !r.state.active() && home.join(&path).is_file() {
                format!("<a href='{path}'>{}</a>", escape(&r.plan.title))
            } else {
                escape(&r.plan.title)
            };
            let usage = if agent::totals(r)["attempts"] != 0 {
                format!("{} tokens", tokens(r))
            } else {
                "No agent".into()
            };
            write!(
                html,
                "<article><div><b>{label}</b><small>{} · {} · {}</small></div><strong class='{}'>{}</strong><span>{}/{} passed</span><time>{}</time><small>{usage}</small></article>",
                date(r.created_ms),
                escape(&r.actor),
                &r.id[..10],
                r.state,
                r.state,
                passed(r),
                r.plan.steps.len(),
                time(elapsed(r))
            )?;
        }
    }
    html.push_str("<footer>Local snapshot. Run <code>flowfield-factory board</code> to refresh. Active runs can be inspected with <code>show</code>.</footer></main>");
    let path = home.join("index.html");
    atomic(&path, html.as_bytes())?;
    Ok(path)
}
pub fn render(dir: &Path, r: &Run) -> Result<()> {
    let mut html = start(
        &r.plan.title,
        &format!("Run {} · {}", &r.id[..10], date(r.created_ms)),
    );
    let waiting = r.results.values().find(|o| o.state == State::Waiting);
    let duration = waiting
        .map(|o| o.started_ms.saturating_sub(r.created_ms))
        .unwrap_or_else(|| elapsed(r))
        .max(1);
    let elapsed_label = if waiting.is_some() {
        "To decision"
    } else {
        "Elapsed"
    };
    let usage = agent::totals(r);
    let waits: u64 = r
        .plan
        .steps
        .iter()
        .filter(|s| s.question.is_some())
        .filter_map(|s| r.results.get(&s.id))
        .map(|o| {
            if o.state == State::Waiting {
                now().saturating_sub(o.started_ms)
            } else {
                o.elapsed_ms
            }
        })
        .sum();
    write!(
        html,
        "<div class='facts'><div>Status<strong class='{}'>{}</strong></div><div>Steps passed<strong>{} / {}</strong></div><div>{elapsed_label}<strong>{}</strong></div>",
        r.state,
        r.state,
        passed(r),
        r.plan.steps.len(),
        time(duration)
    )?;
    if waits > 0 && waiting.is_none() {
        write!(
            html,
            "<div>Decision time<strong>{}</strong></div>",
            time(waits)
        )?;
    }
    if usage["attempts"] != 0 {
        let cost = usage["reported_usd"]
            .as_f64()
            .map(|v| format!("${v:.4}"))
            .unwrap_or_else(|| "Unknown".into());
        write!(
            html,
            "<div>Agent tokens<strong>{}</strong></div><div>Reported cost<strong>{cost}</strong></div>",
            tokens(r)
        )?;
    }
    html.push_str("</div>");
    // Surface the actual assertion or blocker above the timeline.
    let key = r
        .plan
        .steps
        .iter()
        .find(|s| {
            r.results.get(&s.id).is_some_and(|o| {
                matches!(
                    o.state,
                    State::Waiting | State::Interrupted | State::Failed | State::Declined
                )
            })
        })
        .or_else(|| {
            r.plan
                .steps
                .iter()
                .rev()
                .find(|s| s.expect.is_some() || s.id == "verify")
        });
    if let Some(step) = key
        && let Some(o) = r.results.get(&step.id)
    {
        let text = if o.state == State::Passed && o.files.contains_key("stdout") {
            preview(dir, r, &step.id, "stdout")?
        } else {
            escape(&o.note)
        };
        if !text.is_empty() {
            write!(
                html,
                "<div class='outcome'><b>{}</b> <span>{}</span></div>",
                escape(&step.id),
                text.trim()
            )?;
        }
    }
    write!(
        html,
        "<h2>Execution</h2><aside>Source <code>{}</code> &nbsp; Snapshot <code>{}</code> &nbsp; Owner {}</aside>",
        escape(&r.source.chars().take(20).collect::<String>()),
        &r.snapshot[..12],
        escape(&r.actor)
    )?;
    for step in &r.plan.steps {
        let Some(out) = r.results.get(&step.id) else {
            write!(html, "<p>{} · pending</p>", escape(&step.id))?;
            continue;
        };
        let start = 100. * out.started_ms.saturating_sub(r.created_ms) as f64 / duration as f64;
        let ms = if out.state == State::Waiting {
            0
        } else {
            out.elapsed_ms
        };
        let width = 100. * ms as f64 / duration as f64;
        let open = if matches!(
            out.state,
            State::Failed | State::Waiting | State::Interrupted | State::Declined
        ) {
            "open"
        } else {
            ""
        };
        let env = if step.saved.is_some() {
            "Prior run".into()
        } else if out.reused {
            "Snapshot".into()
        } else if let Some(a) = &step.agent {
            format!("{:?}", a.harness)
        } else if step.question.is_some() {
            "Decision".into()
        } else if step.image.is_some() {
            "Docker".into()
        } else {
            "Local".into()
        };
        write!(
            html,
            "<details {open}><summary><b>{}<small>{env}</small></b><span class='{}'>{}</span><span class='track'><i style='margin-left:{:.2}%;width:{:.2}%'></i></span><time>{}</time></summary><section>",
            escape(&step.id),
            out.state,
            out.state,
            start.min(99.),
            width.min(100.),
            if out.state == State::Waiting {
                "Pending".into()
            } else {
                time(ms)
            }
        )?;
        if let Some(image) = &step.image {
            write!(html, "<p>Image <code>{}</code></p>", escape(image))?;
        }
        if let Some(exit) = out.exit {
            write!(html, "<p>Exit {exit}</p>")?;
        }
        let command = if let Some(saved) = &step.saved {
            format!(
                "From run {} · step {}",
                escape(&saved.run),
                escape(&saved.step)
            )
        } else if let Some(a) = &step.agent {
            format!(
                "{} · {}",
                a.model.as_deref().unwrap_or("native default"),
                a.prompt
            )
        } else if let Some(q) = &step.question {
            q.clone()
        } else {
            format!("{:?}", step.command)
        };
        write!(html, "<code>{}</code>", escape(&command))?;
        if let Some(u) = &out.usage {
            write!(
                html,
                "<p>{} tokens · {} input · {} output</p>",
                u.total, u.input, u.output
            )?;
        }
        if !out.note.is_empty() {
            write!(html, "<p>{}</p>", escape(&out.note))?;
        }
        for (key, a) in &out.files {
            let text = preview(dir, r, &step.id, key)?;
            if a.bytes == 0 {
                continue;
            }
            write!(
                html,
                "<h3>{} <small>{} bytes</small></h3><pre>{}</pre><small>Blake3 · <code>{}</code></small>",
                escape(key),
                a.bytes,
                text,
                a.hash
            )?;
        }
        html.push_str("</section></details>");
    }
    write!(
        html,
        "<footer>Elapsed time includes setup, parallel work and any decision time. Expand a step for its outputs.<br>Run <code>{}</code></footer></main>",
        r.id
    )?;
    atomic(&dir.join("report.html"), html.as_bytes())
}
