//! The process that takes a song apart. It is this same app, started again with
//! `stems::WORKER`, so it can be stopped at any moment and gives all its memory
//! back when it ends.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};

use ort::{
    environment::Environment,
    memory::DeviceType,
    session::{builder::AutoDevicePolicy, Session},
    value::TensorRef,
};
use sha2::{Digest, Sha256};

use crate::{
    preview::Sound,
    process,
    progress::Snapshot,
    stems::{is_ready, Hardware, Job, Model, Notes, Stems, Task, Trial, Weights, WORKER},
};

const RATE: usize = 44_100;
const HOST: &str = "https://huggingface.co";

/// Left and right.
type Stereo = [Vec<f32>; 2];
type Result<T> = std::result::Result<T, String>;

fn text(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Does what the JSON in `task` says and returns the exit code.
pub fn main(task: &str) -> i32 {
    let done = serde_json::from_str(task)
        .map_err(text)
        .and_then(|t| match t {
            Task::Separate(job) => separate(&job),
            Task::Hardware { lib } => {
                println!("{}", serde_json::to_string(&hardware(&lib)).map_err(text)?);
                Ok(())
            }
            Task::Try {
                lib,
                model,
                weights,
            } => {
                let trial = trial(&lib, model, &weights)?;
                println!("{}", serde_json::to_string(&trial).map_err(text)?);
                Ok(())
            }
        });
    match done {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ERROR: {e}");
            1
        }
    }
}

// ---- Progress, read by `progress::Tracker` ----

struct Reporter {
    tag: &'static str,
    begun: Instant,
    last: Option<Instant>,
}

impl Reporter {
    fn new(tag: &'static str) -> Self {
        Self {
            tag,
            begun: Instant::now(),
            last: None,
        }
    }

    fn tell(&mut self, fraction: f64, bytes: Option<(u64, u64)>) {
        if self
            .last
            .is_some_and(|t| t.elapsed() < Duration::from_millis(120))
        {
            return;
        }
        self.last = Some(Instant::now());
        let spent = self.begun.elapsed().as_secs_f64();
        let s = Snapshot {
            fraction,
            downloaded: bytes.map_or(0, |b| b.0),
            total: bytes.map(|b| b.1),
            speed: bytes.map(|b| b.0 as f64 / spent.max(0.1)),
            // The first moments say little about the rest.
            eta: (fraction > 0.02 && spent > 2.0).then(|| spent / fraction - spent),
        };
        println!(
            "{} {}",
            self.tag,
            serde_json::to_string(&s).unwrap_or_default()
        );
    }
}

// ---- Models ----

/// Downloads what is missing, continuing where an earlier try stopped.
fn fetch_all(models: &Path, wanted: &[Weights]) -> Result<()> {
    let missing: Vec<_> = wanted.iter().filter(|w| !is_ready(models, w)).collect();
    if missing.is_empty() {
        return Ok(());
    }
    fs::create_dir_all(models).map_err(text)?;
    let total: u64 = missing.iter().map(|w| w.size).sum();
    let mut before = 0;
    let mut reporter = Reporter::new("@model");
    for w in missing {
        let url = format!("{HOST}/{}", w.path);
        fetch(&url, &models.join(w.name), w.size, w.sha256, |got| {
            let got = before + got;
            reporter.tell(got as f64 / total as f64, Some((got, total)));
        })?;
        before += w.size;
    }
    Ok(())
}

