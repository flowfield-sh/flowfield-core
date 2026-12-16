use super::*;

const REVIEW: &str = "tests/fixtures/v1/review.json";
fn git(dir: &Path, args: &[&str]) {
    let o = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=Checks",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{o:?}");
}
#[test]
fn released_formats_and_pending_decisions_survive_reopening() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let expected = "48cac2969d34e239a94051131b0571bc8b594585eb34e3925154d2998b546e01";
    for args in [
        &["validate", REVIEW][..],
        &[
            "validate",
            "tests/fixtures/v1/template.json",
            "--settings",
            "tests/fixtures/v1/settings.json",
        ],
    ] {
        assert_eq!(ff(d, args, 0)["recipes"][0]["hash"], expected);
    }
    for kind in ["recipe", "settings"] {
        assert_eq!(
            ff(d, &["schema", kind], 0)["properties"]["version"]["const"],
            1
        );
    }
    let file = recipe(d, json!({"version":2,"steps":{}}));
    ff(
        d,
        &[
            "validate",
            "tests/fixtures/v1/template.json",
            "--settings",
            &file,
        ],
        1,
    );
    assert!(!d.join("history.sqlite3").exists());
    let saved = ff(d, &["save", "candidate", REVIEW], 0);
    assert_eq!(saved["hash"], expected);
    let pending = ff(d, &["apply", "@candidate", "--allow-local"], 3);
    let id = pending["id"].as_str().unwrap();
    assert_eq!(ff(d, &["migrate", "--check"], 0)["pending"], 0);
    assert!(ff(d, &["migrate"], 0).get("backup").is_none());
    assert_eq!(ff(d, &["show", id], 0)["state"], "waiting");
    ff(d, &["verify-store"], 0);
}
#[test]
fn nested_checkout_selects_local_state_and_isolates_invalid_recipes() {
    let t = tempfile::tempdir().unwrap();
    let base = t.path().canonicalize().unwrap();
    let repo = base.join("repo");
    let sub = repo.join("pkg/sub");
    let config = repo.join(".flowfield");
    let dir = config.join("recipes");
    let state = config.join("state");
    fs::create_dir_all(&sub).unwrap();
    fs::create_dir(&config).unwrap();
    fs::write(config.join(".gitignore"), "/local").unwrap();
    git(&repo, &["init", "-q"]);
    let local = |args: &[&str], code: i32| {
        let o = Command::new(env!("CARGO_BIN_EXE_flowfield"))
            .env_remove("FLOWFIELD_HOME")
            .env("HOME", &base)
            .current_dir(&sub)
            .arg("--json")
            .args(args)
            .output()
            .unwrap();
        assert_eq!(o.status.code(), Some(code), "{o:?}");
        serde_json::from_slice::<Value>(&o.stdout).unwrap()
    };
    for _ in 0..2 {
        assert_eq!(local(&["init"], 0)["home"], json!(state));
    }
    assert_eq!(
        fs::read_to_string(config.join(".gitignore")).unwrap(),
        "/local\n/state/\n"
    );
    local(&["--home", base.join("other").to_str().unwrap(), "list"], 0);
    assert!(!state.exists());
    assert_eq!(local(&["recipes"], 0), json!([]));
    fs::copy(REVIEW, dir.join("check.json")).unwrap();
    fs::write(dir.join("future.json"), r#"{"version":22}"#).unwrap();
    fs::write(dir.join("bad.json"), "bad").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "Add definitions"]);
    fs::write(dir.join("check.json"), "unfinished local edit").unwrap();
    let listed = local(&["recipes"], 0);
    let rows = listed.as_array().unwrap();
    assert_eq!(rows.len(), 3);
    local(&["dashboard", "--export"], 0);
    assert_eq!(rows.iter().filter(|x| x["valid"] == false).count(), 2);
    assert!(
        local(&["validate"], 1)["recipes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|x| x["valid"] == false)
    );
    local(&["apply", "@repo/check", "--allow-local"], 3);
    assert!(state.join("history.sqlite3").is_file());
    assert!(!base.join(".flowfield").exists());
    git(&repo, &["add", "-f", ".flowfield/state/history.sqlite3"]);
    local(&["list"], 2);
    local(&["init"], 2);
}
#[test]
fn init_will_not_write_through_a_symlink() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    git(d, &["init", "-q"]);
    std::os::unix::fs::symlink(d, d.join(".flowfield")).unwrap();
    ff(d, &["init", "--repo", d.to_str().unwrap()], 2);
    assert!(!d.join(".gitignore").exists());
}
#[test]
fn prune_keeps_dependencies_shared_snapshots_and_history() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("shared"), vec![7; 131072]).unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "Add shared file"]);
    let run = || {
        ff(
            d,
            &[
                "run",
                "--repo",
                repo.to_str().unwrap(),
                "--allow-local",
                "--",
                "printf",
                "result",
            ],
            0,
        )
    };
    let a = run();
    let b = run();
    let old = a["id"].as_str().unwrap();
    let kept = b["id"].as_str().unwrap();
    let c = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--outputs",
            "result",
            "--",
            "touch",
            "result",
        ],
        0,
    );
    let pinned = c["id"].as_str().unwrap();
    ff(d, &["pin", pinned, "run"], 0);
    let wait = ff(d, &["apply", REVIEW, "--allow-local"], 3);
    let review = wait["id"].as_str().unwrap();
    assert_eq!(a["storage"]["output_bytes"], 6);
    let sizes = ff(d, &["storage", old], 0);
    assert!(sizes["runs"][0]["snapshot_bytes"].as_u64().unwrap() > 0);
    assert!(sizes["store_bytes"].as_u64().unwrap() >= sizes["project_bytes"].as_u64().unwrap());
    ff(d, &["project", "--keep-days", "1"], 0);
    database(d)
        .execute("UPDATE runs SET ended=1 WHERE ended IS NOT NULL", [])
        .unwrap();
    let plan = || ff(d, &["retention", "--prune"], 0);
    let prune = |v: &Value, code| {
        ff(
            d,
            &[
                "retention",
                "--prune",
                "--apply",
                "--plan-hash",
                v["plan_hash"].as_str().unwrap(),
            ],
            code,
        )
    };
    let stale = plan();
    assert_eq!(stale["protected"][review], "unfinished");
    assert_eq!(stale["protected"][pinned], "pin");
    ff(d, &["stream", "release", kept], 0);
    prune(&stale, 2);
    let selected = plan();
    assert_eq!(selected["expired"], json!([old]));
    assert!(
        selected["selected_bytes"].as_u64().unwrap()
            > selected["reclaimable_bytes"].as_u64().unwrap()
    );
    assert!(d.join("runs").join(old).exists());
    fs::write(d.join("runs").join(old).join("late-note"), "new").unwrap();
    prune(&selected, 2);
    prune(&plan(), 0);
    ff(d, &["repeat", old, "--allow-local"], 2);
    ff(d, &["clean", old], 2);
    assert!(!d.join("runs").join(old).exists());
    assert!(ff(d, &["show", old], 0)["pruned_ms"].is_number());
    assert!(d.join("runs").join(kept).join("source/shared").is_file());
    assert_eq!(plan()["expired"], json!([]));
    ff(d, &["verify-store"], 0);
    database(d)
        .execute(
            "UPDATE records SET data=json_set(data,'$.complete',json('false')) WHERE kind='pruned'",
            [],
        )
        .unwrap();
    ff(d, &["verify-store"], 1);
    let retry = plan();
    assert_eq!(retry["pending_cleanup"], json!([old]));
    prune(&retry, 0);
    ff(d, &["verify-store"], 0);
}
