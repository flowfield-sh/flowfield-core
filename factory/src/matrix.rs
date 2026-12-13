use crate::{engine, intake, library, model::*, stream};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(clap::Args)]
pub struct Matrix {
    recipe: PathBuf,
    #[arg(long)]
    repo: PathBuf,
    #[arg(long)]
    stream: String,
    #[arg(long, required = true)]
    at: Vec<String>,
    /// A tracked file that must exist for the test to apply.
    #[arg(long)]
    requires_file: Vec<PathBuf>,
    #[arg(long)]
    settings: Option<PathBuf>,
    #[arg(long)]
    event: Option<PathBuf>,
    #[arg(long)]
    allow_local: bool,
    #[arg(long)]
    budget: Option<String>,
}

fn git(repo: &Path, args: &[&str]) -> Result<Vec<u8>> {
    let output = Command::new("git").args(args).current_dir(repo).output()?;
    ensure!(
        output.status.success(),
        "cannot resolve target or inspect its files"
    );
    Ok(output.stdout)
}

pub fn run(home: &Path, args: Matrix) -> Result<(Value, bool)> {
    name(&args.stream)?;
    ensure!(
        (1..=16).contains(&args.at.len()),
        "choose 1 to 16 target revisions"
    );
    let (mut plan, _) =
        library::resolve(home, &args.recipe, args.settings.as_deref(), None, "HEAD")?;
    let event = intake::read(args.event.as_deref())?;
    intake::bind(&plan, event.clone())?;
    plan.check(args.allow_local)?;
    ensure!(
        plan.steps
            .iter()
            .all(|s| s.agent.is_none() && s.question.is_none()),
        "matrix accepts checks without native sessions or questions"
    );
    crate::runner::preflight(&plan)?;
    ensure!(
        git(&args.repo, &["rev-parse", "--show-prefix"])?
            .trim_ascii()
            .is_empty(),
        "choose a repository root"
    );
    for p in &args.requires_file {
        relative(p)?;
    }
    let mut targets = vec![];
    let mut seen = HashSet::new();
    // Resolve every ref before any command starts. Never run one revision twice
    // under two names or follow a branch as it moves during a comparison.
    for target in &args.at {
        let sha = String::from_utf8(git(
            &args.repo,
            &[
                "rev-parse",
                "--verify",
                "--end-of-options",
                &format!("{target}^{{commit}}"),
            ],
        )?)?
        .trim()
        .to_owned();
        ensure!(seen.insert(sha.clone()), "duplicate matrix commit");
        let mut missing = vec![];
        if !args.requires_file.is_empty() {
            let files = git(&args.repo, &["ls-tree", "--name-only", "-rz", &sha])?;
            for path in &args.requires_file {
                if !files
                    .split(|b| *b == 0)
                    .any(|p| p == path.as_os_str().as_encoded_bytes())
                {
                    missing.push(path);
                }
            }
        }
        targets.push((target, sha, missing));
    }
    let title = plan.title.clone();
    let mut rows = vec![];
    let mut ok = true;
    let mut tested = 0;
    for (target, sha, missing) in targets {
        if !missing.is_empty() {
            rows.push(
                json!({"target":target,"revision":sha,"state":"inapplicable","missing":missing}),
            );
            continue;
        }
        plan.title = format!("{title} · {target}");
        let r = engine::create(
            home,
            plan.clone(),
            engine::Source::Git(Some(&args.repo), &sha),
            args.allow_local,
            0,
            event.clone(),
            args.budget.as_deref(),
        )
        .with_context(|| format!("prepare {target}"))?;
        let result = engine::drive(home, &r.id)?;
        stream::group(home, &args.stream, std::slice::from_ref(&r.id))?;
        tested += 1;
        ok &= result.state == State::Passed;
        rows.push(json!({"target":target,"revision":sha,"state":result.state,"id":r.id,"report":engine::directory(home,&r).join("report.html")}));
    }
    Ok((
        json!({"stream":args.stream,"targets":rows,"tested":tested}),
        ok && tested > 0,
    ))
}
