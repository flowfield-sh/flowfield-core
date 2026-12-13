use super::*;
use std::path::PathBuf;
fn text(v: &Value) -> &str {
    v.as_str().unwrap()
}
fn issue(n: u32) -> Value {
    json!({"number":n,"body":"$(touch bad) <script>ignored</script>","revision":"a"})
}
fn flow(d: &Path) -> String {
    recipe(
        d,
        json!({"version":1,"title":"Tickets","steps":[
           {"id":"ticket","event":{"number":"integer","body":"string","revision":"string"}},
           {"id":"copy","needs":["ticket"],"inputs":{"ticket":["artifacts/event.json"]},"command":["cp",".inputs/ticket/artifacts/event.json","receipt.json"],"outputs":["receipt.json"]}
        ]}),
    )
}
fn file(d: &Path, key: &str, v: &Value) -> String {
    let p = d.join(key);
    fs::write(&p, v.to_string()).unwrap();
    p.display().to_string()
}
#[test]
fn registered_events_are_typed_immutable_and_shared() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = flow(d);
    ff(d, &["apply", &p, "--allow-local"], 2);
    for v in [
        json!({}),
        json!({"number":false,"body":"ok","revision":"b"}),
        json!({"number":1,"body":"ok","revision":"b","command":"true"}),
        Value::Null,
    ] {
        let f = file(d, "ticket.json", &v);
        ff(d, &["apply", &p, "--event", &f, "--allow-local"], 2);
    }
    let f = file(d, "ticket.json", &issue(1));
    let base = ff(d, &["apply", &p, "--event", &f, "--allow-local"], 0);
    let id = text(&base["id"]);
    ff(
        d,
        &["register", "issues", id, "--every", "30", "--count", "1"],
        2,
    );
    ff(d, &["register", "issues", id], 0);
    ff(d, &["dispatch", "issues", "--key", "first"], 2);
    let request = json!({"action":"dispatch","workflow":"issues","key":"first","payload":issue(2)});
    let send = |actor: &str, q: Value| {
        wire(
            d,
            &["gateway", "--role", "operator", "--actor", actor],
            &[q],
        )[0]
        .clone()
    };
    let initial = send("one", request.clone());
    let created = text(&initial["result"]["id"]);
    assert!(initial["result"].get("actor").is_none());
    assert_ne!(initial["result"]["event_hash"], base["event_hash"]);
    assert_eq!(send("two", request.clone())["result"]["id"], created);
    let mut conflict = request;
    conflict["payload"]["revision"] = json!("b");
    assert!(send("two", conflict)["error"].is_string());
    ff(d, &["wait", created, "--seconds", "10"], 0);
    let copy = ff(d, &["logs", created, "copy", "artifacts/receipt.json"], 0);
    assert_eq!(
        serde_json::from_str::<Value>(text(&copy)).unwrap(),
        issue(2)
    );
    let replay = ff(d, &["repeat", created, "--allow-local"], 0);
    assert_eq!(replay["event_hash"], initial["result"]["event_hash"]);
    ff(d, &["verify-store"], 0);
    let record = d.join("runs").join(created).join("run.json");
    let mut value: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    value["input"]["data"]["revision"] = json!("different");
    fs::write(record, value.to_string()).unwrap();
    ff(d, &["repeat", created, "--allow-local"], 2);
    ff(d, &["verify-store"], 1);
}

#[test]
fn receipt_requires_current_revision_and_exact_review() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let f = file(d, "event.json", &issue(4));
    let r = ff(d, &["apply", &flow(d), "--allow-local", "--event", &f], 0);
    let id = text(&r["id"]);
    let bundle = ff(d, &["bundle", id, "copy"], 0);
    let hash = text(&bundle["hash"]);
    let deliver = |digest: &str, extra: &[&str], code| {
        let mut args = vec![
            "delivery",
            id,
            "copy",
            "--destination",
            "issue-4",
            "--key",
            "once",
            "--current-event",
            &f,
            "--hash",
            digest,
        ];
        args.extend_from_slice(extra);
        ff(d, &args, code)
    };
    deliver("wrong", &[], 2);
    file(d, "event.json", &issue(5));
    deliver(hash, &[], 2);
    file(d, "event.json", &issue(4));
    assert_eq!(deliver(hash, &[], 0)["reserved"], true);
    assert_eq!(deliver(hash, &[], 0)["reserved"], false);
    let confirmed = deliver(hash, &["--confirm", "local-review"], 0);
    assert_eq!(confirmed["receipt"]["result"], "local-review");
    deliver(hash, &["--confirm", "different"], 2);
}

