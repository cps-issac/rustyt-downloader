//! yt-dlp and its helpers: where they are, how they are called, how they are
//! kept up to date.

use std::{
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    preview::{self, Choice, Preview, Sound},
    process,
    progress::TEMPLATES,
    settings::Settings,
    stems::{self, Hardware, Model, Stems, Task, WORKER},
};

const EXE: &str = if cfg!(windows) {
    "yt-dlp.exe"
} else if cfg!(target_os = "macos") {
    "yt-dlp_macos"
} else {
    "yt-dlp_linux"
};
const ARCHIVE: &str = if cfg!(windows) {
    "yt-dlp_win.zip"
} else if cfg!(target_os = "macos") {
    "yt-dlp_macos.zip"
} else {
    "yt-dlp_linux.zip"
};
const RELEASES: &str = "https://github.com/yt-dlp/yt-dlp/releases";
/// Channels can hold tens of thousands of videos.
const MAX_ENTRIES: &str = "1:1000";

#[derive(Clone)]
pub struct Engine {
    /// Shipped with the app and read-only: yt-dlp/, bin/, lib/ and VERSION.
    bundled: PathBuf,
    /// Newer versions of yt-dlp, one folder each.
    updates: PathBuf,
    /// Downloaded models for taking songs apart.
    models: PathBuf,
    /// The app itself, which also does the separating.
    app: PathBuf,
}

/// Everything yt-dlp has to know about one download.
pub struct Job<'a> {
    pub url: &'a str,
    pub choice: &'a Choice,
    /// Unfinished files stay here, so the download folder only gets whole ones.
    pub temp: &'a Path,
}

/// One song to take apart.
pub struct Separation<'a> {
    pub input: &'a Path,
    /// A folder that receives one file per stem.
    pub out: &'a Path,
    pub title: &'a str,
    pub model: Model,
    pub stems: Stems,
    pub format: Sound,
    /// Only this part, as start and length in seconds.
    pub part: Option<(f64, f64)>,
}

impl Engine {
    /// `data` is where the app may keep things.
    pub fn new(bundled: PathBuf, data: &Path, app: PathBuf) -> Self {
        Self {
            bundled,
            updates: data.join("engine"),
            models: data.join("models"),
            app,
        }
    }

    pub fn models(&self) -> &Path {
        &self.models
    }

    fn worker(&self, task: &Task) -> Command {
        let mut cmd = Command::new(&self.app);
        cmd.arg(WORKER)
            .arg(serde_json::to_string(task).expect("plain data"));
        cmd
    }

    pub fn hardware(&self) -> Hardware {
        let task = Task::Hardware {
            lib: self.bundled.join("lib"),
        };
        let answer = process::spawn(&mut self.worker(&task))
            .and_then(|(child, _killer)| child.wait_with_output());
        answer
            .ok()
            .and_then(|out| serde_json::from_slice(&out.stdout).ok())
            .unwrap_or_default()
    }

    pub fn separate_command(&self, part: &Separation) -> Command {
        self.worker(&Task::Separate(Box::new(stems::Job {
            input: part.input.to_owned(),
            out: part.out.to_owned(),
            title: part.title.to_owned(),
            model: part.model,
            stems: part.stems,
            format: part.format,
            models: self.models.clone(),
            bin: self.bundled.join("bin"),
            lib: self.bundled.join("lib"),
            part: part.part,
        })))
    }

    fn bundled_version(&self) -> String {
        let v = fs::read_to_string(self.bundled.join("VERSION")).unwrap_or_default();
        v.trim().to_owned()
    }

