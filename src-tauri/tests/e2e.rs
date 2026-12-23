//! Real downloads through the real engine, from a small web server in this
//! process. Set RUSTYT_ENGINE to an engine folder made by scripts/prepare.py.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use rustyt::{
    engine::Engine,
    preview::{Choice, Media, Preview, Sound},
    queue::{Event, Item, Queue, Status},
    settings::Settings,
    stems::{Model, Stems},
};

struct World {
    dir: tempfile::TempDir,
    engine: Engine,
    engine_dir: PathBuf,
    clip: Arc<Vec<u8>>,
    port: u16,
    /// Start offsets that were asked for on /slow.mp4.
    offsets: Arc<Mutex<Vec<usize>>>,
}

fn world() -> Option<World> {
    let Ok(engine_dir) = std::env::var("RUSTYT_ENGINE") else {
        eprintln!("skipped: RUSTYT_ENGINE is not set");
        return None;
    };
    let engine_dir = dunce::canonicalize(engine_dir).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let clip_file = dir.path().join("source.mp4");
    let ok = Command::new(engine_dir.join("bin/ffmpeg"))
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "nullsrc=d=8:s=640x360,geq=random(1)*255:128:128",
            "-f",
            "lavfi",
            "-i",
            "sine=d=8",
        ])
        .args(["-c:v", "mpeg4", "-b:v", "12M", "-c:a", "aac"])
        .arg(&clip_file)
        .status()
        .unwrap()
        .success();
    assert!(ok);
    let clip = Arc::new(fs::read(clip_file).unwrap());
    let offsets = Arc::new(Mutex::new(Vec::new()));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (c, o) = (clip.clone(), offsets.clone());
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let (c, o) = (c.clone(), o.clone());
            thread::spawn(move || serve(stream, &c, &o));
        }
    });
    let engine = Engine::new(
        engine_dir.clone(),
        dir.path(),
        env!("CARGO_BIN_EXE_rustyt-downloader").into(),
    );
    Some(World {
        engine,
        engine_dir,
        clip,
        port,
        offsets,
        dir,
    })
}

fn serve(mut stream: TcpStream, clip: &[u8], offsets: &Mutex<Vec<usize>>) -> Option<()> {
    let mut lines = BufReader::new(stream.try_clone().ok()?).lines();
    let request = lines.next()?.ok()?;
    let mut start = 0;
    for line in lines.map_while(Result::ok).take_while(|l| !l.is_empty()) {
        if let Some(r) = line.to_lowercase().strip_prefix("range: bytes=") {
            start = r.split('-').next()?.parse().ok()?;
        }
    }
    if request.contains("/missing") {
        return write!(
            stream,
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n"
        )
        .ok();
    }
    let slow = request.contains("/slow");
    if slow && request.starts_with("GET") {
        offsets.lock().unwrap().push(start);
    }
    let body = &clip[start.min(clip.len())..];
    write!(
        stream,
        "HTTP/1.1 206 Partial Content\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
        body.len(), clip.len() - 1, clip.len()
    )
    .ok()?;
    if request.starts_with("HEAD") {
        return None;
    }
    for chunk in body.chunks(clip.len() / 60 + 1) {
        stream.write_all(chunk).ok()?;
        if slow {
            thread::sleep(Duration::from_millis(100));
        }
    }
    Some(())
}

impl World {
    fn media(&self, path: &str, title: Option<&str>) -> Media {
        Media {
            url: format!("http://127.0.0.1:{}/{path}", self.port),
            title: title.map(str::to_owned),
            ..Default::default()
        }
    }

    fn settings(&self) -> Settings {
        Settings {
            folder: self.dir.path().join("Vidéos 影片 100%"),
            ..Default::default()
        }
    }

    fn open(&self) -> (Queue, Arc<Mutex<Vec<Item>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        let l = log.clone();
        let data = self.dir.path().join("data");
        let queue = Queue::open(self.engine.clone(), data, self.settings(), move |e| {
            if let Event::Item { item } = e {
                l.lock().unwrap().push(*item);
            }
        });
        (queue, log)
    }

    fn unfinished(&self) -> usize {
        fs::read_dir(self.dir.path().join("data/unfinished")).map_or(0, |d| d.count())
    }

