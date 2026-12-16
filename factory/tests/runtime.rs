#[path = "runtime/capture.rs"]
mod capture;
#[path = "runtime/context.rs"]
mod context;
#[path = "runtime/continuity.rs"]
mod continuity;
#[path = "runtime/execution.rs"]
mod execution;
#[path = "runtime/library.rs"]
mod library;
#[path = "runtime/recovery.rs"]
mod recovery;
#[path = "runtime/shared.rs"]
mod shared;
#[path = "runtime/storage.rs"]
mod storage;
#[path = "runtime/usage.rs"]
mod usage;
#[path = "runtime/workflows.rs"]
mod workflows;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
fn database(d: &Path) -> rusqlite::Connection {
    rusqlite::Connection::open(d.join("history.sqlite3")).unwrap()
}
// A synthetic supervisor lets queue tests control when a resource becomes free.
struct BusyDevice<'a>(&'a Path, String, fs::File);
impl Drop for BusyDevice<'_> {
    fn drop(&mut self) {
        database(self.0)
            .execute("DELETE FROM resource_queue WHERE id=?", [&self.1])
            .unwrap();
        self.2.unlock().unwrap();
    }
}
fn reserve(d: &Path, held: bool) -> BusyDevice<'_> {
    let r = ff(d, &["run", "--allow-local", "--", "true"], 0);
    let id = r["id"].as_str().unwrap().to_owned();
    let lock = fs::File::open(d.join("runs").join(&id).join("owner")).unwrap();
    lock.lock().unwrap();
    database(d).execute("INSERT INTO resource_queue(project,resource,id,step,held) SELECT project,'device',id,step,? FROM steps WHERE id=?",rusqlite::params![held,&id]).unwrap();
    BusyDevice(d, id, lock)
}
fn clear_outcomes(d: &Path, id: &str, state: &str) {
    let db = database(d);
    db.execute("UPDATE runs SET state=?,ended=NULL WHERE id=?", [state, id])
        .unwrap();
    db.execute("DELETE FROM artifacts WHERE id=?", [id])
        .unwrap();
    db.execute("UPDATE steps SET outcome=NULL WHERE id=?", [id])
        .unwrap();
}
fn ff(d: &Path, args: &[&str], code: i32) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_flowfield"));
    // If a conditional guard regresses, fail the fixture instead of contacting a provider.
    if args.contains(&"--agents") {
        use std::os::unix::fs::PermissionsExt;
        let bin = d.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("codex");
        fs::write(&stub, "#!/bin/sh\nexit 97\n").unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
        cmd.env(
            "PATH",
            std::env::join_paths(
                std::iter::once(bin)
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        );
    }
    let o = cmd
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
            "--outputs",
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
        &["run", "--allow-local", "--outputs", "never", "--", "true"],
        1,
    );
    ff(
        d,
        &[
            "run",
            "--allow-local",
            "--outputs",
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
            "--outputs",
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
fn execution_deadlines_are_optional_and_survive_saving_and_replay() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let mut plan = json!({"version":1,"title":"Deadlines","steps":[
        {"id":"unlimited","command":["true"]},
        {"id":"long","command":["true"],"timeout":172800}
    ]});
    let p = recipe(d, plan.clone());
    ff(d, &["save", "work", &p], 0);
    let saved = ff(d, &["plan", "@work"], 0);
    assert!(saved["steps"][0].get("timeout").is_none());
    assert_eq!(saved["steps"][1]["timeout"], 172800);
    let run = ff(d, &["apply", "@work", "--allow-local"], 0);
    let repeat = ff(
        d,
        &["repeat", run["id"].as_str().unwrap(), "--allow-local"],
        0,
    );
    for r in [run, repeat] {
        assert_eq!(r["steps"][0].get("timeout"), Some(&Value::Null));
        assert_eq!(r["steps"][1]["timeout"], 172800);
    }
    plan["steps"][0]["timeout"] = json!(0);
    ff(d, &["plan", &recipe(d, plan)], 2);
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
    assert_eq!(r["steps"][0]["timeout"], 1);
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
    let protected = recipe(
        d,
        json!({"version":1,"title":"Protect verifier","steps":[
    {"id":"candidate","command":["sh","-ec","printf overwrite > x"],"outputs":["x"]},
    {"id":"check","command":["true"],"needs":["candidate"],"workspace_from":"candidate","protect_snapshot":true}]}),
    );
    let blocked = ff(
        d,
        &["apply", &protected, "--repo", path, "--allow-local"],
        1,
    );
    assert!(
        blocked["steps"][1]["note"]
            .as_str()
            .unwrap()
            .contains("protected workspace")
    );
    assert_eq!(
        fs::read_to_string(
            d.join("runs")
                .join(blocked["id"].as_str().unwrap())
                .join("steps/check/work/x")
        )
        .unwrap(),
        "base"
    );
    ff(d, &["pin", blocked["id"].as_str().unwrap(), "candidate"], 2);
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
    let p = recipe(
        d,
        json!({"version":1,"title":"skip","steps":[
            {"id":"baseline","command":["cat","x"]},
            {"id":"repair","agent":{"harness":"codex","prompt":"never called"},"outputs":["x"],
             "needs":["baseline"],"unless":{"step":"baseline","stdout":"base"}},
            {"id":"check","needs":["repair"],"command":["cat",".inputs/repair/artifacts/x"],"expect":"base"}
        ]}),
    );
    let result = ff(
        d,
        &[
            "apply",
            &p,
            "--allow-local",
            "--agents",
            "1",
            "--repo",
            path,
        ],
        0,
    );
    assert_eq!(result["steps"][1]["reused"], true);
    assert_eq!(result["usage"]["attempts"], 0);
    let origin = result["id"].as_str().unwrap();
    let replay = ff(d, &["repeat", origin, "--reuse-agents", "--allow-local"], 0);
    assert_eq!(replay["steps"][1]["reused"], true);
    assert_eq!(replay["parent"], origin);
    assert_eq!(replay["usage"]["attempts"], 0);
    fs::write(
        d.join("runs")
            .join(origin)
            .join("steps/repair/files/artifacts/x"),
        "modified",
    )
    .unwrap();
    let failed = ff(d, &["repeat", origin, "--reuse-agents", "--allow-local"], 2);
    assert!(
        failed["error"]
            .as_str()
            .unwrap()
            .contains("changed artifact")
    );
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

#[test]
fn schedule_and_retry() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let good = ff(d, &["run", "--allow-local", "--", "printf", "ok"], 0);
    let id = good["id"].as_str().unwrap();
    ff(d, &["register", "probe", id, "--count", "3"], 2);
    ff(
        d,
        &["register", "probe", id, "--every", "1", "--count", "1"],
        0,
    );
    ff(d, &["pause", "probe"], 0);
    assert_eq!(ff(d, &["tick"], 0), json!([]));
    ff(d, &["dispatch", "probe", "--key", "one"], 2);
    ff(d, &["resume", "probe"], 0);
    let tick = ff(d, &["tick"], 0);
    let jid = tick[0]["id"].as_str().unwrap();
    let run = ff(d, &["wait", jid, "--seconds", "6"], 0);
    assert_eq!(run["actor"], "timer");
    assert_eq!(run["parent"], id);
    assert_eq!(ff(d, &["recipes", "--registered"], 0)[0]["remaining"], 0);
    assert_eq!(ff(d, &["tick"], 0), json!([]));
    let a = ff(d, &["dispatch", "probe", "--key", "one"], 0);
    let b = ff(d, &["dispatch", "probe", "--key", "one"], 0);
    assert_eq!(a["id"], b["id"]);
    let jid = a["id"].as_str().unwrap();
    ff(d, &["wait", jid, "--seconds", "6"], 0);
    assert_eq!(ff(d, &["list"], 0).as_array().unwrap().len(), 3);
    let events = ff(d, &["events", jid], 0);
    assert_eq!(events[0]["state"], "queued");
    assert_eq!(
        events.as_array().unwrap().last().unwrap()["state"],
        "passed"
    );
    let board = ff(d, &["dashboard", "--export"], 0);
    assert!(
        fs::read_to_string(board.as_str().unwrap())
            .unwrap()
            .contains(jid)
    );
}
fn wire(d: &Path, args: &[&str], messages: &[Value]) -> Vec<Value> {
    use std::io::Write;
    use std::process::Stdio;
    let mut c = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(d)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut w = c.stdin.take().unwrap();
    for message in messages {
        writeln!(w, "{message}").unwrap();
    }
    drop(w);
    let out = c.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}
#[test]
fn scoped_mcp_and_role_checks() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let a = ff(d, &["run", "--allow-local", "--", "printf", "evidence"], 0);
    let id = a["id"].as_str().unwrap();
    let msgs = [
        json!({"jsonrpc":"2.0","id":0,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"read_output","arguments":{"step":"run","file":"stdout"}}}),
        json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"read_output","arguments":{"step":"run","file":"../work"}}}),
        json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"run_status","arguments":{"id":"other"}}}),
        json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"dispatch"}}),
    ];
    let replies = wire(d, &["mcp", id], &msgs);
    assert_eq!(replies.len(), 7);
    assert!(replies[0]["error"].is_object());
    assert_eq!(replies[1]["result"]["protocolVersion"], "2025-06-18");
    let tools = replies[2]["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 3);
    assert!(
        tools
            .iter()
            .all(|t| t["annotations"]["readOnlyHint"] == true)
    );
    assert_eq!(replies[3]["result"]["content"][0]["text"], "evidence");
    for reply in &replies[4..] {
        assert_eq!(reply["result"]["isError"], true);
    }
    let read = wire(d, &["gateway"], &[json!({"action":"show","id":id})]);
    assert_eq!(read[0]["result"]["id"], id);
    assert!(a["report"].is_string() && a["actor"].is_string());
    let mut status = msgs[..3].to_vec();
    status
        .push(json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"run_status"}}));
    let reply = wire(d, &["mcp", id], &status);
    let projected: Value =
        serde_json::from_str(reply[2]["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert!(projected["storage"].get("available_bytes").is_none());
    assert_eq!(
        projected["storage"]["output_bytes"],
        a["storage"]["output_bytes"]
    );
    assert_eq!(read[0]["result"], projected);
    assert!(projected.get("actor").is_none() && projected.get("report").is_none());
    let list = wire(d, &["gateway"], &[json!({"action":"list"})]);
    assert_eq!(list[0]["result"][0], projected);
    let missing = wire(
        d,
        &["gateway"],
        &[json!({"action":"show","id":"f".repeat(32)})],
    );
    assert!(
        !missing[0]["error"]
            .as_str()
            .unwrap()
            .contains(d.to_str().unwrap())
    );
    for q in [
        json!({"action":"dispatch","workflow":"w","key":"request"}),
        json!({"action":"stop","id":id}),
    ] {
        assert!(
            wire(d, &["gateway"], &[q])[0]["error"]
                .as_str()
                .unwrap()
                .contains("permission")
        );
    }
}
#[test]
fn delivery_requires_hash_and_fresh_path() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--outputs",
            "out",
            "--",
            "sh",
            "-ec",
            "printf '<script>hello</script>' > out",
        ],
        0,
    );
    let id = r["id"].as_str().unwrap();
    let file = "artifacts/out";
    let hash = r["steps"][0]["evidence"][file]["hash"].as_str().unwrap();
    let dest = d.join("result");
    let save = |h: &str, code| {
        ff(
            d,
            &[
                "export",
                id,
                "run",
                file,
                dest.to_str().unwrap(),
                "--hash",
                h,
            ],
            code,
        )
    };
    save("bad", 2);
    assert!(!dest.exists());
    save(hash, 0);
    fs::write(&dest, "other").unwrap();
    save(hash, 2);
    assert_eq!(fs::read_to_string(dest).unwrap(), "other");
    assert_eq!(ff(d, &["clean", id], 0)["directories_removed"], 2);
    assert_eq!(ff(d, &["clean", id], 0)["directories_removed"], 0);
    assert_eq!(
        ff(d, &["logs", id, "run", file], 0),
        "<script>hello</script>"
    );
    let html = fs::read_to_string(r["report"].as_str().unwrap()).unwrap();
    assert!(html.contains("&lt;script&gt;") && !html.contains("<script>"));
    fs::write(
        d.join("runs")
            .join(id)
            .join("steps/run/files/artifacts/out"),
        "changed",
    )
    .unwrap();
    ff(d, &["report", id], 2);
}
#[test]
fn interrupted_reservation_and_recovery() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"one","steps":[{"id":"hold","command":["printf","done"],"resource":"test"}]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 0);
    let id = r["id"].as_str().unwrap();
    let dir = d.join("runs").join(id);
    // Simulate a supervisor disappearing after a committed state transition.
    database(d)
        .execute(
            "UPDATE runs SET state='running',ended=NULL WHERE id=?",
            [id],
        )
        .unwrap();
    database(d).execute("UPDATE steps SET outcome=json_set(outcome,'$.state','running') WHERE id=? AND step='hold'",[id]).unwrap();
    database(d).execute("INSERT INTO resource_queue(project,resource,id,step,held) VALUES ('','test',?,'hold',1)",[id]).unwrap();
    let failed = ff(d, &["apply", &p, "--allow-local"], 1);
    assert!(failed["steps"][0]["note"].as_str().unwrap().contains(id));
    let owner = fs::File::open(dir.join("owner")).unwrap();
    owner.lock().unwrap();
    ff(d, &["recover", id, "--confirm-clean"], 2);
    drop(owner);
    ff(d, &["recover", id], 2);
    let closed = ff(d, &["recover", id, "--confirm-clean"], 0);
    assert_eq!(closed["state"], "interrupted");
    assert_eq!(closed["steps"][0]["state"], "interrupted");
    ff(d, &["apply", &p, "--allow-local"], 0);
    ff(d, &["recover", id, "--confirm-clean"], 2);
}
#[test]
fn decline_is_distinct_from_failure() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"deliver","steps":[{"id":"ok","question":"Continue?"},{"id":"send","needs":["ok"],"command":["false"]}]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    ff(d, &["clean", id], 2);
    let declined = ff(d, &["answer", id, "ok", "No", "--decision", "decline"], 1);
    assert_eq!(declined["state"], "declined");
    assert_eq!(declined["steps"][1]["state"], "skipped");
    let r = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    let stop = wire(
        d,
        &["gateway", "--actor", "alex", "--role", "operator"],
        &[json!({"action":"stop","id":id})],
    );
    assert_eq!(stop[0]["result"]["state"], "stopped");
    let events = ff(d, &["events", id], 0);
    assert_eq!(events.as_array().unwrap().last().unwrap()["actor"], "alex");
    ff(d, &["answer", id, "ok", "too late"], 2);
}

