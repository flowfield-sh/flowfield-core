mod agent;
mod engine;
mod execute;
mod model;
mod report;
mod store;
use anyhow::{Context, Result, bail, ensure};
use clap::{Args, Parser, Subcommand};
use model::*;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};
use store::*;

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(long, global = true, env = "FLOWFIELD_FACTORY_HOME")]
    home: Option<PathBuf>,
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    action: Action,
}
#[derive(Args)]
struct Start {
    /// Git root. With no source the step starts in an empty directory.
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Commit, branch, or "working" for tracked working files.
    #[arg(long, default_value = "HEAD")]
    at: String,
    /// Permit trusted host commands. These are not sandboxed.
    #[arg(long)]
    allow_local: bool,
    /// Maximum number of native agent steps permitted.
    #[arg(long, default_value_t = 0)]
    agents: usize,
    #[arg(long)]
    detach: bool,
}
#[derive(Subcommand)]
enum Action {
    /// Run one command in a new directory. No automatic local fallback.
    Run {
        #[command(flatten)]
        start: Start,
        #[arg(long)]
        image: Option<String>,
        #[arg(long = "output")]
        outputs: Vec<PathBuf>,
        #[arg(long)]
        expect: Option<String>,
        #[arg(long, default_value_t = 300)]
        timeout: u64,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Delegate one bounded task using an installed native harness.
    Agent {
        #[command(flatten)]
        start: Start,
        harness: agent::Harness,
        prompt: String,
        #[arg(long)]
        write: bool,
        #[arg(long)]
        model: Option<String>,
        #[arg(long = "output")]
        outputs: Vec<PathBuf>,
        #[arg(long, default_value_t = 300)]
        timeout: u64,
    },
    /// Answer a paused recipe step and continue its remaining work.
    Answer {
        id: String,
        step: String,
        answer: String,
        #[arg(long)]
        reject: bool,
        #[arg(long)]
        detach: bool,
    },
    /// Run a versioned recipe.
    Apply {
        recipe: PathBuf,
        #[command(flatten)]
        start: Start,
    },
    /// Inspect a recipe without running it.
    Plan {
        recipe: PathBuf,
    },
    /// Repeat the same frozen inputs under a new ID.
    Repeat {
        id: String,
        #[arg(long)]
        allow_local: bool,
        #[arg(long, default_value_t = 0)]
        agents: usize,
        #[arg(long)]
        detach: bool,
    },
    /// Print agent instructions for installation in a host skill directory.
    Skill,
    /// Check which executable names are discoverable without starting them.
    Doctor,
    List,
    Show {
        id: String,
    },
    Wait {
        id: String,
        #[arg(long, default_value_t = 60)]
        seconds: u64,
    },
    Stop {
        id: String,
    },
    Logs {
        id: String,
        step: String,
        #[arg(default_value = "stdout")]
        file: String,
        #[arg(long, default_value_t = 8192)]
        bytes: u64,
    },
    Compare {
        left: String,
        right: String,
        #[arg(long, default_value = "run")]
        step: String,
        #[arg(long, default_value = "stdout")]
        file: String,
    },
    Report {
        id: String,
    },
    #[command(hide = true)]
    Drive {
        id: String,
    },
}
fn summary(home: &Path, r: &Run) -> Value {
    let steps:Vec<_>=r.results.iter().map(|(key,v)|json!({"id":key,"state":v.state,"usage":v.usage,"exit":v.exit,"note":v.note,"elapsed_ms":v.elapsed_ms,"files":v.files.keys().collect::<Vec<_>>() })).collect();
    json!({"id":r.id,"title":r.plan.title,"state":r.state,"usage":agent::totals(r),"parent":r.parent,"created_ms":r.created_ms,"elapsed_ms":r.ended_ms.unwrap_or_else(now).saturating_sub(r.created_ms),"source":r.source,"snapshot":r.snapshot,"steps":steps,"report":engine::directory(home,r).join("report.html")})
}
fn launch(home: &Path, r: Run, detach: bool) -> Result<(Value, bool)> {
    if detach {
        engine::spawn(home, &r)?;
        Ok((summary(home, &r), true))
    } else {
        eprintln!("Run {}", r.id);
        let r = engine::drive(home, &r.id)?;
        Ok((summary(home, &r), r.state == State::Passed))
    }
}
fn act(home: &Path, action: Action) -> Result<(Value, bool)> {
    let value = match action {
        Action::Run {
            start,
            image,
            outputs,
            expect,
            timeout,
            command,
        } => {
            let plan = Plan {
                version: 1,
                title: command[0].clone(),
                parallel: 1,
                steps: vec![Step {
                    id: "run".into(),
                    command,
                    image,
                    timeout_s: timeout,
                    outputs,
                    expect,
                    ..Step::default()
                }],
            };
            return launch(
                home,
                engine::create(
                    home,
                    plan,
                    start.repo.as_deref(),
                    &start.at,
                    start.allow_local,
                    start.agents,
                    None,
                )?,
                start.detach,
            );
        }
        Action::Agent {
            start,
            harness,
            prompt,
            write,
            model,
            outputs,
            timeout,
        } => {
            let plan = Plan {
                version: 1,
                title: format!("{harness:?} assignment"),
                parallel: 1,
                steps: vec![Step {
                    id: "agent".into(),
                    agent: Some(agent::Agent {
                        harness,
                        prompt,
                        model,
                        write,
                    }),
                    timeout_s: timeout,
                    outputs,
                    ..Step::default()
                }],
            };
            return launch(
                home,
                engine::create(home, plan, start.repo.as_deref(), &start.at, false, 1, None)?,
                start.detach,
            );
        }
        Action::Answer {
            id,
            step,
            answer,
            reject,
            detach,
        } => {
            let r = engine::answer(home, &id, &step, &answer, reject)?;
            return launch(home, r, detach);
        }
        Action::Plan { recipe } => {
            let p: Plan = read(&recipe)?;
            p.check(true)?;
            json!(p)
        }
        Action::Apply { recipe, start } => {
            return launch(
                home,
                engine::create(
                    home,
                    read(&recipe)?,
                    start.repo.as_deref(),
                    &start.at,
                    start.allow_local,
                    start.agents,
                    None,
                )?,
                start.detach,
            );
        }
        Action::Repeat {
            id,
            allow_local,
            agents,
            detach,
        } => {
            let old = load(home, &id)?;
            return launch(
                home,
                engine::create(
                    home,
                    old.plan.clone(),
                    None,
                    "HEAD",
                    allow_local,
                    agents,
                    Some(&old),
                )?,
                detach,
            );
        }
        Action::Drive { id } => {
            let r = engine::drive(home, &id)?;
            summary(home, &r)
        }
        Action::Skill => json!(include_str!("../skills/flowfield/SKILL.md")),
        Action::Doctor => {
            use std::os::unix::fs::PermissionsExt;
            let path = std::env::var_os("PATH").unwrap_or_default();
            let mut found = std::collections::BTreeMap::new();
            for bin in ["git", "tar", "docker", "codex", "claude", "pi", "ssh"] {
                found.insert(
                    bin,
                    std::env::split_paths(&path).map(|p| p.join(bin)).find(|p| {
                        p.metadata()
                            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
                    }),
                );
            }
            json!({"version":env!("CARGO_PKG_VERSION"),"home":home,"executables":found,"recipe_version":1})
        }
        Action::List => Value::Array(
            runs(home)?
                .iter()
                .take(50)
                .map(|r| summary(home, r))
                .collect(),
        ),
        Action::Show { id } => summary(home, &load(home, &id)?),
        Action::Wait { id, seconds } => {
            let started = Instant::now();
            loop {
                let r = load(home, &id)?;
                if !r.state.active() || started.elapsed() >= Duration::from_secs(seconds) {
                    return Ok((summary(home, &r), r.state == State::Passed));
                }
                std::thread::sleep(Duration::from_millis(120));
            }
        }
        Action::Stop { id } => {
            let r = load(home, &id)?;
            if r.state == State::Waiting {
                let (k, _) = r
                    .results
                    .iter()
                    .find(|(_, o)| o.state == State::Waiting)
                    .context("no question")?;
                let mut stopped = engine::answer(home, &id, k, "Stopped", true)?;
                atomic(
                    &engine::directory(home, &stopped).join("stop"),
                    b"requested",
                )?;
                stopped = engine::drive(home, &id)?;
                return Ok((summary(home, &stopped), true));
            }
            ensure!(r.state.active(), "already finished");
            atomic(&engine::directory(home, &r).join("stop"), b"requested")?;
            json!({"stop_requested":r.id})
        }
        Action::Logs {
            id,
            step,
            file,
            bytes,
        } => {
            let r = load(home, &id)?;
            let d = engine::directory(home, &r);
            name(&step)?;
            let path = if matches!(file.as_str(), "stdout" | "stderr") && r.state.active() {
                d.join("steps").join(&step).join("files").join(&file)
            } else {
                artifact_path(&d, &r, &step, &file)?
            };
            Value::String(log_text(&path, bytes.min(1_048_576))?)
        }
        Action::Report { id } => {
            let r = load(home, &id)?;
            let d = engine::directory(home, &r);
            report::render(&d, &r)?;
            json!(d.join("report.html"))
        }
        Action::Compare {
            left,
            right,
            step,
            file,
        } => {
            let a = load(home, &left)?;
            let b = load(home, &right)?;
            let readout = |r: &Run| artifact_path(&engine::directory(home, r), r, &step, &file);
            let (p, q) = (readout(&a)?, readout(&b)?);
            let (x, y) = (hash(&p)?, hash(&q)?);
            let first = if x.bytes.max(y.bytes) < 2_000_000 {
                let (aa, bb) = (fs::read(&p)?, fs::read(&q)?);
                let (mut xx, mut yy) = (
                    aa.split_inclusive(|b| *b == 10),
                    bb.split_inclusive(|b| *b == 10),
                );
                let mut n = 0;
                loop {
                    n += 1;
                    let (l, r) = (xx.next(), yy.next());
                    if l != r {
                        let brief = |line: Option<&[u8]>| {
                            line.map(|s| {
                                String::from_utf8_lossy(&s[..s.len().min(256)]).into_owned()
                            })
                        };
                        break Some(json!({"line":n,"left":brief(l),"right":brief(r)}));
                    }
                    if l.is_none() {
                        break None;
                    }
                }
            } else {
                None
            };
            json!({"equal":x.hash==y.hash,"same_source":a.snapshot==b.snapshot,"states":[a.state,b.state],"left":x,"right":y,"first_difference":first})
        }
    };
    Ok((value, true))
}
fn run(cli: Cli) -> Result<ExitCode> {
    let home = match cli.home {
        Some(p) => p,
        None => PathBuf::from(std::env::var_os("HOME").context("set --home")?)
            .join(".flowfield-factory"),
    };
    if home.as_os_str().is_empty() {
        bail!("empty home")
    }
    for k in ["runs", "locks"] {
        fs::create_dir_all(home.join(k))?
    }
    let (v, ok) = act(&home.canonicalize()?, cli.action)?;
    if cli.json {
        println!("{v}")
    } else if let Some(s) = v.as_str() {
        println!("{s}")
    } else if let Some(state) = v.get("state") {
        println!(
            "{}   {}   {} ms",
            v["id"].as_str().unwrap(),
            state.as_str().unwrap(),
            v["elapsed_ms"]
        );
        for step in v["steps"].as_array().unwrap() {
            println!(
                "  {}   {}   {}",
                step["id"].as_str().unwrap(),
                step["state"].as_str().unwrap(),
                step["note"].as_str().unwrap()
            );
        }
        if v["usage"]["attempts"].as_u64().unwrap_or(0) > 0 {
            println!(
                "Tokens {}   measured {} of {} agent attempts",
                v["usage"]["tokens"]
                    .as_u64()
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "unknown".into()),
                v["usage"]["measured"],
                v["usage"]["attempts"]
            );
        }
        if let Some(path) = v["report"].as_str().filter(|p| Path::new(p).is_file()) {
            println!("Report  {path}")
        }
    } else {
        println!("{}", serde_json::to_string_pretty(&v)?)
    }
    Ok(if ok {
        ExitCode::SUCCESS
    } else if v["state"] == "waiting" {
        ExitCode::from(3)
    } else {
        ExitCode::FAILURE
    })
}
fn main() -> ExitCode {
    unsafe {
        libc::umask(0o077);
    }
    let cli = Cli::parse();
    let json = cli.json;
    match run(cli) {
        Ok(code) => code,
        Err(e) => {
            if json {
                println!("{}", json!({"error":format!("{e:#}")}))
            } else {
                eprintln!("Error: {e:#}")
            }
            ExitCode::from(2)
        }
    }
}
