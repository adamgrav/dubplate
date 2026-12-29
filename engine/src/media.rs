//! Folder discovery and read-only audio metadata, independent of any desktop toolkit.
use crate::tools::{self, Cancel};
use anyhow::{Context, Result, ensure};
use lofty::{
    config::ParseOptions,
    file::{AudioFile, FileType, TaggedFileExt},
    probe::Probe,
    tag::{ItemKey, TagType},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

mod fidelity;
pub use fidelity::Fidelity;

pub type Tags = BTreeMap<String, Vec<String>>;

pub fn value<'a>(tags: &'a Tags, key: &str) -> &'a str {
    tags.get(key)
        .and_then(|v| v.first())
        .map(String::as_str)
        .unwrap_or_default()
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn demuxer(path: &Path) -> Option<&'static str> {
    Some(match extension(path).as_str() {
        "flac" => "flac",
        "mp3" => "mp3",
        "wav" | "wave" => "wav",
        "aif" | "aiff" | "aifc" => "aiff",
        "ogg" | "opus" | "oga" => "ogg",
        "m4a" | "m4b" | "mp4" | "alac" => "mov",
        "aac" => "aac",
        "wv" => "wv",
        "ape" => "ape",
        _ => return None,
    })
}

/// Natural order shared by folder discovery, the browser and the filename
/// column. Numeric runs can be longer than a machine integer. Break ties
/// (case or padding) by the original bytes so different listings agree.
pub fn filename_order(a: &std::ffi::OsStr, b: &std::ffi::OsStr) -> std::cmp::Ordering {
    fn number<'a>(input: &mut &'a str) -> &'a str {
        let n = input.bytes().take_while(u8::is_ascii_digit).count();
        let (digits, rest) = input.split_at(n);
        *input = rest;
        digits.trim_start_matches('0')
    }
    let left = a.to_string_lossy();
    let right = b.to_string_lossy();
    let (mut x, mut y) = (left.as_ref(), right.as_ref());
    while let (Some(c), Some(d)) = (x.chars().next(), y.chars().next()) {
        let order = if c.is_ascii_digit() && d.is_ascii_digit() {
            let i = number(&mut x);
            let j = number(&mut y);
            i.len().cmp(&j.len()).then_with(|| i.cmp(j))
        } else {
            x = &x[c.len_utf8()..];
            y = &y[d.len_utf8()..];
            if c.is_ascii() && d.is_ascii() {
                c.to_ascii_lowercase().cmp(&d.to_ascii_lowercase())
            } else {
                c.to_lowercase().cmp(d.to_lowercase())
            }
        };
        if !order.is_eq() {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

pub fn discover(
    paths: &[PathBuf],
    recursive: bool,
    cancel: &Cancel,
    mut visit: impl FnMut(Result<PathBuf>),
) {
    let mut seen = HashSet::new();
    for root in paths {
        if cancel.cancelled() {
            return;
        }
        let walk = WalkDir::new(root)
            .max_depth(if recursive { usize::MAX } else { 1 })
            .follow_root_links(false)
            .follow_links(false)
            .sort_by(|a, b| {
                b.file_type()
                    .is_dir()
                    .cmp(&a.file_type().is_dir())
                    .then_with(|| filename_order(a.file_name(), b.file_name()))
            })
            .into_iter()
            .filter_entry(|e| e.depth() == 0 || !e.file_name().to_string_lossy().starts_with('.'));
        for entry in walk {
            if cancel.cancelled() {
                return;
            }
            match entry {
                Ok(e) if e.file_type().is_file() && demuxer(e.path()).is_some() => {
                    let path = e.into_path();
                    if seen.insert(path.clone()) {
                        visit(Ok(path));
                    }
                }
                Ok(e) if e.depth() == 0 && !e.file_type().is_dir() => visit(Err(anyhow::anyhow!(
                    "Skipped unsupported file or link: {}",
                    e.path().display()
                ))),
                Err(error) => visit(Err(error.into())),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Stamp {
    pub device: u64,
    pub inode: u64,
    pub size: u64,
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}
impl Stamp {
    #[cfg(windows)]
    fn inspect(path: &Path) -> Result<(Self, fs::Metadata)> {
        crate::windows::stamp(path)
    }
    #[cfg(unix)]
    fn inspect(path: &Path) -> Result<(Self, fs::Metadata)> {
        use std::os::unix::fs::MetadataExt;
        let meta = fs::symlink_metadata(path)
            .with_context(|| format!("Cannot inspect {}", path.display()))?;
        ensure!(meta.is_file(), "Expected a regular file, links are skipped");
        let stamp = Self {
            device: meta.dev(),
            inode: meta.ino(),
            size: meta.len(),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        };
        Ok((stamp, meta))
    }
    pub fn read(path: &Path) -> Result<Self> {
        Self::inspect(path).map(|(stamp, _)| stamp)
    }
    pub(crate) fn checked_metadata(&self, path: &Path) -> Result<fs::Metadata> {
        let (current, meta) = Self::inspect(path)?;
        ensure!(
            *self == current,
            "The file changed on disk. Reload before continuing."
        );
        Ok(meta)
    }
    pub fn check(&self, path: &Path) -> Result<()> {
        self.checked_metadata(path).map(drop)
    }
}

#[derive(Clone, Debug)]
pub struct Track {
    pub path: PathBuf,
    pub stamp: Stamp,
    pub codec: String,
    pub tag_types: Vec<String>,
    /// A fallback parser can expose useful information without owning the source format.
    pub read_only_reason: Option<String>,
    pub tags: Tags,
    pub channels: u16,
    pub channel_layout: Option<String>,
    pub rate: u32,
    pub bits: u16,
    pub duration: f64,
    pub kbps: u32,
}

impl Track {
    pub fn title(&self) -> &str {
        let t = value(&self.tags, "TITLE");
        if !t.is_empty() {
            return t;
        }
        self.path
            .file_stem()
            .and_then(|v| v.to_str())
            .unwrap_or("Untitled")
    }
    pub fn get(&self, key: &str) -> &str {
        value(&self.tags, key)
    }
    pub fn format(&self) -> String {
        let mut s = format!("{} · {} kHz", self.codec, self.rate as f64 / 1000.);
        if self.bits > 0 {
            s.push_str(&format!(" · {} bit", self.bits))
        }
        if self.channels > 2
            && let Some(layout) = &self.channel_layout
        {
            s.push_str(&format!(" · {layout}"));
        }
        s
    }
}

pub(crate) fn key(k: ItemKey) -> String {
    match k {
        ItemKey::Year => return "DATE".into(),
        ItemKey::IntegerBpm => return "BPM".into(),
        ItemKey::ComposerSortOrder => return "COMPOSERSORT".into(),
        _ => {}
    }
    k.map_key(TagType::VorbisComments)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{k:?}").to_ascii_uppercase())
}

fn display_file_type(ty: FileType) -> &'static str {
    match ty {
        FileType::Wav => "WAV",
        FileType::Flac => "FLAC",
        FileType::Mpeg => "MP3",
        FileType::Vorbis => "Vorbis",
        FileType::Opus => "Opus",
        FileType::Aiff => "AIFF",
        FileType::Aac => "AAC",
        FileType::Mp4 => "M4A",
        FileType::WavPack => "WavPack",
        FileType::Ape => "APE",
        _ => "Audio",
    }
}

#[derive(Deserialize, Debug)]
pub struct StreamInfo {
    #[serde(default)]
    pub sample_fmt: String,
    #[serde(default)]
    pub codec_name: String,
    #[serde(default)]
    pub sample_rate: String,
    #[serde(default)]
    pub channels: u16,
    pub channel_layout: Option<String>,
    #[serde(default)]
    pub bits_per_raw_sample: Option<String>,
    #[serde(default)]
    pub bits_per_sample: u16,
    pub duration: Option<String>,
    pub bit_rate: Option<String>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
}
#[derive(Deserialize, Debug)]
pub struct ContainerInfo {
    pub duration: Option<String>,
    pub bit_rate: Option<String>,
    #[serde(default)]
    pub tags: BTreeMap<String, String>,
}
#[derive(Deserialize, Debug)]
pub struct ProbeInfo {
    pub streams: Vec<StreamInfo>,
    pub format: ContainerInfo,
}
impl ProbeInfo {
    pub fn audio(&self) -> &StreamInfo {
        &self.streams[0]
    }
    pub fn seconds(&self) -> f64 {
        self.audio()
            .duration
            .as_deref()
            .or(self.format.duration.as_deref())
            .and_then(|v| v.parse().ok())
            .unwrap_or(0.)
    }
    pub fn rate(&self) -> u32 {
        self.audio().sample_rate.parse().unwrap_or_default()
    }
    pub fn depth(&self) -> u16 {
        self.audio()
            .bits_per_raw_sample
            .as_deref()
            .and_then(|s| s.parse().ok())
            .unwrap_or(self.audio().bits_per_sample)
    }
}

pub fn probe(path: &Path, cancel: &Cancel) -> Result<ProbeInfo> {
    let mut cmd = tools::command("ffprobe");
    tools::input(&mut cmd, path)?;
    cmd.args(["-select_streams","a","-show_entries",
        "stream=codec_name,sample_fmt,sample_rate,channels,channel_layout,bits_per_raw_sample,bits_per_sample,duration,bit_rate:format=duration,bit_rate:format_tags:stream_tags",
        "-of","json"]);
    let info: ProbeInfo =
        serde_json::from_slice(&tools::output(&mut cmd, cancel, 4 * 1024 * 1024)?)?;
    ensure!(!info.streams.is_empty(), "No audio stream");
    ensure!(
        (1000..=768000).contains(&info.rate()) && (1..=64).contains(&info.audio().channels),
        "Unsupported sample rate or channel count"
    );
    Ok(info)
}

// Raw AAC has no duration header. A bitrate estimate can be far off for a
// variable-rate recording. Sum packet ticks in the demuxer's time base, then
// convert once so rounding errors do not accumulate on long tracks.
fn adts_timeline(track: &mut Track, cancel: &Cancel) -> Result<()> {
    use std::{io::BufRead, time::Duration};

    let mut cmd = tools::command("ffprobe");
    tools::input(&mut cmd, &track.path)?;
    cmd.args([
        "-select_streams",
        "a:0",
        "-show_entries",
        "packet=duration:stream=time_base,sample_rate,channels,channel_layout",
        "-of",
        "default=noprint_wrappers=1",
    ]);
    tools::stream(&mut cmd, cancel, Duration::from_secs(300), |mut input| {
        let mut line = String::new();
        let mut ticks = 0u64;
        let mut base = None;
        loop {
            cancel.check()?;
            line.clear();
            if input.read_line(&mut line)? == 0 {
                break;
            }
            match line.trim_end().split_once('=') {
                Some(("duration", v)) => {
                    let n = v.parse::<u64>().context("Missing AAC packet duration")?;
                    ensure!(n > 0, "Empty AAC packet");
                    ticks = ticks.checked_add(n).context("AAC duration overflow")?;
                }
                Some(("time_base", v)) => {
                    let (a, b) = v.split_once('/').context("Missing AAC time base")?;
                    base = Some(f64::from(a.parse::<u32>()?) / f64::from(b.parse::<u32>()?));
                }
                Some(("sample_rate", v)) => track.rate = v.parse()?,
                Some(("channels", v)) => track.channels = v.parse()?,
                Some(("channel_layout", v)) => track.channel_layout = Some(v.into()),
                _ => {}
            }
        }
        track.duration = ticks as f64 * base.context("Missing AAC time base")?;
        track.kbps = (track.stamp.size as f64 * 8. / (track.duration * 1000.)).round() as u32;
        Ok(())
    })
}

pub fn read(path: &Path, cancel: &Cancel) -> Result<Track> {
    cancel.check()?;
    let adts = demuxer(path).context("Unsupported file extension")? == "aac";
    let stamp = Stamp::read(path)?;
    let mut track = match read_tags(path, stamp, cancel, adts) {
        Ok(track) => track,
        Err(e) => {
            cancel.check()?;
            read_probe(path, stamp, cancel, &e)
                .with_context(|| format!("Cannot read metadata ({e}) or probe audio"))?
        }
    };
    if adts {
        adts_timeline(&mut track, cancel)?;
    }
    ensure!(
        (1000..=768000).contains(&track.rate) && (1..=64).contains(&track.channels),
        "Invalid audio properties"
    );
    ensure!(
        track.duration.is_finite() && track.duration > 0.,
        "Cannot determine track duration"
    );
    stamp.check(path)?;
    Ok(track)
}

fn read_probe(path: &Path, stamp: Stamp, cancel: &Cancel, reason: &anyhow::Error) -> Result<Track> {
    let detail = probe(path, cancel)?;
    let mut tags = Tags::new();
    for (name, v) in detail.format.tags.iter().chain(detail.audio().tags.iter()) {
        let key = name.to_ascii_uppercase();
        let k = match key.as_str() {
            "ALBUM_ARTIST" => "ALBUMARTIST",
            "TRACK" | "DISC" => {
                let (number, total) = if key == "TRACK" {
                    ("TRACKNUMBER", "TRACKTOTAL")
                } else {
                    ("DISCNUMBER", "DISCTOTAL")
                };
                let (n, sum) = v
                    .split_once('/')
                    .map_or((v.as_str(), None), |(n, t)| (n, Some(t)));
                tags.insert(number.into(), vec![n.into()]);
                if let Some(t) = sum {
                    tags.insert(total.into(), vec![t.into()]);
                }
                continue;
            }
            "LANGUAGE" | "HANDLER_NAME" | "VENDOR_ID" | "COMPATIBLE_BRANDS" | "MAJOR_BRAND"
            | "MINOR_VERSION" => continue,
            other => other,
        };
        tags.insert(k.to_owned(), vec![v.clone()]);
    }
    let mut track = Track {
        path: path.into(),
        stamp,
        codec: String::new(),
        tags,
        read_only_reason: Some(format!("Audio probe only. {reason}")),
        tag_types: vec!["FFprobe".into()],
        rate: 0,
        channels: 0,
        channel_layout: None,
        duration: 0.,
        kbps: 0,
        bits: 0,
    };
    update_from_probe(&mut track, &detail);
    Ok(track)
}

fn update_from_probe(track: &mut Track, detail: &ProbeInfo) {
    track.codec = match detail.audio().codec_name.as_str() {
        "vorbis" => "Vorbis".into(),
        "opus" => "Opus".into(),
        "wavpack" => "WavPack".into(),
        s if s.starts_with("pcm_") => match demuxer(&track.path) {
            Some("wav") => "WAV".into(),
            Some("aiff") => "AIFF".into(),
            _ => s.to_ascii_uppercase(),
        },
        codec => codec.to_ascii_uppercase(),
    };
    track.rate = detail.rate();
    track.duration = detail.seconds();
    track.bits = detail.depth();
    track.channels = detail.audio().channels;
    track.channel_layout = detail.audio().channel_layout.clone();
    track.kbps = detail
        .audio()
        .bit_rate
        .as_ref()
        .or(detail.format.bit_rate.as_ref())
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or_default()
        / 1000;
}

fn read_tags(path: &Path, stamp: Stamp, cancel: &Cancel, adts: bool) -> Result<Track> {
    let options = ParseOptions::new()
        .read_cover_art(false)
        .read_properties(!adts);
    let probe_file = Probe::open(path)?.options(options).guess_file_type()?;
    // Keep folder scans in process. Converting to TaggedFile erases the
    // distinction between AAC and ALAC, so retain it before conversion.
    let (file, mp4_codec) = if probe_file.file_type() == Some(FileType::Mp4) {
        let mp4 = lofty::mp4::Mp4File::read_from(&mut probe_file.into_inner(), options)?;
        let codec = mp4.properties().codec();
        (mp4.into(), codec)
    } else {
        (probe_file.read()?, None)
    };
    cancel.check()?;
    let props = file.properties();
    let mut tags = Tags::new();
    let mut types = vec![];
    // Prefer the primary metadata block. Do not combine shadow ID3v1 values with ID3v2.
    for t in file.tags() {
        types.push(format!("{:?}", t.tag_type()));
    }
    if let Some(tag) = file.primary_tag().or_else(|| file.first_tag()) {
        for item in tag.items() {
            if let Some(v) = item.value().text().or_else(|| item.value().locator()) {
                let list = tags.entry(key(item.key())).or_default();
                if item.key() == ItemKey::Year && !list.is_empty() {
                    continue;
                }
                list.push(v.to_string());
            }
        }
    }
    let mut read_only_reason = None;
    match file.file_type() {
        FileType::Flac | FileType::Opus | FileType::Vorbis => match crate::tag::native_fields(path)
        {
            Ok(raw) => tags = raw,
            Err(e) => read_only_reason = Some(e.to_string()),
        },
        FileType::Mpeg if file.primary_tag().is_some() => {
            match crate::tag::id3_fields(path, &mut tags) {
                Ok(version) => {
                    for ty in &mut types {
                        if ty == "Id3v2" {
                            *ty = format!("ID3v2.{version}");
                        }
                    }
                }
                Err(e) => read_only_reason = Some(e.to_string()),
            }
        }
        FileType::Mpeg if !types.is_empty() => {
            read_only_reason =
                Some("An older or secondary tag would be hidden by a new ID3v2 tag.".into())
        }
        FileType::Mp4 => {
            if let Err(e) = crate::tag::mp4_fields(path, &mut tags) {
                read_only_reason = Some(e.to_string());
            }
        }
        _ => {}
    }
    let mut track = Track {
        read_only_reason,
        path: path.into(),
        stamp,
        codec: mp4_codec
            .map(|v| format!("{v:?}"))
            .unwrap_or_else(|| display_file_type(file.file_type()).into()),
        tag_types: types,
        tags,
        channels: props.channels().unwrap_or(0) as u16,
        channel_layout: None,
        bits: props.bit_depth().unwrap_or(0) as u16,
        rate: props.sample_rate().unwrap_or(0),
        kbps: props
            .audio_bitrate()
            .or(props.overall_bitrate())
            .unwrap_or(0),
        duration: props.duration().as_secs_f64(),
    };
    if matches!(track.codec.as_str(), "AAC" | "MP3" | "Vorbis" | "Opus") {
        track.bits = 0;
    }
    if adts {
        return Ok(track);
    }
    if file.file_type() == FileType::Mp4 && mp4_codec.is_none()
        || track.duration <= 0.
        || !(1000..=768000).contains(&track.rate)
        || !(1..=64).contains(&track.channels)
    {
        update_from_probe(&mut track, &probe(path, cancel)?);
    } else if track.channels > 2 {
        // The channel count alone cannot distinguish side and rear speakers.
        // Leave the layout unknown if only the tag reader accepts the file.
        if let Ok(details) = probe(path, cancel) {
            track.channel_layout = details.audio().channel_layout.clone();
        }
        cancel.check()?;
    }
    Ok(track)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    use std::os::unix::fs::symlink as link_folder;
    /// Junctions need no special privileges, unlike symbolic links.
    #[cfg(windows)]
    fn link_folder(target: &Path, link: impl AsRef<Path>) -> std::io::Result<()> {
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link.as_ref())
            .arg(target)
            .stdout(std::process::Stdio::null())
            .status()?;
        assert!(status.success());
        Ok(())
    }
    #[test]
    fn track_names_follow_numeric_order_across_padding_case_and_long_runs() {
        let mut names = [
            "Écho 20",
            "01",
            "écho 9",
            "2",
            "000",
            "10",
            "02",
            "1",
            "002a",
            "1-10",
            "1-2",
            "100000000000000000000000000000",
        ];
        names.sort_by(|a, b| filename_order(a.as_ref(), b.as_ref()));
        assert_eq!(
            names,
            [
                "000",
                "01",
                "1",
                "1-2",
                "1-10",
                "02",
                "2",
                "002a",
                "10",
                "100000000000000000000000000000",
                "écho 9",
                "Écho 20"
            ]
        );
    }
    #[test]
    fn album_formats_and_tags() {
        for (file, codec) in [("01.flac", "FLAC"), ("03.m4a", "AAC"), ("04.mp3", "MP3")] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../target/samples")
                .join(file);
            let cancel = Cancel::default();
            let t = read(&path, &cancel).unwrap();
            assert_eq!(t.codec, codec);
            assert_eq!(t.rate, 48000);
            assert_eq!(t.get("ARTIST"), "North Pier");
            assert_eq!(t.get("ALBUM"), "Tidal Studies");
            assert!(t.duration > 18.);
            let other = probe(&path, &cancel).unwrap();
            assert!((other.seconds() - t.duration).abs() < 0.2);
        }
    }
    #[test]
    fn ffprobe_recovery_is_always_read_only() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples/01.flac");
        let reason = anyhow::anyhow!("Synthetic parser error");
        let t = read_probe(
            &path,
            Stamp::read(&path).unwrap(),
            &Cancel::default(),
            &reason,
        )
        .unwrap();
        assert_eq!(t.codec, "FLAC");
        assert_eq!(t.get("ARTIST"), "North Pier");
        assert_eq!(t.get("TRACKNUMBER"), "01");
        assert!(!crate::tag::supported(&t));
        assert!(
            t.read_only_reason
                .unwrap()
                .contains("Synthetic parser error")
        );
    }
    #[test]
    fn ignore_links_dotfiles_and_duplicates() {
        let d = tempfile::tempdir().unwrap();
        let sub = d.path().join("disc");
        fs::create_dir(&sub).unwrap();
        for name in ["file.FLAC", ".hidden.mp3", "disc/a.WAV", "other.md"] {
            fs::write(d.path().join(name), []).unwrap();
        }
        link_folder(d.path(), sub.join("loop")).unwrap();
        for (deep, expected) in [(true, 2), (false, 1)] {
            let mut found = Vec::new();
            discover(
                &[d.path().into(), d.path().into()],
                deep,
                &Cancel::default(),
                |r| found.push(r.unwrap()),
            );
            assert_eq!(found.len(), expected);
        }
        let cancel = Cancel::default();
        cancel.cancel();
        discover(&[d.path().into()], true, &cancel, |_| panic!("cancelled"));
    }
    #[test]
    fn discovery_skips_hidden_trees_and_rejects_a_link_as_the_root() {
        let dir = tempfile::tempdir().unwrap();
        let album = dir.path().join("album");
        let hidden = album.join(".staging");
        fs::create_dir_all(&hidden).unwrap();
        fs::write(hidden.join("draft.flac"), []).unwrap();
        fs::write(album.join("10.flac"), []).unwrap();
        fs::write(album.join("2.flac"), []).unwrap();
        let link = dir.path().join("alias");
        link_folder(&album, &link).unwrap();

        let mut files = Vec::new();
        discover(&[link, album.clone()], true, &Cancel::default(), |entry| {
            files.push(entry);
        });
        assert_eq!(files.len(), 3);
        assert!(files[0].is_err());
        assert_eq!(files[1].as_ref().unwrap(), &album.join("2.flac"));
        assert_eq!(files[2].as_ref().unwrap(), &album.join("10.flac"));
    }
    #[test]
    fn external_edits_are_detected() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("test.flac");
        fs::write(&p, b"bad").unwrap();
        let stamp = Stamp::read(&p).unwrap();
        assert!(read(&p, &Cancel::default()).is_err());
        fs::write(&p, b"changed").unwrap();
        assert!(stamp.check(&p).is_err());
    }
}
