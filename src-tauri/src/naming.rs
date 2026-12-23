//! File names for downloads: readable, valid on every system, never clashing.

use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
};

const MAX_BYTES: usize = 150;

/// Turns a title into a name that Windows, macOS and Linux all accept.
pub fn sanitize(title: &str) -> String {
    let mut name = String::new();
    for c in title.chars() {
        // Look-alikes keep titles readable where the real character is illegal.
        let c = match c {
            '/' | '\\' => '⧸',
            ':' => '：',
            '?' => '？',
            '"' => '\'',
            '<' => '‹',
            '>' => '›',
            '|' => '｜',
            '*' => '＊',
            c if c.is_control() => ' ',
            c => c,
        };
        if name.len() + c.len_utf8() > MAX_BYTES {
            break;
        }
        name.push(c);
    }
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    // Leading dots hide files; Windows drops trailing dots and spaces.
    let name = name.trim_matches(|c| c == '.' || c == ' ').to_owned();

    let stem = name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    match name.as_str() {
        "" => "Untitled".into(),
        _ if device => format!("_{name}"),
        _ => name,
    }
}

/// Moves everything in `from` into a new folder `name` inside `folder`.
pub fn move_folder_into(from: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let mut n = 1;
    let target = loop {
        let candidate = folder.join(match n {
            1 => name.to_owned(),
            _ => format!("{name} ({n})"),
        });
        match fs::create_dir(&candidate) {
            Ok(()) => break candidate,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    let moved = fs::read_dir(from)?.try_for_each(|file| {
        let file = file?.path();
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        move_into(&file, &target, &stem).map(drop)
    });
    if let Err(e) = moved {
        let _ = fs::remove_dir_all(&target);
        return Err(e);
    }
    Ok(target)
}

/// Moves a finished file into `folder` as `name`, or `name (2)` and so on when
/// that is taken. Nothing that is already there is ever replaced.
pub fn move_into(file: &Path, folder: &Path, name: &str) -> io::Result<PathBuf> {
    fs::create_dir_all(folder)?;
    let ext = file.extension().map(|e| e.to_string_lossy());
    let ext = ext.map_or(String::new(), |e| format!(".{e}"));
    let mut n = 1;
    let target = loop {
        let candidate = folder.join(match n {
            1 => format!("{name}{ext}"),
            _ => format!("{name} ({n}){ext}"),
        });
        // Creating it claims the name, also against a download ending now.
        match File::create_new(&candidate) {
            Ok(_) => break candidate,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            Err(e) => return Err(e),
        }
    };
    let moved = fs::rename(file, &target).or_else(|_| {
        // Another disk: copy beside the target first, so that a half copied
        // file never carries the real name.
        let part = folder.join(format!(".{name} ({n}){ext}.part"));
        let copied = fs::copy(file, &part).and_then(|_| fs::rename(&part, &target));
        if copied.is_err() {
            let _ = fs::remove_file(&part);
        }
        copied
    });
    if let Err(e) = moved {
        let _ = fs::remove_file(&target);
        return Err(e);
    }
    let _ = fs::remove_file(file);
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_valid_everywhere() {
        assert_eq!(sanitize("AC/DC: Live? \"1991\""), "AC⧸DC： Live？ '1991'");
        assert_eq!(sanitize("  ..hidden.. "), "hidden");
        assert_eq!(sanitize("con"), "_con");
        assert_eq!(sanitize("COM1.mp4"), "_COM1.mp4");
        assert_eq!(sanitize("comet"), "comet");
        assert_eq!(sanitize("\n\t"), "Untitled");
        assert_eq!(sanitize("香港 🎬"), "香港 🎬");
    }

    #[test]
    fn long_names_are_cut_between_characters() {
        let name = sanitize(&"長".repeat(200));
        assert_eq!(name.len(), 150);
        assert_eq!(name.chars().count(), 50);
    }

    #[test]
    fn nothing_is_ever_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("new/Music");
        let save = |text: &str, ext: &str| {
            let file = dir.path().join(format!("file.{ext}"));
            fs::write(&file, text).unwrap();
            let target = move_into(&file, &folder, "Song v1.5").unwrap();
            assert!(!file.exists());
            assert_eq!(fs::read_to_string(&target).unwrap(), text);
            target.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!(save("a", "mp3"), "Song v1.5.mp3");
        assert_eq!(save("b", "mp3"), "Song v1.5 (2).mp3");
        // Another format of the same song needs no number.
        assert_eq!(save("c", "wav"), "Song v1.5.wav");
        assert_eq!(
            fs::read_to_string(folder.join("Song v1.5.mp3")).unwrap(),
            "a"
        );
        // A failed move leaves no empty file behind.
        assert!(move_into(&dir.path().join("gone.wav"), &folder, "Gone").is_err());
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 3);
    }
}
