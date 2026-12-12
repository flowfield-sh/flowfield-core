use super::*;
use std::io::Write;
use std::process::Stdio;

fn capture(home: &Path, args: &[&str], data: &[u8], code: i32) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_flowfield"))
        .arg("--home")
        .arg(home)
        .args(["--json", "capture"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(data).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.code(), Some(code), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn issue_is_data_and_replays_offline() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let data = br#"{"title":"$(exit 9) <script>bad</script>","number":42}"#;
    let intake = capture(d, &["issue.json", "--check-json"], data, 0);
    let id = intake["id"].as_str().unwrap();
    assert_eq!(intake["steps"][0]["files"], json!(["artifacts/issue.json"]));
    assert_eq!(
        ff(d, &["repeat", id, "--dry-run"], 0)["requires_allow_local"],
        false
    );
    let repeat = ff(d, &["repeat", id], 0);
    assert_eq!(
        ff(
            d,
            &[
                "logs",
                repeat["id"].as_str().unwrap(),
                "capture",
                "artifacts/issue.json"
            ],
            0
        ),
        std::str::from_utf8(data).unwrap()
    );
    let first = ff(d, &["bundle", id, "capture"], 0);
    let second = ff(d, &["bundle", repeat["id"].as_str().unwrap(), "capture"], 0);
    assert!(first["content_hash"].is_string());
    assert_eq!(first["content_hash"], second["content_hash"]);
    assert_ne!(first["hash"], second["hash"]);
    let destination = d.join("handoff");
    for invalid in [&first["content_hash"], &second["hash"]] {
        ff(
            d,
            &[
                "bundle",
                id,
                "capture",
                "--to",
                destination.to_str().unwrap(),
                "--hash",
                invalid.as_str().unwrap(),
            ],
            2,
        );
        assert!(!destination.exists());
    }
    let changed = capture(d, &["issue.json"], b"other", 0);
    let changed = ff(
        d,
        &["bundle", changed["id"].as_str().unwrap(), "capture"],
        0,
    );
    assert_ne!(first["content_hash"], changed["content_hash"]);
    let pin = ff(d, &["pin", id, "capture", "--as", "issue"], 0);
    let path = recipe(
        d,
        json!({"version":1,"title":"Read issue","steps":[pin,
        {"id":"read","needs":["issue"],"command":["cat",".inputs/issue/artifacts/issue.json"],
         "expect":std::str::from_utf8(data).unwrap()}]}),
    );
    let run = ff(d, &["apply", &path, "--allow-local"], 0);
    let report = fs::read_to_string(run["report"].as_str().unwrap()).unwrap();
    assert!(!report.contains("<script>bad</script>"));
    ff(d, &["verify-store"], 0);
    let file = d
        .join("runs")
        .join(id)
        .join("steps/capture/files/artifacts/issue.json");
    fs::write(file, "changed").unwrap();
    ff(d, &["pin", id, "capture"], 2);
    let blocked = ff(d, &["apply", &path, "--allow-local"], 1);
    assert_eq!(blocked["steps"][1]["state"], "skipped");
}

#[test]
fn reject_invalid_or_oversized_inputs_before_creating_a_run() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    for name in ["../outside", ".git", "nested/issue", "bad\nname", "a b"] {
        capture(d, &[name], b"data", 2);
    }
    capture(d, &["empty"], b"", 2);
    capture(d, &["issue.json", "--check-json"], b"{", 2);
    capture(d, &["event"], &vec![0; 16 * 1024 * 1024 + 1], 2);
    assert_eq!(ff(d, &["list"], 0), json!([]));
    let binary = capture(d, &["trace.bin"], b"\0\xff\x80", 0);
    assert_eq!(binary["state"], "passed");
}

#[test]
fn capture_cannot_hide_an_executable_or_provide_logs() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    for spec in [
        json!({"command":["true"]}),
        json!({"question":"ok?"}),
        json!({"image":"unused"}),
        json!({"inputs":{}}),
        json!({"outputs":[]}),
        json!({"expect":"yes"}),
    ] {
        let mut s = json!({"id":"get","capture":true,"outputs":["src.txt"]});
        s.as_object_mut()
            .unwrap()
            .extend(spec.as_object().unwrap().clone());
        let path = recipe(d, json!({"version":1,"title":"invalid","steps":[s]}));
        ff(d, &["plan", &path], 2);
    }
    let path = recipe(
        d,
        json!({"version":1,"title":"invalid","steps":[
        {"id":"get","capture":true,"outputs":["src.txt"]},
        {"id":"use","needs":["get"],"inputs":{"get":["stdout"]},"command":["true"]}]}),
    );
    ff(d, &["plan", &path], 2);
}
