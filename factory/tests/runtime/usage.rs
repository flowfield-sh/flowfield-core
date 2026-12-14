use super::*;
use std::os::unix::fs::PermissionsExt;

#[test]
fn requested_and_reported_settings_are_independent() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let bin = d.join("codex");
    fs::write(&bin,r#"#!/bin/sh
set -eu
if [ "$1" = "--version" ]; then echo 'codex-cli 12.3.4';exit 0; fi
case "$*" in *'model_reasoning_effort="medium"'*'--model planned'*) ;; *) exit 6;; esac
echo '{"type":"thread.started","model":"gpt-6.2-sol","reasoning_effort":"low"}'
echo '{"type":"item.completed","item":{"type":"agent_message","text":"hidden-output","model":"invented"}}'
echo '{"type":"turn.completed","usage":{"input_tokens":170,"cached_input_tokens":155,"output_tokens":31,"reasoning_output_tokens":4,"total_cost_usd":0}}'
"#).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
    let proc = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(d)
        .args([
            "--json",
            "agent",
            "codex",
            "private-assignment",
            "--model",
            "planned",
            "--effort",
            "medium",
        ])
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(d.to_path_buf())
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .output()
        .unwrap();
    assert!(proc.status.success(), "{proc:?}");
    let r: Value = serde_json::from_slice(&proc.stdout).unwrap();
    let id = r["id"].as_str().unwrap();
    let s = &r["steps"][0]["session"];
    assert_eq!(s["harness_version"], "12.3.4");
    assert_eq!(s["requested_model"], "planned");
    assert_eq!(s["reported_models"], json!(["gpt-6.2-sol"]));
    assert_eq!(s["requested_effort"], "medium");
    assert_eq!(s["reported_efforts"], json!(["low"]));
    assert_eq!(s["reasoning_output_tokens"], 4);
    assert_eq!(r["usage"]["tokens"], 201);
    assert_eq!(r["usage"]["reported_usd"], 0.);
    assert_eq!(s["api_estimate"]["source"], "reported");
    assert_eq!(s["api_estimate"]["usd"], 0.0003555);
    assert_eq!(r["usage"]["api_estimate_usd"], s["api_estimate"]["usd"]);
    assert_eq!(r["usage"]["estimated"], 1);
    assert!(r["steps"][0]["timeout"].is_null());
    let repeated = ff(d, &["repeat", id, "--reuse-agents"], 0);
    ff(d, &["list"], 0);
    let db = rusqlite::Connection::open(d.join("history.sqlite3")).unwrap();
    let totals: (usize, u64, u64, f64, f64) = db
        .query_row(
            "select count(*),sum(tokens),sum(cached),sum(estimated),sum(reported) from attempts",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .unwrap();
    assert_eq!(totals, (1, 201, 155, 0.0003555, 0.0));
    drop(db);
    for name in ["alpha", "beta"] {
        ff(
            d,
            &["stream", name, id, repeated["id"].as_str().unwrap()],
            0,
        );
    }
    let ledger = ff(d, &["usage", "alpha"], 0);
    assert_eq!(ledger["events"].as_array().unwrap().len(), 1);
    assert_eq!(ledger["events"][0]["model"], "planned");
    assert_eq!(ledger["events"][0]["api_estimate"], s["api_estimate"]);
    assert_eq!(
        ledger["events"][0]["reported_models"],
        json!(["gpt-6.2-sol"])
    );
    let html = fs::read_to_string(
        ff(d, &["dashboard", "--export", "--refresh"], 0)
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert!(html.contains("gpt-6.2-sol") && html.contains("planned"));
    assert_eq!(html.matches("12.3.4").count(), 1);
    assert!(!html.contains("hidden-output") && !html.contains("private-assignment"));
    let p = recipe(
        d,
        json!({"version":1,"title":"invalid","steps":[{"id":"task","agent":{"harness":"pi","prompt":"n","effort":"low"}}]}),
    );
    ff(d, &["plan", &p], 2);
    let p = recipe(
        d,
        json!({"version":1,"title":"invalid","steps":[{"id":"task","agent":{"harness":"codex","prompt":"n","effort":"unknown"}}]}),
    );
    ff(d, &["plan", &p], 2);
}

#[test]
fn dashboard_escapes_history_and_keeps_projects_separate() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"</template><script>untrusted()</script>","steps":[{"id":"review","question":"Should we keep this?"}]}),
    );
    let r = ff(d, &["--project", "demo", "apply", &p], 3);
    let id = r["id"].as_str().unwrap();
    let path = ff(d, &["dashboard", "--export"], 0);
    let html = || fs::read_to_string(path.as_str().unwrap()).unwrap();
    assert!(!html().contains(id));
    ff(d, &["dashboard", "--export", "--projects", "--refresh"], 0);
    let page = html();
    assert!(page.contains(&format!("projects/demo/runs/{id}/report.html")));
    assert!(page.contains("Should we keep this?") && page.contains("&lt;/template&gt;"));
    assert_eq!(page.matches("<script>").count(), 1);
    assert!(!page.contains("<script>untrusted"));
    ff(
        d,
        &["--project", "demo", "dashboard", "--export", "--projects"],
        2,
    );
}

#[test]
fn review_hash_precedes_delivery_authority() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"files","steps":[
            {"id":"make","command":["sh","-c","echo sample > a"],"outputs":["a"]},
            {"id":"review","needs":["make"],"question":"Keep it?"}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    let m = ff(d, &["bundle", id, "make"], 0);
    assert_eq!(m["state"], "waiting");
    let dest = d.join("result");
    let hash = m["hash"].as_str().unwrap();
    let args = [
        "bundle",
        id,
        "make",
        "--to",
        dest.to_str().unwrap(),
        "--hash",
        hash,
    ];
    ff(d, &args, 2);
    ff(
        d,
        &[
            "pack",
            id,
            "make",
            "--to",
            dest.to_str().unwrap(),
            "--hash",
            hash,
        ],
        2,
    );
    ff(d, &["pin", id, "make"], 2);
    assert!(!dest.exists());
    ff(d, &["answer", id, "review", "accepted"], 0);
    assert_eq!(ff(d, &args, 0)["hash"], hash);
}
