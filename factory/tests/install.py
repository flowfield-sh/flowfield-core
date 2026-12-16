"""Exercise standalone installation in a temporary home with no network."""
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile

source = Path(sys.argv[1]).resolve()
version = subprocess.check_output([source, "--version"], text=True).strip().split()[1]
system = platform.system().lower()
cpu = {"aarch64": "arm64"}.get(platform.machine(), platform.machine())
asset = f"flowfield-{system}-{cpu}"
script = Path(__file__).resolve().parents[1] / "install.sh"


def digest(p):
    return hashlib.sha256(p.read_bytes()).hexdigest()


with tempfile.TemporaryDirectory(prefix="flowfield install ") as tmp:
    root = Path(tmp)
    binary = root / "bin" / "flowfield"
    manifest = root / "flowfield-manifest-v1.txt"
    package = root / asset
    env = dict(os.environ, HOME=tmp, FLOWFIELD_DIST_DIR=tmp,
               FLOWFIELD_INSTALL_DIR=str(binary.parent), XDG_CACHE_HOME=tmp,
               FLOWFIELD_UPDATE_CHECKS="0", PATH="/usr/bin:/bin")
    env.pop("FLOWFIELD_HOME", None)

    def run(*args, ok=True):
        result = subprocess.run(args, env=env, capture_output=True, text=True, timeout=10)
        assert (result.returncode == 0) == ok, (args, result.stdout, result.stderr)
        return result.stdout.strip()

    def publish(number):
        manifest.write_text(f"version {number}\n{digest(package)}  {asset}\n")

    shutil.copyfile(source, package)
    publish(version)
    binary.parent.mkdir()
    binary.symlink_to(source)
    run("sh", script, ok=False)
    assert binary.is_symlink()
    binary.unlink()
    binary.write_text("unmanaged")
    run("sh", script, ok=False)
    assert binary.read_text() == "unmanaged"
    binary.unlink()
    run("sh", script)
    assert run(binary, "--version") == f"flowfield {version}"
    assert digest(binary) == digest(source)
    previous = root / ".flowfield"
    previous.mkdir()
    db = previous / "workspace.sqlite3"
    db.write_bytes(b"old")
    run(binary, "doctor", ok=False)
    assert list(previous.iterdir()) == [db] and db.read_bytes() == b"old"
    db.rename(root / "workspace.sqlite3")
    assert Path(json.loads(run(binary, "--json", "doctor"))["home"]) == previous.resolve()
    run("sh", script)
    run(binary, "run", "--allow-local", "--expect", "ok", "--", "printf", "ok")
    assert json.loads(run(binary, "--json", "update", "--check"))["available"] is False
    assert json.loads(run(binary, "--json", "doctor"))["update"]["managed"]
    assert json.loads(run(binary, "--json", "update"))["updated"] is False
    publish("0.0.1")
    run(binary, "update", ok=False)
    publish("99.0.0")
    assert json.loads(run(binary, "--json", "update", "--check"))["available"]
    run(binary, "update", ok=False)  # Binary reports a different version.
    package.write_text("truncated")
    run(binary, "update", ok=False)  # Digest no longer matches.
    assert digest(binary) == digest(source)
    assert json.loads(run(binary, "--json", "verify-store"))["runs"] == 1
    manifest.write_text("version invalid\n")
    run(binary, "update", "--check", ok=False)
    manifest.unlink()
    run(binary, "update", "--check", ok=False)
    assert not (binary.parent / ".flowfield-install.lock").exists()
    package.write_text("#!/bin/sh\nprintf 'flowfield 99.0.0\\n'\n")
    publish("99.0.0")
    # A single installed executable can serve several independent homes.
    other = root / "other"
    run(binary, "--home", other, "service", "start")
    try:
        run("sh", script, ok=False)
        run("sh", script, "update", ok=False)
        run(binary, "update", ok=False)
        assert json.loads(run(binary, "--json", "update", "--check"))["available"]
        assert digest(binary) == digest(source)
    finally:
        run(binary, "--home", other, "service", "stop")
    assert json.loads(run(binary, "--json", "update"))["updated"]
    assert digest(binary) == digest(package)
    binary.write_text("changed")
    run("sh", script, ok=False)
    assert binary.read_text() == "changed"
    print(f"Standalone installation and upgrade checks passed for {asset}")