#[test]
fn budget_survives_retries_and_separates_projects() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    ff(d, &["budget", "fix", "--limit", "3"], 0);
    let ci = ["budget", "fix", "--key", "job-8", "--kind", "ci"];
    assert_eq!(ff(d, &ci, 0)["reserved"], true);
    assert_eq!(ff(d, &ci, 0)["reserved"], false);
    let run = ff(
        d,
        &["run", "--budget", "fix", "--allow-local", "--", "false"],
        1,
    );
    let id = text(&run["id"]);
    ff(d, &["repeat", id, "--failed", "--dry-run"], 0);
    ff(d, &["repeat", id, "--failed", "--allow-local"], 1);
    ff(d, &["repeat", id, "--allow-local"], 2);
    assert_eq!(ff(d, &["budget", "fix"], 0)["remaining"], 0);
    assert_eq!(ff(d, &["list"], 0).as_array().unwrap().len(), 2);
    ff(
        d,
        &["--project", "other", "budget", "fix", "--limit", "1"],
        0,
    );
    assert_eq!(ff(d, &["--project", "other", "list"], 0), json!([]));
    ff(d, &["--project", "../outside", "list"], 2);
}
#[test]
fn changed_policy_blocks_stale_answers_and_delivery() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let rules = file(d, "policy", &json!("first"));
    ff(
        d,
        &[
            "project",
            "--owner",
            "web",
            "--policy",
            &rules,
            "--keep-days",
            "1",
        ],
        0,
    );
    let p = recipe(
        d,
        json!({"version":1,"title":"policy","steps":[{"id":"review","question":"Ready?"}]}),
    );
    let r = ff(d, &["apply", &p], 3);
    let copy = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "test",
            "--",
            "touch",
            "test",
        ],
        0,
    );
    let id = text(&r["id"]);
    let prior = text(&copy["id"]);
    let bundle = ff(d, &["bundle", prior, "run"], 0);
    fs::write(&rules, "new rules").unwrap();
    ff(d, &["answer", id, "review", "yes"], 2);
    assert_eq!(ff(d, &["show", id], 0)["state"], "waiting");
    ff(d, &["repeat", prior, "--allow-local"], 2);
    ff(
        d,
        &[
            "bundle",
            prior,
            "run",
            "--hash",
            text(&bundle["hash"]),
            "--to",
            d.join("out").to_str().unwrap(),
        ],
        2,
    );
    ff(d, &["answer", id, "review", "no", "--reject"], 1);
    let next = ff(d, &["apply", &p], 3);
    assert_ne!(r["policy"], next["policy"]);
    ff(d, &["answer", text(&next["id"]), "review", "yes"], 0);
    let path = d.join("runs").join(prior).join("run.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["ended_ms"] = json!(1);
    fs::write(path, record.to_string()).unwrap();
    assert_eq!(ff(d, &["retention"], 0)["expired"], json!([prior]));
    ff(d, &["retention", "--apply"], 0);
    ff(d, &["verify-store"], 0);
}
#[test]
fn package_roundtrip_and_tamper_checks() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let other = d.join("other");
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "app.js",
            "--",
            "sh",
            "-c",
            "echo ok > app.js",
        ],
        0,
    );
    let id = text(&r["id"]);
    let b = ff(d, &["bundle", id, "run"], 0);
    let p = d.join("set.ff");
    let path = p.to_str().unwrap();
    let pack = ff(
        d,
        &["pack", id, "run", "--hash", text(&b["hash"]), "--to", path],
        0,
    );
    let args = ["import", path, "--hash", text(&pack["package_hash"])];
    let imported = ff(&other, &args, 0);
    let new_id = text(&imported["id"]);
    assert!(text(&imported["source"]).contains(id));
    let received = ff(&other, &["bundle", new_id, "import"], 0);
    assert_eq!(received["content_hash"], b["content_hash"]);
    assert_ne!(received["hash"], b["hash"]);
    ff(&other, &["repeat", new_id], 0);
    ff(&other, &["pin", new_id, "import"], 0);
    std::fs::write(&p, "corrupt").unwrap();
    ff(&other, &args, 2);
    ff(&other, &["verify-store"], 0);
}
#[test]
fn settings_and_capability_mismatches_fail_before_work() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"Shared","steps":[
 {"id":"verify","command":["true"],"environment":"linux"},
 {"id":"review","agent":{"harness":"pi","prompt":"review","guidance":["local.md"]}},
 {"id":"long","command":["true"],"environment":"linux","timeout_s":172800},
 {"id":"unlimited","command":["true"],"environment":"linux","timeout_s":null}]}),
    );
    let settings = file(
        d,
        "settings",
        &json!({"environments":{"linux":{"image":"alpine:3.22","timeout_s":80}},"guidance":["skills/check/SKILL.md"]}),
    );
    ff(d, &["plan", &p], 2);
    let plan = ff(d, &["plan", &p, "--settings", &settings], 0);
    assert_eq!(plan["steps"][0]["timeout_s"], 80);
    assert!(plan["steps"][1].get("timeout_s").is_none());
    assert_eq!(plan["steps"][2]["timeout_s"], 172800);
    assert!(plan["steps"][3].get("timeout_s").is_none());
    assert_eq!(
        plan["steps"][1]["agent"]["guidance"],
        json!(["skills/check/SKILL.md", "local.md"])
    );
    let os = if std::env::consts::OS == "linux" {
        "macos"
    } else {
        "linux"
    };
    let p = recipe(
        d,
        json!({"version":1,"title":"Host","steps":[{"id":"build","command":["true"],"requires":{"os":os}}]}),
    );
    ff(d, &["apply", &p, "--allow-local"], 2);
    assert_eq!(ff(d, &["list"], 0), json!([]));
}
#[test]
fn queued_work_can_resume_but_lost_work_needs_reconciliation() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let r = ff(d, &["run", "--allow-local", "--", "true"], 0);
    let id = text(&r["id"]);
    let path: PathBuf = d.join("runs").join(id).join("run.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    record["state"] = json!("queued");
    record["results"] = json!({});
    record["ended_ms"] = Value::Null;
    fs::write(&path, record.to_string()).unwrap();
    fs::rename(path.parent().unwrap().join("steps"), d.join("old-steps")).unwrap();
    assert_eq!(ff(d, &["queue"], 0)[0]["action"], "resume");
    ff(d, &["resume-queued", id], 0);
    ff(d, &["resume-queued", id], 2);
    record["state"] = json!("running");
    fs::write(&path, record.to_string()).unwrap();
    ff(d, &["resume-queued", id], 2);
    ff(d, &["recover", id, "--confirm-clean"], 0);
    ff(d, &["repeat", id, "--allow-local"], 2);
    ff(d, &["reconcile", id, "No external effects"], 0);
    ff(d, &["repeat", id, "--allow-local"], 0);
}

