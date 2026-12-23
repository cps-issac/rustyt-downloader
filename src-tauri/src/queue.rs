//! The list of downloads: what is waiting, running and finished.

use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use serde::{Deserialize, Serialize};

use crate::{
    engine::{cannot_run, explain, Engine, Job, Separation},
    naming,
    preview::{Choice, Media, Sound},
    process::{self, Killer},
    progress::{Line, Snapshot, Tracker},
    settings::{save_json, Settings},
    stems::{Model, Stems},
};

/// Often enough to look smooth, without flooding the window.
const REPORT_EVERY: Duration = Duration::from_millis(120);

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Waiting,
    Starting,
    Downloading,
    Separating,
    Finishing,
    Paused,
    Failed,
    Done,
}

impl Status {
    fn is_running(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Downloading | Self::Separating | Self::Finishing
        )
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub media: Media,
    pub choice: Choice,
    pub status: Status,
    pub fraction: f64,
    pub folder: PathBuf,
    /// The song to take apart, for stems.
    #[serde(default)]
    pub source: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub size: Option<u64>,
    pub error: Option<String>,
    /// Seconds since 1970.
    pub finished_at: Option<u64>,
    #[serde(skip_deserializing)]
    pub live: Snapshot,
}

impl Item {
    fn new(id: u64, media: Media, choice: Choice, folder: PathBuf) -> Self {
        Self {
            id,
            media,
            choice,
            status: Status::Waiting,
            fraction: 0.0,
            folder,
            source: None,
            file: None,
            size: None,
            error: None,
            finished_at: None,
            live: Snapshot::default(),
        }
    }

    fn is_stems(&self) -> bool {
        matches!(self.choice, Choice::Stems { .. })
    }
}

struct Running {
    /// None once the process has ended and only its file is being moved. The
    /// entry stays until then, so that nothing starts the same work again.
    killer: Option<Killer>,
    stems: bool,
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Item { item: Box<Item> },
    Removed { id: u64 },
}

#[derive(Default)]
struct State {
    items: Vec<Item>,
    running: HashMap<u64, Running>,
    settings: Settings,
    next_id: u64,
    closing: bool,
}

struct Inner {
    state: Mutex<State>,
    engine: Engine,
    /// Holds library.json and the unfinished files.
    data: PathBuf,
    notify: Box<dyn Fn(Event) + Send + Sync>,
}

#[derive(Clone)]
pub struct Queue(Arc<Inner>);

