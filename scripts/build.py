#!/usr/bin/env python3
"""Build the installer for one platform into dist/.

    python3 scripts/build.py <rust-target-triple>

A Mac can build its own two and the Windows one, which needs cargo-xwin, nsis,
llvm and lld. The Linux ones need Linux.
"""
import json
import os
import platform
import shutil
import subprocess
import sys

import prepare

ROOT = prepare.ROOT
# What Tauri calls each kind, and what people download.
KINDS = {
    "aarch64-apple-darwin": {"dmg": "mac-apple-silicon.dmg"},
    "x86_64-apple-darwin": {"dmg": "mac-intel.dmg"},
    "x86_64-pc-windows-msvc": {"nsis": "windows-setup.exe"},
    "x86_64-unknown-linux-gnu": {"deb": "linux.deb", "appimage": "linux.AppImage"},
}


def main(triple: str):
    prepare.main(triple)
    windows = "windows" in triple
    kinds = KINDS[triple]
    # A target folder each, so that they can be built at the same time.
    target = ROOT / "build" / f"target-{triple}"
    config = ROOT / "build" / f"tauri-{triple}.json"
    config.write_text(json.dumps({
        "build": {"beforeBuildCommand": ""},
        "bundle": {"resources": {f"../build/engine-{triple}/": "engine/", "../notices/": "notices/"}},
    }))
    out = target / triple / "release/bundle"
    shutil.rmtree(out, ignore_errors=True)
    cmd = [shutil.which("npx"), "tauri", "build", "--target", triple, "--bundles", ",".join(kinds), "--config", config]
    if windows and platform.system() != "Windows":
        cmd += ["--runner", "cargo-xwin"]
    # CI: lay the disk image out without scripting Finder.
    env = {**os.environ, "CARGO_TARGET_DIR": str(target), "CI": "true"}
    subprocess.run(cmd, cwd=ROOT, env=env, check=True)

    version = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"], cwd=ROOT / "src-tauri"))["packages"][0]["version"]
    for kind, name in kinds.items():
        dest = ROOT / "dist" / f"RustYT-Downloader-{version}-{name}"
        dest.parent.mkdir(exist_ok=True)
        shutil.copy(next((out / kind).glob(f"*{dest.suffix}")), dest)
        print(f"{dest.name}: {dest.stat().st_size / 1e6:.0f} MB")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in KINDS:
        sys.exit(f"usage: build.py <{'|'.join(KINDS)}>   (run `npm run build:ui` first)")
    main(sys.argv[1])
