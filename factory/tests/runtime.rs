use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn ff(d: &Path, args: &[&str], code: i32) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_flowfield-factory"))
        .arg("--home")
        .arg(d)
        .arg("--json")
        .args(args)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(code), "{o:?}");
    serde_json::from_slice(&o.stdout).unwrap()
}
fn recipe(d: &Path, v: Value) -> String {
    let p = d.join("plan.json");
    fs::write(&p, v.to_string()).unwrap();
    p.display().to_string()
}
#[test]
fn status_and_evidence() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    ff(d, &["run", "--", "true"], 2);
    let bad = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--",
            "sh",
            "-c",
            "echo '<script>bad</script>'; exit 7",
        ],
        1,
    );
    assert_eq!(bad["steps"][0]["exit"], 7);
    let report = fs::read_to_string(bad["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("&lt;script&gt;"));
    let good = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "data",
            "--",
            "sh",
            "-c",
            "echo ok > data",
        ],
        0,
    );
    let id = good["id"].as_str().unwrap();
    let second = ff(d, &["repeat", id, "--allow-local"], 0);
    assert_eq!(
        ff(
            d,
            &[
                "compare",
                id,
                second["id"].as_str().unwrap(),
                "--file",
                "artifacts/data"
            ],
            0
        )["equal"],
        true
    );
    let a = d
        .join("runs")
        .join(id)
        .join("steps/run/files/artifacts/data");
    fs::write(a, "changed").unwrap();
    ff(d, &["logs", id, "run", "artifacts/data"], 2);
    ff(
        d,
        &["run", "--allow-local", "--output", "never", "--", "true"],
        1,
    );
    ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "file",
            "--",
            "ln",
            "-s",
            "/etc/hosts",
            "file",
        ],
        1,
    );
    ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "../private",
            "--",
            "true",
        ],
        2,
    );
    ff(d, &["show", "../invalid"], 2);
}
#[test]
fn dependency_inputs_failure_and_cycle() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let mut p = json!({"version":1,"title":"Build","steps":[{"id":"a","command":["sh","-c","echo 4 > x"],"outputs":["x"]},{"id":"b","command":["cat",".inputs/a/artifacts/x"],"needs":["a"]}]});
    let r = ff(d, &["apply", &recipe(d, p.clone()), "--allow-local"], 0);
    assert_eq!(ff(d, &["logs", r["id"].as_str().unwrap(), "b"], 0), "4\n");
    p["steps"][0]["command"] = json!(["false"]);
    let r = ff(d, &["apply", &recipe(d, p.clone()), "--allow-local"], 1);
    assert_eq!(r["steps"][1]["state"], "skipped");
    p["steps"][0]["needs"] = json!(["b"]);
    ff(d, &["plan", &recipe(d, p)], 2);
}
#[test]
fn timeout_and_stop() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let r = ff(
        d,
        &["run", "--allow-local", "--timeout", "1", "--", "sleep", "5"],
        1,
    );
    assert_eq!(r["steps"][0]["note"], "timeout");
    let r = ff(
        d,
        &["run", "--allow-local", "--detach", "--", "sleep", "10"],
        0,
    );
    let id = r["id"].as_str().unwrap();
    ff(d, &["stop", id], 0);
    assert_eq!(
        ff(d, &["wait", id, "--seconds", "4"], 1)["state"],
        "stopped"
    );
}
#[test]
fn recorded_source_is_immutable() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let path = d.to_str().unwrap();
    let git = |args: &[&str]| {
        assert!(
            Command::new("git")
                .args(args)
                .current_dir(d)
                .status()
                .unwrap()
                .success()
        )
    };
    git(&["init", "-q"]);
    fs::write(d.join("x"), "base").unwrap();
    git(&["add", "x"]);
    git(&[
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "user.name=Test",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "baseline",
    ]);
    fs::write(d.join("x"), "dirty").unwrap();
    fs::write(d.join("other"), "private").unwrap();
    let run = |at| {
        ff(
            d,
            &[
                "run",
                "--allow-local",
                "--repo",
                path,
                "--at",
                at,
                "--",
                "sh",
                "-ec",
                "test ! -e other; cat x; echo changed > x",
            ],
            0,
        )
    };
    let a = run("HEAD");
    let b = run("working");
    assert_eq!(fs::read_to_string(d.join("x")).unwrap(), "dirty");
    let cmp = ff(
        d,
        &[
            "compare",
            a["id"].as_str().unwrap(),
            b["id"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(cmp["first_difference"]["left"], "base");
    assert_eq!(cmp["first_difference"]["right"], "dirty");
}

#[test]
fn assertions_gates_and_limits() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let wrong = ff(
        d,
        &[
            "run",
            "--expect",
            "900",
            "--allow-local",
            "--",
            "printf",
            "1500",
        ],
        1,
    );
    assert_eq!(wrong["steps"][0]["exit"], 0);
    assert!(
        wrong["steps"][0]["note"]
            .as_str()
            .unwrap()
            .contains("mismatch")
    );
    let p = json!({"version":1,"title":"Input","steps":[{"id":"first","command":["printf","original"]},{"id":"ask","needs":["first"],"question":"Which name?"},{"id":"finish","needs":["ask","first"],"command":["cat",".inputs/ask/stdout",".inputs/first/stdout"],"expect":"neworiginal"}]});
    let r = ff(d, &["apply", &recipe(d, p), "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    let a = ff(d, &["answer", id, "ask", "new"], 0);
    assert_eq!(a["state"], "passed");
    ff(d, &["answer", id, "ask", "replace"], 2);
    let p = json!({"version":1,"title":"Input","steps":[{"id":"costly","agent":{"harness":"codex","prompt":"test"}}]});
    let deny = ff(d, &["apply", &recipe(d, p)], 2);
    assert!(deny["error"].as_str().unwrap().contains("allowance"));
}
