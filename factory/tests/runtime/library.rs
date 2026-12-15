use super::{ff, recipe};
use serde_json::json;
use std::{fs, process::Command};

#[test]
fn recipes_are_immutable_and_never_grant_authority() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"Check tags","description":"Check a package","tags":["release"],"steps":[{"id":"check","command":["printf","private-argument"]}]}),
    );
    let a = ff(d, &["save", "check", &p], 0);
    assert_eq!(ff(d, &["save", "check", &p], 0), a);
    assert!(ff(d, &["list"], 0).as_array().unwrap().is_empty());
    assert!(
        ff(d, &["recipes", "--registered"], 0)
            .as_array()
            .unwrap()
            .is_empty()
    );
    let list = ff(d, &["recipes", "RELEASE package"], 0);
    assert_eq!(list[0], a);
    let remote = super::wire(
        d,
        &["gateway"],
        &[json!({"action":"recipes","query":"release"})],
    );
    assert_eq!(remote[0]["result"], list);
    assert!(!list.to_string().contains("private-argument"));
    assert_eq!(ff(d, &["--project", "other", "recipes"], 0), json!([]));
    ff(d, &["--project", "other", "plan", "@check"], 2);
    ff(d, &["apply", "@check"], 2);
    let old = a["reference"].as_str().unwrap();
    let p = recipe(
        d,
        json!({"version":1,"title":"New check","steps":[{"id":"approved","question":"Archive?"}]}),
    );
    ff(d, &["save", "check", &p], 2);
    ff(d, &["save", "check", &p, "--replace", "wrong"], 2);
    let b = ff(
        d,
        &[
            "save",
            "check",
            &p,
            "--replace",
            a["hash"].as_str().unwrap(),
        ],
        0,
    );
    assert_eq!(b["revision"], 2);
    assert_eq!(ff(d, &["plan", "@check"], 0)["title"], "New check");
    assert_eq!(ff(d, &["plan", old], 0)["title"], "Check tags");
    ff(
        d,
        &[
            "apply",
            "@check",
            "--recipe-hash",
            a["hash"].as_str().unwrap(),
        ],
        2,
    );
    assert_eq!(ff(d, &["list"], 0), json!([]));
    let r = ff(d, &["apply", old, "--allow-local"], 0);
    assert_eq!(r["recipe_hash"], a["hash"]);
    assert_eq!(
        ff(
            d,
            &["save", "other", "--from", r["id"].as_str().unwrap()],
            0
        )["hash"],
        a["hash"]
    );
    assert_eq!(
        ff(d, &["recipes", "--history"], 0)
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let page = ff(d, &["dashboard", "--export"], 0);
    assert!(
        !fs::read_to_string(page.as_str().unwrap())
            .unwrap()
            .contains("private-argument")
    );
    super::database(d).execute("UPDATE records SET data=replace(data,'private-argument','changed') WHERE kind='recipes' AND key='check'",[]).unwrap();
    ff(d, &["plan", old], 2);
    ff(d, &["verify-store"], 1);
}

#[test]
fn team_recipe_uses_exact_commit_and_never_shadows_a_local_name() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let repo = d.join("repo");
    let dir = repo.join(".flowfield/recipes");
    fs::create_dir_all(&dir).unwrap();
    let git = |args: &[&str]| {
        let o = Command::new("git")
            .args([
                "-c",
                "user.name=Checks",
                "-c",
                "user.email=test@example.invalid",
            ])
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap();
        assert!(o.status.success());
        String::from_utf8(o.stdout).unwrap().trim().to_owned()
    };
    git(&["init", "-q"]);
    ff(d, &["save", "site", "@example/site"], 0);
    let save = |label: &str| {
        fs::write(repo.join("current"), label).unwrap();
        fs::write(dir.join("site.json"),json!({"version":1,"title":label,"steps":[{"id":"compare","command":["cat","current"],"expect":label}]}).to_string()).unwrap();
        git(&["add", "."]);
        git(&["commit", "-qm", label]);
        git(&["rev-parse", "HEAD"])
    };
    let sha = save("before");
    save("after");
    fs::write(dir.join("site.json"), "invalid local edit").unwrap();
    let path = repo.to_str().unwrap();
    let list = ff(d, &["recipes", "--repo", path], 0);
    assert_eq!(list.as_array().unwrap().len(), 2);
    assert_eq!(list[1]["title"], "after");
    let r = ff(
        d,
        &[
            "apply",
            "@repo/site",
            "--repo",
            path,
            "--at",
            &sha,
            "--allow-local",
        ],
        0,
    );
    assert_eq!(r["source"], sha);
    ff(
        d,
        &[
            "save",
            "personal",
            "@repo/site",
            "--repo",
            path,
            "--at",
            &sha,
        ],
        0,
    );
    assert_eq!(ff(d, &["plan", "@personal"], 0)["title"], "before");
    assert_eq!(r["title"], "before");
    ff(
        d,
        &[
            "apply",
            "@repo/site",
            "--repo",
            path,
            "--at",
            "working",
            "--allow-local",
        ],
        2,
    );
    assert_eq!(
        ff(d, &["plan", "@site", "--repo", path], 0)["title"],
        "Package the site"
    );
    assert_eq!(
        ff(d, &["recipes", "github", "--examples"], 0)[0]["source"],
        "example"
    );
}