fn fetch(url: &str, file: &Path, size: u64, sha256: &str, mut tell: impl FnMut(u64)) -> Result<()> {
    let part = file.with_extension("onnx.part");
    let mut sum = Sha256::new();
    let mut have = match File::open(&part) {
        Ok(mut f) => io::copy(&mut f, &mut sum).map_err(text)?,
        Err(_) => 0,
    };
    if have > size {
        let _ = fs::remove_file(&part);
        (have, sum) = (0, Sha256::new());
    }
    if have < size {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_recv_response(Some(Duration::from_secs(30)))
            .user_agent("RustYT-Downloader")
            .build()
            .into();
        let mut call = agent.get(url);
        if have > 0 {
            call = call.header("Range", format!("bytes={have}-"));
        }
        let offline = |e: String| format!("The model could not be downloaded: {e}. Try again.");
        let answer = call.call().map_err(|e| offline(text(e)))?;
        // A server that ignores the range sends the file from its beginning.
        if have > 0 && answer.status() != 206 {
            (have, sum) = (0, Sha256::new());
        }
        let mut out = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(have == 0)
            .append(have > 0)
            .open(&part)
            .map_err(text)?;
        let mut body = answer
            .into_body()
            .into_with_config()
            .limit(size + 1)
            .reader();
        let mut buffer = vec![0; 1 << 18];
        loop {
            let n = body.read(&mut buffer).map_err(|e| offline(text(e)))?;
            if n == 0 {
                break;
            }
            out.write_all(&buffer[..n]).map_err(text)?;
            sum.update(&buffer[..n]);
            have += n as u64;
            tell(have);
        }
        out.sync_all().map_err(text)?;
        if have < size {
            return Err("The model did not finish downloading. Try again to continue.".into());
        }
    }
    let actual: String = sum.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if actual != sha256 {
        let _ = fs::remove_file(&part);
        return Err("The model arrived damaged and was deleted. Try again.".into());
    }
    fs::rename(&part, file).map_err(text)
}

// ---- ONNX Runtime ----

fn library(lib: &Path, name: &str) -> PathBuf {
    lib.join(if cfg!(windows) {
        format!("{name}.dll")
    } else if cfg!(target_os = "macos") {
        format!("lib{name}.dylib")
    } else {
        format!("lib{name}.so")
    })
}

fn runtime(lib: &Path) -> Result<Environment> {
    // Windows looks for these beside the program, not beside the library.
    #[cfg(windows)]
    for name in [
        "vcruntime140",
        "vcruntime140_1",
        "msvcp140",
        "msvcp140_1",
        "msvcp140_atomic_wait",
        "dxcompiler",
    ] {
        let _ = ort::util::preload_dylib(library(lib, name));
    }
    let env = ort::init_from(library(lib, "onnxruntime"))
        .map_err(|e| {
            eprintln!("{e}");
            "This system is too old to take songs apart. On a Mac it needs macOS 14."
        })?
        .with_telemetry(false)
        .build()
        .map_err(text)?;
    env.set_log_level(ort::logging::LogLevel::Error);
    Ok(env)
}

/// Makes the graphics chip available. False when there is none to use.
fn find_gpu(env: &Environment, lib: &Path) -> Option<String> {
    let plugin = library(lib, "onnxruntime_providers_webgpu");
    if !plugin.exists() || std::env::var_os("RUSTYT_NO_GPU").is_some() {
        return None;
    }
    env.register_ep_library("webgpu", plugin).ok()?;
    let gpu = env.devices().find(is_gpu)?;
    let vendor = gpu
        .hardware_device()
        .vendor()
        .unwrap_or_default()
        .to_owned();
    Some(if vendor.is_empty() {
        "Unknown".into()
    } else {
        vendor
    })
}

fn is_gpu(d: &ort::device::Device) -> bool {
    d.hardware_device().ty() == DeviceType::GPU && d.ep().is_ok_and(|ep| ep.contains("WebGpu"))
}

fn hardware(lib: &Path) -> Hardware {
    let mut system = sysinfo::System::new();
    system.refresh_memory();
    Hardware {
        memory: system.total_memory() as f64 / (1u64 << 30) as f64,
        cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
        gpu: runtime(lib).ok().and_then(|env| find_gpu(&env, lib)),
    }
}

/// Runs one segment on both and compares. In a process of its own, as a broken
/// graphics driver can take its process down.
fn trial(lib: &Path, model: Model, weights: &Path) -> Result<Trial> {
    let env = runtime(lib)?;
    find_gpu(&env, lib).ok_or("no graphics chip")?;
    // Noise that comes and goes, the same every time.
    let mut seed = 1u32;
    let mut noise = |i: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let loudness = 0.2 * (i as f32 / 9000.0).sin();
        loudness * (seed as f32 / u32::MAX as f32 - 0.5)
    };
    let run = |gpu: bool, input: &Stereo| -> Result<(f64, Vec<Stereo>)> {
        let mut net = Net::open(&env, model, weights, gpu)?;
        // The first run also prepares the chip's programs.
        if gpu {
            net.run(input)?;
        }
        let begun = Instant::now();
        let out = net.run(input)?;
        Ok((begun.elapsed().as_secs_f64(), out))
    };
    let length = Shape::of(model).segment;
    let input: Stereo = [
        (0..length).map(&mut noise).collect(),
        (0..length).map(&mut noise).collect(),
    ];
    let (gpu, a) = run(true, &input)?;
    let (cpu, b) = run(false, &input)?;
    let mut error = 0f64;
    // Measured against the sound that went in, as stems can be near silent.
    let signal = input
        .iter()
        .flatten()
        .map(|x| (*x as f64).powi(2))
        .sum::<f64>();
    for (x, y) in a
        .iter()
        .flatten()
        .flatten()
        .zip(b.iter().flatten().flatten())
    {
        error += (*x as f64 - *y as f64).powi(2);
    }
    Ok(Trial {
        gpu,
        cpu,
        agreement: 10.0 * (signal / error.max(1e-12)).log10(),
    })
}

