use super::*;
use std::sync::{Arc, Barrier};

fn legacy(d: &Path, id: &str) {
    let dir = d.join("runs").join(id);
    fs::create_dir_all(dir.join("source")).unwrap();
    let run = json!({
        "id":id,"actor":"tester","created_ms":12,"ended_ms":null,"state":"queued",
        "source":"empty","snapshot":blake3::hash(b"").to_hex().to_string(),
        "parent":null,"plan":{"title":"Publish notes","version":1,"steps":[
            {"id":"compile","command":["true"]},{"id":"check","needs":["compile"],"question":"Ship?"}]},
        "results":{},"events":[{"at_ms":12,"step":null,"state":"queued","actor":"tester"}]
    });
    fs::write(dir.join("run.json"), run.to_string()).unwrap();
}
fn v1(d: &Path) {
    database(d).execute_batch("CREATE TABLE runs(project TEXT,id TEXT,stamp TEXT,created INTEGER,state TEXT,search TEXT,summary TEXT);
        CREATE TABLE attempts(ordinal INTEGER); PRAGMA user_version=1;").unwrap();
}

#[test]
fn migration_is_atomic_and_stale_files_never_replace_database_rows() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let project = d.join("projects/site");
    let id = "1".repeat(32);
    legacy(d, &id);
    legacy(&project, &id);
    v1(d);
    let bad = project.join("streams/publication.json");
    fs::create_dir_all(bad.parent().unwrap()).unwrap();
    fs::write(&bad, "broken").unwrap();
    ff(d, &["list"], 2);
    assert_eq!(
        database(d)
            .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        1
    );
    assert!(!d.join(".store-version").exists());
    fs::write(&bad, json!([id]).to_string()).unwrap();
    assert_eq!(
        ff(
            d,
            &["--project", "site", "list", "--query", "publication"],
            0
        )[0]["id"],
        id
    );
    let db = database(d);
    assert_eq!(
        db.query_row("SELECT count(*) FROM steps", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        4
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM events", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        2
    );
    ff(&project, &["list"], 2);
    assert!(!project.join("history.sqlite3").exists());
    assert_eq!(ff(d, &["list", "--query", "publication"], 0), json!([]));
    for path in [project.join("runs").join(&id).join("run.json"), bad] {
        fs::write(path, "no longer a record").unwrap();
    }
    legacy(&project, &"2".repeat(32));
    let version = || {
        db.query_row("PRAGMA data_version", [], |r| r.get::<_, u64>(0))
            .unwrap()
    };
    let before = version();
    let list = ff(d, &["--project", "site", "list"], 0);
    assert_eq!(list.as_array().unwrap().len(), 1);
    assert_eq!(list[0]["steps"][1]["id"], "check");
    assert_eq!(
        ff(d, &["--project", "site", "stream", "publication"], 0)["runs"][0]["id"],
        id
    );
    assert_eq!(
        ff(d, &["--project", "site", "show", &id], 0)["state"],
        "queued"
    );
    assert_eq!(version(), before, "read paths wrote to the database");
}

#[test]
fn concurrent_first_use_imports_once_and_refuses_a_live_supervisor() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let id = "3".repeat(32);
    legacy(d, &id);
    let guard = fs::File::create(d.join("runs").join(&id).join("owner")).unwrap();
    guard.lock().unwrap();
    ff(d, &["list"], 2);
    drop(guard);
    let gate = Arc::new(Barrier::new(6));
    std::thread::scope(|s| {
        for n in 0..6 {
            let start = gate.clone();
            let id = &id;
            s.spawn(move || {
                start.wait();
                assert_eq!(ff(d, &["list"], 0)[0]["id"], *id);
                ff(d, &["stream", &format!("batch{n}"), id], 0);
            });
        }
    });
    let db = database(d);
    assert_eq!(
        db.query_row("SELECT count(*) FROM streams", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        6
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM runs", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        1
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
    assert!(ff(d, &["catalog"], 0)[0]["last"].is_null());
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
