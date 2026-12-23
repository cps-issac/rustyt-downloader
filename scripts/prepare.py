#!/usr/bin/env python3
"""Assemble the download engine for one platform into build/engine-<target>/.

    python3 scripts/prepare.py <rust-target-triple>
"""
import hashlib
import json
import os
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile
from concurrent.futures import ThreadPoolExecutor
from fnmatch import fnmatch
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILD = ROOT / "build"
LOCK = json.loads((ROOT / "scripts/lock.json").read_text())


def fetch(item: dict) -> Path:
    """Download into the cache, refusing anything but the pinned file."""
    dest = BUILD / "cache" / f"{item['sha256'][:12]}-{item['url'].rsplit('/', 1)[1]}"
    if not dest.exists():
        dest.parent.mkdir(parents=True, exist_ok=True)
        tmp = dest.with_name(f"{dest.name}.{os.getpid()}.part")
        subprocess.run(["curl", "-fsSL", "--retry", "3", "-o", tmp, item["url"]], check=True)
        tmp.replace(dest)
    if hashlib.sha256(dest.read_bytes()).hexdigest() != item["sha256"]:
        dest.unlink()
        sys.exit(f"checksum mismatch: {item['url']}")
    return dest


def compile_quickjs(arch: str, dest: Path):
    """The Mac program QuickJS publishes only starts on macOS 26, so build it."""
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["tar", "xzf", fetch(LOCK["quickjs-source"]), "-C", tmp, "--strip-components", "1"], check=True)
        subprocess.run([
            "clang", "-arch", arch, "-mmacosx-version-min=11.0", "-O2", "-w",
            "-D_GNU_SOURCE", "-DQUICKJS_NG_BUILD", "-o", dest,
            "qjs.c", "quickjs.c", "quickjs-libc.c", "libregexp.c", "libunicode.c", "dtoa.c",
            "gen/repl.c", "gen/standalone.c",
        ], cwd=tmp, check=True)


def contents(archive: Path):
    """Names and readers for the files in a zip, wheel, tar or single program."""
    if zipfile.is_zipfile(archive):
        with zipfile.ZipFile(archive) as z:
            for name in z.namelist():
                yield name, lambda name=name: z.open(name)
    elif tarfile.is_tarfile(archive):
        with tarfile.open(archive) as t:
            for member in t.getmembers():
                if member.isfile() or member.issym():  # Links are followed.
                    yield member.name, lambda member=member: t.extractfile(member)
    else:
        yield archive.name.split("-", 1)[1], lambda: open(archive, "rb")


def unpack(item: dict, out: Path):
    archive = fetch(item)
    if item.get("yt-dlp"):
        with zipfile.ZipFile(archive) as z:
            z.extractall(out / "yt-dlp")
        return
    wanted = [(folder, pattern) for folder in ("bin", "lib") for pattern in item.get(folder, [])]
    single = len(wanted) == 1
    found = set()
    for name, read in contents(archive):
        base = name.rsplit("/", 1)[-1]
        for folder, pattern in wanted:
            # A download that is itself the program carries the platform's name.
            if fnmatch(base, pattern) or single and base == item["url"].rsplit("/", 1)[1]:
                target = out / folder / (base if "*" in pattern else pattern)
                target.parent.mkdir(exist_ok=True)
                with read() as src, open(target, "wb") as dst:
                    shutil.copyfileobj(src, dst)
                found.add((folder, pattern))
    if missing := set(wanted) - found:
        sys.exit(f"{item['url']} has no {missing}")


def main(triple: str):
    windows, mac = "windows" in triple, "apple" in triple
    arch = "arm64" if triple.startswith("aarch64") else "x86_64"
    items = LOCK["targets"][triple]
    with ThreadPoolExecutor() as pool:
        list(pool.map(fetch, [*items, *([LOCK["quickjs-source"]] if mac else [])]))

    out = BUILD / f"engine-{triple}"
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    (out / "VERSION").write_text(LOCK["yt-dlp"])
    for item in items:
        unpack(item, out)
    if mac:
        compile_quickjs(arch, out / "bin/qjs")

    if not windows:
        for f in [*(out / "bin").iterdir(), *(out / "lib").iterdir(), out / "yt-dlp" / ("yt-dlp_macos" if mac else "yt-dlp_linux")]:
            f.chmod(0o755)
    if mac:
        # The libraries hold code for both kinds of Mac; keep the one we need.
        # Each half has its own signature, so this does not break signing.
        for f in [*(out / "yt-dlp/_internal").rglob("*"), *(out / "lib").iterdir()]:
            if f.is_file() and f.read_bytes()[:4] == b"\xca\xfe\xba\xbe":
                subprocess.run(["lipo", f, "-thin", arch, "-output", f], check=True)

    files = [f for f in out.rglob("*") if f.is_file()]
    print(f"{out.name}: {len(files)} files, {sum(f.stat().st_size for f in files) / 1e6:.0f} MB")


if __name__ == "__main__":
    if len(sys.argv) != 2 or sys.argv[1] not in LOCK["targets"]:
        sys.exit(f"usage: prepare.py <{'|'.join(LOCK['targets'])}>")
    main(sys.argv[1])
