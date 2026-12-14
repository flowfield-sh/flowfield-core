use super::{ff, recipe};
use serde_json::json;
use std::{fs, process::Command, thread, time::Duration};

#[test]
fn git_apply_in_a_nested_store_targets_the_step_copy() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    assert!(
        Command::new("git")
            .current_dir(d)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success()
    );
    fs::write(d.join("message"), "outer\n").unwrap();
    let script = r#"printf 'before\n' > message
git apply - <<'PATCH'
diff --git a/message b/message
--- a/message
+++ b/message
@@ -1 +1 @@
-before
+after
PATCH
cat message
git init -q
git rev-parse --is-inside-work-tree"#;
    ff(
        &d.join("nested store"),
        &[
            "run",
            "--allow-local",
            "--expect",
            "after\ntrue",
            "--",
            "sh",
            "-ec",
            script,
        ],
        0,
    );
    assert_eq!(fs::read_to_string(d.join("message")).unwrap(), "outer\n");
}

#[test]
fn reproduction_matches_status_and_output_together() {
    let t = tempfile::tempdir().unwrap();
    let check = |status, expected, code| {
        ff(
            t.path(),
            &[
                "run",
                "--allow-local",
                "--expect-exit",
                status,
                "--expect",
                expected,
                "--",
                "expr",
                "7",
                "-",
                "7",
            ],
            code,
        )
    };
    let good = check("1", "0", 0);
    assert_eq!(good["steps"][0]["exit"], 1);
    assert_eq!(good["steps"][0]["expect_exit"], 1);
    check("0", "0", 1);
    check("1", "not zero", 1);
    check("1", " ", 2);
    check("125", "0", 2);
    ff(
        t.path(),
        &["run", "--allow-local", "--expect-exit", "1", "--", "false"],
        2,
    );
}

#[test]
fn case_only_move_requires_both_verified_names() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("item"), "sample").unwrap();
    for args in [vec!["init", "-q"], vec!["add", "item"]] {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let apply = |cmd, outputs, code| {
        let p = recipe(
            d,
            json!({"version":1,"title":"Case","steps":[
                {"id":"change","command":["sh","-ec",cmd],"outputs":outputs,"removals":["item"]},
                {"id":"read","needs":["change"],"workspace_from":"change",
                 "command":["sh","-ec","test \"$(ls -1 | grep -i '^item$')\" = Item && cat Item"],"expect":"sample"}
            ]}),
        );
        ff(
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
            code,
        )
    };
    apply("true", json!(["Item"]), 1);
    apply("true", json!(["Item", "ITEM"]), 2);
    apply("mv item tmp && mv tmp Item", json!(["Item"]), 0);
    assert_eq!(fs::read_to_string(repo.join("item")).unwrap(), "sample");
    if repo.join("Item").exists() {
        fs::rename(repo.join("item"), repo.join("tmp")).unwrap();
        fs::rename(repo.join("tmp"), repo.join("Item")).unwrap();
        apply("true", json!(["Item"]), 2);
    }
}

#[test]
fn waiters_keep_arrival_order_across_cancellation_and_stale_tickets() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let device = super::reserve(d, true);
    let stale = super::reserve(d, false);
    let stale_id = stale.1.clone();
    stale.2.unlock().unwrap();
    let order = d.join("order");
    let mut ids = vec![];
    for item in ["first", "middle", "last"] {
        let p = recipe(
            d,
            json!({"version":1,"title":item,"steps":[
                {"id":"work","resource":"device","resource_timeout_s":15,
                 "command":["sh","-ec","echo \"$1\" >> \"$2\"","sh",item,order]}
            ]}),
        );
        let r = ff(d, &["apply", &p, "--detach", "--allow-local"], 0);
        let id = r["id"].as_str().unwrap().to_owned();
        let mut seen = false;
        for _ in 0..150 {
            let step = &ff(d, &["show", &id], 0)["steps"][0];
            if step["resource_wait"]["position"] == ids.len() + 1 {
                seen = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert!(seen, "missing queue position for {item}");
        ids.push(id);
    }
    ff(d, &["stop", &ids[1]], 0);
    ff(d, &["wait", &ids[1]], 1);
    drop(device);
    for i in [0, 2] {
        let r = ff(d, &["wait", &ids[i]], 0);
        assert!(r["steps"][0]["resource_wait"]["position"].is_null());
    }
    assert_eq!(
        super::database(d)
            .query_row(
                "SELECT count(*) FROM resource_queue WHERE id=?",
                [stale_id],
                |r| r.get::<_, u32>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(fs::read_to_string(order).unwrap(), "first\nlast\n");
}

#[test]
fn verification_reports_lost_results_and_evidence_records() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--output",
            "sample",
            "--",
            "touch",
            "sample",
        ],
        0,
    );
    let id = r["id"].as_str().unwrap();
    super::database(d)
        .execute(
            "DELETE FROM artifacts WHERE id=? AND path='artifacts/sample'",
            [id],
        )
        .unwrap();
    let report = ff(d, &["verify-store"], 1);
    assert!(
        report["issues"][0]
            .as_str()
            .unwrap()
            .contains("missing evidence record")
    );
    super::clear_outcomes(d, id, "passed");
    let report = ff(d, &["verify-store"], 1);
    assert!(
        report["issues"][0]
            .as_str()
            .unwrap()
            .contains("incomplete results")
    );
}

#[test]
fn restored_workflow_repairs_only_proven_missing_receipts() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    ff(d, &["verify-store"], 1);
    assert!(!d.join("runs").exists());
    let source = ff(d, &["run", "--allow-local", "--", "printf", "ok"], 0);
    ff(d, &["register", "check", source["id"].as_str().unwrap()], 0);
    let dispatch = |key| {
        let job = ff(d, &["dispatch", "check", "--key", key], 0);
        let id = job["id"].as_str().unwrap().to_owned();
        ff(d, &["wait", &id], 0);
        id
    };
    let first = dispatch("a");
    let db = super::database(d);
    let key: String = db
        .query_row("SELECT request FROM requests", [], |r| r.get(0))
        .unwrap();
    let remove = || {
        assert_eq!(
            db.execute("DELETE FROM requests WHERE request=?", [&key])
                .unwrap(),
            1
        )
    };
    let second = dispatch("b");
    assert_ne!(first, second);
    remove();
    assert_eq!(ff(d, &["verify-store"], 1)["repaired"], 0);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM requests WHERE request=?",
            [&key],
            |r| r.get::<_, i32>(0)
        )
        .unwrap(),
        0
    );
    assert_eq!(dispatch("a"), first);
    remove();
    let fix = || ["verify-store", "--repair-receipts"];
    assert_eq!(ff(d, &fix(), 0)["repaired"], 1);
    assert_eq!(ff(d, &fix(), 0)["repaired"], 0);
    db.execute("UPDATE requests SET id=? WHERE request=?", [&second, &key])
        .unwrap();
    fs::write(
        d.join("runs").join(&first).join("steps/run/files/stdout"),
        "no",
    )
    .unwrap();
    let problems = ff(d, &fix(), 1);
    assert_eq!(problems["repaired"], 0);
    assert_eq!(problems["issues"].as_array().unwrap().len(), 2);
    assert_eq!(
        db.query_row("SELECT id FROM requests WHERE request=?", [&key], |r| {
            r.get::<_, String>(0)
        })
        .unwrap(),
        second
    );
    ff(d, &["dispatch", "check", "--key", "a"], 2);
    assert_eq!(fs::read_dir(d.join("runs")).unwrap().count(), 3);
}