impl Queue {
    /// Restores the list and carries on with whatever was interrupted.
    pub fn open(
        engine: Engine,
        data: PathBuf,
        settings: Settings,
        notify: impl Fn(Event) + Send + Sync + 'static,
    ) -> Self {
        let file = data.join("library.json");
        let mut items: Vec<Item> = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|_| {
                // Keep a damaged list for inspection instead of overwriting it.
                let _ = fs::rename(&file, data.join("library.damaged.json"));
                Vec::new()
            }),
            Err(_) => Vec::new(),
        };
        for item in items.iter_mut().filter(|i| i.status.is_running()) {
            item.status = Status::Waiting;
        }
        let state = State {
            next_id: items.iter().map(|i| i.id + 1).max().unwrap_or(1),
            items,
            settings,
            ..Default::default()
        };
        let queue = Self(Arc::new(Inner {
            state: Mutex::new(state),
            engine,
            data,
            notify: Box::new(notify),
        }));
        queue.drop_orphaned_parts();
        queue.pump(&mut queue.lock());
        queue
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn temp(&self, id: u64) -> PathBuf {
        self.0.data.join("unfinished").join(id.to_string())
    }

    fn drop_orphaned_parts(&self) {
        let ids: HashSet<_> = self.lock().items.iter().map(|i| i.id.to_string()).collect();
        for e in fs::read_dir(self.0.data.join("unfinished"))
            .into_iter()
            .flatten()
            .flatten()
        {
            if !ids.contains(&*e.file_name().to_string_lossy()) {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }

    fn save(&self, state: &State) {
        if let Err(e) = save_json(&self.0.data.join("library.json"), &state.items) {
            eprintln!("could not save the library: {e}");
        }
    }

    fn report(&self, item: &Item) {
        (self.0.notify)(Event::Item {
            item: Box::new(item.clone()),
        });
    }

    pub fn items(&self) -> Vec<Item> {
        self.lock().items.clone()
    }

    pub fn item(&self, id: u64) -> Option<Item> {
        self.lock().items.iter().find(|i| i.id == id).cloned()
    }

    pub fn settings(&self) -> Settings {
        self.lock().settings.clone()
    }

    pub fn set_settings(&self, settings: Settings) {
        let mut state = self.lock();
        state.settings = settings;
        self.pump(&mut state);
    }

    /// Mean progress of everything unfinished, for the Dock and taskbar.
    pub fn overall(&self) -> Option<f64> {
        let state = self.lock();
        let open: Vec<_> = state
            .items
            .iter()
            .filter(|i| i.status.is_running() || i.status == Status::Waiting)
            .map(|i| i.fraction)
            .collect();
        (!open.is_empty()).then(|| open.iter().sum::<f64>() / open.len() as f64)
    }

    /// Adds downloads, to the usual folder unless another is given. A playlist
    /// gets a folder of its own inside it.
    pub fn add(
        &self,
        media: Vec<Media>,
        choice: Choice,
        folder: Option<PathBuf>,
        playlist: Option<&str>,
    ) {
        let mut state = self.lock();
        let mut folder = folder.unwrap_or_else(|| state.settings.folder.clone());
        if let Some(title) = playlist {
            folder.push(naming::sanitize(title));
        }
        for m in media {
            let id = state.next_id;
            state.next_id += 1;
            let item = Item::new(id, m, choice.clone(), folder.clone());
            self.report(&item);
            state.items.push(item);
        }
        self.pump(&mut state);
        self.save(&state);
    }

    /// Takes a finished download apart, into a folder beside it.
    pub fn separate(
        &self,
        id: u64,
        model: Model,
        stems: Stems,
        format: Sound,
    ) -> Result<(), String> {
        let mut state = self.lock();
        let song = state.items.iter().find(|i| i.id == id);
        let song = song.filter(|i| i.status == Status::Done && !i.is_stems());
        let song = song.ok_or("It is not finished yet.")?;
        let file = song.file.clone().filter(|f| f.exists());
        let file = file.ok_or("The file has been moved or deleted.")?;
        let choice = Choice::Stems {
            model,
            stems,
            format,
            label: model.label().into(),
        };
        let (media, folder) = (song.media.clone(), song.folder.clone());
        let mut item = Item::new(state.next_id, media, choice, folder);
        item.source = Some(file);
        state.next_id += 1;
        self.report(&item);
        state.items.push(item);
        self.pump(&mut state);
        self.save(&state);
        Ok(())
    }

    pub fn is_separating(&self) -> bool {
        self.lock().running.values().any(|r| r.stems)
    }

    pub fn pause(&self, id: u64) {
        let mut state = self.lock();
        self.pause_if(&mut state, |i| i.id == id);
    }

    pub fn pause_all(&self) {
        let mut state = self.lock();
        self.pause_if(&mut state, |_| true);
    }

    fn pause_if(&self, state: &mut State, wanted: impl Fn(&Item) -> bool) {
        let State { items, running, .. } = &mut *state;
        for item in items.iter_mut().filter(|i| wanted(i)) {
            if !item.status.is_running() && item.status != Status::Waiting {
                continue;
            }
            item.status = Status::Paused;
            item.live = Snapshot::default();
            if let Some(k) = running.get(&item.id).and_then(|r| r.killer.as_ref()) {
                k.kill();
            }
            self.report(item);
        }
        self.pump(state);
        self.save(state);
    }

    /// Continues a paused download or tries a failed one again.
    pub fn resume(&self, id: u64) {
        self.resume_if(|i| i.id == id && matches!(i.status, Status::Paused | Status::Failed));
    }

    pub fn resume_all(&self) {
        self.resume_if(|i| i.status == Status::Paused);
    }

    fn resume_if(&self, wanted: impl Fn(&Item) -> bool) {
        let mut state = self.lock();
        for item in state.items.iter_mut().filter(|i| wanted(i)) {
            item.status = Status::Waiting;
            item.error = None;
            self.report(item);
        }
        self.pump(&mut state);
        self.save(&state);
    }

    /// Takes downloads off the list. Finished files stay where they are.
    pub fn remove(&self, ids: &[u64]) {
        let mut state = self.lock();
        for &id in ids {
            state.items.retain(|i| i.id != id);
            match state.running.get(&id) {
                // Its thread deletes the unfinished files once it has ended.
                Some(r) => r.killer.iter().for_each(Killer::kill),
                None => drop(fs::remove_dir_all(self.temp(id))),
            }
            (self.0.notify)(Event::Removed { id });
        }
        self.pump(&mut state);
        self.save(&state);
    }

    /// Ends every download for now; they continue at the next start.
    pub fn close(&self) {
        {
            let mut state = self.lock();
            state.closing = true;
            self.save(&state);
            let running = state.running.values();
            running.flat_map(|r| &r.killer).for_each(Killer::kill);
        }
        let deadline = Instant::now() + Duration::from_secs(3);
        while !self.lock().running.is_empty() && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Starts waiting downloads, oldest first, up to the limit.
    fn pump(&self, state: &mut State) {
        if state.closing {
            return;
        }
        let State {
            items,
            running,
            settings,
            ..
        } = &mut *state;
        for item in items.iter_mut() {
            // Still in `running`: paused and resumed before the old process
            // ended. Its thread calls pump again when it has.
            if item.status != Status::Waiting || running.contains_key(&item.id) {
                continue;
            }
            // Taking one song apart keeps the whole computer busy already.
            let stems = item.is_stems();
            let busy = running.values().filter(|r| r.stems == stems).count();
            if busy >= if stems { 1 } else { settings.parallel } {
                continue;
            }
            item.live = Snapshot::default();
            let temp = self.temp(item.id);
            let mut cmd = match &item.choice {
                Choice::Stems {
                    model,
                    stems,
                    format,
                    ..
                } => {
                    // It cannot continue half-way, except downloading models.
                    item.fraction = 0.0;
                    self.0.engine.separate_command(&Separation {
                        input: item.source.as_deref().unwrap_or(Path::new("")),
                        out: &temp,
                        title: &naming::sanitize(item.media.title.as_deref().unwrap_or_default()),
                        model: *model,
                        stems: *stems,
                        format: *format,
                        part: None,
                    })
                }
                choice => self.0.engine.download_command(
                    settings,
                    &Job {
                        url: &item.media.url,
                        choice,
                        temp: &temp,
                    },
                ),
            };
            match process::spawn(&mut cmd) {
                Ok((child, killer)) => {
                    let killer = Some(killer);
                    running.insert(item.id, Running { killer, stems });
                    item.status = Status::Starting;
                    let (queue, id) = (self.clone(), item.id);
                    thread::spawn(move || queue.follow(id, child));
                }
                Err(e) => {
                    item.status = Status::Failed;
                    item.error = Some(cannot_run(&e));
                }
            }
            self.report(item);
        }
    }

    /// Watches one yt-dlp process until it ends.
    fn follow(&self, id: u64, mut child: std::process::Child) {
        let mut stderr = child.stderr.take().expect("piped");
        let errors = thread::spawn(move || {
            let mut bytes = Vec::new();
            let _ = stderr.read_to_end(&mut bytes);
            String::from_utf8_lossy(&bytes).into_owned()
        });

        let mut tracker = Tracker::default();
        let mut result = None;
        let mut reported: Option<Instant> = None;
        for line in BufReader::new(child.stdout.take().expect("piped")).split(b'\n') {
            let Ok(line) = line else { break };
            match tracker.read(&String::from_utf8_lossy(&line)) {
                Some(Line::Start(info)) => self.change(id, |item| {
                    let text = |k: &str| info[k].as_str().map(str::to_owned);
                    let m = &mut item.media;
                    m.title = m.title.take().or_else(|| text("title"));
                    m.channel = m
                        .channel
                        .take()
                        .or_else(|| text("channel"))
                        .or_else(|| text("uploader"));
                    m.thumbnail = m.thumbnail.take().or_else(|| text("thumbnail"));
                    m.duration = m.duration.or(info["duration"].as_f64());
                }),
                Some(Line::Progress(p)) => {
                    if reported.is_some_and(|t| t.elapsed() < REPORT_EVERY) {
                        continue;
                    }
                    reported = Some(Instant::now());
                    self.change(id, |item| {
                        item.status = Status::Downloading;
                        // A resumed download starts over in the tracker.
                        item.fraction = item.fraction.max(p.fraction);
                        item.live = p;
                    });
                }
                Some(Line::Separating(p)) => self.change(id, |item| {
                    item.status = Status::Separating;
                    item.fraction = p.fraction;
                    item.live = p;
                }),
                Some(Line::Finishing) => self.change(id, |item| {
                    item.status = Status::Finishing;
                    item.fraction = 1.0;
                    item.live = Snapshot::default();
                }),
                Some(Line::Done { file, title }) => result = Some((PathBuf::from(file), title)),
                None => {}
            }
        }

        // Reap only without a killer, so nobody can signal a reused id.
        let errors = errors.join().unwrap_or_default();
        let ok = {
            let mut state = self.lock();
            if let Some(r) = state.running.get_mut(&id) {
                r.killer = None;
            }
            child.wait().is_ok_and(|s| s.success())
        };
        // Without the lock, as moving to another disk can take a while.
        let outcome = match result.filter(|_| ok) {
            Some((file, title)) => self.deliver(id, &file, title),
            None => Err(explain(&errors)),
        };

        let mut state = self.lock();
        state.running.remove(&id);
        let temp = self.temp(id);
        let closing = state.closing;
        match (state.items.iter_mut().find(|i| i.id == id), outcome) {
            (None, outcome) => {
                let _ = fs::remove_dir_all(&temp);
                if let Ok(Some(file)) = outcome {
                    let _ = fs::remove_file(&file).or_else(|_| fs::remove_dir_all(&file));
                }
            }
            (Some(item), outcome) => {
                match outcome {
                    Ok(Some(file)) => {
                        let _ = fs::remove_dir_all(&temp);
                        item.size = size_of(&file);
                        item.file = Some(file);
                        item.status = Status::Done;
                        item.fraction = 1.0;
                        item.finished_at = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .ok()
                            .map(|d| d.as_secs());
                    }
                    Err(e) if item.status.is_running() && !closing => {
                        item.status = Status::Failed;
                        item.error = Some(e);
                    }
                    _ => {}
                }
                item.live = Snapshot::default();
                let item = item.clone();
                self.report(&item);
            }
        }
        self.pump(&mut state);
        self.save(&state);
    }

    /// Moves a finished file to where the person wants it. None if they took it
    /// off the list in the meantime.
    fn deliver(
        &self,
        id: u64,
        file: &Path,
        title: Option<String>,
    ) -> Result<Option<PathBuf>, String> {
        let (folder, title) = {
            let mut state = self.lock();
            let Some(item) = state.items.iter_mut().find(|i| i.id == id) else {
                return Ok(None);
            };
            item.media.title = item.media.title.take().or(title);
            let mut title = naming::sanitize(item.media.title.as_deref().unwrap_or_default());
            if let Choice::Stems { label, .. } = &item.choice {
                title = format!("{title} ({label})");
            }
            (item.folder.clone(), title)
        };
        let moved = if file.is_dir() {
            naming::move_folder_into(file, &folder, &title)
        } else {
            naming::move_into(file, &folder, &title)
        };
        moved.map(Some).map_err(|e| explain(&format!("ERROR: {e}")))
    }

    /// Updates a running download, unless it was paused or removed meanwhile.
    fn change(&self, id: u64, f: impl FnOnce(&mut Item)) {
        let mut state = self.lock();
        if let Some(item) = state.items.iter_mut().find(|i| i.id == id) {
            if item.status.is_running() {
                f(item);
                self.report(item);
            }
        }
    }
}

/// Of a file, or of the files in a folder.
fn size_of(path: &Path) -> Option<u64> {
    let size = |p: &Path| fs::metadata(p).ok().map(|m| m.len());
    if !path.is_dir() {
        return size(path);
    }
    let files = fs::read_dir(path).ok()?.flatten();
    Some(files.filter_map(|f| size(&f.path())).sum())
}
