"""Check that the packaged Windows workbench loads and starts the capture engine."""

import argparse
import http.client
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.parse import urlsplit
from zipfile import ZipFile
import tomllib

version = tomllib.loads(Path("desktop/Cargo.toml").read_text())["package"]["version"]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("package", type=Path, nargs="?", default=Path(f"dist/recho-windows-{version}.zip"))
args = parser.parse_args()

with tempfile.TemporaryDirectory(prefix="recho-smoke-", ignore_cleanup_errors=True) as folder:
    root = Path(folder)
    with ZipFile(args.package) as package:
        package.extract("recho.exe", root)
    data = root / "data"
    descriptor_path = data / "control.json"
    startup = subprocess.STARTUPINFO(dwFlags=subprocess.STARTF_USESHOWWINDOW)
    app = subprocess.Popen(
        [str(root / "recho.exe")], cwd=root, startupinfo=startup,
        env=dict(os.environ, RECHO_DATA_DIR=str(data), RECHO_PROXY_PORT="0"),
        stderr=subprocess.PIPE,
    )
    try:
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            assert app.poll() is None, f"Recho exited ({app.returncode}): {app.stderr.read()!r}"
            if descriptor_path.is_file():
                break
            time.sleep(.1)
        else:
            raise AssertionError("The desktop app did not start the capture engine")

        descriptor = json.loads(descriptor_path.read_bytes())
        connection = http.client.HTTPConnection("127.0.0.1", urlsplit(descriptor["url"]).port, timeout=5)
        try:
            connection.request("GET", "/state", headers={"Authorization": "Bearer " + descriptor["token"]})
            response = connection.getresponse()
            assert response.status == 200 and json.load(response)["running"], "Capture engine is not running"
        finally:
            connection.close()
        print("Windows workbench and capture engine started from the ZIP")
    finally:
        app.terminate()
        app.communicate(timeout=5)
