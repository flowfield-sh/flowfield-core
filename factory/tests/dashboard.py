"""Verify that the offline viewer authorizes only the compiled dashboard program."""
import base64
import hashlib
from html.parser import HTMLParser
from pathlib import Path
import subprocess
import sys
import tempfile


class Viewer(HTMLParser):
    def __init__(self):
        super().__init__()
        self.programs = []
        self.policy = ""
        self.active = False

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "meta" and attrs.get("http-equiv") == "Content-Security-Policy":
            self.policy = attrs["content"]
        if tag == "script":
            assert "src" not in attrs
            self.programs.append("")
            self.active = True

    def handle_endtag(self, tag):
        if tag == "script":
            self.active = False

    def handle_data(self, data):
        if self.active:
            self.programs[-1] += data


with tempfile.TemporaryDirectory() as home:
    subprocess.run([sys.argv[1], "--home", home, "dashboard", "--export"], check=True, capture_output=True)
    viewer = Viewer()
    html = (Path(home) / "dashboard.html").read_text(encoding="utf-8")
    assert (Path(home) / "index.html").is_file()
    assert all(f'href="#{view}"' in html for view in ("runs","streams","recipes"))
    assert "dashboard --export --refresh" in html
    viewer.feed(html)
    (program,) = viewer.programs
    digest = base64.b64encode(hashlib.sha256(program.encode()).digest()).decode()
    expected = f"script-src 'sha256-{digest}'"
    assert expected in viewer.policy.split(";"), f"Update the dashboard policy to {expected}"
    assert "default-src 'none'" in viewer.policy
    print("Offline dashboard policy verified")
