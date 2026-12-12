use super::{ff, recipe};
use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::Command,
    time::{Duration, Instant},
};

fn fixture(d: &Path) {
    let root = d.join("repo");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("old.txt"), "original").unwrap();
    for args in [["init", "-q"], ["add", "old.txt"]] {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(&root)
                .status()
                .unwrap()
                .success()
        );
    }
}

fn apply(d: &Path, steps: Value, code: i32) -> Value {
    let plan = recipe(
        d,
        json!({"version":1,"title":"Check a revision","steps":steps}),
    );
    let root = d.join("repo");
    ff(
        d,
        &[
            "apply",
            &plan,
            "--repo",
            root.to_str().unwrap(),
            "--at",
            "working",
            "--allow-local",
        ],
        code,
    )
}

#[test]
fn moves_round_trip_through_pins_without_modifying_the_checkout() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fixture(d);
    let step = json!({"id":"move","command":["mv","old.txt","new.txt"],"outputs":["new.txt"],"removals":["old.txt"]});
    let first = apply(d, json!([step]), 0);
    let id = first["id"].as_str().unwrap();
    ff(d, &["clean", id], 0);
    let pin = ff(d, &["pin", id, "move"], 0);
    let digest = ff(d, &["logs", id, "move", "removals/old.txt"], 0);
    assert_eq!(digest, blake3::hash(b"original").to_hex().as_str());
    assert_eq!(pin["saved"]["hashes"].as_object().unwrap().len(), 2);
    let mut check = json!({"id":"verify","needs":["move"],"workspace_from":"move",
        "inputs":{"move":["artifacts/new.txt","removals/old.txt"]},
        "command":["sh","-ec","test ! -e old.txt; cat new.txt"],"expect":"original"});
    let verified = apply(d, json!([pin, check]), 0);
    let candidate = verified["id"].as_str().unwrap();
    let report = fs::read_to_string(verified["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("Removed <code>old.txt</code>") && report.contains("Original BLAKE3"));
    assert!(report.find("Removed <code>").unwrap() < report.find("artifacts/new.txt").unwrap());
    let bundle = ff(d, &["bundle", candidate, "move"], 0);
    assert_eq!(bundle["removals"]["old.txt"], digest);
    let dest = d.join("output");
    ff(
        d,
        &[
            "bundle",
            candidate,
            "move",
            "--to",
            dest.to_str().unwrap(),
            "--hash",
            bundle["hash"].as_str().unwrap(),
        ],
        0,
    );
    assert!(!dest.join("old.txt").exists());
    assert_eq!(
        fs::read_to_string(dest.join("new.txt")).unwrap(),
        "original"
    );
    assert!(!d.join("repo/new.txt").exists());
    assert_eq!(
        fs::read_to_string(d.join("repo/old.txt")).unwrap(),
        "original"
    );

    check["inputs"] = json!({"move":["artifacts/new.txt"]});
    check["command"] = json!(["cat", "old.txt"]);
    apply(d, json!([pin, check]), 0);
    check["inputs"] = json!({"move":["removals/old.txt"]});
    check["protect_snapshot"] = json!(true);
    let protected = apply(d, json!([pin, check]), 1);
    assert!(
        protected["steps"][1]["note"]
            .as_str()
            .unwrap()
            .contains("protected")
    );
    check["protect_snapshot"] = json!(false);
    fs::write(d.join("repo/old.txt"), "upstream change").unwrap();
    let stale = apply(d, json!([pin, check]), 1);
    assert!(
        stale["steps"][1]["note"]
            .as_str()
            .unwrap()
            .contains("target changed")
    );
    assert!(stale["steps"][1]["exit"].is_null());
    fs::write(
        d.join("runs")
            .join(id)
            .join("steps/move/files/removals/old.txt"),
        "changed",
    )
    .unwrap();
    ff(d, &["pin", id, "move"], 2);
    ff(d, &["bundle", id, "move"], 2);
    let invalid = apply(d, json!([pin, check]), 1);
    assert_eq!(invalid["steps"][1]["state"], "skipped");
}

#[test]
fn removal_requires_a_file_before_and_absence_after() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fixture(d);
    let mut step = json!({"id":"remove","command":["true"],"removals":["old.txt"]});
    let still_here = apply(d, json!([step]), 1);
    assert!(
        still_here["steps"][0]["note"]
            .as_str()
            .unwrap()
            .contains("still present")
    );
    step["command"] = json!(["mv", "old.txt", "scratch"]);
    let deleted = apply(d, json!([step]), 0);
    let id = deleted["id"].as_str().unwrap();
    let pin = ff(d, &["pin", id, "remove"], 0);
    apply(
        d,
        json!([pin,{"id":"check","needs":["remove"],"workspace_from":"remove","command":["test","!","-e","old.txt"]}]),
        0,
    );
    let bundle = ff(d, &["bundle", id, "remove"], 0);
    ff(
        d,
        &[
            "bundle",
            id,
            "remove",
            "--to",
            d.join("empty").to_str().unwrap(),
            "--hash",
            bundle["hash"].as_str().unwrap(),
        ],
        2,
    );
    assert!(!d.join("empty").exists());
    step["removals"] = json!(["missing.txt"]);
    let missing = apply(d, json!([step]), 1);
    assert!(missing["steps"][0]["exit"].is_null());
    for name in [
        "../old.txt",
        "a//b",
        ".git/x",
        ".inputs/stderr",
        "foo/./file",
    ] {
        step["removals"] = json!([name]);
        apply(d, json!([step]), 2);
    }
    step["removals"] = json!(["old.txt"]);
    step["outputs"] = json!(["old.txt"]);
    apply(d, json!([step]), 2);
}

