use super::{ff, recipe};
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn selected_context_tracks_drift_without_inlining_contents() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let repo = d.join("repo");
    fs::create_dir(&repo).unwrap();
    for name in ["SKILL.md", "notes.txt"] {
        fs::write(repo.join(name), "retained content").unwrap();
    }
    for args in [vec!["init", "-q"], vec!["add", "."]] {
        assert!(
            Command::new("git")
                .current_dir(&repo)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    }
    let stub = d.join("codex");
    fs::write(&stub,r#"#!/bin/sh
set -eu
for arg do last=$arg; done
case "$last" in *"retained content"*) exit 3;; esac
case "$last" in *'SKILL.md'*'notes.txt'*) ;; *) exit 4;; esac
test "$(cat SKILL.md)" = 'retained content'
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"ok"}}' '{"type":"turn.completed","usage":{"input_tokens":10,"cached_input_tokens":8,"output_tokens":3}}'
"#).unwrap();
    fs::set_permissions(&stub, fs::Permissions::from_mode(0o700)).unwrap();
    let dir = repo.to_str().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .env(
            "PATH",
            std::env::join_paths(
                std::iter::once(d.to_path_buf())
                    .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
            )
            .unwrap(),
        )
        .arg("--home")
        .arg(d)
        .args([
            "--json",
            "agent",
            "codex",
            "Check",
            "--repo",
            dir,
            "--at",
            "working",
            "--guidance",
            "SKILL.md",
            "--references",
            "notes.txt",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let job: Value = serde_json::from_slice(&output.stdout).unwrap();
    let id = job["id"].as_str().unwrap();
    let files = ff(d, &["context", id, "--repo", dir], 0);
    assert_eq!(files["files"][0]["kind"], "guidance");
    assert_eq!(files["files"][1]["kind"], "reference");
    fs::write(repo.join("SKILL.md"), "new content").unwrap();
    fs::remove_file(repo.join("notes.txt")).unwrap();
    let diff = ff(d, &["context", id, "--repo", dir], 1);
    assert_eq!(diff["files"][0]["status"], "changed");
    assert_eq!(diff["files"][1]["status"], "missing");
    assert_eq!(
        ff(d, &["context", id], 0)["files"][0]["hash"],
        files["files"][0]["hash"]
    );
    let plan = |a: Value| {
        recipe(
            d,
            json!({"version":1,"title":"Context","steps":[{"id":"review","agent":a}]}),
        )
    };
    for input in [
        json!({"guidance":["../SKILL.md"]}),
        json!({"guidance":["SKILL.md"],"references":["SKILL.md"]}),
        json!({"references":[".inputs/a/stdout"]}),
    ] {
        let mut agent = input;
        agent["harness"] = json!("codex");
        agent["prompt"] = json!("read");
        ff(d, &["plan", &plan(agent)], 2);
    }
    let p = plan(json!({"harness":"codex","prompt":"read","guidance":["missing.md"]}));
    ff(
        d,
        &[
            "apply", &p, "--repo", dir, "--at", "working", "--agents", "1",
        ],
        2,
    );
    let p = recipe(
        d,
        json!({"version":1,"title":"Overlay","steps":[
            {"id":"make","command":["sh","-c","echo different > SKILL.md"],"outputs":["SKILL.md"]},
            {"id":"review","needs":["make"],"workspace_from":"make","agent":{"harness":"codex","prompt":"read","guidance":["SKILL.md"]}}
        ]}),
    );
    let res = ff(
        d,
        &[
            "apply",
            &p,
            "--repo",
            dir,
            "--at",
            "working",
            "--allow-local",
            "--agents",
            "1",
        ],
        1,
    );
    assert!(
        res["steps"][1]["note"]
            .as_str()
            .unwrap()
            .contains("context changed")
    );
    assert_eq!(res["usage"]["attempts"], 0);
}
