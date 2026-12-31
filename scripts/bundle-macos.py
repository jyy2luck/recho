"""Package the Rust executable using only the Python standard library."""
import argparse
from pathlib import Path
import plistlib
import shutil
import subprocess

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("profile", nargs="?", choices=("debug", "release"), default="release")
args = parser.parse_args()

root = Path(__file__).resolve().parent.parent
version = subprocess.check_output(
    ["cargo", "pkgid", "--locked", "-p", "recho"], cwd=root, text=True
).strip().split("#")[-1].split("@")[-1]
build = root / "app/build" / args.profile
bundle = build / "recho.app/Contents"
(bundle / "MacOS").mkdir(parents=True, exist_ok=True)
(bundle / "Resources").mkdir(parents=True, exist_ok=True)
shutil.rmtree(bundle / "Resources/licenses", ignore_errors=True)
shutil.copy2(root / "desktop/assets/icons/recho.icns", bundle / "Resources/recho.icns")
shutil.copy2(build / "recho", bundle / "MacOS/recho")
with (bundle / "Info.plist").open("wb") as output:
    plistlib.dump({
        "CFBundleExecutable": "recho",
        "CFBundleIdentifier": "io.github.jyy2luck.recho",
        "CFBundleName": "recho",
        "CFBundleDisplayName": "recho",
        "CFBundleIconFile": "recho.icns",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": version,
        "CFBundleVersion": version,
        "LSMinimumSystemVersion": "12.0",
        "NSHighResolutionCapable": True,
        "NSSupportsAutomaticGraphicsSwitching": True,
    }, output)
