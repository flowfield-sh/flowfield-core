use super::*;
use std::sync::{Arc, Barrier};

#[test]
fn only_empty_databases_are_initialized() {
    for version in [0, 1, 2, 3, 99] {
        let t = tempfile::tempdir().unwrap();
        let d = t.path();
        let db = database(d);
        db.execute_batch("CREATE TABLE unrelated(x); INSERT INTO unrelated VALUES (42);")
            .unwrap();
        db.pragma_update(None, "user_version", version).unwrap();
        ff(d, &["list"], 2);
        assert_eq!(
            db.query_row("SELECT x FROM unrelated", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            42
        );
        assert_eq!(
            db.query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
                .unwrap(),
            version
        );
        assert!(!d.join(".store-version").exists());
    }
}

#[test]
fn only_sqlite_supplies_run_history() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let dir = d.join("runs").join("1".repeat(32));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("run.json"), "invalid").unwrap();
    assert_eq!(ff(d, &["list"], 0), json!([]));
    let run = ff(
        d,
        &["--project", "site", "run", "--allow-local", "--", "true"],
        0,
    );
    let project = d.join("projects/site");
    ff(&project, &["list"], 2);
    assert!(!project.join("history.sqlite3").exists());
    let db = database(d);
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, u64>(0))
            .unwrap()
    };
    let before = version();
    assert_eq!(ff(d, &["--project", "site", "list"], 0)[0]["id"], run["id"]);
    assert_eq!(ff(d, &["list"], 0), json!([]));
    assert_eq!(version(), before, "read paths wrote to the database");
    drop(db);
    fs::rename(d.join("history.sqlite3"), d.join("missing")).unwrap();
    ff(d, &["list"], 2);
    assert!(!d.join("history.sqlite3").exists());
}

#[test]
fn concurrent_first_use_creates_one_store() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let gate = Arc::new(Barrier::new(6));
    std::thread::scope(|s| {
        for n in 0..6 {
            let start = gate.clone();
            s.spawn(move || {
                start.wait();
                assert_eq!(
                    ff(d, &["--project", &format!("batch{n}"), "list"], 0),
                    json!([])
                );
            });
        }
    });
    assert_eq!(
        database(d)
            .query_row("SELECT count(*) FROM projects", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        7
    );
}

#[test]
fn dispatch_failure_rolls_back_budget_registration_and_all_run_rows() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    ff(d, &["budget", "jobs", "--limit", "2"], 0);
    let source = ff(
        d,
        &["run", "--budget", "jobs", "--allow-local", "--", "true"],
        0,
    );
    let id = source["id"].as_str().unwrap();
    ff(d, &["register", "checks", id], 0);
    let db = database(d);
    db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON requests BEGIN SELECT raise(ABORT,'injected failure'); END;").unwrap();
    let dispatch = ["dispatch", "checks", "--key", "release"];
    ff(d, &dispatch, 2);
    for table in ["runs", "steps", "summaries"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, u32>(0))
                .unwrap(),
            1
        );
    }
    assert_eq!(fs::read_dir(d.join("runs")).unwrap().count(), 1);
    assert_eq!(ff(d, &["budget", "jobs"], 0)["remaining"], 1);
    assert!(ff(d, &["recipes", "--registered"], 0)[0]["last"].is_null());
    db.execute_batch("DROP TRIGGER fail").unwrap();
    let job = ff(d, &dispatch, 0);
    ff(d, &["wait", job["id"].as_str().unwrap()], 0);
    assert_eq!(ff(d, &dispatch, 0)["id"], job["id"]);
    assert_eq!(ff(d, &["budget", "jobs"], 0)["remaining"], 0);
    ff(d, &["verify-store"], 0);
}

#[test]
fn history_is_independent_of_artifacts_but_verification_checks_the_bytes() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let job = ff(d, &["run", "--allow-local", "--", "printf", "done"], 0);
    let id = job["id"].as_str().unwrap();
    let dir = d.join("runs").join(id);
    assert!(!dir.join("run.json").exists());
    assert!(!d.join("catalog").exists());
    let db = database(d);
    assert_eq!(
        db.query_row("SELECT state FROM steps WHERE id=?", [id], |r| r
            .get::<_, String>(0))
            .unwrap(),
        "passed"
    );
    assert_eq!(
        db.query_row(
            "SELECT bytes FROM artifacts WHERE id=? AND path='stdout'",
            [id],
            |r| r.get::<_, u64>(0)
        )
        .unwrap(),
        4
    );
    fs::rename(&dir, d.join("unmounted")).unwrap();
    assert_eq!(ff(d, &["list"], 0)[0]["id"], id);
    assert_eq!(ff(d, &["show", id], 0)["steps"][0]["state"], "passed");
    assert!(
        !ff(d, &["verify-store"], 1)["issues"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    fs::rename(d.join("unmounted"), &dir).unwrap();
    ff(d, &["verify-store"], 0);
}

#[test]
fn internal_service_lock_does_not_reserve_a_user_resource() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    ff(d, &["list"], 0);
    let service = fs::File::create(d.join("locks/service")).unwrap();
    service.lock().unwrap();
    let r = ff(
        d,
        &[
            "run",
            "--allow-local",
            "--resource",
            "service",
            "--resource-timeout",
            "1",
            "--",
            "true",
        ],
        0,
    );
    assert_eq!(r["state"], "passed");
    assert_eq!(
        database(d)
            .query_row("SELECT count(*) FROM resource_queue", [], |r| r
                .get::<_, u32>(0))
            .unwrap(),
        0
    );
}