/// Whether to use the graphics chip, found out once per model and chip.
fn choose_gpu(env: &Environment, job: &Job, weights: &Weights) -> bool {
    let Some(vendor) = find_gpu(env, &job.lib) else {
        return false;
    };
    let mut notes = Notes::load(&job.models);
    let key = format!(
        "{} {vendor} {}",
        &weights.sha256[..8],
        env!("CARGO_PKG_VERSION")
    );
    if let Some(t) = notes.trials.get(&key) {
        return t.use_gpu();
    }
    let task = Task::Try {
        lib: job.lib.clone(),
        model: job.model,
        weights: job.models.join(weights.name),
    };
    // One that crashed or hung counts as wrong.
    let trial = ask::<Trial>(&task, Duration::from_secs(150)).unwrap_or(Trial {
        gpu: 0.0,
        cpu: 0.0,
        agreement: 0.0,
    });
    notes.trials.insert(key, trial);
    notes.save(&job.models);
    trial.use_gpu()
}

/// Has another copy of this program answer a small question.
fn ask<T: serde::de::DeserializeOwned>(task: &Task, limit: Duration) -> Option<T> {
    let mut cmd = Command::new(std::env::current_exe().ok()?);
    cmd.arg(WORKER).arg(serde_json::to_string(task).ok()?);
    // In our own group, so that stopping us stops it too.
    process::quiet(&mut cmd);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let end = Instant::now() + limit;
    while child.try_wait().ok()?.is_none() {
        if Instant::now() > end {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let mut answer = String::new();
    child.stdout.take()?.read_to_string(&mut answer).ok()?;
    serde_json::from_str(answer.lines().last()?).ok()
}

// ---- Networks ----

/// How a network wants its sound cut up, in frames.
#[derive(Clone, Copy)]
struct Shape {
    segment: usize,
    /// From the start of one segment to the next.
    hop: usize,
    fade: usize,
    /// Mirrored sound added before the start and after the end.
    pad: usize,
}

impl Shape {
    /// As in each model's own published way of running it.
    fn of(model: Model) -> Self {
        match model {
            Model::Htdemucs | Model::HtdemucsFt => Self {
                segment: 343_980,
                hop: 343_980 - 85_995,
                fade: 85_995,
                pad: 0,
            },
            Model::Roformer => Self {
                segment: 352_800,
                hop: 176_400,
                fade: 35_280,
                pad: 176_400,
            },
        }
    }
}

struct Net<'a> {
    env: &'a Environment,
    file: PathBuf,
    gpu: bool,
    session: Session,
    spectrum: Option<Spectrum>,
}

impl<'a> Net<'a> {
    fn open(env: &'a Environment, model: Model, file: &Path, gpu: bool) -> Result<Self> {
        Ok(Self {
            env,
            file: file.to_owned(),
            gpu,
            session: Self::session(env, file, gpu)?,
            spectrum: (model == Model::Roformer).then(Spectrum::new),
        })
    }

    fn session(env: &Environment, file: &Path, gpu: bool) -> Result<Session> {
        // Left to itself it would try Core ML, which cannot run these.
        let mut builder = Session::builder(env)
            .map_err(text)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(text)?;
        if gpu {
            let device = env.devices().find(is_gpu);
            builder = builder.with_devices(device, None).map_err(text)?;
        } else {
            // Without a pool of memory it is as fast and needs 40% less of it.
            let cpu = ort::ep::CPU::default().with_arena_allocator(false).build();
            builder = builder
                .with_execution_providers([cpu.error_on_failure()])
                .map_err(text)?
                .with_memory_pattern(false)
                .map_err(text)?;
        }
        builder.commit_from_file(file).map_err(text)
    }

    /// Demucs returns drums, bass, other and vocals; RoFormer only vocals.
    fn run(&mut self, mix: &Stereo) -> Result<Vec<Stereo>> {
        match self.try_run(mix) {
            // Out of graphics memory, or the driver restarted.
            Err(_) if self.gpu => {
                self.gpu = false;
                self.session = Self::session(self.env, &self.file, false)?;
                self.try_run(mix)
            }
            done => done,
        }
    }

    fn try_run(&mut self, mix: &Stereo) -> Result<Vec<Stereo>> {
        if let Some(spectrum) = &mut self.spectrum {
            let bins = spectrum.forward(mix);
            let shape = [1, 4, BINS, bins.len() / 4 / BINS];
            let input = TensorRef::from_array_view((shape, &*bins)).map_err(text)?;
            let out = self
                .session
                .run(ort::inputs!["mix_spec" => input])
                .map_err(text)?;
            let (_, vocals) = out["stems_spec"]
                .try_extract_tensor::<f32>()
                .map_err(text)?;
            Ok(vec![spectrum.back(vocals, mix[0].len())])
        } else {
            let n = mix[0].len();
            let joined = mix.concat();
            let input = TensorRef::from_array_view(([1, 2, n], &*joined)).map_err(text)?;
            let out = self
                .session
                .run(ort::inputs!["mix" => input])
                .map_err(text)?;
            let (_, stems) = out["stems"].try_extract_tensor::<f32>().map_err(text)?;
            let stereo = |s: &[f32]| [s[..n].to_vec(), s[n..].to_vec()];
            Ok(stems.chunks_exact(2 * n).map(stereo).collect())
        }
    }
}

const FFT: usize = 2048;
const STEP: usize = 441;
const BINS: usize = FFT / 2 + 1;

/// RoFormer works on a spectrum: a Hann window, centred frames, mirrored edges,
/// as PyTorch's `stft` and `istft` have them.
struct Spectrum {
    window: Vec<f32>,
    forward: std::sync::Arc<dyn realfft::RealToComplex<f32>>,
    back: std::sync::Arc<dyn realfft::ComplexToReal<f32>>,
}

impl Spectrum {
    fn new() -> Self {
        let mut planner = realfft::RealFftPlanner::new();
        let turn = 2.0 * std::f64::consts::PI / FFT as f64;
        Self {
            window: (0..FFT)
                .map(|i| (0.5 - 0.5 * (turn * i as f64).cos()) as f32)
                .collect(),
            forward: planner.plan_fft_forward(FFT),
            back: planner.plan_fft_inverse(FFT),
        }
    }

    /// Real and imaginary parts of the left, then of the right, each `BINS`
    /// rows of frames.
    fn forward(&self, mix: &Stereo) -> Vec<f32> {
        let half = FFT / 2;
        let n = mix[0].len();
        let frames = n / STEP + 1;
        let mut out = vec![0.0; 4 * BINS * frames];
        let mut time = self.forward.make_input_vec();
        let mut bins = self.forward.make_output_vec();
        for (side, planes) in mix.iter().zip(out.chunks_exact_mut(2 * BINS * frames)) {
            let (re, im) = planes.split_at_mut(BINS * frames);
            let at = |i: isize| {
                let last = n as isize - 1;
                let i = i.abs();
                side[(if i > last { 2 * last - i } else { i }) as usize]
            };
            for t in 0..frames {
                let start = (t * STEP) as isize - half as isize;
                for (i, (x, w)) in time.iter_mut().zip(&self.window).enumerate() {
                    *x = at(start + i as isize) * w;
                }
                self.forward
                    .process(&mut time, &mut bins)
                    .expect("sizes match");
                for (k, b) in bins.iter().enumerate() {
                    re[k * frames + t] = b.re;
                    im[k * frames + t] = b.im;
                }
            }
        }
        out
    }

    fn back(&self, planes: &[f32], length: usize) -> Stereo {
        let half = FFT / 2;
        let frames = planes.len() / 4 / BINS;
        let mut bins = self.back.make_input_vec();
        let mut time = self.back.make_output_vec();
        let mut one = |planes: &[f32]| {
            let (re, im) = planes.split_at(BINS * frames);
            let mut sound = vec![0f32; FFT + STEP * (frames - 1)];
            let mut weight = vec![0f32; sound.len()];
            for t in 0..frames {
                for (k, b) in bins.iter_mut().enumerate() {
                    b.re = re[k * frames + t];
                    b.im = im[k * frames + t];
                }
                // A real signal has none here, and the transform insists.
                bins[0].im = 0.0;
                bins[BINS - 1].im = 0.0;
                self.back
                    .process(&mut bins, &mut time)
                    .expect("sizes match");
                for (i, (x, w)) in time.iter().zip(&self.window).enumerate() {
                    sound[t * STEP + i] += x * w / FFT as f32;
                    weight[t * STEP + i] += w * w;
                }
            }
            (half..half + length)
                .map(|i| sound[i] / weight[i].max(1e-8))
                .collect()
        };
        let (left, right) = planes.split_at(planes.len() / 2);
        [one(left), one(right)]
    }
}

// ---- Cutting up and joining ----

/// Frames in order, with mirrored sound at both ends.
struct Source<R> {
    input: R,
    pad: usize,
    /// Read but not yet taken.
    queue: Vec<[f32; 2]>,
    /// The last frames read, to be mirrored at the end.
    tail: Vec<[f32; 2]>,
    /// Frames of real sound so far.
    real: usize,
    ended: bool,
}

impl<R: Read> Source<R> {
    fn new(input: R, pad: usize) -> io::Result<Self> {
        let mut s = Self {
            input,
            pad,
            queue: Vec::new(),
            tail: Vec::new(),
            real: 0,
            ended: false,
        };
        if pad > 0 {
            s.read(pad + 1)?;
            // Too short to mirror.
            if s.real <= pad {
                s.pad = 0;
            }
            let mut mirrored: Vec<_> = s
                .queue
                .iter()
                .take(s.pad + 1)
                .skip(1)
                .rev()
                .copied()
                .collect();
            mirrored.append(&mut s.queue);
            s.queue = mirrored;
            s.finish();
        }
        Ok(s)
    }

    fn read(&mut self, frames: usize) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(frames * 8);
        self.input
            .by_ref()
            .take(frames as u64 * 8)
            .read_to_end(&mut bytes)?;
        let value = |b: &[u8]| f32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        let new = bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| [value(b), value(&b[4..])]);
        let before = self.queue.len();
        self.queue.extend(new);
        let got = self.queue.len() - before;
        self.real += got;
        self.ended = got < frames;
        self.tail.extend_from_slice(&self.queue[before..]);
        let extra = self.tail.len().saturating_sub(self.pad + 1);
        self.tail.drain(..extra);
        Ok(())
    }

    fn finish(&mut self) {
        if self.ended && self.pad > 0 {
            self.queue.extend(self.tail.iter().rev().skip(1));
        }
    }

    /// Fills `into` up to `length` frames as far as there are any.
    fn fill(&mut self, into: &mut Stereo, length: usize) -> io::Result<()> {
        let wanted = length - into[0].len();
        if self.queue.len() < wanted && !self.ended {
            self.read(wanted - self.queue.len())?;
            self.finish();
        }
        let n = wanted.min(self.queue.len());
        for f in self.queue.drain(..n) {
            into[0].push(f[0]);
            into[1].push(f[1]);
        }
        Ok(())
    }
}

