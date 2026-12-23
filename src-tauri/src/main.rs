#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Mutex, OnceLock,
    },
};

use rustyt::{
    engine::{cannot_run, explain, Engine, Separation},
    preview::{
        audio_options, standard_options, AudioOption, Choice, Media, Preview, Sound, VideoOption,
    },
    process::{self, Killer},
    progress::{Line, Snapshot, Tracker},
    queue::{Event, Item, Queue},
    separator,
    settings::{save_json, Settings, BROWSERS},
    stems::{self, Hardware, Model, ModelOption, Stems, WORKER},
};
use serde::Serialize;
use tauri::{
    window::{ProgressBarState, ProgressBarStatus},
    AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow,
};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

struct App {
    news: mpsc::Sender<News>,
    queue: Queue,
    engine: Engine,
    settings_file: PathBuf,
    /// The lookup in progress. Only the newest link matters.
    lookup: Mutex<Option<Killer>>,
    lookup_id: AtomicU64,
    hardware: OnceLock<Hardware>,
    /// A number that tells one comparison from the next, and its process.
    comparing: Mutex<(u64, Option<Killer>)>,
    /// Short samples to compare models with.
    samples: PathBuf,
}

#[derive(Serialize)]
struct Start {
    items: Vec<Item>,
    settings: Settings,
    browsers: &'static [&'static str],
    engine: String,
    options: Vec<VideoOption>,
    audio: Vec<AudioOption>,
    version: &'static str,
    platform: &'static str,
}

#[tauri::command]
fn start(app: State<App>) -> Start {
    // Batches sent before the page was listening are never answered.
    let _ = app.news.send(News::Seen);
    Start {
        items: app.queue.items(),
        settings: app.queue.settings(),
        browsers: BROWSERS,
        engine: app.engine.version(),
        options: standard_options(),
        audio: audio_options(None, None, None, None),
        version: env!("CARGO_PKG_VERSION"),
        platform: std::env::consts::OS,
    }
}

/// Resolves to nothing if a newer lookup, or `stop_lookup`, replaced this one.
#[tauri::command(async)]
fn look_up(app: State<App>, link: &str, whole_playlist: bool) -> Result<Option<Preview>, String> {
    stop_lookup(app.clone());
    let id = app.lookup_id.load(Ordering::SeqCst);
    let is_current = || app.lookup_id.load(Ordering::SeqCst) == id;
    let result = app
        .engine
        .preview(&app.queue.settings(), link.trim(), whole_playlist, |k| {
            let mut slot = app.lookup.lock().unwrap();
            if is_current() {
                *slot = Some(k);
            } else {
                k.kill();
            }
        });
    let mut slot = app.lookup.lock().unwrap();
    if !is_current() {
        return Ok(None);
    }
    *slot = None;
    result.map(Some)
}

#[tauri::command]
fn stop_lookup(app: State<App>) {
    let mut slot = app.lookup.lock().unwrap();
    app.lookup_id.fetch_add(1, Ordering::SeqCst);
    if let Some(k) = slot.take() {
        k.kill();
    }
}

#[tauri::command(async)]
fn download(
    app: State<App>,
    media: Vec<Media>,
    choice: Choice,
    folder: Option<PathBuf>,
    playlist: Option<String>,
) {
    app.queue.add(media, choice, folder, playlist.as_deref());
}

#[tauri::command(async)]
fn pause(app: State<App>, id: Option<u64>) {
    match id {
        Some(id) => app.queue.pause(id),
        None => app.queue.pause_all(),
    }
}

#[tauri::command(async)]
fn resume(app: State<App>, id: Option<u64>) {
    match id {
        Some(id) => app.queue.resume(id),
        None => app.queue.resume_all(),
    }
}

/// Takes items off the list; with `trash`, their files go to the bin too.
#[tauri::command(async)]
fn remove(app: State<App>, ids: Vec<u64>, trash: bool) -> Result<(), String> {
    if trash {
        for file in ids
            .iter()
            .filter_map(|&id| app.queue.item(id)?.file)
            .filter(|f| f.exists())
        {
            bin(&file).map_err(|e| format!("Could not delete {}: {e}", file.display()))?;
        }
    }
    app.queue.remove(&ids);
    Ok(())
}

fn bin(file: &PathBuf) -> Result<(), trash::Error> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        // The default drives Finder, which asks for a permission first.
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(file)
}

/// Plays a finished file, or shows it in its folder.
#[tauri::command(async)]
fn open(handle: AppHandle, app: State<App>, id: u64, reveal: bool) -> Result<(), String> {
    let file = app
        .queue
        .item(id)
        .and_then(|i| i.file)
        .ok_or("It is not finished yet.")?;
    if !file.exists() {
        return Err("The file has been moved or deleted.".into());
    }
    let opener = handle.opener();
    if reveal {
        opener.reveal_item_in_dir(&file)
    } else {
        opener.open_path(file.to_string_lossy(), None::<&str>)
    }
    .map_err(|e| e.to_string())
}

