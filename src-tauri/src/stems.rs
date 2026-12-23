//! Taking a song apart: which models there are, what this computer can run,
//! and what the separate process that does the work is asked to do.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{preview::Sound, settings::save_json};

/// The first argument that turns the app into the separating process.
pub const WORKER: &str = "--separate";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Model {
    /// One network that finds all four stems.
    Htdemucs,
    /// Four of them, each trained further on one stem.
    HtdemucsFt,
    /// Mel-Band RoFormer by Kimberley Jensen: only vocals, but the cleanest.
    Roformer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stems {
    /// Vocals and everything else.
    Two,
    /// Vocals, drums, bass and the rest.
    Four,
}

/// A file on Hugging Face, pinned to one revision and checked after download.
#[derive(Debug, PartialEq)]
pub struct Weights {
    pub name: &'static str,
    /// Repository, revision and file.
    pub path: &'static str,
    pub size: u64,
    pub sha256: &'static str,
}

const HT: Weights = Weights {
    name: "htdemucs.onnx",
    path: "StemSplitio/htdemucs-onnx/resolve/d54ed9eb60e258ea82131c6ee14578628816456a/htdemucs_fp16weights.onnx",
    size: 165_612_636,
    sha256: "d05c269d0178d2a72ad484b10b11dd370193fc923201c3b27a99f848745db70a",
};
const FT_VOCALS: Weights = Weights {
    name: "htdemucs_ft_vocals.onnx",
    path: "StemSplitio/htdemucs-ft-onnx/resolve/8616370ed541bc183dbe15fb0d54d5f49918f47e/htdemucs_ft_vocals_fp16weights.onnx",
    size: 165_612_636,
    sha256: "0cbe651f535415c9d26a7bb614f7d322dd5a080fa0298f2e50f478030a994dce",
};
const FT_DRUMS: Weights = Weights {
    name: "htdemucs_ft_drums.onnx",
    path: "StemSplitio/htdemucs-ft-onnx/resolve/8616370ed541bc183dbe15fb0d54d5f49918f47e/htdemucs_ft_drums_fp16weights.onnx",
    size: 165_612_636,
    sha256: "047764dff888cfb87da917013377d4ec7a134f7419cbe486d9c339aa17975ddd",
};
const FT_BASS: Weights = Weights {
    name: "htdemucs_ft_bass.onnx",
    path: "StemSplitio/htdemucs-ft-onnx/resolve/8616370ed541bc183dbe15fb0d54d5f49918f47e/htdemucs_ft_bass_fp16weights.onnx",
    size: 165_612_636,
    sha256: "b533037176b14b2df31c92a5d5b3d5660d0811b9b360d3db761964768b079961",
};
const FT_OTHER: Weights = Weights {
    name: "htdemucs_ft_other.onnx",
    path: "StemSplitio/htdemucs-ft-onnx/resolve/8616370ed541bc183dbe15fb0d54d5f49918f47e/htdemucs_ft_other_fp16weights.onnx",
    size: 165_612_636,
    sha256: "b739171a7057b3107bb0711c6222d4a619b41b13a8f04026431d30f32ad2bd71",
};
const ROFORMER: Weights = Weights {
    name: "mel_band_roformer.onnx",
    path: "audiojs/mel-roformer/resolve/c1aba02c00a0bee852d6754fe6ede8164f90a4b3/mel-roformer.fp16.onnx",
    size: 464_050_097,
    sha256: "adcbbb826f12453fbb86652b503242d565a9c81cdef1bca2fe0e54752eba91ef",
};

impl Model {
    pub const ALL: [Self; 3] = [Self::Htdemucs, Self::HtdemucsFt, Self::Roformer];

    pub fn label(self) -> &'static str {
        match self {
            Self::Htdemucs => "HTDemucs",
            Self::HtdemucsFt => "HTDemucs FT",
            Self::Roformer => "RoFormer",
        }
    }

    /// The files it needs, none if it cannot make these stems.
    pub fn weights(self, stems: Stems) -> &'static [Weights] {
        match (self, stems) {
            (Self::Htdemucs, _) => &[HT],
            (Self::HtdemucsFt, Stems::Two) => &[FT_VOCALS],
            // In the order of the network's outputs.
            (Self::HtdemucsFt, Stems::Four) => &[FT_DRUMS, FT_BASS, FT_OTHER, FT_VOCALS],
            (Self::Roformer, Stems::Two) => &[ROFORMER],
            (Self::Roformer, Stems::Four) => &[],
        }
    }

    /// How well vocals come out: median signal-to-distortion ratio in dB over
    /// the 50 test songs of MUSDB18, as the models' publishers measured it.
    fn score(self) -> f64 {
        match self {
            Self::Htdemucs => 8.8,
            Self::HtdemucsFt => 9.2,
            Self::Roformer => 12.1,
        }
    }
}