    /// Downloaded versions, newest first. Versions are dates (2026.12.12), so
    /// they sort as text.
    fn updated_versions(&self) -> Vec<String> {
        let mut found: Vec<_> = fs::read_dir(&self.updates)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join(EXE).is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| is_version(n))
            .collect();
        found.sort_by(|a, b| b.cmp(a));
        found
    }

    pub fn version(&self) -> String {
        let bundled = self.bundled_version();
        match self.updated_versions().into_iter().next() {
            Some(v) if v > bundled => v,
            _ => bundled,
        }
    }

    fn program(&self) -> PathBuf {
        let version = self.version();
        if version == self.bundled_version() {
            self.bundled.join("yt-dlp").join(EXE)
        } else {
            self.updates.join(version).join(EXE)
        }
    }

    /// Removes versions no longer in use. Call before any download starts.
    pub fn clean_up(&self) {
        let current = self.version();
        for entry in fs::read_dir(&self.updates).into_iter().flatten().flatten() {
            if entry.file_name().to_str() != Some(&current) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        if current == self.bundled_version() {
            let _ = fs::remove_dir_all(self.updates.join(current));
        }
    }

    fn command(&self, settings: &Settings) -> Command {
        let bin = self.bundled.join("bin");
        let qjs = bin.join(if cfg!(windows) { "qjs.exe" } else { "qjs" });
        let mut cmd = Command::new(self.program());
        process::clean(&mut cmd);
        cmd.args(["--ignore-config", "--no-warnings", "--encoding", "utf-8"])
            .args(["--color", "never", "--socket-timeout", "20"])
            .arg("--ffmpeg-location")
            .arg(&bin)
            // YouTube's signatures need a JavaScript engine; use only ours.
            .args(["--no-js-runtimes", "--js-runtimes"])
            .arg(format!("quickjs:{}", qjs.display()));
        if let Some(browser) = &settings.browser {
            cmd.args(["--cookies-from-browser", browser]);
        }
        cmd
    }

    /// Looks a link up. `on_start` receives the handle that can stop it.
    pub fn preview(
        &self,
        settings: &Settings,
        link: &str,
        whole_playlist: bool,
        on_start: impl FnOnce(process::Killer),
    ) -> Result<Preview, String> {
        let mut cmd = self.command(settings);
        // The same order as for downloading, so the sizes shown are those of
        // the formats that will be picked.
        if let Some(order) = order(settings, None) {
            cmd.args(["-S", &order]);
        }
        cmd.args(["-J", "--flat-playlist", "--playlist-items", MAX_ENTRIES])
            .arg(if whole_playlist {
                "--yes-playlist"
            } else {
                "--no-playlist"
            })
            .args(["--", link]);
        let (child, killer) = process::spawn(&mut cmd).map_err(|e| cannot_run(&e))?;
        // Keeps the process alive if the caller has no use for the killer.
        let _alive = killer.clone();
        on_start(killer);
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        // Broken entries fail the exit code even though the rest is fine.
        match serde_json::from_slice::<Value>(&out.stdout) {
            Ok(info) if !info.is_null() => preview::parse(&info, link),
            _ => Err(explain(&String::from_utf8_lossy(&out.stderr))),
        }
    }

    pub fn download_command(&self, settings: &Settings, job: &Job) -> Command {
        let mut cmd = self.command(settings);
        cmd.args(["--quiet", "--progress", "--newline", "--no-playlist"])
            .args(["--no-mtime", "--embed-metadata", "--retries", "10"])
            .args(TEMPLATES);
        match job.choice {
            Choice::Video { res, .. } => {
                if let Some(order) = order(settings, *res) {
                    cmd.args(["-S", &order]);
                }
                cmd.args(["-f", "bv*+ba/b", "--merge-output-format", "mp4/mkv"]);
            }
            Choice::Audio { format, .. } | Choice::Stems { format, .. } => {
                sound_args(&mut cmd, *format)
            }
        }
        // Everything happens in the private folder, where yt-dlp cannot mistake
        // one of the person's own files for something it made itself.
        cmd.arg("-P")
            .arg(job.temp)
            .args(["-o", "file.%(ext)s"])
            .args(["--", job.url]);
        cmd
    }

    /// Installs the newest yt-dlp if there is one and returns its version.
    pub fn update(&self) -> Result<Option<String>, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(600)))
            .user_agent("RustYT-Downloader")
            .build()
            .into();
        let get = |url: &str, limit: u64| -> Result<Vec<u8>, String> {
            let mut res = agent
                .get(url)
                .call()
                .map_err(|e| format!("Could not reach GitHub: {e}"))?;
            let mut body = Vec::new();
            res.body_mut()
                .with_config()
                .limit(limit)
                .reader()
                .read_to_end(&mut body)
                .map_err(|e| format!("The update did not finish downloading: {e}"))?;
            Ok(body)
        };

        // One small file names the version's checksums and needs no API quota.
        let page = agent
            .head(format!("{RELEASES}/latest"))
            .call()
            .map_err(|e| format!("Could not reach GitHub: {e}"))?;
        let latest = ureq::ResponseExt::get_uri(&page)
            .path()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        if !is_version(&latest) {
            return Err("GitHub did not name a latest version.".into());
        }
        if latest <= self.version() {
            return Ok(None);
        }

        let base = format!("{RELEASES}/download/{latest}");
        let sums = get(&format!("{base}/SHA2-256SUMS"), 1 << 20)?;
        let archive = get(&format!("{base}/{ARCHIVE}"), 300 << 20)?;
        verify(&archive, ARCHIVE, &String::from_utf8_lossy(&sums))?;
        self.install(&latest, &archive).map_err(|e| e.to_string())?;
        Ok(Some(latest))
    }

    /// Unpacks beside the final place and renames, so a version folder is
    /// always complete.
    pub fn install(&self, version: &str, archive: &[u8]) -> io::Result<()> {
        let staging = self.updates.join(format!("{version}.new"));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging)?;
        zip::ZipArchive::new(io::Cursor::new(archive))
            .and_then(|mut z| z.extract(&staging))
            .map_err(io::Error::other)?;
        let exe = staging.join(EXE);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&exe, fs::Permissions::from_mode(0o755))?;
        }
        let (child, _killer) = process::spawn(Command::new(&exe).arg("--version"))?;
        let out = child.wait_with_output()?;
        if String::from_utf8_lossy(&out.stdout).trim() != version {
            let _ = fs::remove_dir_all(&staging);
            return Err(io::Error::other(
                "The new version does not run on this computer.",
            ));
        }
        let target = self.updates.join(version);
        let _ = fs::remove_dir_all(&target);
        fs::rename(staging, target)
    }
}

