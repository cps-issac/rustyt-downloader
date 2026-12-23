# RustYT Downloader

Saves video and music from YouTube and the other sites yt-dlp supports, and can
take songs apart into vocals and instruments. A native app for Windows, Mac and
Linux, written in Rust (Tauri) with a Svelte interface.

## Install

| Computer | File |
| --- | --- |
| Mac with Apple Silicon | `mac-apple-silicon.dmg` |
| Mac with Intel | `mac-intel.dmg` |
| Windows 10 or 11 | `windows-setup.exe` |
| Ubuntu 22.04, Debian 12 or later | `linux.deb` |
| Other Linux, 64-bit Intel or AMD | `linux.AppImage` |

Get them from [Releases](https://github.com/cps-issac/rustyt-downloader/releases/latest).

The installers are not signed with a paid developer certificate, so the first
start needs one extra step:

- Mac: open the app once, then System Settings, Privacy & Security, Open Anyway.
- Windows: More info, then Run anyway.
- Linux AppImage: allow it to run as a program first (`chmod +x`).

## Audio formats

| Format | What it is |
| --- | --- |
| Original | The site's own sound, copied without conversion. On YouTube usually Opus at about 130 kbps |
| WAV | The same sound uncompressed, 16 bit. Largest |
| FLAC | The same sound packed without loss, 16 bit |
| M4A | The site's AAC version, or a conversion if it has none |
| MP3 320, 192, 128 | Conversions, for players that need MP3 |
| Opus small | The site's low-rate version, for speech. Smallest |

No format sounds better than what the site has. WAV and FLAC only avoid losing
more when the file is edited or converted again.

## Taking songs apart

Optional: nothing is downloaded until it is used. The microphone button on a
finished download opens it. The models are of the same families as those in
Ultimate Vocal Remover, run directly by the app, without Python.

| Model | Stems | Vocals, SDR | Download |
| --- | --- | --- | --- |
| HTDemucs | vocals and instrumental, or vocals, drums, bass and other | 8.8 dB | 166 MB |
| HTDemucs FT | the same | 9.2 dB | 166 MB, all four stems 662 MB |
| Mel-Band RoFormer | vocals and instrumental | 12.1 dB | 464 MB |

SDR is how much louder the wanted sound is than everything wrong with it, as the
publishers measured it on the MUSDB18 test songs. Higher is cleaner. No model
removes vocals perfectly.

The app suggests a model for the computer it runs on, and "Hear the difference"
makes a 15 second sample with each, to switch between while it plays.

The graphics chip is used through WebGPU (Metal, Direct3D 12 or Vulkan). Before
relying on it, the app runs one segment on both the graphics chip and the
processor and only uses the chip if the results agree and it is faster. Intel
Macs use the processor. On a Mac this part needs macOS 14 (Intel: 13.4).

## How it is built

- `src-tauri/src`: `queue.rs` runs the downloads, `engine.rs` talks to yt-dlp,
  `preview.rs` works out which formats exist, `naming.rs` names and moves files.
  `stems.rs` lists the models, `separator.rs` is the process that runs them.
- `ui/`: the interface. `ui/tokens.css` holds every colour, size, corner and
  timing; `npm run check` fails if a component uses a raw value.
- `scripts/lock.json`: the exact yt-dlp, FFmpeg, QuickJS and ONNX Runtime files, with
  checksums. Models are pinned the same way in `stems.rs`.

yt-dlp, FFmpeg and QuickJS run as separate programs inside the app. Their
licences are in `notices/` and are installed with it.

## Build

Needs Rust, Node 22 and Python 3.

    npm ci
    npm run build:ui
    python3 scripts/build.py aarch64-apple-darwin

The other targets are `x86_64-apple-darwin`, `x86_64-pc-windows-msvc` and
`x86_64-unknown-linux-gnu`, the last one only on Linux. A Mac
can build the Windows installer too, with nsis, llvm and lld from Homebrew:

    uvx --from cargo-xwin python3 scripts/build.py x86_64-pc-windows-msvc

## Test

    npm run check
    RUSTYT_ENGINE=$PWD/build/engine-aarch64-apple-darwin \
      RUSTYT_MODELS=$PWD/build/models \
      cargo test --manifest-path src-tauri/Cargo.toml

`.github/workflows/build.yml` runs the same tests on Windows, Linux, Intel and
Apple Silicon machines, builds the installers, installs them and lets the app
finish a download and a separation (`scripts/smoke.py`).
