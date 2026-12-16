"""Exercise the installed CLI, browser transport, supervisors and MCP together."""
import concurrent.futures
import http.client
import json
import os
import pty
import time
import select
from pathlib import Path
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit


def cli(*args, code=0):
    p = subprocess.run([*cmd, "--json", *args], capture_output=True, text=True, timeout=20)
    assert p.returncode == code, (args, p.stdout, p.stderr)
    return json.loads(p.stdout)


def post(body, status=200, raw=False, **headers):
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
    try:
        conn.request("POST", "/api", json.dumps(body), {
            "Content-Type": "application/json", **headers
        })
        res = conn.getresponse()
        payload = res.read()
        assert res.status == status, (res.status, status, payload[:128])
        if raw or status != 200:
            return payload
        return json.loads(payload)
    finally:
        conn.close()


def browser(op, status=200, raw=False, **args):
    return post({"project": "books", "action": {"op": op, **args}}, status, raw=raw, Origin=f"http://127.0.0.1:{port}")


def check_browser(default_url, project_url):
    # Exercise the real terminal checks while keeping CI and developer desktops quiet.
    directory = home / "launchers"
    directory.mkdir()
    events = directory / "opened"
    for name in ["open", "xdg-open"]:
        launcher = directory / name
        launcher.write_text('#!/bin/sh\nprintf "%s\\n" "$1" >> "$OPENED"\n')
        launcher.chmod(0o700)
    env = dict(os.environ, PATH=str(directory), OPENED=str(events),
               FLOWFIELD_HOME=str(home), FLOWFIELD_UPDATE_CHECKS="0")
    master, slave = pty.openpty()
    try:
        def terminal(*args, stdin=slave, stdout=slave):
            return subprocess.run([cmd[0], *args], env=env, stdin=stdin, stdout=stdout,
                                  stderr=subprocess.PIPE, check=True, timeout=10)

        terminal()
        terminal("--project", "books", "dashboard")
        terminal("--no-open")
        terminal("dashboard", "--no-open")
        terminal("--json")
        terminal("dashboard", "--export")
        terminal(stdin=subprocess.DEVNULL)
        redirected = terminal(stdout=subprocess.PIPE)
        assert redirected.stdout.decode().strip() == default_url
        assert json.loads(terminal("--json", stdout=subprocess.PIPE).stdout) == default_url
        deadline = time.monotonic() + 3
        while (not events.exists() or len(events.read_text().splitlines()) < 2) and time.monotonic() < deadline:
            time.sleep(0.02)
        assert sorted(events.read_text().splitlines()) == sorted([default_url, project_url])
        assert default_url.encode() in os.read(master, 4096)
    finally:
        os.close(slave)
        os.close(master)