fn git(repo: &Path, args: &[&str]) {
    assert!(
        Command::new("git")
            .current_dir(repo)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.org",
                "-c",
                "commit.gpgsign=false"
            ])
            .args(args)
            .status()
            .unwrap()
            .success()
    );
}
#[test]
fn review_is_bound_to_the_saved_source_and_live_checkout() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let path = repo.to_str().unwrap();
    let p = recipe(
        d,
        json!({"version":1,"title":"Read","steps":[{"id":"review","question":"Keep?"}]}),
    );
    fs::write(repo.join("item"), "a").unwrap();
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "-qm", "first"]);
    let original = ff(d, &["apply", &p, "--repo", path], 3);
    assert_eq!(original["review_source"]["status"], "current");
    let id = original["id"].as_str().unwrap();
    let rev = original["revision"].as_str().unwrap();
    assert!(!original.to_string().contains(path));
    fs::write(repo.join("item"), "b").unwrap();
    git(&repo, &["commit", "-qam", "next"]);
    let current = ff(d, &["show", id], 0);
    assert_eq!(current["review_source"]["status"], "changed");
    assert_eq!(current["review_source"]["reviewed"], original["source"]);
    assert_ne!(current["revision"], rev);
    ff(
        d,
        &[
            "answer",
            id,
            "review",
            "OK",
            "--revision",
            rev,
            "--decision",
            "approve",
        ],
        2,
    );
    assert_eq!(ff(d, &["show", id], 0)["state"], "waiting");
    database(d).execute("DELETE FROM checkouts", []).unwrap();
    assert_eq!(
        ff(d, &["show", id], 0)["review_source"]["status"],
        "unlinked"
    );
    ff(d, &["context", id, "--repo", path, "--track"], 0);
    assert_eq!(ff(d, &["show", id], 0)["revision"], current["revision"]);
    let repeated = ff(d, &["repeat", id], 3);
    assert_eq!(repeated["review_source"], current["review_source"]);
    fs::rename(&repo, d.join("moved")).unwrap();
    assert_eq!(
        ff(d, &["show", id], 0)["review_source"]["status"],
        "unavailable"
    );
    fs::rename(d.join("moved"), &repo).unwrap();
    let r = ff(
        d,
        &[
            "answer",
            id,
            "review",
            "Keep the original",
            "--decision",
            "approve",
            "--revision",
            current["revision"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(r["source"], original["source"]);
}

#[test]
fn snapshots_share_frozen_bytes_only_and_track_uncommitted_edits() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir_all(repo.join("sub")).unwrap();
    git(&repo, &["init", "-q"]);
    fs::write(repo.join("sub/a"), "original").unwrap();
    fs::write(repo.join("sub.b"), "same").unwrap();
    fs::write(repo.join("tool"), "same").unwrap();
    fs::set_permissions(repo.join("tool"), fs::Permissions::from_mode(0o700)).unwrap();
    git(&repo, &["add", "."]);
    let p = recipe(
        d,
        json!({"version":1,"title":"Change","steps":[
        {"id":"edit","command":["sh","-ec","test -x tool; test ! -x sub.b; echo altered > sub.b"]},
        {"id":"review","needs":["edit"],"question":"Keep?"}]}),
    );
    let apply = || {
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
            3,
        )
    };
    let a = apply();
    assert_eq!(a["review_source"]["status"], "current");
    fs::write(repo.join("sub/a"), "changed").unwrap();
    let a_id = a["id"].as_str().unwrap();
    assert_eq!(
        ff(d, &["show", a_id], 0)["review_source"]["status"],
        "changed"
    );
    let b = apply();
    let left = d.join("runs").join(a_id);
    let right = d.join("runs").join(b["id"].as_str().unwrap());
    let ino = |dir: &Path, name: &str| fs::metadata(dir.join(name)).unwrap().ino();
    assert_eq!(ino(&left, "source/sub.b"), ino(&right, "source/sub.b"));
    assert_ne!(ino(&left, "source/tool"), ino(&left, "source/sub.b"));
    assert_ne!(ino(&left, "source/sub/a"), ino(&right, "source/sub/a"));
    assert_ne!(ino(&left, "source/sub.b"), ino(&repo, "sub.b"));
    assert_ne!(
        ino(&left, "source/sub.b"),
        ino(&left, "steps/edit/work/sub.b")
    );
    assert_eq!(
        fs::read_to_string(left.join("source/sub.b")).unwrap(),
        "same"
    );
    assert_eq!(
        fs::read_to_string(left.join("source/sub/a")).unwrap(),
        "original"
    );
    ff(d, &["verify-store"], 0);
}

#[test]
fn one_project_cannot_block_another_projects_resource() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let busy = super::reserve(d, true);
    let r = ff(
        d,
        &[
            "--project",
            "other",
            "run",
            "--allow-local",
            "--resource",
            "device",
            "--resource-timeout",
            "1",
            "--",
            "true",
        ],
        0,
    );
    assert_eq!(r["state"], "passed");
    assert_eq!(
        database(d)
            .query_row("SELECT id FROM resource_queue WHERE held=1", [], |r| r
                .get::<_, String>(
                0
            ))
            .unwrap(),
        busy.1
    );
}
