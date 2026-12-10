"""Isolated WebView smoke and app-process Release memory sample; requires macOS UI access."""
import argparse
import ctypes
import gzip
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import platform
import socket
import sqlite3
import statistics
import subprocess
import tempfile
import threading
import time
import urllib.request

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--executable", type=Path, default=Path("app/build/release/recho.app/Contents/MacOS/recho"))
parser.add_argument("--evidence-dir", type=Path, default=Path("research/evidence/webview-macos"))
args = parser.parse_args()
root = Path(__file__).resolve().parent.parent
evidence = args.evidence_dir.resolve()
evidence.mkdir(parents=True, exist_ok=True)
helper = evidence / "macos-ui"
subprocess.run(["swiftc", str(root / "scripts/macos-ui.swift"), "-o", str(helper)], check=True)
data = Path(tempfile.mkdtemp(prefix="recho-smoke-"))
log = (evidence / "app.log").open("w")
app = subprocess.Popen([str(args.executable.resolve())], env=dict(os.environ, RECHO_DATA_DIR=str(data), RECHO_PROXY_PORT="0"), stdout=log, stderr=log)
libproc = ctypes.CDLL("/usr/lib/libproc.dylib")
samples = []
phase = "startup"
done = threading.Event()


def sample():
    while not done.wait(.2):
        usage = (ctypes.c_uint64 * 32)()
        if libproc.proc_pid_rusage(app.pid, 2, ctypes.byref(usage)) == 0:
            samples.append({"time": time.monotonic(), "phase": phase, "rss": usage[8], "footprint": usage[9], "cpu_ns": usage[2] + usage[3]})


threading.Thread(target=sample, daemon=True).start()