/// Runs `net` over overlapping segments and fades them into each other. `give`
/// receives the original and the stems, piece by piece and in order.
fn overlap(
    input: impl Read,
    shape: Shape,
    mut net: impl FnMut(&Stereo) -> Result<Vec<Stereo>>,
    mut give: impl FnMut(&Stereo, &[Stereo]) -> Result<()>,
) -> Result<usize> {
    let Shape {
        segment, hop, fade, ..
    } = shape;
    let mut source = Source::new(input, shape.pad).map_err(text)?;
    // Never quite zero, so the outermost frames can be divided by it.
    let window: Vec<f32> = (0..segment)
        .map(|i| ((i + 1).min(segment - i) as f32 / (fade + 1) as f32).min(1.0))
        .collect();
    let mut mix: Stereo = Default::default();
    let mut sums: Vec<Stereo> = Vec::new();
    let mut weight = vec![0f32; segment];
    // Where `mix` starts; the mirrored beginning lies below zero.
    let mut at = -(source.pad as isize);
    loop {
        let known = mix[0].len();
        source.fill(&mut mix, segment).map_err(text)?;
        let have = mix[0].len();
        // Whether there is anything the segment before has not covered.
        let more = have > known;
        if more {
            let mut full = mix.clone();
            full.iter_mut().for_each(|side| side.resize(segment, 0.0));
            let stems = net(&full)?;
            sums.resize_with(stems.len(), || [vec![0.0; segment], vec![0.0; segment]]);
            for (sum, stem) in sums.iter_mut().flatten().zip(stems.iter().flatten()) {
                for ((s, x), w) in sum.iter_mut().zip(stem).zip(&window) {
                    *s += x * w;
                }
            }
            weight.iter_mut().zip(&window).for_each(|(a, w)| *a += w);
        }

        // Later segments no longer touch the first `hop` frames. At the end
        // there are none, so everything goes out.
        let last = !more || source.ended && source.queue.is_empty();
        let n = if last { have } else { hop };
        let from = (-at).clamp(0, n as isize) as usize;
        let to = (source.real as isize - at).clamp(from as isize, n as isize) as usize;
        if to > from {
            let part = |s: &Stereo| [s[0][from..to].to_vec(), s[1][from..to].to_vec()];
            let mut out: Vec<Stereo> = sums.iter().map(part).collect();
            for side in out.iter_mut().flatten() {
                side.iter_mut()
                    .zip(&weight[from..to])
                    .for_each(|(x, w)| *x /= w);
            }
            give(&part(&mix), &out)?;
        }
        if last {
            break;
        }
        for side in mix.iter_mut() {
            side.drain(..n);
        }
        for side in sums.iter_mut().flatten().chain([&mut weight]) {
            side.drain(..n);
            side.resize(segment, 0.0);
        }
        at += n as isize;
    }
    Ok(source.real)
}