fn sound_args(cmd: &mut Command, sound: Sound) {
    const STEREO: &str = "ba[audio_channels<=?2]/ba/b";
    let (formats, target, quality) = match sound {
        // "best" and a matching target copy the stream instead of converting.
        Sound::Original => (STEREO, "best", None),
        Sound::Opus => (
            "ba[acodec=opus][audio_channels<=?2]/ba[audio_channels<=?2]/ba/b",
            "opus",
            Some("160K"),
        ),
        Sound::OpusSmall => (
            "ba[acodec=opus][abr<=80]/ba[acodec=opus]/ba/b",
            "opus",
            Some("64K"),
        ),
        Sound::Wav => (STEREO, "wav", None),
        Sound::Flac => (STEREO, "flac", None),
        Sound::M4a => (
            "ba[acodec^=mp4a][audio_channels<=?2]/ba[audio_channels<=?2]/ba/b",
            "m4a",
            Some("192K"),
        ),
        Sound::Mp3320 => (STEREO, "mp3", Some("320K")),
        Sound::Mp3192 => (STEREO, "mp3", Some("192K")),
        Sound::Mp3128 => (STEREO, "mp3", Some("128K")),
    };
    cmd.args(["-f", formats, "-x", "--audio-format", target]);
    if let Some(q) = quality {
        cmd.args(["--audio-quality", q]);
    }
    // WAV has no place for a cover picture.
    if sound != Sound::Wav {
        cmd.args(["--embed-thumbnail", "--convert-thumbnails", "jpg"]);
    }
    // Decoded sound would become 24 bit, much larger for nothing one can hear.
    if sound == Sound::Flac {
        cmd.args(["--ppa", "ExtractAudio+ffmpeg_o:-sample_fmt s16"]);
    }
}

/// How yt-dlp should rank formats, None for its own way: resolution first, then
/// the most efficient codec.
fn order(settings: &Settings, res: Option<u32>) -> Option<String> {
    let res = res.map_or("res".to_owned(), |r| format!("res:{r}"));
    if settings.compatible {
        Some(format!("{res},vcodec:h264,acodec:aac,channels:2"))
    } else {
        (res != "res").then_some(res)
    }
}

fn is_version(s: &str) -> bool {
    s.starts_with("20") && s.contains('.') && s.chars().all(|c| c.is_ascii_digit() || c == '.')
}

fn verify(data: &[u8], name: &str, sums: &str) -> Result<(), String> {
    let actual: String = Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let listed = sums.lines().any(|line| {
        let mut words = line.split_whitespace();
        words.next() == Some(&actual) && words.next() == Some(name)
    });
    if listed {
        Ok(())
    } else {
        Err("The update is damaged and was not installed.".into())
    }
}

pub fn cannot_run(e: &io::Error) -> String {
    format!(
        "The download engine could not start: {e}. Reinstalling RustYT Downloader should fix it."
    )
}

