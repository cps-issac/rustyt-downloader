use std::{fs, io, path::Path, path::PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub folder: PathBuf,
    /// How many downloads run at once.
    pub parallel: usize,
    /// Prefer H.264 and AAC, which every player opens, over smaller codecs.
    pub compatible: bool,
    /// Browser whose sign-in is used for age-restricted and private videos.
    pub browser: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            folder: PathBuf::new(),
            parallel: 3,
            compatible: true,
            browser: None,
        }
    }
}

/// Browsers whose cookies can be read. Chromium on Windows encrypts them in a
/// way only the browser itself can undo.
pub const BROWSERS: &[&str] = if cfg!(windows) {
    &["firefox"]
} else if cfg!(target_os = "macos") {
    &["chrome", "firefox", "safari", "edge", "brave"]
} else {
    &["chrome", "firefox", "edge", "brave"]
};

impl Settings {
    /// Missing or damaged settings fall back to the defaults.
    pub fn load(file: &Path, default_folder: PathBuf) -> Self {
        let mut s: Self = fs::read(file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        if s.folder.as_os_str().is_empty() {
            s.folder = default_folder;
        }
        s.checked()
    }

    /// Brings values from outside into range.
    pub fn checked(mut self) -> Self {
        self.parallel = self.parallel.clamp(1, 6);
        self.browser = self.browser.filter(|b| BROWSERS.contains(&b.as_str()));
        self
    }
}

/// Writes through a temporary file so a crash cannot leave half a file.
pub fn save_json<T: Serialize>(file: &Path, value: &T) -> io::Result<()> {
    if let Some(dir) = file.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(tmp, file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bad_values_are_repaired() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("s.json");
        assert_eq!(Settings::load(&file, "/d".into()).folder, Path::new("/d"));
        fs::write(&file, r#"{"parallel": 99, "browser": "--exec=rm"}"#).unwrap();
        let s = Settings::load(&file, "/d".into());
        assert_eq!((s.parallel, s.browser), (6, None));
        fs::write(&file, "{oops").unwrap();
        assert_eq!(Settings::load(&file, "/d".into()).parallel, 3);
    }
}
