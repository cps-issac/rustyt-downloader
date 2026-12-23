#!/usr/bin/env python3
"""Check that a built app needs nothing a clean computer lacks.

    python3 scripts/check_portable.py <rust-target-triple>
"""
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Part of every Windows 10 and 11.
WINDOWS = re.compile(r"(api-ms-win-|ext-ms-)|^(" + "|".join("""kernel32 user32 gdi32 advapi32 shell32 ole32 oleaut32 ntdll ws2_32
bcrypt bcryptprimitives crypt32 secur32 shlwapi comctl32 comdlg32 version winmm dwmapi uxtheme imm32 userenv psapi iphlpapi rpcrt4 setupapi
cfgmgr32 propsys msvcrt ucrtbase ncrypt dnsapi winhttp wininet avicap32 mfplat mf mfreadwrite evr strmiids dxgi d3d11 d3d12 dxva2 opengl32 msi
combase msimg32 dwrite d2d1 cabinet mpr netapi32 pdh powrprof wtsapi32 normaliz usp10 gdiplus oleacc rstrtmgr dbghelp winspool.drv avrt shcore ksuser msacm32 cryptui wintrust wldap32
""".split()) + r")(\.dll)?$", re.I)


def run(*cmd):
    return subprocess.run(cmd, capture_output=True, text=True).stdout


def mac(triple):
    """Looks inside the disk image people will download."""
    image = sorted((ROOT / "dist").glob("*apple-silicon.dmg" if triple.startswith("aarch64") else "*intel.dmg"))[-1]
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["hdiutil", "attach", "-quiet", "-readonly", "-nobrowse", "-mountpoint", folder, image], check=True)
        try:
            return mac_app(Path(folder) / "RustYT Downloader.app", triple)
        finally:
            subprocess.run(["hdiutil", "detach", "-quiet", folder], check=True)


def mac_app(app, triple):
    want = "arm64" if triple.startswith("aarch64") else "x86_64"
    declared = run("plutil", "-extract", "LSMinimumSystemVersion", "raw", str(app / "Contents/Info.plist")).strip()
    number = lambda v: tuple(int(n) for n in v.split("."))
    problems, needs, count = [], {}, 0
    for f in app.rglob("*"):
        if f.is_symlink() or not f.is_file() or f.open("rb").read(4) not in (b"\xcf\xfa\xed\xfe", b"\xca\xfe\xba\xbe"):
            continue
        count += 1
        name = str(f.relative_to(app))
        if want not in run("lipo", "-archs", str(f)).split():
            problems.append(f"{name}: not {want}")
        load = run("otool", "-arch", want, "-l", str(f))
        # Only taking songs apart needs these, and it says so on older systems.
        optional = "/engine/lib/" in f"/{name}"
        for v in [] if optional else re.findall(r"(?:minos|LC_VERSION_MIN_MACOSX\n\s*cmdsize \d+\n\s*version) ([\d.]+)", load):
            needs.setdefault(v, []).append(name)
        for lib in re.findall(r"cmd LC_LOAD_DYLIB\n\s*cmdsize \d+\n\s*name (\S+)", load):
            if not lib.startswith(("/usr/lib/", "/System/", "@")):
                problems.append(f"{name}: needs {lib}")
    for v in sorted(needs, key=number, reverse=True)[:4]:
        print(f"  macOS {v}: {len(needs[v])} files, such as {needs[v][0]}")
        if number(v)[:2] > number(declared)[:2]:
            problems.append(f"needs macOS {v}, but the app says {declared}")
    if subprocess.run(["codesign", "--verify", "--deep", "--strict", str(app)]).returncode:
        problems.append("the signature is broken")
    return count, problems


def windows(triple):
    readobj = shutil.which("llvm-readobj") or "/opt/homebrew/opt/llvm/bin/llvm-readobj"
    engine = ROOT / f"build/engine-{triple}"
    files = [ROOT / f"build/target-{triple}" / triple / "release/rustyt-downloader.exe"]
    # Beside the program these would be found; the app loads them by path.
    files += [f for f in engine.rglob("*") if f.suffix.lower() in (".exe", ".dll", ".pyd")]
    problems = []
    for f in files:
        # The folders Python looks in: beside the file, the main one, *.libs.
        inner = engine / "yt-dlp/_internal"
        near = {p.name.lower() for d in (f.parent, inner, *inner.glob("*.libs")) if d.is_dir() for p in d.iterdir()}
        out = run(readobj, "--coff-imports", "--file-headers", str(f))
        if "IMAGE_FILE_MACHINE_AMD64" not in out:
            problems.append(f"{f.name}: not 64 bit")
        for dll in set(re.findall(r"^Import \{\s*Name: (\S+)", out, re.M)):
            if dll.lower() not in near and not WINDOWS.search(dll):
                problems.append(f"{f.name}: needs {dll}")
    return len(files), problems


def linux(triple):
    """Installs nothing: reads what the programs in the .deb ask for."""
    package = sorted((ROOT / "dist").glob("*.deb"))[-1]
    # In Debian 12 and Ubuntu 22.04 or later, beside what the package depends on.
    system = re.compile(r"^(ld-linux-x86-64|lib(c|m|dl|rt|pthread|mvec|resolv|util|stdc\+\+|gcc_s|z|gtk-3|gdk-3|cairo|cairo-gobject|gdk_pixbuf-2\.0|"
                        r"glib-2\.0|gobject-2\.0|gio-2\.0|soup-3\.0|webkit2gtk-4\.1|javascriptcoregtk-4\.1|gstreamer-1\.0|gstbase-1\.0|dbus-1|atk-1\.0|pango-1\.0|pangocairo-1\.0))\.so")
    problems, newest, count = [], (0,), 0
    with tempfile.TemporaryDirectory() as folder:
        subprocess.run(["dpkg-deb", "-x", package, folder], check=True)
        files = [f for f in Path(folder).rglob("*") if f.is_file() and not f.is_symlink() and f.open("rb").read(4) == b"\x7fELF"]
        ours = {f.name for f in Path(folder).rglob("*.so*")}
        for f in files:
            count += 1
            for lib in re.findall(r"\(NEEDED\).*\[(.+)\]", run("readelf", "-dW", str(f))):
                if lib not in ours and not system.match(lib):
                    problems.append(f"{f.name}: needs {lib}")
            for v in re.findall(r"Name: GLIBC_([\d.]+)", run("readelf", "-VW", str(f))):
                newest = max(newest, tuple(map(int, v.split("."))))
    print("  glibc", ".".join(map(str, newest)))
    if newest > (2, 35):
        problems.append("needs a newer glibc than Ubuntu 22.04 has")
    return count, problems


if __name__ == "__main__":
    triple = sys.argv[1]
    count, problems = (windows if "windows" in triple else linux if "linux" in triple else mac)(triple)
    print(f"{triple}: {count} programs and libraries checked")
    if not count:
        problems.append("found nothing to check")
    if problems:
        sys.exit("\n".join("  PROBLEM " + p for p in problems))
