use super::*;

#[test]
fn noisy_commands_keep_running_without_truncating_declared_files() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    ff(d, &["project", "--log-bytes", "11"], 0);
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--outputs",
            "answer",
            "--",
            "sh",
            "-c",
            "head -c 35000000 /dev/zero; printf 1234567890123456; printf abcdefghijklmnop >&2; printf 0123456789abcdef >answer",
        ],
        0,
    );
    let id = r["id"].as_str().unwrap();
    let step = &r["steps"][0];
    assert_eq!(step["discarded_bytes"]["stdout"], 35000005);
    assert_eq!(step["discarded_bytes"]["stderr"], 5);
    for (key, want) in [
        ("stdout", "... tail only ...\n67890123456"),
        ("stderr", "... tail only ...\nfghijklmnop"),
        ("artifacts/answer", "0123456789abcdef"),
    ] {
        assert_eq!(ff(d, &["logs", id, "run", key], 0), want);
    }
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--log-bytes",
            "3",
            "--expect",
            "yes",
            "--",
            "printf",
            "notyes",
        ],
        1,
    );
    assert!(
        r["steps"][0]["note"]
            .as_str()
            .unwrap()
            .contains("incomplete")
    );
    let p = recipe(
        d,
        json!({"version":1,"title":"Use data","steps":[
           {"id":"print","command":["printf","notyes"],"log_bytes":3},
           {"id":"use","command":["true"],"needs":["print"],"inputs":{"print":["stdout"]}}
        ]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 1);
    assert!(
        r["steps"][1]["note"]
            .as_str()
            .unwrap()
            .contains("incomplete log")
    );
}

#[test]
fn mcp_exposes_only_chosen_operations_and_follows_a_live_step() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let chat = |selection: &str, calls: Vec<Value>| {
        let mut wire_in = vec![
            json!({"jsonrpc":"2.0","id":0,"method":"initialize"}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","method":"tools/list","id":1}),
        ];
        for (i, params) in calls.into_iter().enumerate() {
            wire_in.push(json!({"jsonrpc":"2.0","method":"tools/call","id":i+2,"params":params}));
        }
        wire(d, &["mcp", "--tools", selection], &wire_in)
    };
    let run = json!({"name":"run","arguments":{"command":["sh","-c","printf start; sleep 1; printf end"],"allow_local":true,"log_bytes":6}});
    let denied = chat("read", vec![run.clone()]);
    assert_eq!(denied[2]["result"]["isError"], true);
    let x = chat(
        "run",
        vec![
            json!({"name":"stop","arguments":{"id":"no"}}),
            json!({"name":"run","arguments":{"command":["true"],"home":"other"}}),
            run,
        ],
    );
    assert_eq!(x[1]["result"]["tools"].as_array().unwrap().len(), 1);
    assert_eq!(x[2]["result"]["isError"], true);
    assert_eq!(x[3]["result"]["isError"], true);
    let read = |x: &Value| -> Value {
        assert_eq!(x["result"]["isError"], false, "{x}");
        serde_json::from_str(x["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    };
    let r = read(&x[4]);
    let id = r["id"].as_str().unwrap();
    let logs = |cursor: u64| {
        read(
            &chat(
                "read_logs",
                vec![
                    json!({"name":"read_logs","arguments":{"id":id,"step":"run","file":"stdout","cursor":cursor}}),
                ],
            )[2],
        )
    };
    for _ in 0..40 {
        if logs(0)["text"] == "start" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    assert_eq!(logs(0)["done"], false);
    let output = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(d)
        .args(["logs", id, "run", "--follow"])
        .output()
        .unwrap();
    assert_eq!(output.stdout, b"startend");
    let result = logs(5);
    assert_eq!(result["text"], "end");
    assert_eq!(result["done"], true);
    assert_eq!(logs(0)["skipped_bytes"], 2);
}

#[test]
fn independent_dispatches_share_slots_and_request_keys() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let gate = d.join("hold");
    let original = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--",
            "sh",
            "-c",
            r#"while [ -e "$1" ]; do sleep 0.05; done"#,
            "hold",
            gate.to_str().unwrap(),
        ],
        0,
    );
    fs::write(&gate, "hold").unwrap();
    ff(
        d,
        &["register", "daily", original["id"].as_str().unwrap()],
        0,
    );
    ff(d, &["project", "--parallel", "2"], 0);
    let jobs = std::thread::scope(|scope| {
        let futures = ["one", "two", "one", "three"]
            .map(|key| scope.spawn(move || ff(d, &["dispatch", "daily", "--key", key], 0)));
        futures.map(|f| f.join().unwrap())
    });
    assert_eq!(jobs[0]["id"], jobs[2]["id"]);
    let mut overlap = false;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::time::Instant::now() < deadline {
        let rows = ff(d, &["list"], 0);
        assert_eq!(rows.as_array().unwrap().len(), 4);
        let states: Vec<_> = rows
            .as_array()
            .unwrap()
            .iter()
            .map(|r| &r["steps"][0]["state"])
            .collect();
        assert!(states.iter().filter(|s| ***s == "running").count() <= 2);
        if states.iter().filter(|s| ***s == "running").count() == 2
            && states.iter().any(|s| **s == "queued")
        {
            overlap = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fs::remove_file(gate).unwrap();
    assert!(overlap);
    for job in jobs {
        ff(d, &["wait", job["id"].as_str().unwrap()], 0);
    }
    let res = ff(d, &["recipes", "--registered"], 0);
    assert_eq!(res[0]["name"], "daily");
    ff(d, &["verify-store"], 0);
}

#[test]
fn database_persists_search_and_isolates_projects() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let a = ff(d, &["run", "--allow-local", "--", "true"], 0);
    ff(d, &["stream", "Docs", a["id"].as_str().unwrap()], 0);
    for _ in 0..2 {
        assert_eq!(ff(d, &["list", "--query", "DOCS"], 0)[0]["id"], a["id"]);
        assert_eq!(ff(d, &["--project", "private", "list"], 0), json!([]));
        let p = d.join("history.sqlite3");
        assert_eq!(
            rusqlite::Connection::open(&p)
                .unwrap()
                .query_row("SELECT count(*) FROM runs", [], |row| row
                    .get::<_, usize>(0))
                .unwrap(),
            1
        );
    }
    let path = d.join("history.sqlite3");
    fs::rename(&path, d.join("backup")).unwrap();
    ff(d, &["list"], 2);
    assert!(!path.exists());
}

#[test]
fn interleaved_dispatch_cannot_replace_a_waiting_timer() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let plan = recipe(
        d,
        json!({"version":1,"title":"Review","steps":[{"id":"ask","question":"Continue?"}]}),
    );
    let id = ff(d, &["apply", &plan], 3);
    let id = id["id"].as_str().unwrap();
    ff(d, &["answer", id, "ask", "ok"], 0);
    ff(
        d,
        &["register", "gate", id, "--every", "1", "--count", "2"],
        0,
    );
    let first = ff(d, &["tick"], 0);
    let first = first[0]["id"].as_str().unwrap();
    ff(d, &["wait", first], 3);
    let manual = ff(d, &["dispatch", "gate", "--key", "case-b"], 0);
    let manual = manual["id"].as_str().unwrap();
    ff(d, &["wait", manual], 3);
    ff(d, &["answer", manual, "ask", "ok"], 0);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(ff(d, &["tick"], 0), json!([]));
    ff(d, &["answer", first, "ask", "ok"], 0);
    let next = ff(d, &["tick"], 0);
    ff(d, &["wait", next[0]["id"].as_str().unwrap()], 3);
}

#[test]
fn names_are_consistent_across_plans_flags_and_tools() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let definition = recipe(
        d,
        json!({"version":1,"title":"Shared","steps":[{"id":"test","command":["true"],"timeout":12,"resource":"lab","resource_timeout":6}]}),
    );
    let a = ff(d, &["save", "shared", &definition], 0);
    let plan = ff(d, &["plan", "@shared"], 0);
    let step = &plan["steps"][0];
    assert_eq!(step["timeout"], 12);
    assert_eq!(step["resource_timeout"], 6);
    let saved: String = database(d)
        .query_row(
            "SELECT data FROM records WHERE kind='recipes' AND key='shared'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&saved).unwrap()["revisions"][0]["plan"],
        plan
    );
    let b = ff(d, &["save", "copy", &recipe(d, plan)], 0);
    assert_eq!(a["hash"], b["hash"]);
    let run = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--timeout",
            "12",
            "--resource",
            "lab",
            "--resource-timeout",
            "6",
            "--log-bytes",
            "1024",
            "--",
            "true",
        ],
        0,
    );
    let step = &run["steps"][0];
    assert_eq!(step["timeout"], 12);
    assert_eq!(step["resource_timeout"], 6);
    assert_eq!(step["log_bytes"], 1024);
    let list = ff(d, &["mcp", "--list-tools"], 0);
    let run = list["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "run")
        .unwrap();
    for field in ["timeout", "resource_timeout", "log_bytes"] {
        assert_eq!(run["inputSchema"]["properties"][field]["type"], "integer");
    }
}

#[test]
fn explicit_home_named_like_a_project_keeps_its_own_database() {
    let temp = tempfile::tempdir().unwrap();
    let nested = temp.path().join("projects").join("web");
    ff(&nested, &["list"], 0);
    assert!(nested.join("history.sqlite3").is_file());
    assert!(!temp.path().join("history.sqlite3").exists());
}

#[test]
fn reject_superseded_names_instead_of_guessing() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    for field in ["timeout_s", "resource_timeout_s"] {
        let spec = json!({"version":1,"title":"Test","steps":[{"id":"test","command":["true"],"resource":"lab",field:12}]});
        let f = recipe(d, spec);
        ff(d, &["plan", &f], 2);
    }
    for args in [
        vec!["board"],
        vec!["recheck", "job"],
        vec!["catalog"],
        vec!["run", "--output", "item", "--", "true"],
        vec!["answer", "job", "test", "stop", "--reject"],
    ] {
        let result = Command::new(env!("CARGO_BIN_EXE_flowfield"))
            .arg("--home")
            .arg(d)
            .args(args)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&result.stderr).contains("Usage:"));
    }
}