#[test]
#[ignore = "requires a local Docker daemon and alpine:3.22"]
fn docker_isolation_and_cancellation() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let r = ff(
        d,
        &[
            "run",
            "--image",
            "alpine:3.22",
            "--outputs",
            "result",
            "--",
            "sh",
            "-ec",
            "test ! -S /var/run/docker.sock; test -z \"$DISPLAY\"; test ! -d /Users; test $(wc -l </proc/net/route) -le 1; echo result > result",
        ],
        0,
    );
    assert!(
        r["steps"][0]["image"]
            .as_str()
            .unwrap()
            .starts_with("sha256:")
    );
    let r = ff(
        d,
        &[
            "run",
            "--image",
            "alpine:3.22",
            "--timeout",
            "2",
            "--",
            "sleep",
            "30",
        ],
        1,
    );
    assert_eq!(r["steps"][0]["note"], "timeout");
    let name = format!("ff-{}-run", r["id"].as_str().unwrap());
    let query = Command::new("docker")
        .args([
            "ps",
            "-a",
            "--filter",
            &format!("name={name}"),
            "--format",
            "{{.Names}}",
        ])
        .output()
        .unwrap();
    assert!(
        query.status.success() && query.stdout.is_empty(),
        "{query:?}"
    );
}

#[test]
fn supervisor_loss_never_restarts_work() {
    use std::{
        thread::sleep,
        time::{Duration, Instant},
    };
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"interrupt","steps":[
            {"id":"bounded","resource":"unit","command":["sh","-ec","echo started; sleep 1; echo done"]},
            {"id":"later","needs":["bounded"],"command":["false"]}
        ]}),
    );
    let mut child = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(d)
        .args(["apply", &p, "--allow-local"])
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    let holder = || {
        database(d)
            .query_row(
                "SELECT id FROM resource_queue WHERE held=1 AND resource='unit'",
                [],
                |r| r.get::<_, String>(0),
            )
            .ok()
    };
    let id = loop {
        if let Some(id) = holder()
            && ff(d, &["logs", &id, "bounded"], 0)
                .as_str()
                .unwrap()
                .contains("started")
        {
            break id;
        }
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(15));
    };
    child.kill().unwrap();
    child.wait().unwrap();
    let dir = d.join("runs").join(&id);
    // Writing the last line can precede process exit. The orphaned group
    // still owns the resource while the queue reports a live worker.
    loop {
        let q = ff(d, &["queue"], 0);
        assert_eq!(q[0]["action"], "reconcile");
        if q[0]["live_workers"] == json!([]) {
            break;
        }
        assert_eq!(q[0]["live_workers"], json!(["bounded"]));
        assert_eq!(holder().as_ref(), Some(&id));
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(20));
    }
    while !dir.join("steps/bounded/log-stdout.json").exists() {
        assert!(Instant::now() < deadline);
        sleep(Duration::from_millis(20));
    }
    let r = ff(d, &["recover", &id, "--confirm-clean"], 0);
    assert_eq!(r["state"], "interrupted");
    assert_eq!(r["steps"][1]["state"], "skipped");
    assert_eq!(ff(d, &["logs", &id, "bounded"], 0), "started\ndone\n");
    assert!(!dir.join("steps/later").exists());
    assert!(holder().is_none());
    assert_eq!(ff(d, &["queue"], 0)[0]["action"], "record_effects");
    ff(
        d,
        &["reconcile", &id, "Checked the worker and its outputs"],
        0,
    );
    assert_eq!(ff(d, &["queue"], 0), json!([]));
}