def wait_for(predicate, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return
        assert app.poll() is None, f"App exited {app.returncode}: {(evidence / 'app.log').read_text()}"
        time.sleep(.15)
    raise AssertionError("Timed out waiting for app state")


def ui(action, *values):
    return subprocess.check_output([str(helper), str(app.pid), action, *map(str, values)], text=True)


def tree():
    return json.dumps(json.loads(ui("tree")), ensure_ascii=False)


def windows_tree():
    return [node for node in json.loads(ui("tree")).get("children", []) if node.get("AXRole") == "AXWindow"]


def window_contains(*texts):
    window = json.dumps(windows_tree(), ensure_ascii=False)
    return all(text in window for text in texts)


def window_nodes():
    def walk(node):
        yield node
        for child in node.get("children", []):
            yield from walk(child)

    for window in windows_tree():
        yield from walk(window)


def labels(node):
    return [node.get(name, "") for name in ("AXTitle", "AXDescription", "AXValue", "AXHelp")]


def menu_choices():
    return {
        label.removeprefix("✓ ") for node in window_nodes() if node.get("AXRole") == "AXCheckBox"
        for label in labels(node)
    }


def click_prefix(prefix):
    title = None

    def find():
        nonlocal title
        title = next((label for node in window_nodes() for label in labels(node) if label.startswith(prefix)), None)
        return title is not None

    wait_for(find)
    ui("click-text", title)


def within(label, text):
    return any(label in labels(node) and text in json.dumps(node, ensure_ascii=False) for node in window_nodes())


def open_capture(url):
    wait_for(lambda: url in tree())
    ui("double-click-text", url)
    wait_for(lambda: within("抓包详情", url))


def copy_body(expected, phase="响应"):
    wait_for(lambda: within(phase, "复制正文"))
    ui("clear-clipboard")
    ui("press", "复制正文", phase)
    wait_for(lambda: subprocess.check_output(["pbpaste"]) == expected, timeout=3)


def screenshot(name):
    windows = json.loads(ui("windows"))
    window = next((window for window in windows if window.get("kCGWindowName") == "recho"), windows[0])
    subprocess.run(["screencapture", "-x", "-l", str(window["kCGWindowNumber"]), str(evidence / (name + ".png"))], check=True)


class Origin(BaseHTTPRequestHandler):
    def do_POST(self):
        body = self.rfile.read(int(self.headers["Content-Length"]))
        output = gzip.compress(body) if self.path == "/gzip" else body
        self.send_response(200)
        self.send_header("Content-Type", "application/octet-stream" if self.path == "/binary" else "text/plain; charset=utf-8")
        self.send_header("Content-Length", str(len(output)))
        if self.path == "/gzip":
            self.send_header("Content-Encoding", "gzip")
        if self.path.startswith("/plain?"):
            self.send_header("Set-Cookie", "session=test==; Expires=Wed, 09 Jun 2032 10:18:14 GMT; HttpOnly")
            self.send_header("Set-Cookie", "theme=dark; Path=/; SameSite=Lax")
        self.end_headers()
        self.wfile.write(output)

    def log_message(self, *_):
        pass


origin = ThreadingHTTPServer(("127.0.0.1", 0), Origin)
threading.Thread(target=origin.serve_forever, daemon=True).start()
report = {"platform": platform.platform(), "data_directory": str(data), "pid": app.pid, "memory_scope": "app process"}
try:
    wait_for(lambda: (data / "control.json").exists())
    descriptor = json.loads((data / "control.json").read_text())

    def api(path):
        request = urllib.request.Request(descriptor["url"] + path, headers={"Authorization": "Bearer " + descriptor["token"]})
        with urllib.request.urlopen(request, timeout=10) as response:
            return json.load(response)

    initial = api("/state")
    settings = api("/settings")
    assert settings["autoSaveCaptures"] is False and settings["incognito"] is False
    assert settings["liveCaptureLimit"] == 1500
    assert settings["captureArchiveIntervalSecs"] == 10
    port = initial["proxyPort"]
    report["proxy_port"] = port
    wait_for(lambda: bool(json.loads(ui("windows"))))
    ui("activate")
    wait_for(lambda: "稍后安装" in tree())
    ui("click-text", "稍后安装")
    wait_for(lambda: api("/settings")["interceptTLSConfigured"])
    wait_for(lambda: "抓包保存" in tree())
    phase = "empty"
    time.sleep(5)
    screenshot("empty")

    def proxy(path, body, headers=None):
        connection = http.client.HTTPConnection("127.0.0.1", port, timeout=10)
        connection.request("POST", f"http://127.0.0.1:{origin.server_port}{path}", body=body, headers={"Content-Type": "text/plain", **(headers or {})})
        response = connection.getresponse()
        received = response.read()
        assert response.status == 200
        if path == "/gzip":
            received = gzip.decompress(received)
        assert received == body
        connection.close()

    database = sqlite3.connect(f"file:{data / 'capture-history.sqlite'}?mode=ro", uri=True)

    def history_count():
        return database.execute("SELECT count(*) FROM sessions").fetchone()[0]

    ui("press", "调试工具")
    ui("press", "网络环境")
    wait_for(lambda: window_contains("启用网络环境", "预设", "应用"))
    ui("key", 53)
    ui("key", 122)  # F1 returns to the capture workbench.
    report["network_condition_settings"] = True

    proxy("/url-viewer", b"captured response")
    wait_for(lambda: "/url-viewer" in tree() and "共 1 项" in tree())
    captured_url = f"http://127.0.0.1:{origin.server_port}/url-viewer"
    ui("click-text", captured_url)
    ui("key", 32, "cmd")  # Cmd+U opens the URL viewer.
    wait_for(lambda: within("查看 URL", captured_url))
    ui("clear-clipboard")
    ui("press", "复制 URL", "查看 URL")
    wait_for(lambda: subprocess.check_output(["pbpaste"], text=True) == captured_url)
    report["url_viewer"] = True
    ui("press", "清空捕获")
    ui("press", "清空", "清空捕获")
    wait_for(lambda: not api("/state")["sessions"] and "共 0 项" in tree())

    phase = "capture_controls"
    ui("press", "抓包保存")
    click_prefix("实时列表上限")
    row_options = {f"{count} 条" for count in (500, 1000, 1500, 2000, 2500, 3000)}
    wait_for(lambda: row_options <= menu_choices())
    ui("click-text", "500 条")
    wait_for(lambda: api("/settings")["liveCaptureLimit"] == 500)
    interval_options = {f"{seconds} 秒" for seconds in (5, 10, 20, 30, 60)}
    ui("press", "抓包保存")
    assert interval_options.isdisjoint(menu_choices())
    ui("click-text", "自动归档")
    wait_for(lambda: api("/settings")["autoSaveCaptures"])
    ui("press", "抓包保存")
    click_prefix("自动归档间隔")
    wait_for(lambda: interval_options <= menu_choices())
    ui("click-text", "5 秒")
    wait_for(lambda: api("/settings")["captureArchiveIntervalSecs"] == 5)
    ui("press", "抓包保存")
    ui("click-text", "无痕抓包")
    wait_for(lambda: api("/settings")["incognito"])
    assert not api("/settings")["autoSaveCaptures"]
    proxy("/private", b"incognito")
    wait_for(lambda: "/private" in tree())
    ui("press", "抓包保存")
    assert interval_options.isdisjoint(menu_choices())
    ui("key", 53)
    assert any("归档捕获" in labels(node) and node.get("AXEnabled") in ("0", "false") for node in window_nodes())
    assert history_count() == 0 and api("/state")["sessions"]
    ui("key", 7, "ctrl")  # Ctrl+X clears live captures.
    ui("press", "清空", "清空捕获")
    wait_for(lambda: not api("/state")["sessions"])
    assert history_count() == 0
    ui("press", "抓包保存")
    ui("click-text", "手动归档")
    wait_for(lambda: not api("/settings")["incognito"])
    report["capture_controls"] = {
        "manual_by_default": True,
        "row_and_interval_presets": True,
        "auto_and_incognito_modes": True,
        "incognito_archive_disabled": True,
    }
    print("Capture mode and settings controls passed", flush=True)

    text = ("webview-start\n" + ("abcdefghijklmnopqrstuvwxyz0123456789" * 2 + "\n") * 1100 + "中文正文\nwebview-tail-END\n").encode()
    phase = "webview_interaction"
    path = "/plain?item=first&item=second&decoded=a+b"
    proxy(path, text, {"Cookie": "session=test==; theme=dark"})
    url = f"http://127.0.0.1:{origin.server_port}{path}"
    wait_for(lambda: url in tree())
    ui("click-text", url)
    wait_for(lambda: "已选择 1" in tree())
    assert not within("抓包详情", url)
    ui("key", 36)  # Enter opens the selected capture's details.
    wait_for(lambda: within("抓包详情", url))
    copy_body(text)
    screenshot("plain-detail")
    ui("click-text", "查询参数")
    wait_for(lambda: within("请求", '"a b"') and within("请求", '"first"') and within("请求", '"second"'))
    ui("click-text", "Cookie")
    wait_for(lambda: within("请求", '"test=="') and within("请求", '"dark"'))
    ui("click-text", "Set-Cookie")
    wait_for(lambda: within("响应", 'Wed, 09 Jun 2032 10:18:14 GMT') and within("响应", '"SameSite"'))
    ui("click-text", "响应体")
    ui("click-text", "请求体")
    copy_body(text, "请求")
    ui("click-text", "请求头")
    wait_for(lambda: window_contains(str(len(text)), "text/plain"))
    screenshot("request-headers")
    ui("click-text", "总览")
    ui("press", "加载更多正文")
    wait_for(lambda: "webview-tail-END" in tree())
    ui("hover-text", "响应体", 60)
    ui("scroll", -10000)
    screenshot("plain-tail")
    ui("scroll", 10000)
    ui("click-text", "Hex")
    hex_tail = f"{(len(text) - 1) // 16 * 16:08x}  "
    wait_for(lambda: window_contains("00000000  ", hex_tail))
    ui("hover-text", "响应体", 60)
    ui("scroll", -10000)
    screenshot("hex-tail")
    ui("scroll", 10000)
    ui("click-text", "Raw")
    proxy("/gzip", text)
    gzip_url = f"http://127.0.0.1:{origin.server_port}/gzip"
    open_capture(gzip_url)
    copy_body(text)
    ui("press", "Raw2", "响应")
    wait_for(lambda: within("响应", "00000000  1f 8b 08"))
    ui("click-text", "响应体")
    copy_body(text)
    screenshot("gzip-detail")
    ui("key", 53)  # Escape closes the inspector.
    phase = "capture_explorer"
    address = "127.0.0.1"
    authority = f"{address}:{origin.server_port}"

    def address_labels():
        return sum(address in labels(node) for node in window_nodes())

    initial_address_labels = address_labels()
    ui("click-text", "搜索设备、应用程序和域名")
    ui("key", 0)  # A cannot match the loopback address.
    wait_for(lambda: address_labels() < initial_address_labels)
    ui("key", 51)
    wait_for(lambda: address_labels() == initial_address_labels)
    ui("click-text", "路径", "0", "侧边栏")
    ui("click-text", f"路径 {authority}")
    ui("click-text", f"路径 {authority}/gzip")
    wait_for(lambda: within("抓包详情", gzip_url))
    ui("key", 53)
    ui("press", f"筛选路径 {authority}/gzip")
    wait_for(lambda: "共 1 项" in tree())
    ui("press", f"筛选路径 {authority}/gzip")
    wait_for(lambda: "共 2 项" in tree())
    ui("press", f"筛选路径 {authority}")
    wait_for(lambda: "已选 1 个路径，清空选择" in tree())
    ui("press", f"筛选路径 {authority}/gzip")
    wait_for(lambda: "共 1 项" in tree() and "已选 1 个路径，清空选择" in tree())
    ui("press", "已选 1 个路径，清空选择")
    wait_for(lambda: "共 2 项" in tree())
    ui("right-click-text", f"路径 {authority}")
    wait_for(lambda: window_contains("已选择 2", "导出所选 HAR"))
    ui("key", 53)
    ui("click-text", "路径", "0", "侧边栏")
    report["capture_explorer"] = {"facet_search": True, "path_details": True, "path_filter": True, "directory_selection": True}
    phase = "capture_columns"
    ui("right-click-text", "图标")
    wait_for(lambda: window_contains("恢复默认", "路径", "协议", "头部信息"))
    ui("click-text", "路径", "0", "列选项")
    ui("click-text", "头部信息")
    ui("click-text", "请求头 · Content-Type")
    ui("key", 53)  # Escape closes the column options.
    wait_for(lambda: window_contains('"/gzip"', '"文本"', '"text/plain"'))
    column_preferences = data / "desktop-capture-columns.json"
    wait_for(lambda: column_preferences.exists() and "request:content-type" in column_preferences.read_text())
    assert "path" in json.loads(column_preferences.read_text())["visible"]
    phase = "webview_interaction"
    ui("click-text", "JSON")
    wait_for(lambda: "共 0 项" in tree())
    ui("click-text", "All")
    wait_for(lambda: "共 2 项" in tree())
    binary = bytes(range(256)) * 320 + b"binary-END"
    proxy("/binary", binary)
    binary_url = f"http://127.0.0.1:{origin.server_port}/binary"
    open_capture(binary_url)
    wait_for(lambda: window_contains('"二进制数据"'))
    wait_for(lambda: "00000000  00 01 02" in tree())
    ui("press", "加载更多正文")
    binary_tail = f"{(len(binary) - 1) // 16 * 16:08x}  "
    wait_for(lambda: binary_tail in tree())
    ui("hover-text", "响应体", 60)
    ui("scroll", -10000)
    screenshot("binary-tail")
    ui("click-text", binary_url)  # Focus the grid before moving between rows.
    ui("key", 126)
    wait_for(lambda: within("抓包详情", gzip_url))
    ui("key", 125)
    wait_for(lambda: within("抓包详情", binary_url))
    ui("key", 5, "ctrl")  # Ctrl+G toggles capture.
    wait_for(lambda: not api("/state")["running"])
    ui("key", 5, "ctrl")
    wait_for(lambda: api("/state")["running"])
    screenshot("resumed")
    assert history_count() == 0
    ui("press", "归档捕获")
    wait_for(lambda: history_count() == 3)
    assert len(api("/state")["sessions"]) == 3
    ui("press", "归档捕获")
    wait_for(lambda: "没有新增归档" in tree())
    assert history_count() == 3
    proxy("/discard", b"unarchived")
    wait_for(lambda: len(api("/state")["sessions"]) == 4)
    ui("key", 7, "ctrl")
    wait_for(lambda: not api("/state")["sessions"])
    assert history_count() == 3
    report["webview"] = {"plain_and_gzip_decoded_bytes": len(text), "binary_bytes": len(binary), "exact_copy": True, "request_body_and_headers": True, "expanded_text_and_hex_tail": True, "quick_filters": True, "pause_resume": True, "archive_preserves_live_and_deduplicates": True, "clear_discards_unarchived_and_preserves_history": True}
    print("WebView capture, copy, pause/resume, archive and clear passed", flush=True)

    payload = ("p" * 400 + "\n") * 160
    payload = payload.encode()
    phase = "capture200"
    for index in range(200):
        proxy(f"/load/{index}", payload)
        time.sleep(.03)
    phase = "loaded"
    time.sleep(5)
    screenshot("loaded200")
    assert history_count() == 3
    report["workload"] = {"sequential_posts": 200, "request_and_response_bytes_each": len(payload), "spacing_ms": 30, "stable_window_seconds": 3}
    phase = "keyboard"
    first = f"http://127.0.0.1:{origin.server_port}/load/0"
    open_capture(first)
    for _ in range(35):
        ui("key", 125)
    target = f"http://127.0.0.1:{origin.server_port}/load/35"
    wait_for(lambda: within("抓包详情", target))
    screenshot("keyboard-scrolled")
    report["webview"]["keyboard_detail_and_cross_viewport"] = True
    ui("click-text", "新建标签")
    wait_for(lambda: window_contains("新建临时捕获"))
    ui("click-text", "新建临时捕获")
    wait_for(lambda: api("/settings")["captureGroup"] != "default")
    group = api("/settings")["captureGroup"]
    wait_for(lambda: window_contains("调试 2 (0)"))
    proxy("/second-space", b"independent capture")
    second = f"http://127.0.0.1:{origin.server_port}/second-space"
    wait_for(lambda: second in tree() and target not in tree())
    ui("click-text", "调试")
    wait_for(lambda: api("/settings")["captureGroup"] == "default")
    wait_for(lambda: "共 200 项" in tree() and second not in tree())
    ui("click-text", "调试 2")
    wait_for(lambda: api("/settings")["captureGroup"] == group)
    wait_for(lambda: second in tree())
    ui("press", "关闭 调试 2")
    wait_for(lambda: api("/settings")["captureGroup"] == "default" and "调试 2" not in tree())
    ui("key", 118)  # F4 opens persisted history, including the previously cleared rows.
    wait_for(lambda: "第 1 页" in tree())
    wait_for(lambda: window_contains('"/plain"', '"text/plain"'))
    report["webview"]["capture_column_options_and_type_icons"] = True
    assert any(row["url"] == url for row in api(f"/history?query=127.0.0.1:{origin.server_port}/plain"))
    assert not any(row["url"] == second for row in api(f"/history?query=127.0.0.1:{origin.server_port}/second-space"))
    report["webview"]["independent_capture_tabs_and_history"] = True
    ui("click-text", "新建标签")
    ui("click-text", "新建 HTTP")
    wait_for(lambda: window_contains("授权", "发送"))
    ui("click-text", "授权")
    wait_for(lambda: window_contains("授权类型"))
    ui("click-text", "授权类型")
    wait_for(lambda: window_contains("API Key"))
    ui("click-text", "API Key")
    wait_for(lambda: window_contains("API Key 名称", "添加到", "请求头"))
    report["api_key_authorization"] = True
    phase = "shutdown"
    ui("close")
    app.wait(timeout=10)
    assert app.returncode == 0
    assert not (data / "control.json").exists()
    assert history_count() == 3
    with socket.socket() as probe:
        probe.bind(("0.0.0.0", port))
    report["clean_shutdown"] = True
    for name in ["empty", "loaded"]:
        values = [sample for sample in samples if sample["phase"] == name]
        recent = [sample for sample in values if sample["time"] >= values[-1]["time"] - 3]
        report[name] = {key + "_mib": round(statistics.median(sample[key] for sample in recent) / 1024**2, 2) for key in ["footprint", "rss"]}
        report[name]["cpu_percent_one_core"] = round((recent[-1]["cpu_ns"] - recent[0]["cpu_ns"]) / ((recent[-1]["time"] - recent[0]["time"]) * 1e9) * 100, 2)
    report["sampled_peak_footprint_mib"] = round(max(sample["footprint"] for sample in samples) / 1024**2, 2)
    report["executable_bytes"] = args.executable.stat().st_size
    print(json.dumps(report, ensure_ascii=False, indent=2), flush=True)
except Exception:
    try:
        screenshot("failure")
        (evidence / "failure-tree.json").write_text(tree())
    except Exception:
        pass
    raise
finally:
    done.set()
    if app.poll() is None:
        app.terminate()
        try:
            app.wait(timeout=5)
        except subprocess.TimeoutExpired:
            app.kill()
            app.wait()
    origin.shutdown()
    log.close()
    (evidence / "samples.json").write_text(json.dumps(samples))
    (evidence / "result.json").write_text(json.dumps(report, ensure_ascii=False, indent=2))