    fn leftovers(&self) -> Vec<PathBuf> {
        let mut found = vec![self.dir.path().join("data/unfinished")];
        let mut at = 0;
        while at < found.len() {
            let inside = fs::read_dir(&found[at]).into_iter().flatten().flatten();
            found.extend(inside.map(|e| e.path()).collect::<Vec<_>>());
            at += 1;
        }
        found
    }

    fn streams(&self, file: &Path) -> String {
        let out = Command::new(self.engine_dir.join("bin/ffprobe"))
            .args([
                "-v",
                "error",
                "-show_entries",
                "stream=codec_name",
                "-of",
                "csv=p=0",
            ])
            .arg(file)
            .output()
            .unwrap();
        String::from_utf8(out.stdout)
            .unwrap()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

fn wait(queue: &Queue, id: u64, what: &str, check: impl Fn(&Item) -> bool) -> Item {
    let end = Instant::now() + Duration::from_secs(50);
    loop {
        let item = queue.item(id).expect("item is on the list");
        if check(&item) {
            return item;
        }
        assert!(item.status != Status::Failed, "{what}: {:?}", item.error);
        assert!(
            Instant::now() < end,
            "timed out waiting for {what}: {item:?}"
        );
        thread::sleep(Duration::from_millis(50));
    }
}

fn best() -> Choice {
    Choice::Video {
        res: None,
        label: "Best".into(),
    }
}

fn sound(format: Sound) -> Choice {
    Choice::Audio {
        format,
        label: String::new(),
    }
}

#[test]
fn saves_every_sound_format() {
    let Some(w) = world() else { return };
    let (queue, _) = w.open();
    let folder = w.dir.path().join("Music");
    let wanted = [
        (Sound::Original, "m4a", "aac"),
        (Sound::Opus, "opus", "opus"),
        (Sound::Wav, "wav", "pcm_s16le"),
        (Sound::Flac, "flac", "flac"),
        (Sound::M4a, "m4a", "aac"),
        (Sound::Mp3320, "mp3", "mp3"),
        (Sound::Mp3128, "mp3", "mp3"),
    ];
    for (n, (format, ..)) in wanted.iter().enumerate() {
        let media = w.media(&format!("clip.mp4?{n}"), Some("Tone"));
        queue.add(vec![media], sound(*format), Some(folder.clone()), None);
    }
    for (n, (_, ext, codec)) in wanted.iter().enumerate() {
        let done = wait(&queue, n as u64 + 1, ext, |i| i.status == Status::Done);
        let file = done.file.unwrap();
        assert_eq!(file.parent().unwrap(), folder);
        assert_eq!(file.extension().unwrap().to_str().unwrap(), *ext);
        assert_eq!(&w.streams(&file), codec);
    }
    // Numbers only where two files would have the same name.
    let mut names: Vec<_> = std::fs::read_dir(&folder)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "Tone (2).m4a",
            "Tone (2).mp3",
            "Tone.flac",
            "Tone.m4a",
            "Tone.mp3",
            "Tone.opus",
            "Tone.wav"
        ]
    );
    let size = |n: u64| queue.item(n).unwrap().size.unwrap();
    // 8 s of stereo or mono at 16 bits; and a lower rate must be smaller.
    assert!(
        size(3) > 700_000 && size(6) > size(7) * 2,
        "{} {} {}",
        size(3),
        size(6),
        size(7)
    );
}