#[test]
fn skill_install_matches_shipped_file() {
    let t = tempfile::tempdir().unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(t.path())
        .arg("skill")
        .output()
        .unwrap();
    assert!(o.status.success());
    assert_eq!(o.stdout, include_bytes!("../skills/flowfield/SKILL.md"));
}

#[test]
fn exact_bundle_and_private_workspace() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    let p = recipe(
        root,
        json!({"version":1,"title":"Build files","steps":[
            {"id":"make","command":["sh","-ec","mkdir src; printf original > src/app; printf theme > css; printf internal > trace"],"outputs":["src/app","css"],"diagnostics":["trace"]},
            {"id":"check","needs":["make"],"workspace_from":"make","command":["sh","-ec","test ! -e trace; cat src/app css; printf edit > src/app"],"expect":"originaltheme"}
        ]}),
    );
    let r = ff(root, &["apply", &p, "--allow-local"], 0);
    let id = r["id"].as_str().unwrap();
    let pin = ff(root, &["pin", id, "make", "--as", "candidate"], 0);
    assert_eq!(pin["id"], "candidate");
    assert_eq!(pin["saved"]["hashes"].as_object().unwrap().len(), 2);
    assert_eq!(
        pin["saved"]["hashes"]["artifacts/css"],
        r["steps"][0]["evidence"]["artifacts/css"]["hash"]
    );
    ff(root, &["pin", id, "make", "--as", "../bad"], 2);
    ff(root, &["pin", id, "check"], 2);
    let check = recipe(
        root,
        json!({"version":1,"title":"Separate checks","steps":[pin,
    {"id":"verify","command":["sh","-ec","test ! -e .inputs/candidate/stdout; cat src/app css"],"expect":"originaltheme","needs":["candidate"],"workspace_from":"candidate","protect_snapshot":true}]}),
    );
    let checked = ff(root, &["apply", &check, "--allow-local"], 0);
    assert_eq!(checked["steps"][0]["reused"], true);
    assert_eq!(checked["usage"]["attempts"], 0);
    let manifest = ff(root, &["bundle", id, "make"], 0);
    let digest = manifest["hash"].as_str().unwrap();
    let dest = root.join("checked");
    let deliver = |hash: &str, exit| {
        ff(
            root,
            &[
                "bundle",
                id,
                "make",
                "--to",
                dest.to_str().unwrap(),
                "--hash",
                hash,
            ],
            exit,
        )
    };
    deliver("bad", 2);
    assert!(!dest.exists());
    fs::create_dir(&dest).unwrap();
    deliver(digest, 2);
    assert_eq!(fs::read_dir(&dest).unwrap().count(), 0);
    fs::remove_dir(&dest).unwrap();
    deliver(digest, 0);
    assert_eq!(
        fs::read_to_string(dest.join("src/app")).unwrap(),
        "original"
    );
    assert_eq!(fs::read_to_string(dest.join("css")).unwrap(), "theme");
    assert!(!dest.join("trace").exists());
    deliver(digest, 2);
    fs::write(
        root.join("runs")
            .join(id)
            .join("steps/make/files/artifacts/css"),
        "edited",
    )
    .unwrap();
    ff(root, &["bundle", id, "make"], 2);
    ff(root, &["pin", id, "make"], 2);
    assert_eq!(
        ff(root, &["apply", &check, "--allow-local"], 1)["steps"][1]["state"],
        "skipped"
    );
    ff(root, &["dashboard", "--export", "--refresh"], 2);
    let p = recipe(
        root,
        json!({"version":1,"title":"No direct edge","steps":[{"id":"check","command":["true"],"workspace_from":"absent"}]}),
    );
    ff(root, &["plan", &p], 2);
}