/// Opens a folder that holds downloads, or the usual one.
#[tauri::command(async)]
fn open_folder(handle: AppHandle, app: State<App>, folder: Option<PathBuf>) -> Result<(), String> {
    let usual = app.queue.settings().folder;
    let folder = folder.unwrap_or_else(|| usual.clone());
    if folder == usual {
        std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    } else if !app.queue.items().iter().any(|i| i.folder == folder) {
        return Err("That folder holds no downloads.".into());
    }
    if !folder.is_dir() {
        return Err(format!("{} has been moved or deleted.", folder.display()));
    }
    let opener = handle.opener();
    opener
        .open_path(folder.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// Nothing when the person closes the dialog without choosing.
#[tauri::command(async)]
fn choose_folder(handle: AppHandle, window: WebviewWindow) -> Option<PathBuf> {
    handle
        .dialog()
        .file()
        .set_parent(&window)
        .blocking_pick_folder()?
        .into_path()
        .ok()
}

#[tauri::command(async)]
fn save_settings(app: State<App>, settings: Settings) -> Result<Settings, String> {
    let settings = settings.checked();
    save_json(&app.settings_file, &settings)
        .map_err(|e| format!("Could not save the settings: {e}"))?;
    app.queue.set_settings(settings.clone());
    Ok(settings)
}

#[derive(Serialize)]
struct Separator {
    hardware: Hardware,
    models: Vec<ModelOption>,
    /// Bytes the downloaded models take up.
    space: u64,
}

#[tauri::command(async)]
fn separator(app: State<App>) -> Separator {
    let hardware = app.hardware.get_or_init(|| app.engine.hardware()).clone();
    Separator {
        models: stems::options(app.engine.models(), &hardware),
        space: stems::space_used(app.engine.models()),
        hardware,
    }
}

#[tauri::command(async)]
fn separate(
    app: State<App>,
    id: u64,
    model: Model,
    stems: Stems,
    format: Sound,
) -> Result<(), String> {
    stop_comparing(app.clone());
    app.queue.separate(id, model, stems, format)
}

#[tauri::command(async)]
fn delete_models(app: State<App>) -> Result<(), String> {
    if app.queue.is_separating() || app.comparing.lock().unwrap().1.is_some() {
        return Err("The models are in use.".into());
    }
    stems::delete_all(app.engine.models()).map_err(|e| format!("Could not delete them: {e}"))
}

#[derive(Clone, Serialize)]
struct Comparing {
    model: Model,
    /// Still downloading the model.
    downloading: bool,
    live: Snapshot,
}

/// Takes a short part of a finished download apart, to listen to.
#[tauri::command(async)]
fn compare(
    handle: AppHandle,
    app: State<App>,
    id: u64,
    model: Model,
    from: f64,
    seconds: f64,
) -> Result<(), String> {
    if app.queue.is_separating() {
        return Err("Another song is being taken apart. Compare when it is done.".into());
    }
    let file = app.queue.item(id).and_then(|i| i.file);
    let file = file.ok_or("It is not finished yet.")?;
    let mut cmd = app.engine.separate_command(&Separation {
        input: &file,
        out: &app.samples.join(model.label()),
        title: SAMPLE,
        model,
        stems: Stems::Two,
        format: Sound::Wav,
        part: Some((from, seconds)),
    });
    let (mut child, killer) = process::spawn(&mut cmd).map_err(|e| cannot_run(&e))?;
    let number = {
        let mut slot = app.comparing.lock().unwrap();
        if let Some(old) = slot.1.replace(killer) {
            old.kill();
        }
        slot.0 += 1;
        slot.0
    };
    let mut stderr = child.stderr.take().expect("piped");
    let errors = std::thread::spawn(move || {
        let mut bytes = Vec::new();
        let _ = stderr.read_to_end(&mut bytes);
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let mut tracker = Tracker::default();
    let mut done = false;
    for line in BufReader::new(child.stdout.take().expect("piped"))
        .lines()
        .map_while(Result::ok)
    {
        let (downloading, live) = match tracker.read(&line) {
            Some(Line::Progress(p)) => (true, p),
            Some(Line::Separating(p)) => (false, p),
            Some(Line::Done { .. }) => {
                done = true;
                continue;
            }
            _ => continue,
        };
        let _ = handle.emit(
            "comparing",
            Comparing {
                model,
                downloading,
                live,
            },
        );
    }
    let errors = errors.join().unwrap_or_default();
    // Taken out before reaping, so nobody can signal a reused id.
    {
        let mut slot = app.comparing.lock().unwrap();
        if slot.0 == number {
            slot.1 = None;
        }
        let _ = child.wait();
    }
    if done {
        Ok(())
    } else {
        Err(explain(&errors))
    }
}

const SAMPLE: &str = "sample";

#[tauri::command]
fn stop_comparing(app: State<App>) {
    if let Some(k) = app.comparing.lock().unwrap().1.take() {
        k.kill();
    }
}

/// The sound of one stem made by `compare`, as a WAV file.
#[tauri::command(async)]
fn sample(app: State<App>, model: Model, vocals: bool) -> Result<tauri::ipc::Response, String> {
    let stem = if vocals { "Vocals" } else { "Instrumental" };
    let folder: &Path = &app.samples.join(model.label());
    std::fs::read(folder.join(format!("{SAMPLE} ({stem}).wav")))
        .map(tauri::ipc::Response::new)
        .map_err(|e| e.to_string())
}

/// The new version, or nothing if the newest is already installed.
#[tauri::command(async)]
fn update_engine(app: State<App>) -> Result<Option<String>, String> {
    app.engine.update()
}

fn show_window(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    let _ = app.show();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn show_progress(app: &AppHandle) {
    let (Some(state), Some(window)) = (app.try_state::<App>(), app.get_webview_window("main"))
    else {
        return;
    };
    let overall = state.queue.overall();
    let _ = window.set_progress_bar(ProgressBarState {
        status: Some(if overall.is_some() {
            ProgressBarStatus::Normal
        } else {
            ProgressBarStatus::None
        }),
        progress: overall.map(|f| (f * 100.0) as u64),
    });
}

enum News {
    Queue(Event),
    /// The page has dealt with everything it was sent.
    Seen,
}

/// Passes changes on to the page. Systems suspend a page nobody can see, so the
/// next batch waits until it has seen the last, keeping only the newest state.
fn deliver_news(app: &AppHandle, inbox: mpsc::Receiver<News>) {
    let mut latest = BTreeMap::new();
    let mut waiting = false;
    for news in inbox {
        match news {
            News::Seen => waiting = false,
            News::Queue(event) => {
                let id = match &event {
                    Event::Item { item } => item.id,
                    Event::Removed { id } => *id,
                };
                latest.insert(id, event);
                show_progress(app);
            }
        }
        if !waiting && !latest.is_empty() {
            let batch: Vec<_> = std::mem::take(&mut latest).into_values().collect();
            waiting = app.emit("queue", batch).is_ok();
        }
    }
}

#[tauri::command]
fn seen(app: State<App>) {
    let _ = app.news.send(News::Seen);
}

fn main() {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some(WORKER) {
        std::process::exit(separator::main(&args.next().unwrap_or_default()));
    }
    let app = tauri::Builder::default()
        // First, so a second launch ends before it touches the library.
        .plugin(tauri_plugin_single_instance::init(|app, _, _| {
            show_window(app)
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(tauri::generate_handler![
            start,
            seen,
            look_up,
            stop_lookup,
            download,
            pause,
            resume,
            remove,
            open,
            open_folder,
            choose_folder,
            save_settings,
            separator,
            separate,
            delete_models,
            compare,
            stop_comparing,
            sample,
            update_engine
        ])
        .setup(|app| {
            // Windows returns \\?\ paths, which other programs trip over.
            let simple = |p: PathBuf| dunce::simplified(&p).to_path_buf();
            let data = simple(app.path().app_data_dir()?);
            let exe = std::env::current_exe()?;
            // Tauri does not look beside a program started through a link.
            let resources = match exe.canonicalize()?.parent().and_then(Path::parent) {
                Some(contents) if cfg!(target_os = "macos") => contents.join("Resources"),
                _ => app.path().resource_dir()?,
            };
            let engine = Engine::new(simple(resources.join("engine")), &data, exe);
            let samples = data.join("samples");
            let _ = std::fs::remove_dir_all(&samples);
            engine.clean_up();
            let settings_file = data.join("settings.json");
            // Linux without desktop folders set up does not name one.
            let downloads = app
                .path()
                .download_dir()
                .or_else(|_| app.path().home_dir().map(|h| h.join("Downloads")))?
                .join("RustYT");
            let settings = Settings::load(&settings_file, downloads);

            let (news, inbox) = mpsc::channel();
            let events = news.clone();
            let queue = Queue::open(engine.clone(), data, settings, move |e| {
                drop(events.send(News::Queue(e)))
            });
            app.manage(App {
                queue,
                engine,
                settings_file,
                lookup: Mutex::new(None),
                lookup_id: AtomicU64::new(0),
                hardware: OnceLock::new(),
                comparing: Mutex::new((0, None)),
                samples,
                news,
            });
            // On a thread of its own: the queue reports while it holds its lock.
            let handle = app.handle().clone();
            std::thread::spawn(move || deliver_news(&handle, inbox));
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("could not start the app");

    app.run(|app, event| match event {
        // Mac apps keep working with their window closed; Quit ends them.
        #[cfg(target_os = "macos")]
        RunEvent::WindowEvent {
            event: tauri::WindowEvent::CloseRequested { api, .. },
            ..
        } => {
            api.prevent_close();
            let _ = app.hide();
        }
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => show_window(app),
        RunEvent::Exit => {
            let state = app.state::<App>();
            stop_lookup(state.clone());
            stop_comparing(state.clone());
            let _ = std::fs::remove_dir_all(&state.samples);
            state.queue.close();
        }
        _ => {}
    });
}