/// Turns yt-dlp's last error into something a person can act on.
pub fn explain(stderr: &str) -> String {
    let Some(raw) = stderr.lines().rev().find_map(|l| l.strip_prefix("ERROR: ")) else {
        return match stderr.lines().rev().find(|l| !l.trim().is_empty()) {
            Some(l) => format!("The download stopped: {}", l.trim()),
            None => "The download stopped without saying why. Try again.".into(),
        };
    };
    let low = raw.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| low.contains(w));
    let hint = if has(&["unsupported url", "is not a valid url"]) {
        "This link does not lead to a video RustYT can download."
    } else if has(&[
        "sign in",
        "log in",
        "login",
        "age-restricted",
        "cookies",
        "members-only",
        "private video",
    ]) {
        "The site wants you to be signed in. Choose the browser you are signed in with in Settings, then try again."
    } else if has(&[
        "getaddrinfo",
        "resolve host",
        "network is unreachable",
        "timed out",
        "connection refused",
        "nodename nor servname",
        "name or service not known",
        "connection reset",
        "remote end closed",
        "[ssl:",
    ]) {
        "The site cannot be reached. Check your connection, then try again."
    } else if has(&["no space left", "errno 28", "not enough space"]) {
        "The disk is full. Free some space, then try again."
    } else if has(&[
        "permission denied",
        "errno 13",
        "operation not permitted",
        "access is denied",
        "read-only file system",
    ]) {
        "RustYT may not write to the download folder. Choose another one in Settings."
    } else if has(&[
        "unavailable",
        "removed",
        "404",
        "not available",
        "has been terminated",
    ]) {
        "This video is not available. It may have been removed or blocked in your country."
    } else if has(&[
        "403",
        "unable to extract",
        "nsig",
        "signature",
        "please report this issue",
    ]) {
        "The site has changed. Update the download engine in Settings, then try again."
    } else {
        // "[site] id: message" with advice for programmers after a semicolon.
        let msg = raw
            .split_once(": ")
            .filter(|(p, _)| p.starts_with('['))
            .map_or(raw, |(_, m)| m);
        return msg
            .split("; please report")
            .next()
            .unwrap_or(msg)
            .trim()
            .to_owned();
    };
    hint.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_what_to_do() {
        let e = explain("WARNING: x\nERROR: [youtube] abc: Sign in to confirm you're not a bot. Use --cookies\n");
        assert!(e.contains("Settings"), "{e}");
        assert!(explain("ERROR: [generic] Unsupported URL: https://x").contains("does not lead"));
        assert!(
            explain("ERROR: unable to download video data: HTTP Error 403: Forbidden")
                .contains("Update")
        );
        assert_eq!(
            explain("ERROR: [site] 12: Premieres in 3 hours"),
            "Premieres in 3 hours"
        );
        assert!(explain(
            "ERROR: [generic] x: [SSL: UNEXPECTED_EOF_WHILE_READING] EOF; please report this issue"
        )
        .contains("cannot be reached"));
        assert!(explain("ERROR: Permission denied (os error 13)").contains("another one"));
        assert!(explain("").contains("Try again"));
    }

    #[test]
    fn only_listed_archives_are_accepted() {
        let hash = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        assert!(verify(b"hello", "a.zip", &format!("00 b.zip\n{hash}  a.zip\n")).is_ok());
        assert!(verify(b"hello", "a.zip", &format!("{hash}  b.zip\n")).is_err());
        assert!(verify(b"hellO", "a.zip", &format!("{hash}  a.zip\n")).is_err());
    }

    #[test]
    fn newest_version_wins() {
        let dir = tempfile::tempdir().unwrap();
        let (bundled, updates) = (dir.path().join("b"), dir.path().join("engine"));
        fs::create_dir_all(&bundled).unwrap();
        fs::write(bundled.join("VERSION"), "2026.12.12\n").unwrap();
        let engine = Engine::new(bundled.clone(), dir.path(), PathBuf::new());
        for v in ["2026.11.01", "2027.01.05", "2027.02.01.new"] {
            fs::create_dir_all(updates.join(v)).unwrap();
            fs::write(updates.join(v).join(EXE), "").unwrap();
        }
        assert_eq!(engine.version(), "2027.01.05");
        engine.clean_up();
        assert_eq!(fs::read_dir(&updates).unwrap().count(), 1);
        fs::write(bundled.join("VERSION"), "2027.03.01").unwrap();
        assert_eq!(engine.version(), "2027.03.01");
        engine.clean_up();
        assert_eq!(fs::read_dir(&updates).unwrap().count(), 0);
    }
}