#[test]
fn failed_checks_retain_diagnostics_without_delivery() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"No handoff","steps":[
            {"id":"verify","command":["sh","-ec","printf fail > reason; ln -s reason link; exit 8"],"diagnostics":["reason","link","missing"]},
            {"id":"later","needs":["verify"],"command":["true"]}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 1);
    let id = r["id"].as_str().unwrap();
    assert_eq!(r["steps"][0]["exit"], 8);
    assert_eq!(r["steps"][1]["state"], "skipped");
    ff(d, &["clean", id], 0);
    assert_eq!(
        ff(d, &["logs", id, "verify", "diagnostics/reason"], 0),
        "fail"
    );
    ff(d, &["logs", id, "verify", "diagnostics/link"], 2);
    ff(d, &["bundle", id, "verify"], 2);
    let p = recipe(
        d,
        json!({"version":1,"title":"bad path","steps":[{"id":"x","command":["true"],"diagnostics":["../bad"]}]}),
    );
    ff(d, &["plan", &p], 2);
}

#[test]
fn workstream_ledger_is_scoped_idempotent_and_private() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let a = ff(
        d,
        &["run", "--allow-local", "--", "printf", "hidden-value"],
        0,
    );
    let id = a["id"].as_str().unwrap();
    // A synthetic persisted native outcome keeps this test offline.
    database(d).execute("UPDATE steps SET definition=json_set(definition,'$.command',json('[]'),'$.agent',json(?)),outcome=json_set(outcome,'$.usage',json(?)) WHERE id=?",
        rusqlite::params![json!({"harness":"codex","prompt":"hidden-prompt"}).to_string(),
            json!({"input":75,"output":6,"cached":55,"total":81,"reported_usd":null}).to_string(),id]).unwrap();
    let other = ff(d, &["run", "--allow-local", "--", "true"], 0);
    let unrelated = other["id"].as_str().unwrap();
    ff(d, &["stream", "../bad", id], 2);
    ff(d, &["stream", "example", id, id], 0);
    let one = ff(d, &["stream", "example", id], 0);
    assert_eq!(one["runs"].as_array().unwrap().len(), 1);
    assert_eq!(one["usage"]["tokens"], 81);
    ff(d, &["stream", "example", unrelated, "not-a-run"], 2);
    let usage = ff(d, &["usage", "example"], 0);
    assert_eq!(usage["events"].as_array().unwrap().len(), 1);
    assert_eq!(usage["events"][0]["cached_input_tokens"], 55);
    assert!(usage["events"][0]["reported_usd"].is_null());
    assert!(!usage.to_string().contains("hidden-"));
    ff(d, &["dashboard", "--export", "--refresh"], 0);
    let board = fs::read_to_string(d.join("stream-example.html")).unwrap();
    assert!(board.contains(id) && !board.contains(unrelated));
    assert!(board.contains("--primary: #315f80") && board.contains("prefers-color-scheme:dark"));
    assert!(board.contains("<svg aria-hidden=") && !board.contains("@import"));
    assert!(!board.contains("<script"));
}
#[path = "runtime/readiness.rs"]
mod readiness;
