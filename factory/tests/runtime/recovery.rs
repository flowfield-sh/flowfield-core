use super::{ff, recipe};
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn stale_review_cannot_consume_an_answer_or_run_the_next_step() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let delivered = d.join("sent");
    let p = recipe(
        d,
        json!({"version":1,"title":"Review","steps":[
            {"id":"build","command":["sh","-ec","echo v1 > out"],"outputs":["out"]},
            {"id":"review","question":"Keep this version?", "needs":["build"]},
            {"id":"ship","needs":["review"],"command":["touch",delivered]}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    let dir = d.join("runs").join(id);
    let answer = ["answer", id, "review", "yes"];
    for (file, previous) in [
        ("steps/build/files/artifacts/out", Some("v1\n")),
        ("steps/build/files/stderr", Some("")),
        ("source/extra", None),
    ] {
        let f = dir.join(file);
        fs::write(&f, "modified").unwrap();
        ff(d, &answer, 2);
        assert!(!delivered.exists() && !dir.join("steps/review/files/stdout").exists());
        assert_eq!(ff(d, &["show", id], 0)["state"], "waiting");
        if let Some(bytes) = previous {
            fs::write(f, bytes).unwrap()
        } else {
            fs::remove_file(f).unwrap()
        }
    }
    ff(d, &answer, 0);
    assert!(delivered.exists());
}

#[test]
fn selective_retry_reuses_verified_outputs_and_requires_fresh_permission() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let ready = d.join("ready");
    let count = d.join("count");
    let p = recipe(
        d,
        json!({"version":1,"title":"Transient failure","steps":[
            {"id":"build","command":["sh","-ec","echo run >> \"$1\"; echo ok > out; echo trace > info","sh",count],"outputs":["out"],"diagnostics":["info"]},
            {"id":"check","command":["test","-f",ready]},
            {"id":"report","needs":["check","build"],"inputs":{"build":["artifacts/out"]},"command":["cat",".inputs/build/artifacts/out"],"expect":"ok"}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 1);
    let id = r["id"].as_str().unwrap();
    ff(d, &["clean", id], 0);
    fs::write(ready, "ready").unwrap();
    let dry_run = ff(d, &["repeat", id, "--failed", "--dry-run"], 0);
    assert_eq!(
        dry_run["steps"],
        json!([{"id":"build","action":"reuse"},{"id":"check","action":"local"},{"id":"report","action":"local"}])
    );
    assert_eq!(dry_run["requires_allow_local"], true);
    ff(d, &["repeat", id, "--failed"], 2);
    let retry = ["repeat", id, "--failed", "--allow-local"];
    let diagnostic = d
        .join("runs")
        .join(id)
        .join("steps/build/files/diagnostics/info");
    fs::write(&diagnostic, "changed").unwrap();
    ff(d, &retry, 2);
    assert_eq!(ff(d, &["list"], 0).as_array().unwrap().len(), 1);
    fs::write(diagnostic, "trace\n").unwrap();
    let child = ff(d, &retry, 0);
    assert_eq!(child["parent"], id);
    assert_eq!(child["snapshot"], r["snapshot"]);
    assert_eq!(child["steps"][0]["reused"], true);
    assert_eq!(child["steps"][0]["evidence"], r["steps"][0]["evidence"]);
    assert_eq!(fs::read_to_string(count).unwrap(), "run\n");
    assert_eq!(ff(d, &["show", id], 0)["state"], "failed");
    ff(
        d,
        &[
            "repeat",
            child["id"].as_str().unwrap(),
            "--failed",
            "--dry-run",
        ],
        2,
    );
}

#[test]
fn retry_reaches_new_decisions_but_never_carries_one_forward() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let ready = d.join("ready");
    let p = recipe(
        d,
        json!({"version":1,"title":"Consent","steps":[
            {"id":"check","command":["test","-f",ready]},
            {"id":"review","needs":["check"],"question":"Continue?"},
            {"id":"next","needs":["review"],"command":["false"]}
        ]}),
    );
    let failed = ff(d, &["apply", &p, "--allow-local"], 1);
    fs::write(&ready, "ok").unwrap();
    let waiting = ff(
        d,
        &[
            "repeat",
            failed["id"].as_str().unwrap(),
            "--failed",
            "--allow-local",
        ],
        3,
    );
    let id = waiting["id"].as_str().unwrap();
    ff(d, &["repeat", id, "--failed", "--allow-local"], 2);
    ff(d, &["answer", id, "review", "yes"], 1);
    let refused = ff(d, &["repeat", id, "--failed", "--allow-local"], 2);
    assert!(refused["error"].as_str().unwrap().contains("decision"));
}

#[test]
fn input_selection_controls_both_copies_and_validates_names() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let mut p = json!({"version":1,"title":"Minimal transfer","steps":[
        {"id":"make","command":["sh","-ec","echo ok > a; echo other > b; echo trace > info"],"outputs":["a","b"],"diagnostics":["info"]},
        {"id":"check","needs":["make"],"workspace_from":"make","inputs":{"make":["artifacts/a"]},
          "command":["sh","-ec","test ! -e b; test ! -e info; test \"$(find .inputs -type f)\" = .inputs/make/artifacts/a; cat a"],"expect":"ok"},
        {"id":"order","needs":["check"],"inputs":{},"command":["test","!","-e",".inputs"]}
    ]});
    ff(d, &["apply", &recipe(d, p.clone()), "--allow-local"], 0);
    for bad in [
        json!(null),
        json!({}),
        json!({"make":["artifacts/typo"]}),
        json!({"other":["stdout"]}),
        json!({"make":["artifacts/a","artifacts/a"]}),
        json!({"make":["stdout"]}),
    ] {
        p["steps"][1]["inputs"] = bad;
        ff(d, &["plan", &recipe(d, p.clone())], 2);
    }
}

#[test]
fn missing_input_is_not_a_worker_attempt() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"Absent optional trace","steps":[
            {"id":"check","command":["true"],"diagnostics":["trace"]},
            {"id":"review","needs":["check"],"inputs":{"check":["diagnostics/trace"]},"agent":{"harness":"codex","prompt":"Read the trace"}}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local", "--agents", "1"], 1);
    assert_eq!(r["usage"]["attempts"], 0);
    assert!(r["steps"][1]["note"].as_str().unwrap().contains("trace"));
    let id = r["id"].as_str().unwrap();
    ff(d, &["stream", "checks", id], 0);
    assert_eq!(ff(d, &["usage", "checks"], 0)["events"], json!([]));
    let denied = ff(d, &["repeat", id, "--failed", "--dry-run"], 2);
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("Rerun the producer")
    );
}

#[test]
fn retry_counts_only_the_workers_that_may_run_again() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"Failed worker","steps":[
            {"id":"build","command":["true"]},
            {"id":"review","needs":["build"],"inputs":{},"agent":{"harness":"codex","prompt":"Read"}}
        ]}),
    );
    // ff places a failing local executable first on PATH.
    let r = ff(d, &["apply", &p, "--allow-local", "--agents", "1"], 1);
    assert_eq!(r["usage"]["attempts"], 1);
    let id = r["id"].as_str().unwrap();
    let dry_run = ff(d, &["repeat", id, "--failed", "--dry-run"], 0);
    assert_eq!(dry_run["requires_allow_local"], false);
    assert_eq!(dry_run["agents"], 1);
    ff(d, &["repeat", id, "--failed"], 2);
}

#[test]
fn working_snapshot_refuses_conflicts_and_dangling_links() {
    use std::os::unix::fs::symlink;
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let r = Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(r.status.success(), "{r:?}");
        String::from_utf8(r.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    let file = repo.join("source");
    fs::write(&file, "unresolved").unwrap();
    let oid = git(&["hash-object", "-w", "source"]);
    let mut child = Command::new("git")
        .args(["update-index", "--index-info"])
        .current_dir(&repo)
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    writeln!(child.stdin.take().unwrap(), "100644 {oid} 2\tsource").unwrap();
    assert!(child.wait().unwrap().success());
    let run = [
        "run",
        "--repo",
        repo.to_str().unwrap(),
        "--at",
        "working",
        "--allow-local",
        "--",
        "true",
    ];
    assert!(
        ff(d, &run, 2)["error"]
            .as_str()
            .unwrap()
            .contains("unmerged")
    );
    git(&["add", "source"]);
    fs::remove_file(&file).unwrap();
    ff(d, &run, 0);
    symlink("missing", &file).unwrap();
    ff(d, &run, 2);
    git(&["add", "source"]);
    ff(d, &run, 2);
}
