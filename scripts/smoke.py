#!/usr/bin/env python3
"""Install what people will download, start it, and see it finish real work.

    python3 scripts/smoke.py <rust-target-triple>

For machines that are thrown away afterwards: it writes to the app's own data.
"""
import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import wave
from functools import partial
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ID = "io.github.rustyt-downloader"
HOME = Path.home()
WORK = Path(tempfile.mkdtemp())
PICTURES = ROOT / "build/smoke"


def built(pattern: str) -> Path:
    return sorted((ROOT / "dist").glob(pattern))[-1]


def install(triple: str) -> tuple[Path, list[list]]:
    """Installs it and returns the program and the ways to start it."""
    if "windows" in triple:
        subprocess.run([built("*windows-setup.exe"), "/S"], check=True)
        exe = Path(os.environ["LOCALAPPDATA"]) / "RustYT Downloader/rustyt-downloader.exe"
        return exe, [[exe]]
    if "linux" in triple:
        subprocess.run(["sudo", "apt-get", "install", "-y", built("*linux.deb")], check=True)
        image = built("*.AppImage")
        image.chmod(0o755)
        exe = Path("/usr/bin/rustyt-downloader")
        return exe, [[exe], [image, "--appimage-extract-and-run"]]
    folder = WORK / "image"
    subprocess.run(["hdiutil", "attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint", folder,
                    built("*apple-silicon.dmg" if triple.startswith("aarch64") else "*intel.dmg")], check=True)
    app = WORK / "RustYT Downloader.app"
    subprocess.run(["cp", "-R", folder / app.name, app], check=True)
    subprocess.run(["hdiutil", "detach", "-quiet", folder], check=True)
    exe = app / "Contents/MacOS/rustyt-downloader"
    # Without the question about windows after an earlier crash.
    return exe, [[exe, "-ApplePersistenceIgnoreState", "YES"]]


def data_folder() -> Path:
    if sys.platform == "win32":
        return Path(os.environ["APPDATA"]) / ID
    if sys.platform == "darwin":
        return HOME / "Library/Application Support" / ID
    return HOME / ".local/share" / ID


def serve_song() -> str:
    """Twelve seconds of two notes, over HTTP."""
    site = WORK / "site"
    site.mkdir()
    with wave.open(str(site / "song.wav"), "wb") as w:
        w.setparams((2, 2, 44100, 0, "NONE", ""))
        w.writeframes(b"".join(
            int(9000 * ((t // 50 % 2) - 0.5)).to_bytes(2, "little", signed=True)
            + int(9000 * ((t // 73 % 2) - 0.5)).to_bytes(2, "little", signed=True)
            for t in range(12 * 44100)))
    handler = partial(http.server.SimpleHTTPRequestHandler, directory=site)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return f"http://127.0.0.1:{server.server_port}/song.wav"


def item(number: int, url: str, choice: dict, folder: Path, source: Path | None = None) -> dict:
    return {
        "id": number, "choice": choice, "status": "waiting", "fraction": 0, "folder": str(folder),
        "media": {"url": url, "title": f"Song {number}", "channel": None, "thumbnail": None, "duration": 12},
        "source": source and str(source), "file": None, "size": None, "error": None, "finished_at": None,
    }


def picture(name: str):
    PICTURES.mkdir(parents=True, exist_ok=True)
    file = PICTURES / f"{name}.png"
    if sys.platform == "win32":
        script = ("Add-Type -AssemblyName System.Windows.Forms,System.Drawing;$s=[System.Windows.Forms.Screen]::PrimaryScreen.Bounds;"
                  "$b=New-Object System.Drawing.Bitmap $s.Width,$s.Height;[System.Drawing.Graphics]::FromImage($b).CopyFromScreen($s.Location,[System.Drawing.Point]::Empty,$s.Size);"
                  f"$b.Save('{file}')")
        cmd = ["powershell", "-NoProfile", "-Command", script]
    elif sys.platform == "darwin":
        cmd = ["screencapture", "-x", file]
    else:
        cmd = ["import", "-window", "root", file]
    if subprocess.run(cmd).returncode:
        print(f"  no picture: {name}")


def use(command: list, name: str, url: str):
    """Starts the app with work waiting, as after a restart, and lets it finish."""
    data, folder = data_folder(), WORK / f"Downloads {name}"
    shutil.rmtree(data, ignore_errors=True)
    data.mkdir(parents=True)
    models = Path(os.environ.get("RUSTYT_MODELS", ""))
    if (models / "htdemucs.onnx").is_file():
        (data / "models").mkdir()
        shutil.copy(models / "htdemucs.onnx", data / "models")
    (data / "settings.json").write_text(json.dumps({"folder": str(folder)}))
    stems = {"kind": "stems", "model": "htdemucs", "stems": "two", "format": "wav", "label": "HTDemucs"}
    (data / "library.json").write_text(json.dumps([
        item(1, url, {"kind": "audio", "format": "mp3320", "label": "MP3 320"}, folder),
        item(2, url, stems, folder, WORK / "site/song.wav"),
    ]))
    begun = time.monotonic()
    app = subprocess.Popen(command)
    try:
        shown = False
        while True:
            time.sleep(0.5)
            if app.poll() is not None:
                sys.exit(f"{name}: the app ended with {app.returncode}")
            if not shown and time.monotonic() - begun > 6:
                picture(f"{name}-working")
                shown = True
            try:
                items = json.loads((data / "library.json").read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if bad := [i["error"] for i in items if i["status"] == "failed"]:
                sys.exit(f"{name}: {bad}")
            if all(i["status"] == "done" for i in items):
                break
            if time.monotonic() - begun > 420:
                sys.exit(f"{name}: not done after 7 minutes: {[(i['status'], i['fraction']) for i in items]}")
        print(f"{name}: finished after {time.monotonic() - begun:.1f} s")
        time.sleep(4)
        picture(f"{name}-done")
    finally:
        app.terminate()
        app.wait(20)
    files = sorted(str(f.relative_to(folder)) for f in folder.rglob("*") if f.is_file())
    stem = Path("Song 2 (HTDemucs)")
    if files != sorted(["Song 1.mp3", str(stem / "Song 2 (Instrumental).wav"), str(stem / "Song 2 (Vocals).wav")]):
        sys.exit(f"{name}: unexpected files {files}")
    notes = json.loads((data / "models/notes.json").read_text())
    print("  graphics chip:", notes["trials"] or "none", " speed:", notes["speeds"])


def main(triple: str):
    if data_folder().exists() and not os.environ.get("CI"):
        sys.exit(f"{data_folder()} exists; this would replace it")
    url = serve_song()
    exe, commands = install(triple)
    print(f"installed: {sum(1 for f in exe.parent.rglob('*') if f.is_file())} files beside the program")
    for number, command in enumerate(commands):
        use([str(c) for c in command], f"{triple}-{number}", url)


if __name__ == "__main__":
    if sys.platform.startswith("linux") and not os.environ.get("DISPLAY"):
        os.execvp("xvfb-run", ["xvfb-run", "-a", "-s", "-screen 0 1100x820x24", "dbus-run-session", sys.executable, *sys.argv])
    main(sys.argv[1])