def exercise():
    global port
    scope = ["--project", "books"]
    # A fresh home can be opened directly on a project.
    # Simulate an agent starting a second job with a sibling's pipe open.
    reader, writer = os.pipe()
    try:
        with os.fdopen(writer, "wb"):
            result = subprocess.run([*cmd, "--json", *scope, "dashboard"],
                                    capture_output=True, pass_fds=(writer,), check=True, timeout=20)
        assert select.select([reader], [], [], 2)[0], "service inherited another caller's pipe"
        assert os.read(reader, 1) == b""
        link = urlsplit(json.loads(result.stdout))
    finally:
        os.close(reader)
    port = link.port
    assert link.path == "/projects/books/runs" and not link.query and not link.fragment
    for path in ("", "/runs", "/runs/abc/steps/build", "/recipes/store/site/123456789abc",
                 "/recipes/store/site/123456789abc/steps/check", "/workstreams/edition",
                 "/workstreams", "/usage", "/inbox", "/missing", "/runs/abc/unknown"):
        for prefix in ("", "/default", "/projects/books"):
            if not path and prefix:
                continue
            conn = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
            conn.request("GET", prefix + (path or "/"))
            response = conn.getresponse()
            if path in ("/missing", "/runs/abc/unknown"):
                assert response.status == 404
            else:
                assert response.status == 200 and b'src="/admin.js"' in response.read()
            conn.close()
    assert urlsplit(cli(*scope,"dashboard")) == link
    assert cli("service","status")["url"] == cli("dashboard")
    check_browser(cli("dashboard"), link.geturl())
    assert set(json.loads((home/"service.json").read_text())) == {"port"}
    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        assert len(set(pool.map(lambda _: cli("service", "start")["pid"], range(4)))) == 1
    req = {"project": "books", "action": {"op": "list"}}
    post(req, 403, Origin="https://example.invalid")
    post(req, 403, Host="example.invalid")
    assert post(req) == []
    browser("shutdown", 403)
    browser("launch", 403, id="a")
    browser("plan", 409, reference="/etc/hosts")
    post({"project": "../", "action": {"op": "list"}}, 409)
    settings = home / "settings.json"
    settings.write_text(json.dumps({"version": 1, "steps": {"publish": {
        "command": ["sh", "-c", "printf 'chapter 1' > book.txt"],
        "outputs": ["book.txt"]
    }}}))
    plan = home / "book.json"
    steps = [{"id": "compose", "uses": "publish"},
             {"id": "editor", "needs": ["compose"], "question": "Keep this edition?"}]
    spec = {"version": 1, "title": "Edition <one>", "steps": steps}
    plan.write_text(json.dumps(spec))
    cli(*scope, "plan", plan, code=2)
    cli(*scope, "save", "edition", plan, "--settings", settings)
    steps[0]["command"] = ["false"]
    plan.write_text(json.dumps(spec))
    cli(*scope, "plan", plan, "--settings", settings, code=2)
    settings.unlink()
    assert browser("plan", reference="@edition")["steps"][0]["command"][0] == "sh"
    cli(*scope, "apply", "@edition", code=2)
    run = cli(*scope, "apply", "@edition", "--allow-local", code=3)
    rid = run["id"]
    assert run["state"] == "waiting"
    assert cli(*scope, "show", rid, "--step", "compose")["definition"]["outputs"] == ["book.txt"]
    assert cli(*scope, "dashboard", "--run", rid) == f"{link.geturl()}/{rid}"
    assert cli("list") == []
    assert post(req)[0]["id"] == rid
    assert cli(*scope, "list")[0]["id"] == rid
    detail = browser("detail", id=rid)
    def stable(steps):
        return [{k: v for k, v in s.items() if k != "elapsed_ms"} for s in steps]

    assert stable(detail["steps"]) == stable(cli(*scope, "show", rid)["steps"])
    output = dict(id=rid, step="compose", file="artifacts/book.txt")
    assert browser("download", raw=True, **output) == b"chapter 1"
    messages = [
        {"id": 1, "method": "initialize", "params": {}},
        {"method": "notifications/initialized"},
        {"id": 2, "method": "tools/list"},
        {"id": 3, "method": "tools/call", "params": {"name": "read_output", "arguments": output}},
        {"id": 4, "method": "tools/call", "params": {"name": "list_runs"}},
        {"id": 5, "method": "tools/call", "params": {"name": "list_recipes"}},
        {"id": 7, "method": "tools/call", "params": {"name": "list_runs", "arguments": {"page": 2}}},
        {"id": 6, "method": "tools/call", "params": {"name": "run_status", "arguments": {"id": rid}}},
        {"id": 8, "method": "tools/call", "params": {"name": "storage", "arguments": {"id": rid}}},
    ]
    wire = "".join(json.dumps(dict(m, jsonrpc="2.0")) + "\n" for m in messages)
    results = subprocess.check_output([*cmd, *scope, "mcp"], input=wire, text=True, timeout=10)
    replies = [json.loads(line)["result"] for line in results.splitlines()]
    assert all(t["annotations"]["readOnlyHint"] for t in replies[1]["tools"])
    assert replies[2]["content"][0]["text"] == "chapter 1"
    assert json.loads(replies[3]["content"][0]["text"])[0]["id"] == rid
    assert json.loads(replies[4]["content"][0]["text"])[0]["name"] == "edition"
    assert json.loads(replies[5]["content"][0]["text"]) == cli(*scope, "list", "--page", "2") == []
    assert json.loads(replies[6]["content"][0]["text"])["steps"][0]["timeout"] is None
    space = json.loads(replies[7]["content"][0]["text"])
    assert space["runs"][0]["id"] == rid and space["store_bytes"] >= space["project_bytes"]
    answer = dict(id=rid, step="editor", reason="private editorial note", revision=detail["revision"])
    browser("answer", decision="hold", **answer)
    browser("answer", 409, decision="approve", **answer)
    answer["revision"] = browser("detail", id=rid)["revision"]
    browser("answer", decision="approve", **answer)
    assert cli(*scope, "wait", rid, "--seconds", "4")["state"] == "passed"
    report = browser("report", raw=True, id=rid)
    assert report == Path(cli(*scope, "report", rid, "--summary")).read_bytes()
    assert b"&lt;one&gt;" in report and b"chapter 1" not in report and b"private editorial" not in report
    evidence = home / "projects/books/runs" / rid / "steps/compose/files/artifacts/book.txt"
    evidence.write_text("tampered")
    browser("download", 409, **output)
    pending = cli(*scope, "run", "--allow-local", "--detach", "--", "sh", "-c", "sleep 1; printf finished")
    cli("service", "stop")
    assert not cli("service", "status")["running"]
    assert cli(*scope, "wait", pending["id"], "--seconds", "5")["state"] == "passed"
    port = urlsplit(cli("dashboard")).port
    assert post(req)[-1]["id"] == rid
    assert cli(*scope, "show", pending["id"])["state"] == "passed"
    def tool(selection, operation, **arguments):
        batch = [*messages[:2], {"id": 3, "method": "tools/call",
                 "params": {"name": operation, "arguments": arguments}}]
        channel = "".join(json.dumps(dict(m, jsonrpc="2.0")) + "\n" for m in batch)
        result = subprocess.check_output([*cmd, *scope, "mcp", "--tools", selection],
                                         input=channel, text=True, timeout=10)
        reply = json.loads(result.splitlines()[-1])["result"]
        if reply["isError"]:
            return {"error": reply["content"][0]["text"]}
        return json.loads(reply["content"][0]["text"])

    assert "error" in tool("read", "apply", recipe="@edition", allow_local=True)
    fresh = tool("read,apply", "apply", recipe="@edition", allow_local=True)
    assert "id" in fresh, fresh
    review = cli(*scope, "wait", fresh["id"], code=3)
    assert review["state"] == "waiting"
    answer = dict(id=fresh["id"], step="editor", answer="checked")
    assert "error" in tool("apply", "answer", **answer, decision="approve")
    assert "error" in tool("answer", "answer", **answer)
    assert "error" not in tool("answer", "answer", **answer, decision="approve")
    assert cli(*scope, "wait", fresh["id"])["state"] == "passed"
    cli(*scope, "register", "edition", fresh["id"])
    a = tool("dispatch", "dispatch", name="edition", key="first")
    b = tool("dispatch", "dispatch", name="edition", key="first")
    assert a["id"] == b["id"]
    assert cli(*scope, "wait", a["id"], code=3)["state"] == "waiting"
    assert cli("list") == []
    assert (home / "history.sqlite3").is_file()
    print("Service, project scope, recipes, MCP, review races, exports and restart verified")


with tempfile.TemporaryDirectory() as folder:
    home = Path(folder)
    cmd = [str(Path(sys.argv[1]).resolve()), "--home", folder]
    try:
        exercise()
    finally:
        cli("service", "stop")
