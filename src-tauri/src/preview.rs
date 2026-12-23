//! What yt-dlp knows about a link, reduced to what the person chooses from.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::stems::{Model, Stems};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Choice {
    /// `res` is the shorter side in pixels, None for the best there is.
    Video {
        res: Option<u32>,
        label: String,
    },
    Audio {
        format: Sound,
        label: String,
    },
    /// Taken apart into stems.
    Stems {
        model: Model,
        stems: Stems,
        format: Sound,
        label: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sound {
    /// The site's best stereo sound, copied without conversion.
    Original,
    Opus,
    /// The site's own low-rate Opus, copied.
    OpusSmall,
    Wav,
    Flac,
    M4a,
    Mp3320,
    Mp3192,
    Mp3128,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VideoOption {
    pub choice: Choice,
    /// Estimated bytes, sound included.
    pub size: Option<u64>,
    pub fps: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AudioOption {
    pub choice: Choice,
    pub size: Option<u64>,
    /// Kilobits per second, where that says something about the sound.
    pub kbps: Option<u32>,
    /// The site's file as it is, rather than a conversion of it.
    pub copied: bool,
}

/// The best sound the site has, which no conversion can improve on.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Source {
    pub codec: String,
    pub kbps: Option<u32>,
    pub hertz: Option<u32>,
}

/// One downloadable thing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub url: String,
    pub title: Option<String>,
    pub channel: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Preview {
    Video {
        media: Media,
        options: Vec<VideoOption>,
        audio: Vec<AudioOption>,
        source: Option<Source>,
        live: bool,
    },
    Playlist {
        title: String,
        channel: Option<String>,
        entries: Vec<Media>,
        options: Vec<VideoOption>,
        audio: Vec<AudioOption>,
    },
}

/// Expects formats in the order yt-dlp prefers them, best last.
pub fn parse(info: &Value, link: &str) -> Result<Preview, String> {
    if info["_type"] == "playlist" || info["entries"].is_array() {
        let mut entries = Vec::new();
        collect_entries(info, &mut entries);
        if entries.is_empty() {
            return Err("There are no videos behind this link.".into());
        }
        return Ok(Preview::Playlist {
            title: text(info, &["title", "id"]).unwrap_or_else(|| "Playlist".into()),
            channel: text(info, &["channel", "uploader"]),
            entries,
            options: standard_options(),
            audio: audio_options(None, None, None, None),
        });
    }

    let none = Vec::new();
    let formats = info["formats"].as_array().unwrap_or(&none);
    let audio = formats
        .iter()
        .rfind(|f| has(f, "acodec") && !has(f, "vcodec"));
    let audio_size = audio.and_then(|f| size(f, info));

    // The one yt-dlp will pick at each resolution: later ones replace earlier.
    let mut best: BTreeMap<u32, &Value> = BTreeMap::new();
    for f in formats.iter().filter(|f| has(f, "vcodec")) {
        if let Some(res) = resolution(f) {
            best.insert(res, f);
        }
    }
    let mut options: Vec<_> = best
        .iter()
        .rev()
        .map(|(&res, f)| {
            let sound = if has(f, "acodec") {
                Some(0)
            } else {
                audio_size.or(Some(0))
            };
            VideoOption {
                choice: Choice::Video {
                    res: Some(res),
                    label: label(f, res),
                },
                size: size(f, info).zip(sound).map(|(v, a)| v + a),
                fps: f["fps"]
                    .as_f64()
                    .map(|n| n.round() as u32)
                    .filter(|n| *n > 30),
            }
        })
        .collect();
    let only_audio = !formats.is_empty() && formats.iter().all(|f| f["vcodec"] == "none");
    if options.is_empty() && !only_audio {
        options.push(VideoOption {
            choice: Choice::Video {
                res: None,
                label: "Original".into(),
            },
            size: formats.last().and_then(|f| size(f, info)),
            fps: None,
        });
    }
    // Plain files say nothing about their codecs; assume there is sound.
    let silent = !formats.is_empty() && formats.iter().all(|f| f["acodec"] == "none");
    let original = pick_sound(formats, |_| true);
    Ok(Preview::Video {
        media: media(info, link),
        options,
        audio: if silent {
            Vec::new()
        } else {
            let small = pick_sound(formats, |f| {
                codec(f) == "Opus" && kbps(f).is_some_and(|k| k <= 80)
            });
            let aac = pick_sound(formats, |f| codec(f) == "AAC");
            audio_options(
                info["duration"].as_f64(),
                original.map(|f| (f, size(f, info))),
                aac.map(|f| (f, size(f, info))),
                small.map(|f| (f, size(f, info))),
            )
        },
        source: original.map(|f| Source {
            codec: codec(f),
            kbps: kbps(f),
            hertz: f["asr"].as_f64().map(|n| n as u32),
        }),
        live: info["is_live"] == true,
    })
}

/// For links that were not looked at one by one.
pub fn standard_options() -> Vec<VideoOption> {
    let option = |res, label: &str| VideoOption {
        choice: Choice::Video {
            res,
            label: label.into(),
        },
        size: None,
        fps: None,
    };
    vec![
        option(None, "Best"),
        option(Some(2160), "4K"),
        option(Some(1440), "1440p"),
        option(Some(1080), "1080p"),
        option(Some(720), "720p"),
        option(Some(480), "480p"),
    ]
}

type Found<'a> = Option<(&'a Value, Option<u64>)>;

/// Every sound format on offer, best first. Without a source, as for playlists,
/// it is the same list without numbers.
pub fn audio_options(
    seconds: Option<f64>,
    original: Found,
    aac: Found,
    small: Found,
) -> Vec<AudioOption> {
    let option = |format, label: &str, size, kbps, copied| AudioOption {
        choice: Choice::Audio {
            format,
            label: label.into(),
        },
        size,
        kbps,
        copied,
    };
    let at_rate = |k: u32| seconds.map(|s| (s * f64::from(k) * 125.0) as u64);
    let source = original.map(|(f, _)| codec(f));
    let (size, rate) = original.map_or((None, None), |(f, size)| (size, kbps(f)));
    let hertz = original
        .and_then(|(f, _)| f["asr"].as_f64())
        .unwrap_or(48_000.0);
    // Stereo at 16 bits per sample.
    let wav = seconds.map(|s| (s * hertz * 4.0) as u64);

    let mut list = Vec::new();
    match source.as_deref() {
        None => list.push(option(Sound::Original, "Original", None, None, true)),
        Some(name @ ("Opus" | "AAC" | "MP3" | "FLAC" | "Vorbis")) => {
            let label = if name == "AAC" { "M4A" } else { name };
            list.push(option(Sound::Original, label, size, rate, true));
        }
        Some(_) => list.push(option(Sound::Original, "Original", size, rate, true)),
    }
    list.push(option(Sound::Wav, "WAV", wav, None, false));
    // Music usually packs to a bit over half.
    list.push(option(
        Sound::Flac,
        "FLAC",
        wav.map(|n| n * 11 / 20),
        None,
        false,
    ));
    match (source.as_deref(), aac) {
        (Some("AAC"), _) => {}
        (_, Some((f, size))) => list.push(option(Sound::M4a, "M4A", size, kbps(f), true)),
        (None, None) => list.push(option(Sound::M4a, "M4A", None, None, false)),
        (_, None) => list.push(option(Sound::M4a, "M4A", at_rate(192), Some(192), false)),
    }
    if source.as_deref() != Some("Opus") {
        let kbps = source.is_some().then_some(160);
        list.push(option(
            Sound::Opus,
            "Opus",
            kbps.and_then(at_rate),
            kbps,
            false,
        ));
    }
    for (format, k) in [
        (Sound::Mp3320, 320),
        (Sound::Mp3192, 192),
        (Sound::Mp3128, 128),
    ] {
        list.push(option(
            format,
            &format!("MP3 {k}"),
            at_rate(k),
            Some(k),
            false,
        ));
    }
    if let Some((f, size)) = small.filter(|(f, _)| kbps(f) != rate) {
        list.push(option(Sound::OpusSmall, "Opus small", size, kbps(f), true));
    }
    list
}

/// The sound-only format yt-dlp would take by itself, among stereo ones.
fn pick_sound(formats: &[Value], wanted: impl Fn(&Value) -> bool) -> Option<&Value> {
    let rank = |f: &Value| {
        let codec = match codec(f).as_str() {
            "FLAC" => 5,
            "Opus" => 4,
            "Vorbis" => 3,
            "AAC" => 2,
            "MP3" => 1,
            _ => 0,
        };
        let number = |k: &str| f[k].as_f64().unwrap_or(-1.0);
        // Volume-levelled copies ("-drc") are never the original.
        let levelled = f["format_id"].as_str().is_some_and(|i| i.ends_with("-drc"));
        (
            !levelled,
            number("language_preference"),
            number("quality"),
            codec,
            number("abr"),
        )
    };
    formats
        .iter()
        .filter(|f| has(f, "acodec") && !has(f, "vcodec"))
        .filter(|f| f["audio_channels"].as_u64().is_none_or(|c| c <= 2))
        .filter(|f| wanted(f))
        .max_by(|a, b| {
            rank(a)
                .partial_cmp(&rank(b))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn codec(f: &Value) -> String {
    let c = f["acodec"].as_str().unwrap_or("").to_ascii_lowercase();
    match c.as_str() {
        "opus" => "Opus".into(),
        "vorbis" => "Vorbis".into(),
        "flac" => "FLAC".into(),
        "mp3" => "MP3".into(),
        c if c.starts_with("mp4a.40.34") => "MP3".into(),
        c if c.starts_with("mp4a") || c.starts_with("aac") => "AAC".into(),
        c => c.to_ascii_uppercase(),
    }
}

fn kbps(f: &Value) -> Option<u32> {
    let rate = f["abr"].as_f64().or(f["tbr"].as_f64())?;
    Some(rate.round() as u32).filter(|n| *n > 0)
}

/// Channels list their tabs as playlists inside a playlist.
fn collect_entries(info: &Value, out: &mut Vec<Media>) {
    for e in info["entries"].as_array().into_iter().flatten() {
        if e["entries"].is_array() {
            collect_entries(e, out);
        } else if let Some(url) = text(e, &["url", "webpage_url"]) {
            out.push(media(e, &url));
        }
    }
}

fn media(info: &Value, link: &str) -> Media {
    Media {
        url: text(info, &["webpage_url"]).unwrap_or_else(|| link.into()),
        title: text(info, &["title"]),
        channel: text(info, &["channel", "uploader"]),
        thumbnail: thumbnail(info),
        duration: info["duration"].as_f64(),
    }
}

/// Big enough to look sharp, without fetching a 4K picture for a small box.
fn thumbnail(info: &Value) -> Option<String> {
    let list = info["thumbnails"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let wide_enough = list
        .iter()
        .filter(|t| t["width"].as_u64().is_some_and(|w| w >= 640))
        .min_by_key(|t| t["width"].as_u64());
    wide_enough
        .and_then(|t| text(t, &["url"]))
        .or_else(|| text(info, &["thumbnail"]))
        .or_else(|| list.last().and_then(|t| text(t, &["url"])))
        .map(|u| u.replacen("http://", "https://", 1))
}

fn text(v: &Value, keys: &[&str]) -> Option<String> {
    keys.iter()
        .filter_map(|k| v[k].as_str())
        .find(|s| !s.trim().is_empty())
        .map(str::to_owned)
}

fn has(format: &Value, codec: &str) -> bool {
    format[codec].as_str().is_some_and(|c| c != "none")
}

/// yt-dlp's `res`: the shorter side, so portrait videos compare correctly.
fn resolution(f: &Value) -> Option<u32> {
    let (w, h) = (f["width"].as_u64(), f["height"].as_u64());
    match (w, h) {
        (Some(w), Some(h)) => Some(w.min(h) as u32),
        _ => h.map(|h| h as u32),
    }
}

/// The site's own name when it has one: a 1920×800 film is still "1080p".
fn label(f: &Value, res: u32) -> String {
    let digits = f["format_note"]
        .as_str()
        .and_then(|n| n.split_once('p'))
        .and_then(|(d, _)| d.parse::<u32>().ok())
        .unwrap_or(res);
    match digits {
        4320 => "8K".into(),
        2160 => "4K".into(),
        n => format!("{n}p"),
    }
}

fn size(f: &Value, info: &Value) -> Option<u64> {
    let known = ["filesize", "filesize_approx"]
        .iter()
        .find_map(|k| f[k].as_f64());
    known
        .or_else(|| Some(f["tbr"].as_f64()? * 125.0 * info["duration"].as_f64()?))
        .map(|n| n as u64)
        .filter(|n| *n > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn labels(p: &Preview) -> Vec<(String, Option<u64>)> {
        let (Preview::Video { options, .. } | Preview::Playlist { options, .. }) = p;
        options
            .iter()
            .map(|o| match &o.choice {
                Choice::Video { label, .. } => (label.clone(), o.size),
                other => panic!("{other:?}"),
            })
            .collect()
    }

    fn film() -> Value {
        json!({
            "webpage_url": "https://x/v", "title": "Film", "uploader": "Me", "duration": 100,
            "thumbnails": [{"url": "http://t/s.jpg", "width": 120}, {"url": "http://t/m.jpg", "width": 640},
                           {"url": "http://t/l.jpg", "width": 3000}],
            "formats": [
                {"format_id": "sb", "vcodec": "none", "acodec": "none", "height": 90},
                {"format_id": "a", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 128, "asr": 44100, "filesize": 10},
                {"format_id": "o", "vcodec": "none", "acodec": "opus", "abr": 160.4, "asr": 48000, "filesize": 20},
                {"format_id": "h", "vcodec": "avc1.64", "acodec": "none", "width": 1920, "height": 800,
                 "format_note": "1080p", "fps": 24, "filesize": 500},
                {"format_id": "v", "vcodec": "av01.0", "acodec": "none", "width": 1920, "height": 800,
                 "format_note": "1080p", "fps": 24, "filesize": 300},
                {"format_id": "4", "vcodec": "vp9", "acodec": "none", "width": 3840, "height": 2160,
                 "format_note": "2160p60", "fps": 60, "tbr": 8}
            ]
        })
    }

    #[test]
    fn offers_what_exists_with_sizes() {
        let p = parse(&film(), "l").unwrap();
        // 8 kbit/s for 100 s is 100 000 bytes; sound is the last one listed.
        assert_eq!(
            labels(&p),
            [("4K".into(), Some(100_020)), ("1080p".into(), Some(320))]
        );
        let Preview::Video { media, options, .. } = p else {
            panic!()
        };
        assert_eq!(options[0].fps, Some(60));
        assert_eq!(
            options[1].choice,
            Choice::Video {
                res: Some(800),
                label: "1080p".into()
            }
        );
        assert_eq!(media.thumbnail.as_deref(), Some("https://t/m.jpg"));
    }

    #[test]
    fn portrait_uses_the_short_side() {
        let v = json!({"formats": [{"vcodec": "avc1", "acodec": "mp4a", "width": 1080, "height": 1920}]});
        assert_eq!(labels(&parse(&v, "l").unwrap())[0].0, "1080p");
    }

    #[test]
    fn plain_files_and_audio_only() {
        let v = json!({"title": "clip", "formats": [{"format_id": "0", "url": "u"}]});
        assert_eq!(
            labels(&parse(&v, "l").unwrap()),
            [("Original".into(), None)]
        );
        let v = json!({"formats": [{"vcodec": "none", "acodec": "mp3"}]});
        let Preview::Video {
            options,
            audio,
            media,
            ..
        } = parse(&v, "link").unwrap()
        else {
            panic!()
        };
        assert!(options.is_empty() && !audio.is_empty());
        assert_eq!(media.url, "link");
    }

    #[test]
    fn nested_playlists_are_flattened() {
        let v = json!({"_type": "playlist", "title": "Ch", "entries": [
            {"entries": [{"url": "u1", "title": "a"}]}, {"entries": [{"url": "u2"}, {"title": "no link"}]}]});
        let Preview::Playlist { entries, .. } = parse(&v, "l").unwrap() else {
            panic!()
        };
        assert_eq!(
            entries.iter().map(|e| e.url.as_str()).collect::<Vec<_>>(),
            ["u1", "u2"]
        );
        assert!(parse(&json!({"entries": []}), "l").is_err());
    }

    fn sounds(p: &Preview) -> Vec<(String, Option<u64>, bool)> {
        let (Preview::Video { audio, .. } | Preview::Playlist { audio, .. }) = p;
        let name = |c: &Choice| match c {
            Choice::Audio { label, .. } => label.clone(),
            other => panic!("{other:?}"),
        };
        audio
            .iter()
            .map(|a| (name(&a.choice), a.size, a.copied))
            .collect()
    }

    #[test]
    fn sound_starts_from_what_the_site_has() {
        let p = parse(&film(), "l").unwrap();
        let s = sounds(&p);
        assert_eq!(s[0], ("Opus".into(), Some(20), true));
        // 100 s of 48 kHz stereo at 16 bits.
        assert_eq!(s[1], ("WAV".into(), Some(19_200_000), false));
        assert_eq!(s[3], ("M4A".into(), Some(10), true));
        assert_eq!(s[4], ("MP3 320".into(), Some(4_000_000), false));
        assert_eq!(s.iter().filter(|s| s.0 == "Opus").count(), 1);
        let Preview::Video { source, .. } = p else {
            panic!()
        };
        let source = source.unwrap();
        assert_eq!(
            (source.codec.as_str(), source.kbps, source.hertz),
            ("Opus", Some(160), Some(48_000))
        );
    }

    #[test]
    fn surround_and_levelled_sound_are_passed_over() {
        let v = json!({"duration": 10, "formats": [
            {"format_id": "140", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 129, "audio_channels": 2, "quality": 3},
            {"format_id": "140-drc", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 130, "audio_channels": 2, "quality": 3},
            {"format_id": "258", "vcodec": "none", "acodec": "mp4a.40.2", "abr": 388, "audio_channels": 6, "quality": 4}]});
        let Preview::Video { source, audio, .. } = parse(&v, "l").unwrap() else {
            panic!()
        };
        assert_eq!(source.unwrap().kbps, Some(129));
        // AAC is the original here, so Opus is offered as a conversion.
        assert!(audio.iter().any(|a| !a.copied
            && matches!(
                a.choice,
                Choice::Audio {
                    format: Sound::Opus,
                    ..
                }
            )));
        let list = parse(&json!({"entries": [{"url": "u"}]}), "l").unwrap();
        assert_eq!(sounds(&list).len(), 8);
        let mute = json!({"formats": [{"vcodec": "avc1", "acodec": "none", "height": 720}]});
        assert!(sounds(&parse(&mute, "l").unwrap()).is_empty());
    }
}
