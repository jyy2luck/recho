"""Upgrade an isolated macOS app from a public release through its UI."""
import argparse
import hashlib
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import platform
import plistlib
import signal
import subprocess
import tempfile
import threading
import time
import urllib.request


def wait_for(description, predicate, timeout=30):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        result = predicate()
        if result:
            return result
        time.sleep(.25)
    raise AssertionError(f"Timed out waiting for {description}")


class Origin(BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.end_headers()
        self.wfile.write(b"updated Recho forwarded this request")

    def log_message(self, *_):
        pass


def verify_capture(state, port, marker):
    with ThreadingHTTPServer(("127.0.0.1", 0), Origin) as origin:
        server = threading.Thread(target=origin.serve_forever, daemon=True)
        server.start()
        try:
            url = f"http://127.0.0.1:{origin.server_port}/{marker}"
            connection = http.client.HTTPConnection("127.0.0.1", port, timeout=5)
            try:
                connection.request("GET", url)
                response = connection.getresponse()
                assert response.status == 200
                assert response.read() == b"updated Recho forwarded this request"
            finally:
                connection.close()
            wait_for("fresh capture", lambda: any(row["url"] == url for row in state()["sessions"]))
        finally:
            origin.shutdown()


def smoke(name, expected, source, evidence):
    with tempfile.TemporaryDirectory(prefix="recho-update-smoke-") as scratch:
        scratch = Path(scratch).resolve()
        bundle = scratch / "recho.app"
        subprocess.run(["ditto", name, bundle], check=True)
        executable = bundle / "Contents/MacOS/recho"
        plist = bundle / "Contents/Info.plist"

        def version():
            return plistlib.loads(plist.read_bytes())["CFBundleShortVersionString"]

        def executable_digest():
            with executable.open("rb") as binary:
                return hashlib.file_digest(binary, "sha256").hexdigest()

        previous = version()
        versions = [tuple(map(int, value.split("."))) for value in (previous, expected)]
        assert versions[0] < versions[1], (previous, expected)
        old_digest = executable_digest()
        data = scratch / "data"
        data.mkdir()
        preferences = {"language": "zh-CN", "appearance": "system", "color": "monochrome"}
        if source == "gitee":
            preferences["update_source"] = source
        theme = data / "desktop-theme.json"
        theme.write_text(json.dumps(preferences))
        helper = scratch / "macos-ui"
        subprocess.run(["swiftc", str(Path(__file__).with_name("macos-ui.swift")), "-o", helper], check=True)
        opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

        def matching_processes():
            processes = subprocess.check_output(["ps", "-axo", "pid=,command="], text=True)
            for line in processes.splitlines():
                pid, command = line.strip().split(maxsplit=1)
                if command == str(executable):
                    yield int(pid)

        def ui(pid, action, *values):
            return subprocess.check_output([helper, str(pid), action, *values], timeout=15, encoding="utf-8")

        def api(path, payload=None):
            descriptor = json.loads((data / "control.json").read_text())
            request = urllib.request.Request(
                descriptor["url"] + path,
                data=json.dumps(payload).encode() if payload else None,
                headers={"Authorization": "Bearer " + descriptor["token"], "Content-Type": "application/json"},
                method="PATCH" if payload else "GET",
            )
            with opener.open(request, timeout=5) as response:
                return json.load(response)

        def wait_ui(pid, *labels, timeout=30):
            def contains():
                tree = ui(pid, "tree")
                if "更新失败" in tree:
                    raise AssertionError(tree)
                return tree if all(label in tree for label in labels) else None

            return wait_for(" / ".join(labels), contains, timeout)

        def wait_update(pid, *labels, timeout=30):
            tree = wait_ui(pid, *labels, timeout=timeout)
            assert "已切换至" not in tree, "Update used the alternate source"
            return tree

        with (evidence / "app.log").open("w") as log:
            env = dict(os.environ, RECHO_DATA_DIR=str(data), RECHO_PROXY_PORT="0")
            app = subprocess.Popen([executable], env=env, stdout=log, stderr=log)
            running_pid = app.pid
            try:
                wait_for("engine control descriptor", (data / "control.json").exists)
                wait_for("macOS window", lambda: json.loads(ui(app.pid, "windows")))
                ui(app.pid, "activate")
                wait_ui(app.pid, "稍后安装")
                ui(app.pid, "press", "稍后安装")
                wait_for("first-run certificate choice", lambda: api("/settings")["interceptTLSConfigured"])
                api("/settings", {"liveCaptureLimit": 1000})
                assert api("/settings")["liveCaptureLimit"] == 1000
                wait_ui(app.pid, "有新版本", timeout=75)
                ui(app.pid, "press", "有新版本")
                (evidence / "offered.json").write_text(
                    wait_update(app.pid, f"发现新版本 {expected}", "下载更新"),
                    encoding="utf-8",
                )
                ui(app.pid, "press", "下载更新")
                (evidence / "ready.json").write_text(
                    wait_update(app.pid, f"版本 {expected} 已下载", "重启并更新", timeout=180),
                    encoding="utf-8",
                )
                assert app.poll() is None and version() == previous
                ui(app.pid, "press", "重启并更新")
                assert app.wait(timeout=30) == 0
                running_pid = wait_for(
                    "restarted app at the original path",
                    lambda: next((pid for pid in matching_processes() if pid != app.pid), None),
                )
                assert version() == expected
                digest = executable_digest()
                assert digest != old_digest
                subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)
                wait_for("restarted capture engine", (data / "control.json").exists)
                assert api("/settings")["liveCaptureLimit"] == 1000
                assert json.loads(theme.read_text()).get("update_source", "github") == source
                state = api("/state")
                assert state["running"] and state["proxyPort"] > 0
                verify_capture(lambda: api("/state"), state["proxyPort"], "online-update")
                wait_ui(running_pid, expected)
                ui(running_pid, "press", "设置")
                (evidence / "updated.json").write_text(
                    wait_update(running_pid, expected, "已是最新版本", timeout=75),
                    encoding="utf-8",
                )
                ui(running_pid, "close")
                wait_for("clean shutdown", lambda: not (data / "control.json").exists())
                return {
                    "platform": platform.platform(), "from": previous, "to": expected, "source": source,
                    "old_pid": app.pid, "new_pid": running_pid, "new_executable_sha256": digest,
                    "settings_preserved": True, "capture_after_update": True,
                }
            except Exception:
                try:
                    (evidence / "failure-tree.json").write_text(ui(running_pid, "tree"), encoding="utf-8")
                except (subprocess.SubprocessError, OSError):
                    pass
                raise
            finally:
                for pid in matching_processes():
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--app", type=Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--source", choices=("github", "gitee"), default="github")
    parser.add_argument("--evidence-dir", type=Path, default=Path("research/evidence/online-update-macos"))
    args = parser.parse_args()
    args.evidence_dir.mkdir(parents=True, exist_ok=True)
    report = json.dumps(smoke(args.app.resolve(), args.version, args.source, args.evidence_dir), indent=2)
    (args.evidence_dir / "result.json").write_text(report + "\n", encoding="utf-8")
    print(report)
