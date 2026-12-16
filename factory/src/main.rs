mod agent;
mod catalog;
mod checkout;
mod client;
mod control;
mod format;
mod service;
use control::Action as Op;
mod context;
mod dashboard;
mod db;
mod drift;
mod engine;
mod execute;
mod gateway;
mod history;
mod intake;
mod library;
mod logs;
mod maintenance;
mod matrix;
mod mcp;
mod model;
mod panel;
mod pricing;
mod project;
mod queue;
mod recipe;
mod replay;
mod report;
mod runner;
mod session;
mod storage;
mod store;
mod stream;
mod transfer;
mod update;
mod verify;
use anyhow::{Context, Result, bail};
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
#[command(version, about, override_help=include_str!("help.txt"))]
struct Cli {
    #[arg(long, global = true, env = "FLOWFIELD_HOME")]
    /// State directory (default ~/.flowfield).
    home: Option<PathBuf>,
    #[arg(long, global = true)]
    /// Emit structured output.
    json: bool,
    #[arg(long, global = true)]
    /// Select a named project.
    project: Option<String>,
    /// Print the dashboard URL without opening a browser.
    #[arg(long, global = true)]
    no_open: bool,
    #[command(subcommand)]
    action: Option<Action>,
}
#[derive(Args)]
struct Start {
    /// Charge one attempt to this shared budget.
    #[arg(long)]
    budget: Option<String>,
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
    /// Set up local state and shared recipes in an existing Git checkout.
    Init {
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Check a file or every recipe in a checkout, including uncommitted edits.
    Validate(format::Validate),
    /// Print the JSON Schema for a recipe or shared settings.
    Schema {
        #[arg(value_enum)]
        kind: format::Document,
    },
    /// Check or upgrade an existing controller database, including every project.
    Migrate {
        #[arg(long)]
        check: bool,
    },
    /// Inspect or configure the current project store.
    Project {
        #[arg(long)]
        owner: Option<String>,
        #[arg(long)]
        keep_days: Option<u64>,
        #[arg(long)]
        policy: Option<PathBuf>,
        /// Require Docker for commands and disallow native workers in this store.
        #[arg(long)]
        containers_only: Option<bool>,
        /// Maximum running steps across this project. Zero clears the limit.
        #[arg(long)]
        parallel: Option<u32>,
        /// Default number of retained bytes per log stream.
        #[arg(long,value_parser=clap::value_parser!(u64).range(1..))]
        log_bytes: Option<u64>,
    },
    /// Measure the store and list the largest runs, or inspect a single run.
    Storage {
        id: Option<String>,
        #[arg(long,default_value_t=1,value_parser=clap::value_parser!(u32).range(1..))]
        page: u32,
    },
    /// List eligible working copies. Pruning also removes evidence and retains history.
    Retention {
        /// Include snapshots, files and logs of unreferenced runs.
        #[arg(long)]
        prune: bool,
        /// Exact selection from a previous retention --prune.
        #[arg(long,requires_all=["prune","apply"])]
        plan_hash: Option<String>,
        #[arg(long)]
        apply: bool,
    },
    /// Create a shared attempt budget, inspect it, or reserve an external attempt.
    Budget {
        name: String,
        #[arg(long)]
        limit: Option<u32>,
        #[arg(long, requires = "kind")]
        key: Option<String>,
        #[arg(long, requires = "key")]
        kind: Option<String>,
    },
    /// Show controller OS, architecture and Docker GPU support.
    Capabilities,
    /// Choose a compatible SSH controller and remember it for retries.
    Route(runner::Route),
    /// Find supervised, queued and interrupted work.
    Queue,
    /// Resume a queued run under the exclusive supervisor lock.
    ResumeQueued { id: String },
    /// Record observed external effects before repeating interrupted work.
    Reconcile { id: String, note: String },
    /// Test a recipe across Git revisions and group the results.
    Matrix(matrix::Matrix),
    /// Export a reviewed file set for another store.
    Pack {
        id: String,
        step: String,
        #[arg(long)]
        hash: String,
        #[arg(long)]
        to: PathBuf,
    },
    /// Import a verified package into this store without executing its contents.
    Import {
        path: PathBuf,
        #[arg(long)]
        hash: String,
    },
    /// Check an event revision and reserve or finalize a writeback receipt.
    Delivery(transfer::Delivery),
    /// Save stdin as a named, reusable artifact (up to 16 MiB).
    Capture {
        name: String,
        /// Reject malformed JSON before creating a run.
        #[arg(long)]
        check_json: bool,
    },
    /// Run one command in a new directory. No automatic local fallback.
    Run {
        #[command(flatten)]
        start: Start,
        #[arg(long)]
        image: Option<String>,
        #[arg(long)]
        outputs: Vec<PathBuf>,
        #[arg(long)]
        expect: Option<String>,
        /// Expected command status. A nonzero status requires exact stdout via --expect.
        #[arg(long)]
        expect_exit: Option<u8>,
        /// Hold one named resource while this step runs.
        #[arg(long)]
        resource: Option<String>,
        /// Limit only the wait for a named resource, in seconds.
        #[arg(long,requires="resource",value_parser=clap::value_parser!(u64).range(1..))]
        resource_timeout: Option<u64>,
        /// Stop this step after SECONDS of execution. No time limit by default.
        #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// Retain this many bytes at the end of each log stream.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        log_bytes: Option<u64>,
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
        /// Reasoning effort requested from Codex, when supported by the selected model.
        #[arg(long)]
        effort: Option<String>,
        /// Trusted instructions in the source snapshot, in reading order.
        #[arg(long)]
        guidance: Vec<PathBuf>,
        /// Background material in the source snapshot, treated as data.
        #[arg(long)]
        references: Vec<PathBuf>,
        #[arg(long)]
        outputs: Vec<PathBuf>,
        /// Hold one named resource while this step runs.
        #[arg(long)]
        resource: Option<String>,
        /// Limit only the wait for a named resource, in seconds.
        #[arg(long,requires="resource",value_parser=clap::value_parser!(u64).range(1..))]
        resource_timeout: Option<u64>,
        /// Stop this step after SECONDS of execution. No time limit by default.
        #[arg(long, value_name = "SECONDS", value_parser = clap::value_parser!(u64).range(1..))]
        timeout: Option<u64>,
        /// Retain this many bytes at the end of each log stream.
        #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
        log_bytes: Option<u64>,
    },
    /// List selected worker files and optionally compare with a current directory.
    Context {
        id: String,
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Link a pending commit review to this checkout for future drift checks.
        #[arg(long, requires = "repo")]
        track: bool,
    },
    /// Answer a paused recipe step and continue its remaining work.
    Answer {
        id: String,
        step: String,
        answer: String,
        /// Only answer if the review and checkout still match this revision from show.
        #[arg(long)]
        revision: Option<String>,
        /// Hold keeps the question open. Changes requested and decline stop the run.
        #[arg(long, value_enum)]
        decision: Option<Verdict>,
        #[arg(long)]
        detach: bool,
    },
    /// Save a reusable recipe without running or registering it.
    Save(library::Save),
    /// Find saved recipes, team recipes and registered recipes.
    Recipes(library::Find),
    /// Run a file, @name, @name:HASH or @repo/name.
    Apply {
        recipe: PathBuf,
        /// Abort before starting if the recipe differs from the reviewed version.
        #[arg(long)]
        recipe_hash: Option<String>,
        #[arg(long)]
        settings: Option<PathBuf>,
        #[arg(long)]
        event: Option<PathBuf>,
        #[command(flatten)]
        start: Start,
    },
    /// Inspect a recipe without running it.
    Plan {
        recipe: PathBuf,
        #[arg(long)]
        repo: Option<PathBuf>,
        #[arg(long, default_value = "HEAD")]
        at: String,
        #[arg(long)]
        settings: Option<PathBuf>,
    },
    /// Repeat the same frozen inputs under a new ID.
    Repeat {
        id: String,
        /// Retry failed and skipped steps, verifying prior successes for reuse.
        #[arg(long)]
        failed: bool,
        /// Run checks using verified worker outputs from the original run.
        #[arg(long,conflicts_with_all=["failed","agents"])]
        reuse_agents: bool,
        /// List the planned actions and permissions without creating a run.
        #[arg(long, conflicts_with = "detach")]
        dry_run: bool,
        #[arg(long)]
        allow_local: bool,
        #[arg(long, default_value_t = 0)]
        agents: usize,
        #[arg(long)]
        detach: bool,
    },
    /// Serve selected MCP tools on stdin/stdout. One run is always read-only.
    Mcp {
        id: Option<String>,
        /// Comma-separated tool names. Defaults to read. Use --list-tools for choices.
        #[arg(long, value_delimiter = ',')]
        tools: Vec<String>,
        #[arg(long)]
        list_tools: bool,
    },
    /// Serve one request on an SSH channel. Configure a forced command per key.
    Gateway {
        #[arg(long, value_enum, default_value = "viewer")]
        role: gateway::Role,
        #[arg(long, default_value = "guest")]
        actor: String,
    },
    /// Query a controller through an existing SSH host or config alias.
    Remote {
        host: String,
        #[arg(long)]
        ssh_config: Option<PathBuf>,
        #[command(subcommand)]
        request: gateway::Request,
    },
    /// Make a successful, frozen run repeatable by the controller.
    Register {
        name: String,
        id: String,
        #[arg(long)]
        every: Option<u64>,
        #[arg(long)]
        count: Option<u32>,
    },
    /// Pause a registration.
    Pause { name: String },
    /// Enable a paused registration.
    Resume { name: String },
    /// Claim a named job once per request key.
    Dispatch {
        name: String,
        #[arg(long)]
        event: Option<PathBuf>,
        #[arg(long)]
        key: String,
    },
    /// Launch due schedules once. Invoke from an external timer.
    Tick,
    /// Print agent instructions for installation in a host skill directory.
    Skill,
    /// Check which executable names are discoverable without starting them.
    Doctor,
    /// Update a standalone installation, or check the latest release without installing.
    Update {
        #[arg(long)]
        check: bool,
    },
    /// Check snapshots, evidence, references and dispatch receipts without running work.
    VerifyStore {
        /// Restore missing receipts only when a matching registration remains.
        #[arg(long)]
        repair_receipts: bool,
    },
    /// List runs, newest first, 50 per page.
    List {
        #[arg(long, value_parser = clap::value_parser!(u32).range(1..))]
        page: Option<u32>,
        /// Search titles, IDs, questions, failed steps and streams.
        #[arg(long)]
        query: Option<String>,
    },
    /// Durable state changes, oldest first.
    Events { id: String },
    /// Inspect one run or step.
    Show {
        id: String,
        #[arg(long)]
        step: Option<String>,
    },
    /// Wait for a result or a decision.
    Wait {
        id: String,
        #[arg(long, default_value_t = 60)]
        seconds: u64,
    },
    /// Request cancellation.
    Stop { id: String },
    /// Read a step output or log.
    Logs {
        id: String,
        step: String,
        #[arg(default_value = "stdout")]
        file: String,
        #[arg(long, default_value_t = 8192)]
        bytes: u64,
        /// Keep reading the selected stream until the step finishes.
        #[arg(long, short)]
        follow: bool,
    },
    /// Compare two runs by file or stdout.
    Compare {
        left: String,
        right: String,
        #[arg(long, default_value = "run")]
        step: String,
        #[arg(long, default_value = "stdout")]
        file: String,
    },
    /// Print a recipe step with verified artifacts and removal records, excluding logs.
    Pin {
        id: String,
        step: String,
        /// Step ID in the new recipe. Defaults to the original step ID.
        #[arg(long = "as")]
        alias: Option<String>,
    },
    /// Inspect a step's complete artifact set or deliver that exact set to a new directory.
    Bundle {
        id: String,
        step: String,
        #[arg(long, requires = "hash")]
        to: Option<PathBuf>,
        #[arg(long, requires = "to")]
        hash: Option<String>,
    },
    /// Copy a reviewed, verified artifact to a new file.
    Export {
        id: String,
        step: String,
        file: String,
        destination: PathBuf,
        #[arg(long)]
        hash: String,
    },
    /// Remove only step working copies and scratch directories for a finished run.
    Clean { id: String },
    /// Close a lost supervisor record without retrying any steps.
    Recover {
        id: String,
        #[arg(long)]
        confirm_clean: bool,
    },
    /// Manage this home's background service.
    Service {
        #[command(subcommand)]
        command: client::Service,
    },
    /// Open the local dashboard. Use --no-open to print the URL only.
    Dashboard {
        /// Write a static HTML history instead.
        #[arg(long)]
        export: bool,
        /// Link directly to a run.
        #[arg(long, conflicts_with = "export")]
        run: Option<String>,
        #[arg(skip)]
        scope: Option<String>,
        /// Also show team recipes committed under .flowfield/recipes at HEAD.
        #[arg(long)]
        repo: Option<PathBuf>,
        /// Include named project stores under this home.
        #[arg(long, requires = "export")]
        projects: bool,
        /// Rebuild inactive reports before collecting history.
        #[arg(long)]
        refresh: bool,
    },
    /// Export completed native attempts for a workstream, without prompts, paths or logs.
    Usage { stream: String },
    /// Summarize current work, review time and delivery status by workstream.
    Streams,
    /// Group runs across revisions. Supply no IDs to read a workstream.
    Stream { name: String, ids: Vec<String> },
    /// Write the private run report, or a compact summary for handoff.
    Report {
        id: String,
        #[arg(long)]
        summary: bool,
    },
    #[command(hide = true)]
    Drive { id: String },
    #[command(hide = true)]
    Drain {
        file: String,
        limit: u64,
        harness: Option<agent::Harness>,
    },
}
fn summary(home: &Path, r: &Run) -> Value {
    let steps: Vec<_> = r.plan.steps.iter().map(|s| {
        let mut status = if let Some(v) = r.results.get(&s.id) {
            let alert = if v.state == State::Running && s.agent.is_some() {
                let path = engine::directory(home, r).join("steps").join(&s.id);
                logs::live(&path,"stderr",None,4096).ok().and_then(|v|agent::retry_notice(v["text"].as_str()?))
            } else { None };
            let elapsed = if matches!(v.state, State::Running | State::Waiting) {
                now().saturating_sub(v.started_ms)
            } else { v.elapsed_ms };
            json!({
                "state":v.state, "usage":v.usage, "exit":v.exit, "note":alert.unwrap_or(&v.note),
                "elapsed_ms":elapsed, "reused":v.reused, "evidence":v.files,
                "discarded_bytes":v.discarded_bytes, "files":v.files.keys().collect::<Vec<_>>(), "question":s.question,
                "resource":s.resource, "image":s.image, "harness":s.agent.as_ref().map(|a|a.harness)
            })
        } else { json!({"state":"pending","note":""}) };
        if let Some(v) = r.results.get(&s.id) && let Some(wait) = &v.resource_wait {
            let mut detail = json!(wait);
            if v.state == State::Queued {
                detail["elapsed_ms"] = json!(now().saturating_sub(wait.since_ms));
            }
            detail["timeout"] = json!(s.resource_timeout);
            status["resource_wait"] = detail;
        }
        if let (Some(a),Some(o))=(&s.agent,r.results.get(&s.id)){
            status["session"]=session::fields(a,o);
            status["usage"]=json!(o.usage);
        }
        if !s.command.is_empty() || s.agent.is_some() {
            status["timeout"] = json!(s.timeout);
            status["log_bytes"] = json!(s.log_bytes);
            status["resource_timeout"]=json!(s.resource_timeout);
        }
        status["id"] = json!(s.id);
        status["needs"] = json!(s.needs);
        if let Some(code) = s.expect_exit {status["expect_exit"] = json!(code);}
        if !s.removals.is_empty() { status["removals"] = json!(s.removals); }
        if let Some(inputs) = &s.inputs {
            status["inputs"] = json!(inputs);
        }
        if let Some(from) = &s.workspace_from {
            status["workspace_from"] = json!(from);
            status["protect_snapshot"] = json!(s.protect_snapshot);
        }
        status
    }).collect();
    let mut result = json!({
        "id":r.id, "actor":r.actor, "title":r.plan.title, "state":r.state,
        "usage":agent::totals(r), "parent":r.parent, "created_ms":r.created_ms,
        "elapsed_ms":r.ended_ms.unwrap_or_else(now).saturating_sub(r.created_ms),
        "source":r.source, "snapshot":r.snapshot,"recipe_hash":r.recipe_hash, "steps":steps,"decisions":r.decisions,
        "storage":storage::hint(home,r),"pruned_ms":r.pruned_ms,
        "event_hash":r.input.as_ref().map(|v|&v.hash),"budget":r.budget,"policy":r.policy,
        "report":(!r.state.active() && r.pruned_ms.is_none()).then(||engine::directory(home,r).join("report.html"))
    });
    if r.pruned_ms.is_some() {
        for s in result["steps"].as_array_mut().unwrap() {
            s["files"] = json!([]);
            s["evidence"] = json!({});
        }
    }
    if r.state == State::Waiting {
        let status = drift::status(home, r);
        result["revision"] = json!(drift::revision(r, &status).ok());
        if !status.is_null() {
            result["review_source"] = status;
        }
    }
    result
}
/// Keep controller metadata in local reports and explicit audit history.
/// Shared output, titles, questions and logs are still trusted project data.
fn shared_status(mut v: Value) -> Value {
    fn strip(v: &mut Value) {
        let Value::Object(obj) = v else { return };
        obj.remove("report");
        obj.remove("actor");
        // Project-level storage inspection is separate from sharing a single run.
        if let Some(storage) = obj.get_mut("storage").and_then(Value::as_object_mut) {
            storage.remove("available_bytes");
        }
        if let Some(decisions) = obj.get_mut("decisions").and_then(Value::as_array_mut) {
            for d in decisions.iter_mut().filter_map(Value::as_object_mut) {
                d.remove("actor");
                d.remove("reason");
            }
        }
        let Some(Value::Array(steps)) = obj.get_mut("steps") else {
            return;
        };
        for step in steps {
            if step["question"].is_string() {
                match step["state"].as_str() {
                    Some("passed") => step["note"] = json!("Answered"),
                    Some("declined") => step["note"] = json!("Rejected"),
                    _ => {}
                }
            }
        }
    }
    if let Some(rows) = v.as_array_mut() {
        for row in rows {
            strip(row);
        }
    } else {
        strip(&mut v);
    }
    v
}

fn launch(home: &Path, r: Run, detach: bool) -> Result<(Value, bool)> {
    if client::connected(home)? {
        let v = client::request(home, Op::Launch { id: r.id.clone() })
            .with_context(|| format!("check run {} before retrying", r.id))?;
        return client::finish(home, v, detach);
    }
    if detach {
        engine::spawn(home, &r)?;
        Ok((summary(home, &r), true))
    } else {
        eprintln!("Run {}", r.id);
        let r = engine::drive(home, &r.id)?;
        Ok((summary(home, &r), r.state == State::Passed))
    }
}
fn replay_run(
    home: &Path,
    id: &str,
    mode: replay::Mode,
    allow_local: bool,
    agents: usize,
    detach: bool,
    dry_run: bool,
) -> Result<(Value, bool)> {
    let old = load(home, id)?;
    old.require_files()?;
    if old.state == State::Interrupted && !dry_run {
        let receipt: Value = db::get(home, "reconciled", id)?
            .context("reconcile the interrupted run before repeating")?;
        anyhow::ensure!(receipt["run"] == old.id, "invalid reconciliation");
    }
    let plan = replay::plan(home, &old, mode)?;
    if dry_run {
        return Ok((replay::dry_run(home, &old, &plan)?, true));
    }
    launch(
        home,
        engine::create(
            home,
            plan,
            engine::Source::Frozen(&old),
            allow_local,
            agents,
            old.input.as_ref().map(|i| i.data.clone()),
            old.budget.as_deref(),
        )?,
        detach,
    )
}
fn act(home: &Path, action: Action) -> Result<(Value, bool)> {
    let exclusive = matches!(
        action,
        Action::Retention {
            apply: true,
            prune: true,
            ..
        }
    );
    let _guard = db::upgrade::lease(home, "evidence", exclusive)?;
    let value = match action {
        Action::Init { .. } | Action::Migrate { .. } => unreachable!(),
        Action::Validate(args) => return format::validate(&args),
        Action::Schema { kind } => kind.schema()?,
        Action::Project {
            owner,
            keep_days,
            policy,
            containers_only,
            parallel,
            log_bytes,
        } => project::configure(
            home,
            owner,
            keep_days,
            policy,
            containers_only,
            parallel,
            log_bytes,
        )?,
        Action::Storage { id, page } => storage::inspect(home, id.as_deref(), page)?,
        Action::Retention {
            apply,
            prune,
            plan_hash,
        } => project::retention(home, apply, prune, plan_hash.as_deref())?,
        Action::Budget {
            name,
            limit,
            key,
            kind,
        } => project::budget(home, &name, limit, key.as_deref().zip(kind.as_deref()))?,
        Action::Capabilities => runner::capabilities(),
        Action::Route(args) => return runner::route(home, args),
        Action::Queue => runner::queue(home)?,
        Action::Reconcile { id, note } => runner::reconcile(home, &id, &note)?,
        Action::ResumeQueued { id } => {
            let r = engine::drive(home, &id)?;
            return Ok((summary(home, &r), r.state == State::Passed));
        }
        Action::Matrix(args) => return matrix::run(home, args),
        Action::Pack { id, step, hash, to } => transfer::pack(home, &id, &step, &hash, &to)?,
        Action::Import { path, hash } => {
            return launch(home, transfer::import(home, &path, &hash)?, false);
        }
        Action::Delivery(args) => transfer::delivery(home, args)?,
        Action::Capture { name, check_json } => {
            use std::io::{IsTerminal, Read};
            const LIMIT: u64 = 16 * 1024 * 1024;
            anyhow::ensure!(
                !std::io::stdin().is_terminal(),
                "pipe or redirect data into capture"
            );
            let mut data = Vec::new();
            std::io::stdin().take(LIMIT + 1).read_to_end(&mut data)?;
            anyhow::ensure!(
                !data.is_empty() && data.len() as u64 <= LIMIT,
                "expected 1 byte to 16 MiB on stdin"
            );
            if check_json {
                serde_json::from_slice::<Value>(&data).context("invalid JSON input")?;
            }
            return launch(home, engine::capture(home, name, &data)?, false);
        }
        Action::Run {
            start,
            image,
            outputs,
            expect,
            expect_exit,
            timeout,
            resource,
            resource_timeout,
            log_bytes,
            command,
        } => {
            let plan = Plan {
                version: 1,
                title: command[0].clone(),
                description: Default::default(),
                tags: vec![],
                parallel: 1,
                steps: vec![Step {
                    id: "run".into(),
                    command,
                    image,
                    timeout,
                    resource,
                    resource_timeout,
                    log_bytes,
                    outputs,
                    expect,
                    expect_exit,
                    ..Step::default()
                }],
            };
            return launch(
                home,
                engine::create(
                    home,
                    plan,
                    engine::Source::Git(start.repo.as_deref(), &start.at),
                    start.allow_local,
                    start.agents,
                    None,
                    start.budget.as_deref(),
                )?,
                start.detach,
            );
        }
        Action::Context { id, repo, track } => {
            let (mut info, ok) = context::inspect(home, &id, repo.as_deref())?;
            if track {
                let run = load(home, &id)?;
                drift::track(home, &run, repo.as_deref().context("expected --repo")?)?;
                info["review_source"] = drift::status(home, &run);
            }
            return Ok((info, ok));
        }
        Action::Agent {
            start,
            guidance,
            references,
            harness,
            prompt,
            write,
            model,
            effort,
            outputs,
            timeout,
            resource,
            resource_timeout,
            log_bytes,
        } => {
            let plan = Plan {
                version: 1,
                title: format!("{harness:?} assignment"),
                description: Default::default(),
                tags: vec![],
                parallel: 1,
                steps: vec![Step {
                    id: "agent".into(),
                    agent: Some(agent::Agent {
                        harness,
                        guidance,
                        references,
                        prompt,
                        model,
                        effort,
                        write,
                    }),
                    timeout,
                    resource,
                    resource_timeout,
                    log_bytes,
                    outputs,
                    ..Step::default()
                }],
            };
            return launch(
                home,
                engine::create(
                    home,
                    plan,
                    engine::Source::Git(start.repo.as_deref(), &start.at),
                    false,
                    1,
                    None,
                    start.budget.as_deref(),
                )?,
                start.detach,
            );
        }
        Action::Answer {
            id,
            step,
            answer,
            revision,
            decision,
            detach,
        } => {
            if client::connected(home)? {
                let v = client::request(
                    home,
                    Op::Answer {
                        id,
                        step,
                        reason: answer,
                        decision,
                        revision,
                    },
                )?;
                return client::finish(home, v, detach);
            }
            let r = engine::answer(home, &id, &step, &answer, decision, revision.as_deref())?;
            if r.state == State::Waiting {
                return Ok((summary(home, &r), false));
            }
            return launch(home, r, detach);
        }
        Action::Recipes(mut f)
            if f.repo.is_none() && !f.registered && checkout::source(home).is_some() =>
        {
            f.repo = checkout::source(home);
            json!(library::find(home, &f)?)
        }
        Action::Recipes(f) if f.repo.is_none() => client::request(home, Op::Recipes { find: f })?,
        Action::Recipes(f) => json!(library::find(home, &f)?),
        Action::Save(a) => library::preserve(home, a)?,
        Action::Plan {
            recipe,
            settings,
            repo,
            at,
        } => {
            let (p, _) =
                library::resolve(home, &recipe, settings.as_deref(), repo.as_deref(), &at)?;
            json!(p)
        }
        Action::Apply {
            recipe,
            recipe_hash,
            start,
            settings,
            event,
        } => {
            let local = checkout::source(home);
            let (plan, at) = library::resolve(
                home,
                &recipe,
                settings.as_deref(),
                start.repo.as_deref(),
                &start.at,
            )?;
            if let Some(expected) = recipe_hash {
                anyhow::ensure!(
                    library::hash_plan(&plan)? == expected,
                    "recipe changed since review"
                );
            }
            return launch(
                home,
                engine::create(
                    home,
                    plan,
                    engine::Source::Git(
                        start.repo.as_deref().or_else(|| {
                            recipe
                                .to_str()
                                .filter(|s| s.starts_with("@repo/"))
                                .and(local.as_deref())
                        }),
                        &at,
                    ),
                    start.allow_local,
                    start.agents,
                    intake::read(event.as_deref())?,
                    start.budget.as_deref(),
                )?,
                start.detach,
            );
        }
        Action::Repeat {
            id,
            allow_local,
            agents,
            detach,
            failed,
            reuse_agents,
            dry_run,
        } => {
            let mode = if reuse_agents {
                replay::Mode::Recheck
            } else if failed {
                replay::Mode::Failed
            } else {
                replay::Mode::All
            };
            return replay_run(home, &id, mode, allow_local, agents, detach, dry_run);
        }
        Action::Drain { .. } => unreachable!(),
        Action::Drive { id } => {
            let r = engine::drive(home, &id)?;
            summary(home, &r)
        }
        Action::Register {
            name,
            id,
            every,
            count,
        } => catalog::register(home, &name, &id, every, count)?,
        Action::Dispatch { name, key, event } => client::request(
            home,
            Op::Dispatch {
                name,
                key,
                event: intake::read(event.as_deref())?,
            },
        )?,
        Action::Pause { name } => client::request(home, Op::Pause { name, paused: true })?,
        Action::Resume { name } => client::request(
            home,
            Op::Pause {
                name,
                paused: false,
            },
        )?,
        Action::Tick => catalog::tick(home)?,
        Action::Remote {
            host,
            ssh_config,
            request,
        } => gateway::remote(&host, ssh_config.as_deref(), request)?,
        Action::Gateway { .. } | Action::Mcp { .. } | Action::Update { .. } => unreachable!(),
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
            json!({"version":env!("CARGO_PKG_VERSION"),"home":home,"executables":found,"recipe_version":format::VERSION,"store_version":db::VERSION,"settings_version":format::VERSION,"repo":checkout::source(home),"update":update::cached()})
        }
        Action::VerifyStore { repair_receipts } => return verify::store(home, repair_receipts),
        Action::List { page, query } => client::request(home, Op::List { page, query })?,
        Action::Events { id } => json!(load(home, &id)?.events),
        Action::Show { id, step: None } => client::request(home, Op::Show { id })?,
        Action::Show {
            id,
            step: Some(step),
        } => {
            let detail = client::request(home, Op::Detail { id: id.clone() })?;
            let i = detail["steps"]
                .as_array()
                .context("steps")?
                .iter()
                .position(|s| s["id"] == step)
                .context("unknown step")?;
            json!({"run":id,"definition":detail["plan"]["steps"][i],"result":detail["steps"][i]})
        }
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
        Action::Stop { id } => client::request(home, Op::Stop { id })?,
        Action::Logs {
            id,
            step,
            file,
            bytes,
            ..
        } => {
            let r = load(home, &id)?;
            let d = engine::directory(home, &r);
            name(&step)?;
            if matches!(file.as_str(), "stdout" | "stderr") {
                logs::tail(home, &id, &step, &file, None, bytes)?["text"].take()
            } else {
                let path = artifact_path(&d, &r, &step, &file)?;
                Value::String(log_text(&path, bytes.min(1_048_576))?)
            }
        }
        Action::Recover { id, confirm_clean } => {
            summary(home, &maintenance::recover(home, &id, confirm_clean)?)
        }
        Action::Pin { id, step, alias } => maintenance::pin(home, &id, &step, alias.as_deref())?,
        Action::Bundle { id, step, to, hash } => {
            if to.is_none() {
                maintenance::inspect(home, &id, &step)?
            } else {
                maintenance::bundle(home, &id, &step, to.as_deref(), hash.as_deref())?
            }
        }
        Action::Export {
            id,
            step,
            file,
            destination,
            hash,
        } => maintenance::export(home, &id, &step, &file, &hash, &destination)?,
        Action::Clean { id } => maintenance::clean(home, &id)?,
        Action::Service { .. } => unreachable!(),
        Action::Dashboard {
            export: _,
            run: _,
            projects,
            refresh,
            repo,
            scope,
        } => {
            json!(dashboard::build(
                home,
                projects,
                refresh,
                repo.as_deref(),
                scope.as_deref()
            )?)
        }
        Action::Usage { stream } => stream::ledger(home, &stream)?,
        Action::Streams => client::request(home, Op::Streams)?,
        Action::Stream { name, ids } => stream::show(home, &name, &ids)?,
        Action::Report { id, summary: brief } => {
            load(home, &id)?.require_files()?;
            let r = load(home, &id)?;
            let d = engine::directory(home, &r);
            let _guard = lock(&d.join("owner"))?.context("use show for live runs")?;
            if brief {
                let dest = d.join("summary.html");
                atomic(&dest, report::brief(&load(home, &id)?).as_bytes())?;
                json!(dest)
            } else {
                report::render(&d, &load(home, &id)?)?;
                json!(d.join("report.html"))
            }
        }
        Action::Compare {
            left,
            right,
            step,
            file,
        } => {
            let a = load(home, &left)?;
            let b = load(home, &right)?;
            for r in [&a, &b] {
                anyhow::ensure!(
                    !r.results
                        .get(&step)
                        .is_some_and(|o| o.discarded_bytes.contains_key(&file)),
                    "incomplete log. Compare declared files instead"
                );
            }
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
    let mut action = cli.action.unwrap_or(Action::Dashboard {
        export: false,
        run: None,
        scope: None,
        repo: None,
        projects: false,
        refresh: false,
    });
    anyhow::ensure!(
        !cli.no_open || matches!(action, Action::Dashboard { export: false, .. }),
        "--no-open applies to the live dashboard"
    );
    let _installation = update::lease(matches!(action, Action::Update { check: false }))?;
    if let Action::Init { repo } = &action {
        let v = checkout::init(repo)?;
        if cli.json {
            println!("{v}")
        } else {
            println!(
                "Local store: {}\nRecipes: {}\nCommit .flowfield/.gitignore to share this setup.",
                v["home"].as_str().unwrap(),
                v["recipes"].as_str().unwrap()
            );
            if cli.home.is_some() {
                eprintln!("An explicit home overrides this store.")
            }
        }
        return Ok(ExitCode::SUCCESS);
    }
    if let Action::Schema { kind } = &action {
        println!("{}", serde_json::to_string_pretty(&kind.schema()?)?);
        return Ok(ExitCode::SUCCESS);
    }
    if let Action::Validate(args) = &action {
        let (report, ok) = format::validate(args)?;
        if cli.json {
            println!("{report}")
        } else {
            println!("{}", serde_json::to_string_pretty(&report)?)
        }
        return Ok(if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        });
    }
    if let Action::Drain {
        file,
        limit,
        harness,
    } = action
    {
        logs::drain(&file, limit, harness)?;
        return Ok(ExitCode::SUCCESS);
    }
    if let Action::Update { check } = action {
        update::run(check, cli.json)?;
        return Ok(ExitCode::SUCCESS);
    }
    if !cli.json
        && matches!(
            action,
            Action::Doctor
                | Action::List { .. }
                | Action::Show { .. }
                | Action::Run { .. }
                | Action::Apply { .. }
                | Action::Agent { .. }
        )
    {
        update::notify();
    }
    let mut home = match cli.home {
        Some(p) => p,
        None => match checkout::discover()? {
            Some(dir) => dir,
            None => {
                PathBuf::from(std::env::var_os("HOME").context("set --home")?).join(".flowfield")
            }
        },
    };
    if home.as_os_str().is_empty() {
        bail!("empty home")
    }
    anyhow::ensure!(
        !home.join("workspace.sqlite3").try_exists()?,
        "earlier Flowfield workspace detected. Keep it intact and choose another directory with FLOWFIELD_HOME or --home"
    );
    if let Action::Migrate { check } = action {
        anyhow::ensure!(
            cli.project.is_none(),
            "migration applies to all projects. Omit --project"
        );
        let v = db::upgrade::run(&home.canonicalize()?, check)?;
        if cli.json {
            println!("{v}")
        } else {
            println!("{}", serde_json::to_string_pretty(&v)?)
        }
        return Ok(ExitCode::SUCCESS);
    }
    let root = home.clone();
    if let Some(project) = cli.project.clone() {
        anyhow::ensure!(
            !matches!(action, Action::Dashboard { projects: true, .. }),
            "choose --project NAME or --projects"
        );
        anyhow::ensure!(
            !matches!(action, Action::Remote { .. }),
            "select the team project through its SSH alias"
        );
        name(&project)?;
        anyhow::ensure!(
            project == project.to_ascii_lowercase(),
            "use a lowercase project name"
        );
        if let Action::Dashboard { scope, .. } = &mut action {
            *scope = Some(project.clone());
        }
        home = home.join("projects").join(project);
    }
    if !matches!(action, Action::VerifyStore { .. }) {
        for k in ["runs", "locks"] {
            fs::create_dir_all(root.join(k))?;
            fs::create_dir_all(home.join(k))?;
        }
    }
    let home = home.canonicalize()?;
    if let Some(project) = cli.project.as_deref() {
        anyhow::ensure!(
            control::project(&root.canonicalize()?, Some(project))? == home,
            "project path changed"
        );
    }
    // Status and shutdown must remain available even if the store is unavailable.
    let management = matches!(
        action,
        Action::Service {
            command: client::Service::Stop | client::Service::Status
        }
    );
    let _database = if !management && root.join("locks").is_dir() {
        Some(db::upgrade::lease(&root, "database", false)?)
    } else {
        None
    };
    if !management
        && let Err(e) = db::initialize(&root, &home, matches!(action, Action::VerifyStore { .. }))
    {
        if matches!(action, Action::VerifyStore { .. }) {
            if cli.json {
                println!("{}", json!({"issues":[e.to_string()],"repaired":0}));
            } else {
                eprintln!("{e:#}");
            }
            return Ok(ExitCode::FAILURE);
        }
        return Err(e);
    }
    match &action {
        Action::Service { command } => {
            anyhow::ensure!(
                cli.project.is_none(),
                "the service manages the whole home. Omit --project"
            );
            let v = client::manage(&home, command)?;
            if cli.json {
                println!("{v}")
            } else if v["running"] == true {
                println!(
                    "Running  {}   PID {}",
                    v["url"].as_str().unwrap_or_default(),
                    v["pid"]
                )
            } else if !v.is_null() {
                println!("Stopped")
            }
            return Ok(ExitCode::SUCCESS);
        }
        Action::Dashboard {
            export: false,
            run,
            refresh,
            repo,
            ..
        } => {
            anyhow::ensure!(
                !*refresh && repo.is_none(),
                "--refresh and --repo require dashboard --export"
            );
            if let Some(id) = run {
                load(&home, id)?;
            }
            let link = client::dashboard(
                &root.canonicalize()?,
                cli.project.as_deref(),
                run.as_deref(),
            )?;
            if cli.json {
                println!("{}", json!(link))
            } else {
                println!("{link}");
                if !cli.no_open {
                    client::open_browser(&link);
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        Action::Gateway { role, actor } => {
            gateway::serve(&home, *role, actor)?;
            return Ok(ExitCode::SUCCESS);
        }
        Action::Logs {
            id,
            step,
            file,
            bytes,
            follow,
        } if matches!(file.as_str(), "stdout" | "stderr") || *follow => {
            use std::io::Write;
            let mut cursor = None;
            loop {
                let value = client::request(
                    &home,
                    control::Action::LogTail {
                        id: id.clone(),
                        step: step.clone(),
                        file: file.clone(),
                        cursor,
                        bytes: *bytes,
                    },
                )?;
                let text = value["text"].as_str().context("log response")?;
                let skipped = value["skipped_bytes"].as_u64().unwrap_or_default();
                if cli.json && *follow {
                    if cursor.is_none() || !text.is_empty() || value["done"] == true {
                        println!("{value}");
                    }
                } else if cli.json {
                    println!(
                        "{}",
                        json!(if skipped > 0 {
                            format!("... tail only ...\n{text}")
                        } else {
                            text.to_string()
                        })
                    )
                } else {
                    if skipped > 0 {
                        eprintln!("... {skipped} earlier bytes omitted ...");
                    }
                    print!("{text}");
                }
                std::io::stdout().flush()?;
                if !*follow || value["done"] == true {
                    break;
                }
                cursor = value["cursor"].as_u64();
                if text.len() < *bytes as usize {
                    std::thread::sleep(Duration::from_millis(250));
                }
            }
            return Ok(ExitCode::SUCCESS);
        }
        Action::Mcp {
            id,
            tools,
            list_tools,
        } => {
            mcp::serve(&home, id.as_deref(), tools, *list_tools, cli.json)?;
            return Ok(ExitCode::SUCCESS);
        }
        _ => {}
    }
    let list = if let Action::List { page, .. } = action {
        Some(page.unwrap_or(1))
    } else {
        None
    };
    let sizes = matches!(action, Action::Storage { .. });
    let recipes = matches!(action, Action::Recipes(_));
    let (v, ok) = act(&home, action)?;
    if cli.json {
        println!("{v}")
    } else if let Some(page) = list {
        let rows = v.as_array().context("runs")?;
        if rows.is_empty() {
            println!(
                "{}",
                if page == 1 {
                    "No runs yet."
                } else {
                    "No more runs."
                }
            )
        }
        for row in rows {
            println!(
                "{}  {:11}  {}",
                row["id"].as_str().unwrap_or_default(),
                row["state"].as_str().unwrap_or_default(),
                row["title"].as_str().unwrap_or_default().escape_debug()
            )
        }
        if rows.len() == 50 {
            eprintln!(
                "Next page: flowfield list --page {}",
                page.saturating_add(1)
            );
        }
    } else if sizes {
        storage::display(&v);
    } else if recipes {
        let rows = v.as_array().context("recipe list")?;
        if rows.is_empty() {
            println!("No recipes matched. Try flowfield recipes --examples or add --repo PATH.");
        }
        for row in rows {
            let label = row["reference"]
                .as_str()
                .unwrap_or_else(|| row["name"].as_str().unwrap_or_default());
            let reference = if row["current"] == true {
                label.split(':').next().unwrap_or(label)
            } else {
                label
            };
            println!(
                "{}  {}  {}",
                reference.escape_debug(),
                row["source"].as_str().unwrap_or_default(),
                row["title"].as_str().unwrap_or_default().escape_debug()
            );
            if let Some(error) = row["error"].as_str() {
                eprintln!("  {}", error.escape_debug());
                continue;
            }
            if let Some(text) = row["description"].as_str().filter(|s| !s.is_empty()) {
                println!("  {}", text.escape_debug());
            }
            println!(
                "  {} steps · {} workers · {}  {}",
                row["steps"].as_array().map_or(0, Vec::len),
                row["agents"],
                if row["host"] == true {
                    "host commands"
                } else {
                    "no host commands"
                },
                row["hash"].as_str().unwrap_or_default()
            );
        }
    } else if let Some(s) = v.as_str() {
        if s.ends_with('\n') {
            print!("{s}")
        } else {
            println!("{s}")
        }
    } else if let Some(state) = v.get("state").filter(|_| v.get("steps").is_some()) {
        println!(
            "{}   {}   {} ms",
            v["id"].as_str().context("invalid response")?,
            state.as_str().context("invalid response")?,
            v["elapsed_ms"]
        );
        if let Some(message) = v["review_source"]["warning"].as_str() {
            println!("Warning   {message}");
        }
        for step in v["steps"].as_array().context("invalid step list")? {
            println!(
                "  {}   {}   {}",
                step["id"].as_str().context("invalid response")?,
                step["state"].as_str().context("invalid response")?,
                step["note"].as_str().unwrap_or("")
            );
            if let Some(ms) = step["resource_wait"]["elapsed_ms"].as_u64() {
                println!("    Resource wait   {ms} ms");
            }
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
// A launching process can accidentally pass unrelated pipe writers. If a
// supervisor inherits one, the other caller waits for EOF until the job ends.
// Restrict inheritance before starting any threads or child processes.
fn isolate_descriptors() {
    #[cfg(target_os = "linux")]
    let dir = "/proc/self/fd";
    #[cfg(not(target_os = "linux"))]
    let dir = "/dev/fd";
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if let Ok(fd) = entry.file_name().to_string_lossy().parse::<libc::c_int>()
                && fd > 2
            {
                // SAFETY: F_SETFD takes an integer flag and neither closes the
                // descriptor nor changes the parent's descriptor flags.
                unsafe {
                    libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
                }
            }
        }
    }
}
fn main() -> ExitCode {
    isolate_descriptors();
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
