use crate::{agent, model::*, store::*};
use anyhow::Result;
use std::fmt::Write;
use std::path::Path;

pub(crate) fn escape(s: &str) -> String {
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
pub(crate) fn date(ms: u64) -> String {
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
pub(crate) fn theme() -> String {
    // Embed Core's palette and mark at build time. Reports never fetch assets or run JS.
    let theme = include_str!("../../web/src/theme.css");
    let (_, light) = theme.split_once(":root {").expect("Core light theme");
    let (light, dark) = light.split_once(".dark {").expect("Core dark theme");
    let dark = dark.split_once('}').expect("dark tokens").0;
    format!(":root {{{light} @media(prefers-color-scheme:dark){{:root {{{dark}}}}}")
}
pub(crate) fn start(title: &str, badge: &str) -> String {
    let tokens = theme();
    let page = include_str!("report.html").replace("/* CORE_THEME */", &tokens);
    let logo = include_str!("../../web/public/assets/flowfield.svg")
        .replace("stroke=\"black\"", "stroke=\"currentColor\"")
        .replace("<svg ", "<svg aria-hidden='true' ");
    let title = escape(title);
    format!(
        "{page}<title>{title} · Flowfield</title><header><div><b>{logo}</b><span>{}</span></div></header><main><h1>{title}</h1>",
        escape(badge)
    )
}
fn excerpt(dir: &Path, r: &Run, step: &str, key: &str) -> Result<String> {
    let file = artifact_path(dir, r, step, key)?;
    let mut text = log_text(&file, 4000)?;
    if let Some(n) = r.results[step].discarded_bytes.get(key) {
        text = format!("... {n} earlier bytes discarded ...\n{text}");
    }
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
    let mut digits = number(n);
    if u["measured"] != u["attempts"] {
        digits.push_str(" measured")
    }
    digits
}
fn number(n: u64) -> String {
    let mut digits = n.to_string();
    for i in (0..digits.len()).rev().step_by(3).skip(1) {
        digits.insert(i + 1, ',');
    }
    digits
}
fn passed(r: &Run) -> usize {
    r.results
        .values()
        .filter(|o| o.state == State::Passed)
        .count()
}
pub fn indexes(home: &Path, refresh: bool) -> Result<()> {
    let all = runs(home)?;
    if refresh {
        for r in all
            .iter()
            .filter(|r| !r.state.active() && r.pruned_ms.is_none())
        {
            let d = crate::engine::directory(home, r);
            let Some(_guard) = lock(&d.join("owner"))? else {
                continue;
            };
            let fresh = load(home, &r.id)?;
            if !fresh.state.active() {
                render(&d, &fresh)?;
            }
        }
    }
    let names = crate::stream::names(home)?;
    for k in &names {
        let items = crate::stream::group(home, k, &[])?;
        index(home, &items, Some(k), &names)?;
    }
    index(home, &all, None, &names)
}
fn index(home: &Path, runs: &[Run], stream: Option<&str>, names: &[String]) -> Result<()> {
    let mut html = start(
        stream.unwrap_or("Runs"),
        &format!("Snapshot · {}", date(now())),
    );
    if !names.is_empty() {
        html.push_str("<nav aria-label='Workstreams'>");
        for name in std::iter::once(None).chain(names.iter().map(|k| Some(k.as_str()))) {
            let file = name
                .map(|s| format!("stream-{s}.html"))
                .unwrap_or_else(|| "index.html".into());
            let selected = if name == stream {
                "aria-current='page'"
            } else {
                ""
            };
            write!(
                html,
                "<a {selected} href='{file}'>{}</a>",
                name.unwrap_or("All runs")
            )?;
        }
        html.push_str("</nav>");
    }
    let usage = crate::stream::usage(runs);
    if stream.is_some() && usage["attempts"] != 0 {
        write!(
            html,
            "<aside>{} measured tokens · {} of {} agent steps metered · {} with reported cost</aside>",
            usage["tokens"]
                .as_u64()
                .map(number)
                .unwrap_or_else(|| "Unknown".into()),
            usage["measured"],
            usage["attempts"],
            usage["priced"]
        )?;
    }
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
    if home.join("dashboard.html").is_file() {
        html.push_str("<p><a href='dashboard.html'>Work history and usage</a></p>");
    }
    html.push_str("<footer>Local snapshot. Run <code>flowfield dashboard --export --refresh</code> to refresh. Active runs can be inspected with <code>show</code>.</footer></main>");
    let path = home.join(
        stream
            .map(|k| format!("stream-{k}.html"))
            .unwrap_or_else(|| "index.html".into()),
    );
    atomic(&path, html.as_bytes())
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
        let estimated = usage["api_estimate_usd"]
            .as_f64()
            .map(|usd| {
                format!(
                    "${usd:.4}{}",
                    if usage["estimated"] == usage["attempts"] {
                        ""
                    } else {
                        " partial"
                    }
                )
            })
            .unwrap_or_else(|| "Unknown".into());
        let mut cost = usage["reported_usd"]
            .as_f64()
            .map(|v| format!("${v:.4}"))
            .unwrap_or_else(|| "Unknown".into());
        if usage["priced"] != 0 && usage["priced"] != usage["attempts"] {
            cost.push_str(" partial");
        }
        write!(
            html,
            "<div>Agent tokens<strong>{}</strong></div><div>API estimate<strong>{estimated}</strong></div><div>Reported cost<strong>{cost}</strong></div>",
            tokens(r)
        )?;
    }
    html.push_str("</div>");
    if !r.decisions.is_empty() {
        html.push_str("<h2>Review history</h2>");
        for d in &r.decisions {
            write!(
                html,
                "<p><b>{}</b> · {} · {} · {}<br>{}</p>",
                d.verdict.label(),
                escape(&d.step),
                escape(&d.actor),
                date(d.at_ms),
                escape(&d.reason)
            )?;
        }
    }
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
            excerpt(dir, r, &step.id, "stdout")?
        } else {
            escape(&o.note)
        };
        if !text.is_empty() {
            write!(
                html,
                "<div class='outcome' data-state='{}'><b>{}</b> <span>{}</span></div>",
                r.state,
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
    let mut image_budget = 4 * 1024 * 1024;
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
        let env = if step.event.is_some() {
            "Event".into()
        } else if step.saved.is_some() {
            "Prior run".into()
        } else if step.capture || out.reused {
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
        if let (Some(wait), Some(resource)) = (&out.resource_wait, &step.resource) {
            write!(
                html,
                "<p>Waited {} for <code>{}</code>{}</p>",
                time(wait.elapsed_ms),
                escape(resource),
                wait.holder
                    .as_deref()
                    .map(|id| format!(" · Last holder <code>{}</code>", escape(id)))
                    .unwrap_or_default()
            )?;
        }
        if let Some(image) = &step.image {
            write!(html, "<p>Image <code>{}</code></p>", escape(image))?;
        }
        if let Some(exit) = out.exit {
            write!(html, "<p>Exit {exit}</p>")?;
        }
        let command = if step.event.is_some() {
            "event.json".to_owned()
        } else if step.capture {
            format!("Capture {:?}", step.outputs)
        } else if let Some(saved) = &step.saved {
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
        if out.state == State::Waiting {
            html.push_str("<p>The next step will wait for an answer. No worker is running.</p>");
        } else {
            write!(html, "<code>{}</code>", escape(&command))?;
        }
        if let Some(a) = &step.agent {
            let session = out.session.as_ref();
            let join = |v: &Vec<String>| escape(&v.join(", "));
            let reported = session
                .map(|s| &s.models)
                .filter(|m| !m.is_empty())
                .map(join)
                .unwrap_or_else(|| "Unknown".into());
            let effort = session
                .map(|s| &s.efforts)
                .filter(|m| !m.is_empty())
                .map(join)
                .unwrap_or_else(|| "Unknown".into());
            write!(
                html,
                "<p>{:?} {} · Requested model {} · Effort {}</p><p>Reported model {reported} · Effort {effort}</p>",
                a.harness,
                escape(
                    session
                        .and_then(|s| s.version.as_deref())
                        .unwrap_or("(version unknown)")
                ),
                escape(a.model.as_deref().unwrap_or("Default")),
                escape(a.effort.as_deref().unwrap_or("Default"))
            )?;
        }
        if let Some(u) = &out.usage {
            write!(
                html,
                "<p>{} tokens · {} input · {} output</p>",
                u.total, u.input, u.output
            )?;
        }
        if let Some(cached) = out.usage.as_ref().and_then(|u| u.cached) {
            write!(
                html,
                "<p>{} cached input tokens, included in the input count</p>",
                number(cached)
            )?;
        }
        let shown_above =
            key.is_some_and(|primary| primary.id == step.id) && out.state != State::Passed;
        if !out.note.is_empty() && !shown_above && out.state != State::Waiting {
            write!(html, "<p>{}</p>", escape(&out.note))?;
        }
        // Put removals ahead of potentially long code and image excerpts.
        let (removed, evidence): (Vec<_>, Vec<_>) = out
            .files
            .iter()
            .partition(|(key, _)| key.starts_with("removals/"));
        for (key, a) in removed.into_iter().chain(evidence) {
            if (key.starts_with("artifacts/") || key.starts_with("diagnostics/"))
                && key.ends_with(".png")
                && a.bytes <= image_budget
            {
                use base64::{Engine, engine::general_purpose::STANDARD};
                let data = std::fs::read(artifact_path(dir, r, &step.id, key)?)?;
                if data.starts_with(b"\x89PNG\r\n\x1a\n")
                    && data.len() >= 24
                    && [16, 20]
                        .iter()
                        .all(|i| u32::from_be_bytes(data[*i..*i + 4].try_into().unwrap()) <= 8192)
                {
                    let key = escape(key);
                    write!(
                        html,
                        "<h3>{key}</h3><img alt='{key}' loading='lazy' src='data:image/png;base64,{}'><small>Blake3 · <code>{}</code></small>",
                        STANDARD.encode(data),
                        a.hash
                    )?;
                    image_budget -= a.bytes;
                    continue;
                }
            }
            let text = excerpt(dir, r, &step.id, key)?;
            if let Some(path) = key.strip_prefix("removals/") {
                write!(
                    html,
                    "<h3>Removed <code>{}</code></h3><small>Original BLAKE3 · <code>{text}</code></small>",
                    escape(path)
                )?;
                continue;
            }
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

/// A portable outcome, generated from the same run as the live view. Keep
/// commands, prompts, logs, personal identities and answers in private evidence.
pub fn brief(r: &Run) -> String {
    let mut s = start(&r.plan.title, &date(r.created_ms));
    let _ = write!(
        s,
        "<p>{} · {} · Run <code>{}</code></p><p>Snapshot <code>{}</code></p><table><thead><tr><th>Step</th><th>State</th><th>Time</th><th>Outputs</th></tr></thead><tbody>",
        r.state,
        time(elapsed(r)),
        escape(&r.id),
        escape(&r.snapshot)
    );
    for step in &r.plan.steps {
        let _ = write!(s, "<tr><td>{}</td>", escape(&step.id));
        if let Some(o) = r.results.get(&step.id) {
            let files = o
                .files
                .iter()
                .filter_map(|(k, a)| {
                    k.strip_prefix("artifacts/")
                        .map(|p| format!("{} ({} bytes)", escape(p), a.bytes))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = write!(
                s,
                "<td>{}</td><td>{}</td><td>{files}</td></tr>",
                o.state,
                time(o.elapsed_ms)
            );
        } else {
            s.push_str("<td>Pending</td><td></td><td></td></tr>")
        }
    }
    s.push_str("</tbody></table></main></html>");
    s
}