/// What the process is asked to do, passed as JSON in its second argument.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "lowercase")]
pub enum Task {
    Separate(Box<Job>),
    /// Prints a `Hardware`.
    Hardware {
        lib: PathBuf,
    },
    /// Prints a `Trial`: is the graphics chip right, and is it faster?
    Try {
        lib: PathBuf,
        model: Model,
        weights: PathBuf,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub input: PathBuf,
    /// Receives one file per stem.
    pub out: PathBuf,
    pub title: String,
    pub model: Model,
    pub stems: Stems,
    pub format: Sound,
    /// Where models are kept.
    pub models: PathBuf,
    /// ffmpeg and ffprobe.
    pub bin: PathBuf,
    /// ONNX Runtime.
    pub lib: PathBuf,
    /// Only this part, as start and length in seconds.
    pub part: Option<(f64, f64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    pub gpu: f64,
    pub cpu: f64,
    /// How far the graphics chip's answer is from the processor's, in dB.
    pub agreement: f64,
}

impl Trial {
    /// 40 dB is a hundredth of the sound, far below what the model itself gets
    /// wrong.
    pub fn use_gpu(&self) -> bool {
        self.agreement > 40.0 && self.gpu < self.cpu
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Hardware {
    /// In GB.
    pub memory: f64,
    pub cores: usize,
    /// Who made the graphics chip, if it can be used.
    pub gpu: Option<String>,
}

impl Hardware {
    /// The best model that will not keep this computer busy for ages.
    fn recommended(&self, stems: Stems) -> Model {
        let gpu = self.gpu.as_ref().map(|v| v.to_lowercase());
        // Intel's are mostly built into the processor and slower than it.
        let strong = gpu.is_some_and(|v| !v.contains("intel"));
        match stems {
            Stems::Two if strong && self.memory > 15.0 => Model::Roformer,
            // Costs the same as the plain one here, as only one part is used.
            Stems::Two => Model::HtdemucsFt,
            Stems::Four if strong || self.cores >= 12 => Model::HtdemucsFt,
            Stems::Four => Model::Htdemucs,
        }
    }
}

/// What a person chooses from.
#[derive(Clone, Debug, Serialize)]
pub struct ModelOption {
    pub model: Model,
    pub stems: Stems,
    pub label: &'static str,
    pub score: f64,
    /// Bytes still to download, 0 when it is ready.
    pub missing: u64,
    /// Seconds of work per second of music on this computer, once known.
    pub speed: Option<f64>,
    pub recommended: bool,
}

/// What was learned about this computer, kept beside the models.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub trials: BTreeMap<String, Trial>,
    pub speeds: BTreeMap<String, f64>,
}

impl Notes {
    fn file(models: &Path) -> PathBuf {
        models.join("notes.json")
    }

    pub fn load(models: &Path) -> Self {
        fs::read(Self::file(models))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, models: &Path) {
        if let Err(e) = save_json(&Self::file(models), self) {
            eprintln!("could not keep notes: {e}");
        }
    }

    pub fn speed_key(model: Model, stems: Stems) -> String {
        format!("{model:?} {stems:?}")
    }
}

pub fn is_ready(models: &Path, w: &Weights) -> bool {
    fs::metadata(models.join(w.name)).is_ok_and(|m| m.len() == w.size)
}

pub fn options(models: &Path, hardware: &Hardware) -> Vec<ModelOption> {
    let notes = Notes::load(models);
    let mut found = Vec::new();
    for stems in [Stems::Two, Stems::Four] {
        for model in Model::ALL {
            let weights = model.weights(stems);
            if weights.is_empty() {
                continue;
            }
            found.push(ModelOption {
                model,
                stems,
                label: model.label(),
                score: model.score(),
                missing: weights
                    .iter()
                    .filter(|w| !is_ready(models, w))
                    .map(|w| w.size)
                    .sum(),
                speed: notes.speeds.get(&Notes::speed_key(model, stems)).copied(),
                recommended: model == hardware.recommended(stems),
            });
        }
    }
    found
}

/// Bytes the downloaded models take up.
pub fn space_used(models: &Path) -> u64 {
    files(models)
        .filter_map(|f| f.metadata().ok())
        .map(|m| m.len())
        .sum()
}

pub fn delete_all(models: &Path) -> std::io::Result<()> {
    files(models).try_for_each(|f| fs::remove_file(f.path()))
}

fn files(models: &Path) -> impl Iterator<Item = fs::DirEntry> {
    let ours = |name: &str| name.ends_with(".onnx") || name.ends_with(".onnx.part");
    fs::read_dir(models)
        .into_iter()
        .flatten()
        .flatten()
        .filter(move |f| f.file_name().to_str().is_some_and(ours))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn computer(memory: f64, cores: usize, gpu: Option<&str>) -> Hardware {
        Hardware {
            memory,
            cores,
            gpu: gpu.map(str::to_owned),
        }
    }

    #[test]
    fn recommends_what_the_computer_can_carry() {
        let best = |h: Hardware| (h.recommended(Stems::Two), h.recommended(Stems::Four));
        use Model::*;
        assert_eq!(
            best(computer(64.0, 18, Some("Apple"))),
            (Roformer, HtdemucsFt)
        );
        assert_eq!(
            best(computer(8.0, 8, Some("Apple"))),
            (HtdemucsFt, HtdemucsFt)
        );
        assert_eq!(
            best(computer(16.0, 8, Some("Intel"))),
            (HtdemucsFt, Htdemucs)
        );
        assert_eq!(best(computer(16.0, 4, None)), (HtdemucsFt, Htdemucs));
    }

    #[test]
    fn a_wrong_or_slow_graphics_chip_is_not_used() {
        let trial = |gpu, cpu, agreement| {
            Trial {
                gpu,
                cpu,
                agreement,
            }
            .use_gpu()
        };
        assert!(trial(1.0, 3.0, 80.0));
        assert!(!trial(1.0, 3.0, 12.0));
        assert!(!trial(1.0, 3.0, f64::NAN));
        assert!(!trial(4.0, 3.0, 80.0));
    }

    #[test]
    fn options_say_what_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let all = options(dir.path(), &Hardware::default());
        assert_eq!(all.len(), 5);
        let four = |o: &&ModelOption| o.stems == Stems::Four && o.model == Model::HtdemucsFt;
        assert_eq!(all.iter().find(four).unwrap().missing, 4 * FT_BASS.size);
        let f = fs::File::create(dir.path().join(FT_VOCALS.name)).unwrap();
        f.set_len(FT_VOCALS.size).unwrap();
        fs::write(dir.path().join("notes.json"), "{}").unwrap();
        let all = options(dir.path(), &Hardware::default());
        assert_eq!(all.iter().find(four).unwrap().missing, 3 * FT_BASS.size);
        assert_eq!(space_used(dir.path()), FT_VOCALS.size);
        delete_all(dir.path()).unwrap();
        assert_eq!(space_used(dir.path()), 0);
        assert!(dir.path().join("notes.json").exists());
    }
}