#[test]
fn downloads_video_and_mp3_without_name_clashes() {
    let Some(w) = world() else { return };
    let (queue, log) = w.open();
    queue.add(
        vec![
            w.media("clip.mp4", Some("A: 50% 影片")),
            w.media("clip.mp4?2", Some("A: 50% 影片")),
        ],
        best(),
        None,
        None,
    );
    queue.add(
        vec![w.media("clip.mp4?3", Some("Song"))],
        sound(Sound::Mp3320),
        None,
        Some("My/List"),
    );
    let done = |i: &Item| i.status == Status::Done;
    let folder = w.settings().folder;

    // Whichever ends first gets the plain name.
    let mut files = [1, 2].map(|id| wait(&queue, id, "video", done).file.unwrap());
    files.sort();
    assert_eq!(
        files,
        ["A： 50% 影片 (2).mp4", "A： 50% 影片.mp4"].map(|n| folder.join(n))
    );
    assert_eq!(w.streams(&folder.join("A： 50% 影片.mp4")), "mpeg4 aac");
    let song = wait(&queue, 3, "mp3", done).file.unwrap();
    assert_eq!(song, folder.join("My⧸List").join("Song.mp3"));
    assert_eq!(w.streams(&song), "mp3");
    assert_eq!(w.unfinished(), 0);

    let steps: Vec<f64> = log
        .lock()
        .unwrap()
        .iter()
        .filter(|i| i.id == 1)
        .map(|i| i.fraction)
        .collect();
    assert!(steps.is_sorted() && steps.last() == Some(&1.0), "{steps:?}");
}

#[test]
fn pause_resume_and_restart_continue_where_they_were() {
    let Some(w) = world() else { return };
    let (queue, _) = w.open();
    queue.add(vec![w.media("slow.mp4", Some("Slow"))], best(), None, None);
    wait(&queue, 1, "some progress", |i| i.fraction > 0.2);
    queue.pause(1);
    // At once: the old process may still be ending.
    queue.resume(1);
    wait(&queue, 1, "more progress", |i| {
        i.status == Status::Downloading && i.fraction > 0.5
    });
    queue.close();
    assert!(!w.settings().folder.join("Slow.mp4").exists());
    drop(queue);

    let (queue, _) = w.open();
    assert!(queue.item(1).unwrap().fraction > 0.5);
    let file = wait(&queue, 1, "the end", |i| i.status == Status::Done)
        .file
        .unwrap();
    assert_eq!(w.streams(&file), "mpeg4 aac");
    let offsets = w.offsets.lock().unwrap();
    assert!(
        offsets.iter().any(|o| *o > w.clip.len() / 2),
        "started over: {offsets:?}"
    );
}

#[test]
fn quick_pausing_and_continuing_never_fails() {
    let Some(w) = world() else { return };
    let (queue, log) = w.open();
    queue.add(vec![w.media("slow.mp4", Some("Hasty"))], best(), None, None);
    for n in 0..60 {
        queue.pause(1);
        // From none to a few milliseconds, to meet the old process ending.
        thread::sleep(Duration::from_micros(n * 150));
        queue.resume(1);
        thread::sleep(Duration::from_millis(15));
    }
    let failed = |i: &Item| i.status == Status::Failed;
    assert!(!log.lock().unwrap().iter().any(failed));
    wait(&queue, 1, "progress", |i| i.fraction > 0.1);
}

#[test]
fn removing_stops_and_leaves_nothing() {
    let Some(w) = world() else { return };
    let (queue, _) = w.open();
    queue.add(
        vec![
            w.media("slow.mp4", Some("Gone")),
            w.media("missing.mp4", Some("No")),
        ],
        best(),
        None,
        None,
    );
    wait(&queue, 1, "progress", |i| i.fraction > 0.1);
    queue.remove(&[1]);
    assert!(queue.item(1).is_none());
    let end = Instant::now() + Duration::from_secs(40);
    let failed = loop {
        let item = queue.item(2).unwrap();
        if item.status == Status::Failed {
            break item;
        }
        assert!(Instant::now() < end, "{item:?}");
        thread::sleep(Duration::from_millis(50));
    };
    assert!(failed.error.unwrap().contains("not available"));
    queue.remove(&[2]);
    let end = Instant::now() + Duration::from_secs(2);
    while w.unfinished() > 0 {
        assert!(Instant::now() < end, "{:?}", w.leftovers());
        thread::sleep(Duration::from_millis(20));
    }
    assert!(!w.settings().folder.join("Gone.mp4").exists());
}

#[test]
fn previews_a_link_and_can_be_stopped() {
    let Some(w) = world() else { return };
    let p = w
        .engine
        .preview(&w.settings(), &w.media("clip.mp4", None).url, false, |_| {})
        .unwrap();
    let Preview::Video { options, media, .. } = p else {
        panic!("{p:?}")
    };
    assert_eq!((options.len(), media.title.as_deref()), (1, Some("clip")));
    let e = w
        .engine
        .preview(&w.settings(), "not a link", false, |_| {})
        .unwrap_err();
    assert!(e.contains("does not lead"), "{e}");
    assert!(w
        .engine
        .preview(&w.settings(), &w.media("clip.mp4", None).url, false, |k| k
            .kill())
        .is_err());
}