// ---- Files ----

fn tool(bin: &Path, name: &str) -> Command {
    let mut cmd = Command::new(bin.join(format!("{name}{}", std::env::consts::EXE_SUFFIX)));
    process::quiet(&mut cmd);
    process::clean(&mut cmd);
    cmd.args(["-v", "error"]);
    cmd
}

fn length(job: &Job) -> Result<f64> {
    let out = tool(&job.bin, "ffprobe")
        .args(["-show_entries", "format=duration", "-of", "csv=p=0"])
        .arg(&job.input)
        .output()
        .map_err(text)?;
    let seconds: f64 = String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse()
        .unwrap_or(0.0);
    Ok(match job.part {
        Some((from, seconds_wanted)) => seconds_wanted.min((seconds - from).max(0.0)),
        None => seconds,
    })
}

struct Decoder(Child);

impl Decoder {
    fn open(job: &Job) -> Result<(Self, BufReader<ChildStdout>)> {
        let mut cmd = tool(&job.bin, "ffmpeg");
        if let Some((from, seconds)) = job.part {
            cmd.args(["-ss", &from.to_string(), "-t", &seconds.to_string()]);
        }
        let mut child = cmd
            .arg("-i")
            .arg(&job.input)
            .args([
                "-map",
                "0:a:0",
                "-ac",
                "2",
                "-ar",
                &RATE.to_string(),
                "-f",
                "f32le",
                "-",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(text)?;
        let out = child.stdout.take().expect("piped");
        Ok((Self(child), BufReader::with_capacity(1 << 20, out)))
    }
}

struct Encoder {
    child: Child,
    input: BufWriter<ChildStdin>,
    file: PathBuf,
}

impl Encoder {
    fn open(job: &Job, stem: &str) -> Result<Self> {
        let (ext, codec): (&str, &[&str]) = match job.format {
            Sound::Flac => ("flac", &["-c:a", "flac", "-sample_fmt", "s16"]),
            Sound::Mp3320 => ("mp3", &["-c:a", "libmp3lame", "-b:a", "320k"]),
            _ => ("wav", &["-c:a", "pcm_s16le"]),
        };
        let file = job.out.join(format!("{} ({stem}).{ext}", job.title));
        let mut child = tool(&job.bin, "ffmpeg")
            .args([
                "-y",
                "-f",
                "f32le",
                "-ac",
                "2",
                "-ar",
                &RATE.to_string(),
                "-i",
                "-",
            ])
            .args(codec)
            .arg("-metadata")
            .arg(format!("title={} ({stem})", job.title))
            .arg(&file)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(text)?;
        let input = BufWriter::with_capacity(1 << 20, child.stdin.take().expect("piped"));
        Ok(Self { child, input, file })
    }

    fn write(&mut self, sound: impl Iterator<Item = [f32; 2]>) -> Result<()> {
        for [l, r] in sound {
            self.input
                .write_all(&l.to_le_bytes())
                .and_then(|_| self.input.write_all(&r.to_le_bytes()))
                .map_err(|e| format!("Could not write the file: {e}"))?;
        }
        Ok(())
    }

    fn close(mut self) -> Result<()> {
        self.input.flush().map_err(text)?;
        drop(self.input);
        match self.child.wait() {
            Ok(s) if s.success() && self.file.exists() => Ok(()),
            _ => Err("Could not write the file.".into()),
        }
    }
}

fn separate(job: &Job) -> Result<()> {
    if !job.input.exists() {
        return Err("The song has been moved or deleted.".into());
    }
    let weights = job.model.weights(job.stems);
    if weights.is_empty() {
        return Err(format!("{} cannot make these stems.", job.model.label()));
    }
    fetch_all(&job.models, weights)?;
    let _ = fs::remove_dir_all(&job.out);
    fs::create_dir_all(&job.out).map_err(text)?;

    let env = runtime(&job.lib)?;
    let gpu = choose_gpu(&env, job, &weights[0]);
    let seconds = length(job)?;
    let shape = Shape::of(job.model);
    let mut reporter = Reporter::new("@separate");
    let (mut runs, mut busy) = (0, Duration::ZERO);

    // Models that do one stem each take turns, so only one is in memory.
    for (pass, w) in weights.iter().enumerate() {
        let mut net = Net::open(&env, job.model, &job.models.join(w.name), gpu)?;
        let (mut decoder, input) = Decoder::open(job)?;
        let mut files = match job.stems {
            Stems::Two => vec![
                Encoder::open(job, "Vocals")?,
                Encoder::open(job, "Instrumental")?,
            ],
            Stems::Four => STEMS
                .iter()
                .enumerate()
                .filter(|(i, _)| weights.len() == 1 || *i == pass)
                .map(|(_, name)| Encoder::open(job, name))
                .collect::<Result<_>>()?,
        };
        let mut done = 0;
        let give = |mix: &Stereo, stems: &[Stereo]| {
            done += mix[0].len();
            let here = done as f64 / RATE as f64 / seconds.max(0.1);
            let frames = |s: &Stereo| [s[0].clone(), s[1].clone()];
            let pairs = |s: Stereo| {
                let [l, r] = s;
                l.into_iter().zip(r).map(|(l, r)| [l, r])
            };
            match job.stems {
                Stems::Two => {
                    // Demucs has vocals last, RoFormer has nothing else.
                    let vocals = stems.last().ok_or("The model returned nothing.")?;
                    files[0].write(pairs(frames(vocals)))?;
                    let rest = pairs(frames(mix)).zip(pairs(frames(vocals)));
                    files[1].write(rest.map(|(m, v)| [m[0] - v[0], m[1] - v[1]]))?;
                }
                Stems::Four if weights.len() == 1 => {
                    for (file, stem) in files.iter_mut().zip(stems) {
                        file.write(pairs(frames(stem)))?;
                    }
                }
                Stems::Four => files[0].write(pairs(frames(&stems[pass])))?,
            }
            reporter.tell(
                ((pass as f64 + here.min(1.0)) / weights.len() as f64).min(1.0),
                None,
            );
            Ok(())
        };
        let frames = overlap(
            input,
            shape,
            |mix| {
                let begun = Instant::now();
                let out = net.run(mix);
                runs += 1;
                // The first run also prepares the graphics chip.
                if runs > 1 {
                    busy += begun.elapsed();
                }
                out
            },
            give,
        )?;
        let _ = decoder.0.wait();
        if frames == 0 {
            return Err("There is no sound in this file.".into());
        }
        files.into_iter().try_for_each(Encoder::close)?;
    }

    if runs > 1 {
        let mut notes = Notes::load(&job.models);
        let per_run = busy.as_secs_f64() / (runs - 1) as f64;
        let speed = per_run * weights.len() as f64 * RATE as f64 / shape.hop as f64;
        notes
            .speeds
            .insert(Notes::speed_key(job.model, job.stems), speed);
        notes.save(&job.models);
    }
    let done = serde_json::json!({ "filepath": job.out });
    println!("@done {done}");
    Ok(())
}

/// In the order Demucs returns them.
const STEMS: [&str; 4] = ["Drums", "Bass", "Other", "Vocals"];

#[cfg(test)]
mod tests {
    use super::*;

    fn wave(frames: usize) -> Stereo {
        let tone = |f: f32| (0..frames).map(|i| 0.5 * (i as f32 * f).sin()).collect();
        [tone(0.031), tone(0.0073)]
    }

    fn bytes(s: &Stereo) -> Vec<u8> {
        s[0].iter()
            .zip(&s[1])
            .flat_map(|(l, r)| [l.to_le_bytes(), r.to_le_bytes()].concat())
            .collect()
    }

    fn furthest(a: &Stereo, b: &Stereo) -> f32 {
        assert_eq!(a[0].len(), b[0].len());
        let pairs = a.iter().flatten().zip(b.iter().flatten());
        pairs.map(|(x, y)| (x - y).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn the_spectrum_can_be_turned_back() {
        let spectrum = Spectrum::new();
        let sound = wave(352_800);
        let bins = spectrum.forward(&sound);
        assert_eq!(bins.len(), 4 * 1025 * 801);
        assert!(furthest(&spectrum.back(&bins, 352_800), &sound) < 1e-4);
    }

    /// Networks that change nothing must give back exactly what went in,
    /// whatever the length.
    #[test]
    fn joined_segments_are_seamless() {
        for (hop, fade, pad) in [(75, 25, 0), (50, 10, 50)] {
            let shape = Shape {
                segment: 100,
                hop,
                fade,
                pad,
            };
            for frames in [
                1, 2, 40, 50, 51, 74, 75, 76, 99, 100, 101, 149, 150, 151, 175, 176, 1000,
            ] {
                let sound = wave(frames);
                let (mut out, mut mixed) = (Stereo::default(), Stereo::default());
                let real = overlap(
                    &*bytes(&sound),
                    shape,
                    |mix| {
                        assert_eq!(mix[0].len(), 100);
                        Ok(vec![mix.clone()])
                    },
                    |mix, stems| {
                        for side in 0..2 {
                            out[side].extend(&stems[0][side]);
                            mixed[side].extend(&mix[side]);
                        }
                        Ok(())
                    },
                )
                .unwrap();
                assert_eq!(real, frames);
                assert!(furthest(&mixed, &sound) == 0.0, "{frames} {hop}");
                assert!(furthest(&out, &sound) < 1e-6, "{frames} {hop}");
            }
        }
        let nothing = overlap(
            io::empty(),
            Shape {
                segment: 9,
                hop: 6,
                fade: 3,
                pad: 4,
            },
            |_| Ok(vec![]),
            |_, _| Ok(()),
        );
        assert_eq!(nothing, Ok(0));
    }

    /// A server that stops half-way the first time.
    #[test]
    fn a_model_download_continues_and_is_checked() {
        let data: Vec<u8> = (0..400_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sum: String = Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/m", server.local_addr().unwrap());
        let sent = data.clone();
        let asked = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for cut in [150_000, usize::MAX, usize::MAX] {
                let (mut s, _) = server.accept().unwrap();
                let mut head = Vec::new();
                while !head.ends_with(b"\r\n\r\n") {
                    let mut b = [0];
                    s.read_exact(&mut b).unwrap();
                    head.push(b[0]);
                }
                let head = String::from_utf8(head).unwrap().to_lowercase();
                let from: usize = head
                    .split("bytes=")
                    .nth(1)
                    .map_or(0, |r| r.split('-').next().unwrap().parse().unwrap());
                asked.push(from);
                let code = if from > 0 {
                    "206 Partial Content"
                } else {
                    "200 OK"
                };
                let rest = &sent[from..];
                let _ = write!(
                    s,
                    "HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    rest.len()
                );
                let _ = s.write_all(&rest[..cut.min(rest.len())]);
            }
            asked
        });
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("m.onnx");
        let get = |sum: &str| fetch(&url, &file, 400_000, sum, |_| {});
        assert!(get(&sum).is_err());
        assert!(!file.exists());
        get(&sum).unwrap();
        assert_eq!(fs::read(&file).unwrap(), data);
        // Damaged ones never get the real name.
        fs::remove_file(&file).unwrap();
        assert!(get("00").unwrap_err().contains("damaged"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let asked = asked.join().unwrap();
        assert_eq!((asked[0], asked[2]), (0, 0));
        assert!(asked[1] > 0);
    }
}