#[test]
fn held_reviews_are_auditable_and_workstreams_keep_previous_decisions() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = recipe(
        d,
        json!({"version":1,"title":"Review","steps":[{"id":"check","question":"Ready?"},{"id":"after","command":["printf","done"],"needs":["check"]}]}),
    );
    let r = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = r["id"].as_str().unwrap();
    let hold = [
        "answer",
        id,
        "check",
        "<private-note>",
        "--decision",
        "hold",
    ];
    ff(d, &hold, 3);
    let held = ff(d, &hold, 3);
    assert_eq!(held["decisions"].as_array().unwrap().len(), 1);
    assert_eq!(held["state"], "waiting");
    ff(d, &["stream", "review", id], 0);
    let s = ff(d, &["streams"], 0);
    assert_eq!(s[0]["waiting"], 1);
    assert_eq!(s[0]["latest"]["decision"], "hold");
    assert!(!s.to_string().contains("private-note"));
    let x = ff(
        d,
        &[
            "answer",
            id,
            "check",
            "Revise",
            "--decision",
            "changes-requested",
        ],
        1,
    );
    assert_eq!(x["state"], "declined");
    assert_eq!(x["steps"][1]["state"], "skipped");
    let y = ff(d, &["repeat", id, "--allow-local"], 3);
    assert_eq!(y["decisions"], json!([]));
    let new = y["id"].as_str().unwrap();
    ff(
        d,
        &["answer", new, "check", "Ready", "--decision", "approve"],
        0,
    );
    ff(d, &["stream", "review", new], 0);
    let s = ff(d, &["streams"], 0);
    assert_eq!(s[0]["runs"], 2);
    assert_eq!(s[0]["latest"]["decision"], "approve");
    assert!(s[0]["latest"]["approval_ms"].is_number());
    let view = super::wire(d, &["gateway"], &[json!({"action":"show","id":id})]);
    assert!(!view[0].to_string().contains("private-note"));
    assert_eq!(
        view[0]["result"]["decisions"][1]["verdict"],
        "changes_requested"
    );
    let remote = super::wire(d, &["gateway"], &[json!({"action":"streams"})]);
    assert_eq!(remote[0]["result"], s);
    assert!(s[0]["review_ms"].as_u64().unwrap() > 0);
    let page = ff(d, &["dashboard", "--export", "--refresh"], 0);
    let html = fs::read_to_string(page.as_str().unwrap()).unwrap();
    assert!(!html.contains("private-note"));
    assert!(html.contains("Changes requested"));
    let report = fs::read_to_string(x["report"].as_str().unwrap()).unwrap();
    assert!(report.contains("&lt;private-note&gt;") && !report.contains("<private-note>"));
    ff(d, &["verify-store"], 0);
}

#[test]
fn project_container_restriction_survives_resume_dispatch_and_allowances() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let run = ff(d, &["run", "--allow-local", "--", "printf", "hello"], 0);
    ff(d, &["register", "echo", run["id"].as_str().unwrap()], 0);
    let p = recipe(
        d,
        json!({"version":1,"title":"Test","steps":[{"id":"decision","question":"Go?"},{"id":"go","needs":["decision"],"command":["printf","go"]}]}),
    );
    let wait = ff(d, &["apply", &p, "--allow-local"], 3);
    let id = wait["id"].as_str().unwrap();
    ff(d, &["project", "--containers-only", "true"], 0);
    ff(d, &["answer", id, "decision", "Go"], 2);
    ff(
        d,
        &["answer", id, "decision", "Stop", "--decision", "decline"],
        1,
    );
    ff(d, &["dispatch", "echo", "--key", "once"], 2);
    ff(
        d,
        &["repeat", run["id"].as_str().unwrap(), "--allow-local"],
        2,
    );
    let native = recipe(
        d,
        json!({"version":1,"title":"Ask","steps":[{"id":"ask","agent":{"harness":"codex","prompt":"untrusted task"}}]}),
    );
    ff(d, &["apply", &native, "--agents", "1"], 2);
    assert_eq!(ff(d, &["list"], 0).as_array().unwrap().len(), 2);
    ff(d, &["project", "--containers-only", "false"], 0);
    ff(d, &["run", "--allow-local", "--", "printf", "ok"], 0);
}
