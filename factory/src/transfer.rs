//! A package is bounded data with explicit provenance. It never contains a command.
use crate::{engine, intake, maintenance, model::*, project, store::*};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};
const LIMIT: u64 = 64 * 1024 * 1024;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    version: u32,
    run: String,
    step: String,
    source: String,
    snapshot: String,
    review: String,
    content: String,
    files: BTreeMap<String, String>,
    removals: BTreeMap<String, String>,
}
fn digest(bytes: &[u8]) -> String {
    blake3::hash(bytes).to_hex().to_string()
}

pub fn pack(home: &Path, id: &str, step: &str, expected: &str, to: &Path) -> Result<Value> {
    let run = load(home, id)?;
    project::current(home, &run)?;
    let bundle = maintenance::bundle(home, id, step, None, None)?;
    ensure!(
        bundle["hash"] == expected,
        "review the selected bundle first"
    );
    let mut files = BTreeMap::new();
    let mut total = 0;
    for (path, a) in bundle["files"].as_object().context("missing file list")? {
        let file = artifact_path(
            &engine::directory(home, &run),
            &run,
            step,
            &format!("artifacts/{path}"),
        )?;
        total += file.metadata()?.len();
        ensure!(total <= LIMIT, "file set exceeds 64 MiB");
        let mut data = Vec::new();
        File::open(&file)?
            .take(a["bytes"].as_u64().context("file size")? + 1)
            .read_to_end(&mut data)?;
        ensure!(digest(&data) == a["hash"], "changed package file");
        files.insert(path.clone(), STANDARD.encode(data));
    }
    let package = Package {
        version: 1,
        run: id.into(),
        step: step.into(),
        source: run.source,
        snapshot: run.snapshot,
        review: expected.into(),
        content: bundle["content_hash"]
            .as_str()
            .context("content hash")?
            .into(),
        files,
        removals: serde_json::from_value(bundle["removals"].clone())?,
    };
    let bytes = serde_json::to_vec(&package)?;
    ensure!(bytes.len() <= 96 * 1024 * 1024, "oversized package");
    let hash = digest(&bytes);
    maintenance::write_new(to, &hash, bytes.as_slice())?;
    Ok(json!({"path":to,"package_hash":hash,"content_hash":package.content,"run":id,"step":step}))
}

pub fn import(home: &Path, path: &Path, expected: &str) -> Result<Run> {
    let mut bytes = Vec::new();
    File::open(path)?
        .take(96 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= 96 * 1024 * 1024 && digest(&bytes) == expected,
        "package size or hash mismatch"
    );
    let p: Package = serde_json::from_slice(&bytes)?;
    name(&p.run)?;
    name(&p.step)?;
    ensure!(
        p.version == 1 && p.run.len() == 32 && p.run.bytes().all(|c| c.is_ascii_hexdigit()),
        "invalid origin"
    );
    let valid = |s: &str| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit());
    ensure!(
        valid(&p.snapshot) && p.removals.values().all(|v| valid(v)),
        "invalid package metadata"
    );
    let mut originals = BTreeMap::new();
    let mut files = BTreeMap::new();
    let mut total = 0;
    for (path, encoded) in &p.files {
        let data = STANDARD.decode(encoded)?;
        total += data.len() as u64;
        ensure!(total <= LIMIT, "file set exceeds 64 MiB");
        originals.insert(
            path.clone(),
            Artifact {
                hash: digest(&data),
                bytes: data.len() as u64,
            },
        );
        files.insert(path.clone(), data);
    }
    let review = if p.removals.is_empty() {
        serde_json::to_vec(&("bundle-v1", &p.run, &p.step, &originals))?
    } else {
        serde_json::to_vec(&("bundle-v2", &p.run, &p.step, &originals, &p.removals))?
    };
    ensure!(
        digest(&review) == p.review
            && digest(&serde_json::to_vec(&(
                "bundle-content-v1",
                &originals,
                &p.removals
            ))?) == p.content,
        "inconsistent package manifest"
    );
    let origin = format!(
        "package {expected} from {}/{} snapshot {}",
        p.run, p.step, p.snapshot
    );
    engine::import(home, origin, files, p.removals)
}