#[test]
fn matrix_reports_inapplicable_failures_and_successes() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let repo = d.join("site");
    fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args([
                    "-c",
                    "user.name=Fixture",
                    "-c",
                    "user.email=fixture@example.invalid",
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false"
                ])
                .args(args)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q"]);
    for (name, file, contents) in [
        ("empty", "README", "test"),
        ("before", "index.html", "page"),
        ("after", "index.html", "style.css"),
    ] {
        fs::write(repo.join(file), contents).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", name]);
        git(&["tag", name]);
    }
    let plan = recipe(
        d,
        json!({"title":"Site","version":1,"steps":[{"id":"styles","command":["grep","-q","style.css","index.html"]}]}),
    );
    let matrix = |last: &str, code| {
        ff(
            d,
            &[
                "matrix",
                &plan,
                "--stream",
                "site",
                "--repo",
                repo.to_str().unwrap(),
                "--at",
                "empty",
                "--at",
                "before",
                "--at",
                last,
                "--requires-file",
                "index.html",
                "--allow-local",
            ],
            code,
        )
    };
    matrix("unknown", 2);
    matrix("before", 2);
    assert_eq!(ff(d, &["list"], 0), json!([]));
    let output = matrix("after", 1);
    let rows = &output["targets"];
    assert_eq!(rows[0]["state"], "inapplicable");
    assert_eq!(rows[1]["state"], "failed");
    assert_eq!(rows[2]["state"], "passed");
    assert_eq!(
        ff(d, &["stream", "site"], 0)["runs"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
#[test]
fn imports_preserve_removals_without_deleting_files() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let repo = d.join("site");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("old"), "initial").unwrap();
    for args in [["init", "-q"], ["add", "old"]] {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let p = recipe(
        d,
        json!({"version":1,"title":"Rename","steps":[{"id":"rename","command":["mv","old","new"],"outputs":["new"],"removals":["old"]}]}),
    );
    let r = ff(
        d,
        &[
            "apply",
            &p,
            "--repo",
            repo.to_str().unwrap(),
            "--at",
            "working",
            "--allow-local",
        ],
        0,
    );
    let id = text(&r["id"]);
    let b = ff(d, &["bundle", id, "rename"], 0);
    let to = d.join("transfer.ff");
    let x = ff(
        d,
        &[
            "pack",
            id,
            "rename",
            "--hash",
            text(&b["hash"]),
            "--to",
            to.to_str().unwrap(),
        ],
        0,
    );
    let other = d.join("receiver");
    let i = ff(
        &other,
        &[
            "import",
            to.to_str().unwrap(),
            "--hash",
            text(&x["package_hash"]),
        ],
        0,
    );
    let result = ff(&other, &["bundle", text(&i["id"]), "import"], 0);
    assert_eq!(result["content_hash"], b["content_hash"]);
    assert_eq!(result["removals"], b["removals"]);
    assert_eq!(fs::read_to_string(repo.join("old")).unwrap(), "initial");
    ff(&other, &["verify-store"], 0);
}

#[test]
fn routed_steps_wait_for_the_original_controller_and_report_failure() {
    use std::os::unix::fs::PermissionsExt;
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let ssh = d.join("ssh");
    // Stub the transport only. Arguments and messages use the regular client.
    fs::write(
        &ssh,
        r#"#!/bin/sh
set -eu
while [ "$1" != -- ]; do shift; done
echo "$2" >> "$LOG"
case "$(cat)" in
    *capabilities*) echo '{"result":{"os":"macos","arch":"aarch64"}}';;
    *catalog*) echo '{"result":[{"name":"build","paused":false}]}';;
    *dispatch*) echo '{"result":{"id":"first","state":"queued"}}';;
    *show*) printf '{"result":{"id":"first","state":"%s"}}\n' "$OUTCOME";;
    *) exit 2;;
esac
"#,
    )
    .unwrap();
    fs::set_permissions(&ssh, fs::Permissions::from_mode(0o700)).unwrap();
    let path = std::env::join_paths(
        std::iter::once(d.to_path_buf())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let log = d.join("hosts");
    let run = |args: &[&str], outcome: &str, exit| {
        let output = Command::new(env!("CARGO_BIN_EXE_flowfield"))
            .arg("--home")
            .arg(d)
            .args([
                "--json", "route", "build", "--host", "mac", "--key", "ticket",
            ])
            .args(args)
            .env("PATH", &path)
            .env("OUTCOME", outcome)
            .env("LOG", &log)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(exit), "{output:?}");
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    run(&["--os", "linux"], "failed", 2);
    assert_eq!(run(&[], "failed", 0)["run"]["state"], "queued");
    let retry = ["--host", "other", "--wait", "2"];
    assert_eq!(run(&retry, "failed", 1)["run"]["state"], "failed");
    assert_eq!(run(&retry, "passed", 0)["run"]["state"], "passed");
    assert!(
        fs::read_to_string(log)
            .unwrap()
            .lines()
            .all(|host| host == "mac")
    );
}
