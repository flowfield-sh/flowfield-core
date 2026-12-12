"""Check the local issue adapter with a fake GitHub CLI and the real runtime."""
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

binary = Path(sys.argv[1]).resolve()
adapter = Path(__file__).resolve().parents[1] / "examples/github-issue.py"
with TemporaryDirectory() as tmp:
    root = Path(tmp)
    (root / "flowfield").symlink_to(binary)
    gh = root / "gh"
    gh.write_text('#!/bin/sh\ncat "$ISSUE"\nexit "$STATUS"\n')
    gh.chmod(0o700)
    event = root / "event.json"
    original = dict(url="https://github.com/example/project/issues/42", number=42,
                    title="An issue", body="$(touch unexpected)", labels=[{"name": "ready"}],
                    updatedAt="2026-01-01T12:00:00Z", state="OPEN", privateField="omit")
    env = dict(os.environ, PATH=tmp + os.pathsep + os.environ["PATH"],
               FLOWFIELD_FACTORY_HOME=str(root / "store"), ISSUE=str(event), STATUS="0")

    def intake(*args, status="0", ok=True, **overrides):
        event.write_text(json.dumps({**original, **overrides}))
        result = subprocess.run([sys.executable, adapter, "example/project", "42", *args],
                                env=dict(env, STATUS=status), capture_output=True, cwd=root)
        assert (result.returncode == 0) == ok, result
        if ok:
            return json.loads(result.stdout)
        assert not result.stdout

    intake(ok=False, status="1")
    intake(ok=False, url="https://github.com/example/project/pull/42")
    intake("--require-label", "ready", state="CLOSED", ok=False)
    intake("--require-label", "other", ok=False)
    event_data = intake("--event", "--require-label", "ready")
    assert event_data["number"] == 42 and "privateField" not in event_data
    assert not (root / "store").exists()
    pin = intake("--require-label", "ready")
    snapshot = subprocess.check_output([binary, "logs", pin["saved"]["run"], "capture",
                                        "artifacts/issue.json"], env=env)
    assert json.loads(snapshot)["body"] == original["body"]
    assert "privateField" not in json.loads(snapshot)
    assert not (root / "unexpected").exists()
    for name in ("codex", "claude", "pi"):
        plan = intake("--triage-with", name)
        assert plan["steps"][1]["agent"]["harness"] == name
        assert original["body"] not in json.dumps(plan)
        recipe = root / "review.json"
        recipe.write_text(json.dumps(plan))
        subprocess.run([binary, "plan", recipe], env=env, stdout=subprocess.PIPE, check=True)
    print("Issue intake and triage plans passed")