#[derive(clap::Args)]
pub struct Delivery {
    id: String,
    step: String,
    #[arg(long)]
    hash: String,
    #[arg(long)]
    key: String,
    #[arg(long)]
    destination: String,
    /// A fresh read of the originating issue, including its revision.
    #[arg(long)]
    current_event: PathBuf,
    /// Optional Git root whose HEAD must still match this run.
    #[arg(long)]
    repo: Option<PathBuf>,
    /// Record the external result only after confirming it exists.
    #[arg(long)]
    confirm: Option<String>,
}
pub fn delivery(home: &Path, a: Delivery) -> Result<Value> {
    name(&a.key)?;
    ensure!(
        !a.destination.trim().is_empty() && a.destination.len() <= 512,
        "specify a destination"
    );
    let dir = home.join("deliveries");
    fs::create_dir_all(&dir)?;
    let _guard =
        lock(&home.join("locks").join(format!("delivery.{}", a.key)))?.context("delivery busy")?;
    let path = dir.join(format!("{}.json", a.key));
    let run = load(home, &a.id)?;
    let input = run
        .input
        .as_ref()
        .context("delivery needs a run with an event")?;
    let binding = json!({"run":a.id,"step":a.step,"review":a.hash,"destination":a.destination,"event_hash":input.hash});
    if path.try_exists()? {
        let mut receipt: Value = read(&path)?;
        ensure!(
            receipt["binding"] == binding,
            "key already bound to a different delivery"
        );
        if let Some(note) = a.confirm {
            ensure!(
                !note.trim().is_empty() && note.len() <= 1024,
                "record a short external result"
            );
            ensure!(
                receipt["result"].is_null() || receipt["result"] == note,
                "result already recorded"
            );
            receipt["result"] = json!(note);
            save(&path, &receipt)?;
            crate::store::changed(home);
        }
        return Ok(json!({"reserved":false,"receipt":receipt}));
    }
    ensure!(
        a.confirm.is_none(),
        "reserve a delivery before confirmation"
    );
    project::current(home, &run)?;
    let fresh = intake::read(Some(&a.current_event))?.context("missing event")?;
    ensure!(
        fresh == input.data,
        "event revision changed. Reassess before delivery"
    );
    if let Some(repo) = a.repo {
        let out = std::process::Command::new("git")
            .current_dir(repo)
            .args(["rev-parse", "--verify", "HEAD"])
            .output()?;
        ensure!(
            out.status.success() && String::from_utf8(out.stdout)?.trim() == run.source,
            "target revision changed"
        );
    }
    ensure!(
        maintenance::bundle(home, &a.id, &a.step, None, None)?["hash"] == a.hash,
        "review hash mismatch"
    );
    let receipt = json!({"binding":binding,"at_ms":now(),"result":null});
    save(&path, &receipt)?;
    crate::store::changed(home);
    Ok(json!({"reserved":true,"receipt":receipt}))
}

pub fn verify_receipt(home: &Path, path: &Path) -> Result<()> {
    ensure!(
        path.symlink_metadata()?.is_file(),
        "expected a regular receipt"
    );
    let receipt: Value = read(path)?;
    let binding = &receipt["binding"];
    let id = binding["run"].as_str().context("missing delivery run")?;
    let step = binding["step"].as_str().context("missing delivery step")?;
    let r = load(home, id)?;
    ensure!(
        binding["event_hash"] == r.input.context("missing input")?.hash
            && binding["review"] == maintenance::bundle(home, id, step, None, None)?["hash"]
            && binding["destination"].is_string(),
        "invalid receipt binding"
    );
    Ok(())
}