#[test]
fn request_key_survives_a_missing_latest_receipt() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let original = ff(d, &["run", "--allow-local", "--", "true"], 0);
    ff(
        d,
        &["register", "checks", original["id"].as_str().unwrap()],
        0,
    );
    let dispatch = |key: &str| ff(d, &["dispatch", "checks", "--key", key], 0);
    let a = dispatch("first");
    let id = a["id"].as_str().unwrap();
    ff(d, &["wait", id, "--seconds", "4"], 0);
    let receipt = fs::read_dir(d.join("requests"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    fs::remove_file(&receipt).unwrap();
    ff(d, &["pause", "checks"], 0);
    assert_eq!(dispatch("first")["id"], id);
    assert!(receipt.exists());
    fs::write(&receipt, original["id"].to_string()).unwrap();
    ff(d, &["dispatch", "checks", "--key", "first"], 2);
    assert!(ff(d, &["catalog"], 0)[0].get("last_request").is_none());
    ff(d, &["resume", "checks"], 0);
    fs::remove_file(receipt).unwrap();
    let b = dispatch("second");
    assert_eq!(dispatch("first")["id"], id);
    ff(d, &["wait", b["id"].as_str().unwrap(), "--seconds", "4"], 0);
    assert_eq!(ff(d, &["list"], 0).as_array().unwrap().len(), 3);
}

#[test]
fn resource_deadline_does_not_charge_a_worker_or_block_other_steps() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("locks")).unwrap();
    let lock = fs::File::create(d.join("locks/device")).unwrap();
    lock.lock().unwrap();
    fs::write(d.join("locks/device.claim"), "\"owner\"").unwrap();
    let p = recipe(
        d,
        json!({"version":1,"title":"Busy device","parallel":1,"steps":[
            {"id":"agent","agent":{"harness":"codex","prompt":"local test"},"resource":"device","resource_timeout_s":1},
            {"id":"check","command":["true"]},
            {"id":"dependent","needs":["agent"],"command":["true"]}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local", "--agents", "1"], 1);
    let busy = &r["steps"][0];
    let report = fs::read_to_string(r["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("Waited ") && report.contains("for <code>device</code>"));
    assert_eq!(busy["state"], "failed");
    assert_eq!(busy["resource_wait"]["holder"], "owner");
    assert!(busy["resource_wait"]["elapsed_ms"].as_u64().unwrap() >= 1000);
    assert!(busy["exit"].is_null());
    assert_eq!(r["steps"][1]["state"], "passed");
    assert_eq!(r["steps"][2]["state"], "skipped");
    assert_eq!(r["usage"]["attempts"], 0);
    let events = ff(d, &["events", r["id"].as_str().unwrap()], 0);
    let states: Vec<_> = events
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["step"] == "agent")
        .map(|e| &e["state"])
        .collect();
    assert_eq!(states, ["queued", "failed"]);
}

#[test]
fn resource_wait_is_visible_before_launch_and_survives_completion() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("locks")).unwrap();
    let lock = fs::File::create(d.join("locks/device")).unwrap();
    lock.lock().unwrap();
    let mut p = json!({"version":1,"title":"Wait","steps":[{"id":"step","command":["true"],"resource_timeout_s":10}]});
    ff(d, &["plan", &recipe(d, p.clone())], 2);
    p["steps"][0]["resource"] = json!("device");
    let run = ff(d, &["apply", &recipe(d, p), "--allow-local", "--detach"], 0);
    let id = run["id"].as_str().unwrap();
    let start = Instant::now();
    loop {
        let status = ff(d, &["show", id], 0);
        if status["steps"][0]["state"] == "queued" {
            assert_eq!(status["steps"][0]["resource_wait"]["timeout_s"], 10);
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(15));
    }
    drop(lock);
    let completed = ff(d, &["wait", id, "--seconds", "5"], 0);
    assert!(
        completed["steps"][0]["resource_wait"]["elapsed_ms"]
            .as_u64()
            .unwrap()
            > 0
    );
}
