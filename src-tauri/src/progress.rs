//! Reads the lines we ask yt-dlp to print and turns them into one overall
//! progress. Picture and sound are separate files, so its own percentage runs
//! from 0 to 100 twice.

use serde::Deserialize;
use serde_json::Value;

pub const TEMPLATES: [&str; 8] = [
    "--print",
    "before_dl:@start %(.{title,channel,uploader,thumbnail,duration,filesize,filesize_approx,requested_formats})j",
    "--print",
    "after_move:@done %(.{filepath,title})j",
    "--progress-template",
    "download:@part %(progress.{status,downloaded_bytes,total_bytes,total_bytes_estimate,speed,eta})j",
    "--progress-template",
    "postprocess:@finishing",
];

#[derive(Debug, PartialEq)]
pub enum Line {
    Start(Value),
    Progress(Snapshot),
    /// From our own separating process, which knows its progress itself.
    Separating(Snapshot),
    Finishing,
    Done {
        file: String,
        title: Option<String>,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, Deserialize)]
pub struct Snapshot {
    /// 0 to 1 over all parts.
    pub fraction: f64,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: Option<f64>,
    pub eta: Option<f64>,
}

#[derive(Default)]
pub struct Tracker {
    /// Expected size of each part, in download order.
    sizes: Vec<Option<f64>>,
    finished: usize,
    finished_bytes: f64,
    last: f64,
}

#[derive(Deserialize)]
struct Part {
    status: Option<String>,
    downloaded_bytes: Option<f64>,
    total_bytes: Option<f64>,
    total_bytes_estimate: Option<f64>,
    speed: Option<f64>,
    eta: Option<f64>,
}

impl Tracker {
    pub fn read(&mut self, line: &str) -> Option<Line> {
        let (tag, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
        match tag {
            "@start" => {
                let info: Value = serde_json::from_str(rest).ok()?;
                let size = |v: &Value| {
                    ["filesize", "filesize_approx"]
                        .iter()
                        .find_map(|k| v[k].as_f64())
                };
                self.sizes = match info["requested_formats"].as_array() {
                    Some(parts) => parts.iter().map(size).collect(),
                    None => vec![size(&info)],
                };
                Some(Line::Start(info))
            }
            "@part" => Some(Line::Progress(self.part(serde_json::from_str(rest).ok()?))),
            "@model" => Some(Line::Progress(serde_json::from_str(rest).ok()?)),
            "@separate" => Some(Line::Separating(serde_json::from_str(rest).ok()?)),
            "@finishing" => Some(Line::Finishing),
            "@done" => {
                let info: Value = serde_json::from_str(rest).ok()?;
                Some(Line::Done {
                    file: info["filepath"].as_str()?.to_owned(),
                    title: info["title"].as_str().map(str::to_owned),
                })
            }
            _ => None,
        }
    }

    fn part(&mut self, p: Part) -> Snapshot {
        let got = p.downloaded_bytes.unwrap_or(0.0);
        let size = p.total_bytes.or(p.total_bytes_estimate);
        let here = size
            .filter(|s| *s > 0.0)
            .map_or(0.0, |s| (got / s).min(1.0));
        let count = self.sizes.len().max(self.finished + 1) as f64;

        // Weigh parts by size when every size is known, otherwise equally.
        let known: Option<f64> = self.sizes.iter().copied().sum();
        let known = known.filter(|t| *t > 0.0 && self.finished < self.sizes.len());
        let fraction = match known {
            Some(total) => (self.finished_bytes + got) / total,
            None => (self.finished as f64 + here) / count,
        };
        // Estimates get corrected on the way; the picture must not go back.
        self.last = fraction.clamp(self.last, 1.0);
        let downloaded = self.finished_bytes + got;

        let done = p.status.as_deref() == Some("finished");
        if done {
            self.finished += 1;
            self.finished_bytes += size.unwrap_or(got);
        }
        let single = count == 1.0;
        Snapshot {
            fraction: self.last,
            downloaded: downloaded as u64,
            total: known
                .or(if single { size } else { None })
                .map(|t| t.max(downloaded) as u64),
            speed: p.speed.filter(|_| !done),
            // yt-dlp's estimate covers the current file; ours covers them all.
            eta: match (known, p.speed) {
                (Some(t), Some(s)) if s > 0.0 && !done => Some(((t - downloaded) / s).max(0.0)),
                _ => p.eta.filter(|_| single && !done),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(t: &mut Tracker, json: &str) -> Snapshot {
        match t.read(&format!("@part {json}")) {
            Some(Line::Progress(s)) => s,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn picture_and_sound_make_one_progress() {
        let mut t = Tracker::default();
        t.read(r#"@start {"requested_formats": [{"filesize": 900}, {"filesize_approx": 100}]}"#)
            .unwrap();
        let s = part(
            &mut t,
            r#"{"status":"downloading","downloaded_bytes":450,"total_bytes":900,"speed":50.0}"#,
        );
        assert_eq!((s.fraction, s.total, s.eta), (0.45, Some(1000), Some(11.0)));
        part(
            &mut t,
            r#"{"status":"finished","downloaded_bytes":900,"total_bytes":900}"#,
        );
        let s = part(
            &mut t,
            r#"{"status":"downloading","downloaded_bytes":50,"total_bytes":100}"#,
        );
        assert_eq!((s.fraction, s.downloaded), (0.95, 950));
    }

    #[test]
    fn unknown_sizes_count_equally_and_never_go_back() {
        let mut t = Tracker::default();
        t.read(r#"@start {"requested_formats": [{}, {"filesize": 10}]}"#)
            .unwrap();
        assert_eq!(
            part(
                &mut t,
                r#"{"downloaded_bytes":50,"total_bytes_estimate":100.0}"#
            )
            .fraction,
            0.25
        );
        assert_eq!(
            part(
                &mut t,
                r#"{"downloaded_bytes":60,"total_bytes_estimate":600.0}"#
            )
            .fraction,
            0.25
        );
        assert_eq!(
            part(&mut t, r#"{"status":"finished","downloaded_bytes":600}"#).total,
            None
        );
        assert_eq!(
            part(&mut t, r#"{"downloaded_bytes":5,"total_bytes":10}"#).fraction,
            0.75
        );
    }

    #[test]
    fn other_output_is_ignored() {
        let mut t = Tracker::default();
        assert_eq!(t.read("[youtube] abc: Downloading webpage"), None);
        assert_eq!(t.read("@part not json"), None);
        assert_eq!(
            t.read(r#"@done {"filepath": "/a/\u5f71.mp4", "title": null}"#),
            Some(Line::Done {
                file: "/a/影.mp4".into(),
                title: None
            })
        );
    }
}