/// Set RUSTYT_MODELS to a folder that keeps the downloaded model.
#[test]
fn takes_a_song_apart() {
    let Some(w) = world() else { return };
    let Some(kept) = std::env::var_os("RUSTYT_MODELS").map(PathBuf::from) else {
        eprintln!("skipped: RUSTYT_MODELS is not set");
        return;
    };
    let name = "htdemucs.onnx";
    let model = w.engine.models().join(name);
    fs::create_dir_all(w.engine.models()).unwrap();
    fs::create_dir_all(&kept).unwrap();
    let _ = fs::copy(kept.join(name), &model);

    let (queue, log) = w.open();
    let wav = Choice::Audio {
        format: Sound::Wav,
        label: "WAV".into(),
    };
    queue.add(
        vec![w.media("clip.mp4", Some("Song: 1/2"))],
        wav,
        None,
        None,
    );
    let song = wait(&queue, 1, "the song", |i| i.status == Status::Done);
    queue
        .separate(1, Model::Htdemucs, Stems::Four, Sound::Wav)
        .unwrap();
    queue
        .separate(1, Model::Htdemucs, Stems::Two, Sound::Flac)
        .unwrap();
    // One at a time, as each keeps the whole computer busy.
    assert_eq!(queue.item(3).unwrap().status, Status::Waiting);
    assert!(queue.is_separating());

    let end = Instant::now() + Duration::from_secs(900);
    let folders = [2, 3].map(|id| loop {
        let item = queue.item(id).unwrap();
        match item.status {
            Status::Done => break item.file.unwrap(),
            Status::Failed => panic!("{:?}", item.error),
            _ => assert!(Instant::now() < end, "{item:?}"),
        }
        thread::sleep(Duration::from_millis(50));
    });
    let _ = fs::copy(&model, kept.join(name));
    assert!(log
        .lock()
        .unwrap()
        .iter()
        .any(|i| i.status == Status::Separating && i.fraction > 0.0));

    let names = |folder: &Path| {
        let files = fs::read_dir(folder).unwrap().flatten();
        let mut names: Vec<_> = files
            .map(|f| f.file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let title = "Song： 1⧸2";
    assert_eq!(
        folders[0].file_name().unwrap(),
        &*format!("{title} (HTDemucs)")
    );
    assert_eq!(
        names(&folders[0]),
        ["Bass", "Drums", "Other", "Vocals"].map(|s| format!("{title} ({s}).wav"))
    );
    assert_eq!(
        names(&folders[1]),
        ["Instrumental", "Vocals"].map(|s| format!("{title} ({s}).flac"))
    );

    // Vocals and instrumental together are the song again.
    let samples = |file: &Path| {
        let out = Command::new(w.engine_dir.join("bin/ffmpeg"))
            .args(["-v", "error", "-i"])
            .arg(file)
            .args(["-f", "s16le", "-ac", "2", "-ar", "44100", "-"])
            .output()
            .unwrap();
        let pairs = out.stdout.as_chunks::<2>().0.iter();
        pairs
            .map(|b| i16::from_le_bytes(*b) as i32)
            .collect::<Vec<_>>()
    };
    let whole = samples(&song.file.unwrap());
    let part = |s: &str| samples(&folders[1].join(format!("{title} ({s}).flac")));
    let (vocals, rest) = (part("Vocals"), part("Instrumental"));
    assert_eq!((vocals.len(), rest.len()), (whole.len(), whole.len()));
    let furthest = (0..whole.len())
        .map(|i| (vocals[i] + rest[i] - whole[i]).abs())
        .max();
    assert!(furthest.unwrap() <= 2, "{furthest:?}");
    // The unfinished folders are gone.
    assert_eq!(
        fs::read_dir(w.dir.path().join("data/unfinished"))
            .unwrap()
            .count(),
        0
    );
}
