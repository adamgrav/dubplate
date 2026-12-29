//! Non-destructive conversion with bounded memory. One source at a time.
//! FFmpeg writes only to a private temporary file, never the chosen final name.
use crate::{
    art,
    edit::{self, Patch},
    media::{self, Fidelity, Tags, Track},
    save::{Item, storage},
    tag,
    template::Template,
    tools::{self, Cancel},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tempfile::NamedTempFile;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    #[default]
    Aac,
    Opus,
    Mp3,
    Vorbis,
    Flac,
    Alac,
    Wav,
    Aiff,
    Adts,
}
pub const FORMATS: &[Format] = &[
    Format::Aac,
    Format::Opus,
    Format::Mp3,
    Format::Vorbis,
    Format::Flac,
    Format::Alac,
    Format::Wav,
    Format::Aiff,
    Format::Adts,
];
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Opus => "Opus",
            Self::Mp3 => "MP3",
            Self::Aac => "AAC · M4A",
            Self::Vorbis => "Vorbis",
            Self::Flac => "FLAC",
            Self::Alac => "ALAC",
            Self::Wav => "WAV",
            Self::Aiff => "AIFF",
            Self::Adts => "AAC · ADTS",
        }
    }
    pub fn extension(self) -> &'static str {
        match self {
            Self::Opus => "opus",
            Self::Mp3 => "mp3",
            Self::Aac | Self::Alac => "m4a",
            Self::Vorbis => "ogg",
            Self::Flac => "flac",
            Self::Wav => "wav",
            Self::Aiff => "aiff",
            Self::Adts => "aac",
        }
    }
    pub fn lossless(self) -> bool {
        matches!(self, Self::Flac | Self::Alac | Self::Aiff | Self::Wav)
    }
    pub fn tags(self) -> bool {
        !matches!(self, Self::Wav | Self::Aiff | Self::Adts)
    }
    pub fn rates(self) -> &'static [u32] {
        match self {
            Self::Opus => &[48000],
            Self::Mp3 => &[0, 32000, 44100, 48000],
            Self::Aac | Self::Adts => &[0, 32000, 44100, 48000, 88200, 96000],
            _ => &[0, 32000, 44100, 48000, 88200, 96000, 176400, 192000],
        }
    }
    pub fn choices(self) -> &'static [(u16, &'static str)] {
        match self {
            Self::Opus => &[
                (160, "160 kbps VBR"),
                (96, "96 kbps VBR"),
                (128, "128 kbps VBR"),
                (192, "192 kbps VBR"),
                (256, "256 kbps VBR"),
                (320, "320 kbps VBR"),
            ],
            Self::Mp3 => &[
                (0, "V0 · VBR"),
                (2, "V2 · VBR"),
                (128, "128 kbps"),
                (192, "192 kbps"),
                (256, "256 kbps"),
                (320, "320 kbps"),
            ],
            Self::Aac | Self::Adts => &[
                (256, "256 kbps"),
                (96, "96 kbps"),
                (128, "128 kbps"),
                (160, "160 kbps"),
                (192, "192 kbps"),
                (320, "320 kbps"),
            ],
            Self::Vorbis => &[
                (6, "Quality 6"),
                (3, "Quality 3"),
                (4, "Quality 4"),
                (5, "Quality 5"),
                (8, "Quality 8"),
                (10, "Quality 10"),
            ],
            Self::Flac | Self::Alac => {
                &[(0, "Auto · up to 24 bit"), (16, "16 bit"), (24, "24 bit")]
            }
            Self::Wav | Self::Aiff => &[
                (0, "Auto · up to 32 bit"),
                (16, "16 bit"),
                (24, "24 bit"),
                (32, "32 bit"),
            ],
        }
    }
    fn codec(self, bits: u16) -> String {
        match self {
            Self::Opus => "opus".into(),
            Self::Mp3 => "mp3".into(),
            Self::Aac | Self::Adts => "aac".into(),
            Self::Vorbis => "vorbis".into(),
            Self::Flac => "flac".into(),
            Self::Alac => "alac".into(),
            Self::Wav => format!("pcm_s{bits}le"),
            Self::Aiff => format!("pcm_s{bits}be"),
        }
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Metadata {
    #[default]
    WithArt,
    TagsOnly,
    AudioOnly,
}
impl Metadata {
    pub fn name(self) -> &'static str {
        match self {
            Self::WithArt => "Tags + artwork",
            Self::TagsOnly => "Tags only",
            Self::AudioOnly => "Audio only",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub format: Format,
    pub quality: u16,
    pub rate: u32,
    pub metadata: Metadata,
    pub template: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            format: Format::Aac,
            quality: 256,
            rate: 0,
            metadata: Metadata::WithArt,
            template: "{filename}".into(),
        }
    }
}
fn automatic_rate(format: Format, source: u32) -> Result<u32> {
    let rates: &[u32] = match format {
        // libvorbis accepts arbitrary rates through 200 kHz. Above that
        // resolve to a conventional rate in the same family.
        Format::Vorbis if source > 200_000 => &[176_400, 192_000],
        Format::Mp3 => &[8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000],
        Format::Aac | Format::Adts => &[
            7350, 8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 64000, 88200, 96000,
        ],
        _ => return Ok(source),
    };
    // Preserve native rates, including the 44.1 kHz family when reducing
    // high-resolution material. Never raise an unusual rate implicitly.
    let max = rates[rates.len() - 1];
    let limit = if source > max && source.is_multiple_of(44_100) {
        max / 48_000 * 44_100
    } else {
        source
    };
    rates
        .iter()
        .rev()
        .copied()
        .find(|r| *r <= limit)
        .context("Sample rate too low for this preset. Choose a rate explicitly.")
}

#[test]
fn automatic_rate_does_not_upsample_or_switch_44100_families() {
    for (format, source, expected) in [
        (Format::Mp3, 37_800, 32_000),
        (Format::Aac, 37_800, 32_000),
        (Format::Mp3, 88_200, 44_100),
        (Format::Aac, 88_200, 88_200),
        (Format::Aac, 176_400, 88_200),
        (Format::Adts, 192_000, 96_000),
        (Format::Flac, 37_800, 37_800),
        (Format::Vorbis, 200_000, 200_000),
        (Format::Vorbis, 352_800, 176_400),
        (Format::Vorbis, 384_000, 192_000),
    ] {
        assert_eq!(automatic_rate(format, source).unwrap(), expected);
    }
    assert!(automatic_rate(Format::Aac, 6_000).is_err());
}

impl Settings {
    pub fn switch(&mut self, format: Format) {
        let previously = self.format;
        self.format = format;
        self.quality = format.choices()[0].0;
        self.rate = format.rates()[0];
        if !format.tags() {
            self.metadata = Metadata::AudioOnly;
        } else if !previously.tags() {
            self.metadata = Metadata::WithArt;
        }
    }
    pub fn quality_name(&self) -> &'static str {
        self.format
            .choices()
            .iter()
            .find(|t| t.0 == self.quality)
            .map_or("Choose quality", |t| t.1)
    }
    /// Compare presets even when the destination or filename is invalid.
    /// Lossless compression ratios and quality-based VBR require an encode.
    pub fn estimated_size(&self, items: &[Item], cancel: &Cancel) -> Result<Option<u64>> {
        let mut sum = Some(0u64);
        for item in items {
            cancel.check()?;
            let t = &item.track;
            let (rate, bits) = self.resolved(t)?;
            let bytes = self.audio_size(t, rate, bits);
            sum = sum.zip(bytes).map(|(a, b)| a.saturating_add(b));
        }
        Ok(sum.filter(|_| !matches!(self.format, Format::Flac | Format::Alac)))
    }
    fn audio_size(&self, t: &Track, rate: u32, bits: u16) -> Option<u64> {
        if bits > 0 {
            Some((t.duration * rate as f64 * t.channels as f64 * f64::from(bits / 8)) as u64)
        } else if self.quality <= 10 {
            None
        } else {
            Some((t.duration * f64::from(self.quality) * 125.).round() as u64)
        }
    }
    /// Resolve the encoder's rate and integer depth for a source without
    /// opening a destination or preparing an export.
    pub fn resolved(&self, t: &Track) -> Result<(u32, u16)> {
        ensure!(
            self.format.choices().iter().any(|t| t.0 == self.quality)
                && self.format.rates().contains(&self.rate),
            "Invalid encoding preset"
        );
        ensure!(
            self.format.tags() || self.metadata == Metadata::AudioOnly,
            "Choose Audio only for {}",
            self.format.label()
        );
        let rate = if self.rate > 0 {
            self.rate
        } else {
            automatic_rate(self.format, t.rate)?
        };
        if t.channels > 2 {
            ensure!(
                self.format.lossless(),
                "Choose a lossless preset for multichannel audio"
            );
            let layout = t.channel_layout.as_deref().context(
                "Unknown speaker layout. Use Export copies to keep the original streams.",
            )?;
            // These encoders can substitute a different layout even when the
            // channel count and the interleaved samples stay the same.
            let supported = match self.format {
                Format::Alac => matches!(
                    layout,
                    "3.0" | "4.0" | "5.0" | "5.1" | "6.1(back)" | "7.1(wide)"
                ),
                Format::Aiff => {
                    !matches!(layout, "quad" | "5.0" | "5.1" | "7.1" | "7.1(wide-side)")
                }
                Format::Flac => t.channels <= 8,
                _ => true,
            };
            ensure!(
                supported,
                "{} cannot preserve the {layout} speaker layout. Choose WAV or export a copy.",
                self.format.label()
            );
        }
        // These are limits of the encoders used by our presets. libmp3lame
        // and native AAC can silently cap a request that exceeds the limit.
        let kbps = u32::from(self.quality);
        match self.format {
            Format::Opus if t.channels == 1 => {
                ensure!(kbps <= 256, "Mono Opus supports up to 256 kbps")
            }
            Format::Mp3 if self.quality > 9 => {
                let max = match rate {
                    ..=12000 => 64,
                    12001..=24000 => 160,
                    _ => 320,
                };
                ensure!(
                    kbps <= max,
                    "MP3 at {rate} Hz supports up to {max} kbps. Choose VBR or a higher sample rate."
                );
            }
            Format::Aac | Format::Adts => {
                // At most 6144 bits per channel per 1024-sample AAC frame.
                let max = 6 * rate * u32::from(t.channels) / 1000;
                ensure!(
                    kbps <= max,
                    "AAC at {rate} Hz supports up to {max} kbps for this track. Choose a lower bitrate or a higher sample rate."
                );
            }
            _ => {}
        }
        let bits = if self.format.lossless() {
            match self.quality {
                0 if (1..=16).contains(&t.bits) => 16,
                0 if t.bits > 24 && matches!(self.format, Format::Wav | Format::Aiff) => 32,
                0 => 24,
                n => n,
            }
        } else {
            0
        };
        Ok((rate, bits))
    }
}
#[derive(Debug, Clone)]
pub struct Task {
    pub item: Item,
    pub target: PathBuf,
    pub rate: u32,
    pub bits: u16,
    pub skipped: Vec<String>,
    pub required: u64,
    pub audio_bytes: Option<u64>,
    fidelity: Fidelity,
    wrap_adts: bool,
    #[cfg(target_os = "linux")]
    reviewed: Option<storage::Directory>,
}
impl Task {
    /// A preview can check float peaks before asking for approval. The
    /// converter repeats the check on the verified input before encoding.
    pub fn check_headroom(&self, settings: &Settings, cancel: &Cancel) -> Result<()> {
        if settings.format.lossless() && self.fidelity == Fidelity::Float {
            let t = &self.item.track;
            t.stamp.check(&t.path)?;
            check_headroom(t, settings.format, cancel)?;
            t.stamp.check(&t.path)?;
        }
        Ok(())
    }

    /// Fields the tag writer will request, after number and lyrics mapping.
    pub fn output_tags(&self, settings: &Settings) -> Tags {
        let mut view = self.item.patch.preview(&self.item.track);
        split_numbers(&mut view.tags, &self.item.patch);
        carried(settings, &view).0
    }
}
/// Estimates describe audio data, excluding tags, artwork and container
/// overhead. The space check uses a separate, more conservative budget.
#[derive(Clone, Copy, Debug, Default)]
pub struct Estimate {
    pub source_bytes: u64,
    pub seconds: f64,
    pub audio_bytes: Option<u64>,
    pub lower_depth: bool,
    pub rounds_float: bool,
    pub downsample: bool,
    pub upsample: bool,
    pub lossy_source: bool,
}
impl Estimate {
    pub fn from_tasks(tasks: &[Task]) -> Self {
        let mut total = Self {
            audio_bytes: Some(0),
            ..Self::default()
        };
        for task in tasks {
            let t = &task.item.track;
            total.seconds += t.duration;
            total.source_bytes = total.source_bytes.saturating_add(t.stamp.size);
            total.audio_bytes = total
                .audio_bytes
                .zip(task.audio_bytes)
                .map(|(n, m)| n.saturating_add(m));
            total.lower_depth |= task.bits > 0 && task.bits < t.bits;
            total.downsample |= task.rate < t.rate;
            total.upsample |= task.rate > t.rate;
            total.lossy_source |= !task.fidelity.allows_lossless();
            total.rounds_float |= task.bits > 0 && task.fidelity == Fidelity::Float;
        }
        total
    }
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub root: PathBuf,
    pub settings: Settings,
    pub tasks: Vec<Task>,
    // Deliberately absent from settings, saved presets and new plans.
    exception: Option<Box<Exception>>,
}

// A Plan exposes its tasks for inspection. Keep the approved identities
// private so replacing a task cannot transfer approval to a new source.
#[derive(Clone, Debug)]
struct Exception {
    root: PathBuf,
    settings: Settings,
    tracks: Vec<(PathBuf, media::Stamp, PathBuf, u32, u16)>,
    allowed: bool,
}
impl Exception {
    fn matches(&self, plan: &Plan) -> bool {
        self.settings == plan.settings
            && self.root == plan.root
            && self.tracks.len() == plan.tasks.len()
            && self.tracks.iter().zip(&plan.tasks).all(
                |((path, stamp, target, rate, bits), task)| {
                    *path == task.item.track.path
                        && *stamp == task.item.track.stamp
                        && *target == task.target
                        && *rate == task.rate
                        && *bits == task.bits
                },
            )
    }
}
const TRANSFER: &[&str] = &[
    "TITLE",
    "SUBTITLE",
    "ARTIST",
    "ARTISTS",
    "ALBUM",
    "ALBUMARTIST",
    "ALBUMARTISTS",
    "GENRE",
    "TRACKNUMBER",
    "TRACKTOTAL",
    "DISCNUMBER",
    "DISCTOTAL",
    "DATE",
    "COMPOSER",
    "COMMENT",
    "COMPILATION",
    "ARTISTSORT",
    "TITLESORT",
    "ALBUMSORT",
    "ALBUMARTISTSORT",
    "COPYRIGHT",
    "ISRC",
    "CATALOGNUMBER",
    "BARCODE",
    "LABEL",
    "PUBLISHER",
    "CONDUCTOR",
    "LYRICIST",
    "BPM",
    "GROUPING",
    "WORK",
    "REMIXER",
    "LANGUAGE",
    "MEDIA",
    "ORGANIZATION",
    "COUNTRY",
    "PERFORMER",
    "PRODUCER",
    "ARRANGER",
    "ENGINEER",
    "MIXER",
    "MASTERING",
    "DISCSUBTITLE",
    "MOOD",
    "STYLE",
    "COMPOSERSORT",
    "LICENSE",
    "MOVEMENT",
    "LOCATION",
    "ORIGINALDATE",
    "RELEASEDATE",
    "LYRICS",
    "UNSYNCEDLYRICS",
];

/// Some comments hold the number and total together, as 3/12. Give each its own
/// field, as other formats and the naming patterns need. A separate total wins.
fn split_numbers(tags: &mut Tags, patch: &Patch) {
    for (number, total) in [("TRACKNUMBER", "TRACKTOTAL"), ("DISCNUMBER", "DISCTOTAL")] {
        let Some([pair]) = tags.get(number).map(Vec::as_slice) else {
            continue;
        };
        let Some((n, count)) = pair.split_once('/') else {
            continue;
        };
        let (n, count) = (vec![n.trim().to_owned()], count.trim().to_owned());
        if edit::validate(number, &n).is_err() || !count.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        tags.insert(number.into(), n);
        let count = vec![count];
        if !tags.contains_key(total)
            && !patch.fields.contains_key(total)
            && edit::validate(total, &count).is_ok()
        {
            tags.insert(total.into(), count);
        }
    }
}

/// Lyrics have two names in comments and one place in the other formats. Plain
/// text goes first, because LYRICS can also hold timestamps.
fn place_lyrics(format: Format, tags: &mut Tags, skipped: &mut Vec<String>) {
    let (plain, any) = ("UNSYNCEDLYRICS", "LYRICS");
    let wanted = match format {
        Format::Mp3 => plain,
        Format::Aac | Format::Alac => any,
        _ => return,
    };
    let (first, second) = (tags.remove(plain), tags.remove(any));
    if first.is_some() && second.is_some() && first != second {
        skipped.push(any.into());
    }
    if let Some(values) = first.or(second) {
        // These formats hold one text, not a list.
        let values = if values.is_empty() {
            values
        } else {
            vec![values.join("\n\n")]
        };
        tags.insert(wanted.into(), values);
    }
}

/// The tags that an output takes, and the names of those it leaves out.
fn carried(settings: &Settings, t: &Track) -> (Tags, Vec<String>) {
    let mut tags = t.tags.clone();
    let mut skipped = Vec::new();
    if settings.metadata != Metadata::AudioOnly {
        place_lyrics(settings.format, &mut tags, &mut skipped);
    }
    tags.retain(|k, v| {
        let keep = portable(settings, t, k, v);
        if !keep {
            skipped.push(k.clone());
        }
        keep
    });
    skipped.sort();
    (tags, skipped)
}

// Vorbis comments share text keys and repeated UTF-8 values across these
// containers. Leave measurements, stream layout and encoder bookkeeping
// with the source even when the target uses the same comment format.
fn compatible_comment(format: Format, t: &Track, key: &str) -> bool {
    if !matches!(format, Format::Flac | Format::Opus | Format::Vorbis)
        || !matches!(t.codec.as_str(), "FLAC" | "Opus" | "Vorbis")
        || t.read_only_reason.is_some()
        || key != key.trim()
        || edit::canonical_comment(key) != key
    {
        return false;
    }
    let name: String = key.chars().filter(char::is_ascii_alphanumeric).collect();
    ![
        "REPLAYGAIN",
        "R128",
        "CUESHEET",
        "CHAPTER",
        "ENCODER",
        "ENCODING",
        "TRACKPEAK",
        "ALBUMPEAK",
        "TRACKGAIN",
        "ALBUMGAIN",
        "DYNAMICRANGE",
        "ACCURATERIP",
        "WAVEFORMATEXTENSIBLE",
        "COVERART",
        "METADATABLOCK",
        "ITUNSMPB",
        "ITUNNORM",
        "MP3GAIN",
        "LOUDNESS",
        "HDCD",
        "PEAKLEVEL",
        "MAKEMKV",
        "AUDIODATAHASH",
        "MUSICIP",
        "ACOUSTIDFINGERPRINT",
        "BWF",
        "CDTOC",
        "PREGAP",
        "POSTGAP",
        "SKIPMILLISECONDS",
        "CHANNELMASK",
        "CHANNELMAP",
        "CHANNELLAYOUT",
        "SOURCEBITDEPTH",
        "SAMPLERATE",
        "BITRATE",
        "ENDPADDING",
        "STARTPADDING",
        "DURATION",
        "SAMPLECOUNT",
        "TOTALSAMPLES",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
        && !matches!(
            name.as_str(),
            "PADDING" | "ENCODEDBY" | "BITDEPTH" | "LENGTH" | "MD5" | "CRC32" | "ISFT" | "TOOL"
        )
}
// Review and transfer decide this the same way, so the
// user can see what the destination container cannot represent.
fn portable(settings: &Settings, t: &Track, key: &str, values: &[String]) -> bool {
    if settings.metadata == Metadata::AudioOnly
        || edit::validate(key, values).is_err()
        || (!TRANSFER.contains(&key) && !compatible_comment(settings.format, t, key))
        || values.is_empty()
    {
        return false;
    }
    match (settings.format, key) {
        (Format::Mp3 | Format::Aac | Format::Alac, "BPM") => values[0].parse::<u16>().is_ok(),
        (Format::Mp3, "TRACKTOTAL" | "DISCTOTAL") => {
            let number = if key == "TRACKTOTAL" {
                "TRACKNUMBER"
            } else {
                "DISCNUMBER"
            };
            t.tags
                .get(number)
                .is_some_and(|v| !v.is_empty() && edit::validate(number, v).is_ok())
        }
        _ => true,
    }
}
/// Resolve relative output names and the format policy without touching a
/// destination. A preview alone cannot authorize conversion.
pub fn preview(items: Vec<Item>, settings: &Settings, cancel: &Cancel) -> Result<Vec<Task>> {
    ensure!(!items.is_empty(), "Choose tracks to convert");
    let mut names = HashSet::new();
    let mut tasks = vec![];
    let pattern = Template::parse(&settings.template)?;
    for item in items {
        cancel.check()?;
        let mut t = item.patch.preview(&item.track);
        split_numbers(&mut t.tags, &item.patch);
        let (rate, bits) = settings.resolved(&t).with_context(|| {
            t.path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned()
        })?;
        let target = pattern.render(&t, settings.format.extension())?;
        ensure!(
            names.insert(edit::collision_key(&target)),
            "Duplicate output name: {}",
            target.display()
        );
        let (_, skipped) = carried(settings, &t);
        let audio_bytes = settings.audio_size(&t, rate, bits);
        let size = if bits > 0 {
            audio_bytes.expect("PCM size for resolved depth")
        } else if settings.format == Format::Vorbis {
            // Quality-based VBR has no bitrate ceiling. Independent stereo
            // noise at 96 kHz can exceed 780 kbps at Q6. Reserve a byte
            // per channel sample through 96 kHz, keeping the old floor.
            let per_second = (rate.min(96_000) * u32::from(t.channels)).max(48_000);
            (t.duration * f64::from(per_second)) as u64
        } else {
            let kbps = if settings.quality <= 10 {
                320
            } else {
                settings.quality
            };
            (t.duration * f64::from(kbps) * 150.) as u64
        }
        .saturating_add(256 * 1024);
        // Only a probe can distinguish e.g. companded WAV or hybrid WV.
        // For lossless targets inspect every source regardless of its label.
        let fidelity = match (settings.format.lossless(), t.codec.as_str()) {
            (false, "FLAC" | "ALAC" | "APE") => Fidelity::Lossless,
            (false, "MP3" | "AAC" | "Opus" | "Vorbis") => Fidelity::Lossy,
            _ => {
                item.track.stamp.check(&item.track.path)?;
                media::probe(&item.track.path, cancel)?.fidelity(&item.track.path, cancel)?
            }
        };
        tasks.push(Task {
            fidelity,
            wrap_adts: false,
            item,
            target,
            rate,
            bits,
            skipped,
            required: size,
            audio_bytes,
            #[cfg(target_os = "linux")]
            reviewed: None,
        });
    }
    #[cfg(target_os = "linux")]
    storage::check_folders(tasks.iter().map(|t| t.target.as_path()))?;
    for task in &tasks {
        for ancestor in task.target.ancestors().skip(1) {
            ensure!(
                !names.contains(&edit::collision_key(ancestor)),
                "An output is also a folder: {}",
                ancestor.display()
            );
        }
    }
    Ok(tasks)
}

impl Plan {
    /// Lossless output from lossy or unclassified audio requires an explicit
    /// decision for this review. A mixed queue is held before its first item.
    pub fn needs_lossless_override(&self) -> bool {
        self.exception
            .as_ref()
            .is_some_and(|e| !e.allowed || !e.matches(self))
    }

    pub fn allow_lossless_for_this_plan(&mut self) {
        let matches = self.exception.as_ref().is_some_and(|e| e.matches(self));
        if let Some(e) = &mut self.exception {
            e.allowed = matches;
        }
    }

    pub fn build(
        items: Vec<Item>,
        root: &Path,
        settings: Settings,
        cancel: &Cancel,
    ) -> Result<Self> {
        let tasks = preview(items, &settings, cancel)?;
        Self::prepare(tasks, root, settings, cancel)
    }

    /// Place a raw ADTS track in a taggable M4A without encoding it.
    /// No rate or bitrate change is requested. Ordinary conversion plans
    /// retain their explicit encoder settings.
    pub fn wrap_adts(item: Item, root: &Path, cancel: &Cancel) -> Result<Self> {
        let t = &item.track;
        t.stamp.check(&t.path)?;
        ensure!(media::demuxer(&t.path) == Some("aac"), "Expected raw ADTS");
        let probe = media::probe(&t.path, cancel)?;
        ensure!(
            probe.streams.len() == 1
                && probe.audio().codec_name == "aac"
                && probe.rate() == t.rate
                && probe.audio().channels == t.channels,
            "Expected one AAC stream"
        );
        let settings = Settings::default();
        let mut view = item.patch.preview(t);
        split_numbers(&mut view.tags, &item.patch);
        let task = Task {
            target: Template::parse(&settings.template)?.render(&view, "m4a")?,
            rate: t.rate,
            bits: 0,
            skipped: carried(&settings, &view).1,
            required: t.stamp.size.saturating_add(256 * 1024),
            audio_bytes: Some(t.stamp.size),
            fidelity: Fidelity::Lossy,
            wrap_adts: true,
            item,
            #[cfg(target_os = "linux")]
            reviewed: None,
        };
        Self::prepare(vec![task], root, settings, cancel)
    }

    fn prepare(
        mut tasks: Vec<Task>,
        root: &Path,
        settings: Settings,
        cancel: &Cancel,
    ) -> Result<Self> {
        let root = storage::canonicalize(root)?;
        storage::writable(&root)?;
        storage::local(&root, false)?;
        #[cfg(target_os = "linux")]
        let mut directories = std::collections::HashMap::new();
        let mut required = 8_000_000u64;
        for task in &mut tasks {
            cancel.check()?;
            let source = &task.item.track.path;
            task.item.track.stamp.check(source)?;
            // Find artwork that cannot be carried over before encoding anything.
            let pictures = artwork(&task.item, &settings).with_context(|| {
                source
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            })?;
            for picture in pictures {
                task.required = task.required.saturating_add(picture.data.len() as u64);
            }
            task.target = root.join(&task.target);
            let existing = storage::folder(&root, &task.target, false)?;
            storage::local(&existing, false)?;
            #[cfg(target_os = "linux")]
            {
                task.reviewed = Some(storage::Directory::review(&mut directories, &existing)?);
            }
            ensure!(
                storage::missing(&task.target)?,
                "Already exists: {}",
                task.target.display()
            );
            required = required.saturating_add(task.required);
        }
        // A temporary tagged copy can coexist with the encoded file.
        let peak = tasks.iter().map(|t| t.required).max().unwrap_or(0);
        storage::space(&root, required.saturating_add(peak))?;
        let exception = (settings.format.lossless()
            && tasks.iter().any(|t| !t.fidelity.allows_lossless()))
        .then(|| {
            Box::new(Exception {
                settings: settings.clone(),
                root: root.clone(),
                allowed: false,
                tracks: tasks
                    .iter()
                    .map(|t| {
                        (
                            t.item.track.path.clone(),
                            t.item.track.stamp,
                            t.target.clone(),
                            t.rate,
                            t.bits,
                        )
                    })
                    .collect(),
            })
        });
        Ok(Self {
            root,
            settings,
            tasks,
            exception,
        })
    }
}

fn encoding(cmd: &mut Command, task: &Task, p: &Settings) -> Result<()> {
    let t = &task.item.track;
    let rate = task.rate.to_string();
    let quality = p.quality.to_string();
    let kbps = format!("{}k", quality);
    cmd.args([
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
        "-map_metadata:s:a",
        "-1",
        "-map_chapters",
        "-1",
        "-vn",
        "-sn",
        "-dn",
    ]);
    if task.wrap_adts {
        ensure!(
            p.format == Format::Aac && task.rate == t.rate,
            "Invalid AAC copy settings"
        );
        cmd.args(["-c:a", "copy", "-bsf:a", "aac_adtstoasc"]);
        return Ok(());
    }
    cmd.args(["-ar", &rate, "-threads", "1"]);
    let bits = task.bits;
    if p.format.lossless() {
        let sample = match (bits, p.format) {
            (16, Format::Alac) => "s16p",
            (16, _) => "s16",
            (_, Format::Alac) => "s32p",
            _ => "s32",
        };
        let mut filter = format!("aresample=osr={rate}:osf={sample}");
        let dither = t.bits == 0 || t.bits > bits || task.rate != t.rate;
        if dither && bits < 32 {
            filter.push_str(&format!(
                ":dither_method=triangular_hp:output_sample_bits={bits}"
            ));
        }
        cmd.args(["-af", &filter, "-sample_fmt", sample]);
    }
    match p.format {
        Format::Opus => {
            cmd.args([
                "-c:a",
                "libopus",
                "-b:a",
                &kbps,
                "-vbr",
                "on",
                "-application",
                "audio",
                "-compression_level",
                "10",
            ]);
        }
        Format::Mp3 => {
            cmd.args([
                "-c:a",
                "libmp3lame",
                "-id3v2_version",
                "4",
                "-write_xing",
                "1",
            ]);
            if p.quality <= 9 {
                cmd.args(["-q:a", &quality]);
            } else {
                cmd.args(["-b:a", &kbps]);
            }
        }
        Format::Vorbis => {
            cmd.args(["-c:a", "libvorbis", "-q:a", &quality]);
        }
        Format::Aac | Format::Adts => {
            cmd.args(["-c:a", "aac", "-b:a", &kbps]);
        }
        Format::Flac => {
            cmd.args([
                "-c:a",
                "flac",
                "-compression_level",
                "8",
                "-bits_per_raw_sample",
                &bits.to_string(),
            ]);
        }
        Format::Alac => {
            cmd.args(["-c:a", "alac"]);
        }
        Format::Wav | Format::Aiff => {
            cmd.args(["-c:a", &p.format.codec(bits)]);
            if p.format == Format::Wav {
                cmd.args(["-rf64", "auto"]);
            }
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub enum Progress {
    Encoding(f32),
    Transferring,
    Checking,
}
fn encode(
    task: &Task,
    settings: &Settings,
    tmp: &NamedTempFile,
    cancel: &Cancel,
    report: &mut impl FnMut(Progress),
) -> Result<()> {
    let t = &task.item.track;
    let mut cmd = tools::command("ffmpeg");
    cmd.args([
        "-y",
        "-progress",
        "pipe:1",
        "-nostats",
        "-stats_period",
        "0.15",
    ]);
    tools::input(&mut cmd, &t.path)?;
    encoding(&mut cmd, task, settings)?;
    #[cfg(not(target_os = "linux"))]
    cmd.arg(tmp.path());
    #[cfg(target_os = "linux")]
    {
        // Give the child a seekable descriptor for the already-open inode.
        // Reopening a name with -y after a progress callback could truncate
        // someone else's replacement. FFmpeg has -nostdin, so fd 0 is free.
        let muxer = match settings.format {
            Format::Aac | Format::Alac => "ipod",
            Format::Adts => "adts",
            other => other.extension(),
        };
        cmd.stdin(tmp.as_file().try_clone()?)
            .args(["-f", muxer, "/proc/self/fd/0"]);
    }
    report(Progress::Encoding(0.));
    tools::stream(&mut cmd, cancel, Duration::from_secs(12 * 3600), |input| {
        let mut last = Instant::now();
        for line in input.lines() {
            cancel.check()?;
            if let Some(us) = line?
                .strip_prefix("out_time_us=")
                .and_then(|v| v.parse::<f64>().ok())
                && last.elapsed() >= Duration::from_millis(100)
            {
                report(Progress::Encoding(
                    (us / 1e6 / t.duration).clamp(0., 1.) as f32
                ));
                last = Instant::now();
            }
        }
        Ok(())
    })
}
/// The pictures that an output takes, at most one of each type.
fn artwork(item: &Item, p: &Settings) -> Result<Vec<art::Picture>> {
    if p.metadata != Metadata::WithArt {
        return Ok(vec![]);
    }
    let mut pictures = item.patch.pictures(&art::embedded(&item.track.path)?);
    if matches!(p.format, Format::Aac | Format::Alac) {
        let front = pictures.iter().position(|p| p.kind == 3).unwrap_or(0);
        pictures = pictures.into_iter().skip(front).take(1).collect();
        for pic in &mut pictures {
            pic.kind = 3;
            pic.description.clear();
        }
    }
    let mut kinds = HashSet::new();
    for pic in &pictures {
        ensure!(
            kinds.insert(pic.kind),
            "Several {} images. Choose Tags only or replace them with one in Artwork.",
            pic.name()
        );
    }
    Ok(pictures)
}
fn transfer(
    tmp: NamedTempFile,
    task: &Task,
    p: &Settings,
    dir: &Path,
    cancel: &Cancel,
) -> Result<NamedTempFile> {
    if p.metadata == Metadata::AudioOnly {
        return Ok(tmp);
    }
    let output = media::read(tmp.path(), cancel)?;
    let mut patch = Patch::default();
    for (k, v) in task.output_tags(p) {
        patch.put(&output.tags, &k, v)?;
    }
    for pic in artwork(&task.item, p)? {
        patch.art.insert(pic.kind, Some(pic));
    }
    if patch.is_empty() {
        return Ok(tmp);
    }
    tag::prepare(&output, &patch, dir, cancel)
}

/// Floating-point audio can exceed full scale. Whole-number samples cannot, and
/// comparing both files as whole numbers clips each the same way. Look first.
fn check_headroom(t: &Track, format: Format, cancel: &Cancel) -> Result<()> {
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &t.path)?;
    cmd.args([
        "-map",
        "0:a:0",
        "-c:a",
        "pcm_f32le",
        "-f",
        "f32le",
        "pipe:1",
    ]);
    let peak = tools::stream(
        &mut cmd,
        cancel,
        Duration::from_secs(12 * 3600),
        |mut input| {
            let mut buf = vec![0; 128 * 1024];
            let mut held = 0;
            let mut peak = 0f32;
            loop {
                cancel.check()?;
                let got = input.read(&mut buf[held..])?;
                if got == 0 {
                    break;
                }
                let (samples, rest) = buf[..held + got].as_chunks::<4>();
                peak = samples.iter().try_fold(peak, |p, b| -> Result<f32> {
                    let sample = f32::from_le_bytes(*b);
                    ensure!(sample.is_finite(), "Invalid floating-point sample");
                    Ok(p.max(sample.abs()))
                })?;
                held = rest.len();
                let end = samples.len() * 4;
                buf.copy_within(end..end + held, 0);
            }
            Ok(peak)
        },
    )?;
    ensure!(
        peak <= 1.,
        "This floating-point file peaks {:.2} dB above full scale and {} would clip it. Lower its level first or export a copy.",
        (20. * peak.log10()).max(0.01),
        format.label()
    );
    Ok(())
}

fn pcm(path: &Path, cancel: &Cancel) -> Result<(u64, blake3::Hash)> {
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, path)?;
    cmd.args([
        "-map",
        "0:a:0",
        "-vn",
        "-sn",
        "-dn",
        "-c:a",
        "pcm_s32le",
        "-f",
        "s32le",
        "pipe:1",
    ]);
    tools::stream(
        &mut cmd,
        cancel,
        Duration::from_secs(12 * 3600),
        |mut input| {
            let mut buf = vec![0; 128 * 1024];
            let mut n = 0u64;
            let mut digest = blake3::Hasher::new();
            loop {
                cancel.check()?;
                let got = input.read(&mut buf)?;
                if got == 0 {
                    break;
                }
                digest.update(&buf[..got]);
                n += got as u64;
            }
            ensure!(n > 0, "No decoded samples");
            Ok((n, digest.finalize()))
        },
    )
}
fn verify(temp: &Path, task: &Task, settings: &Settings, cancel: &Cancel) -> Result<()> {
    let t = &task.item.track;
    let probe = media::probe(temp, cancel)?;
    ensure!(
        probe.streams.len() == 1 && probe.audio().codec_name == settings.format.codec(task.bits),
        "Unexpected encoded format"
    );
    ensure!(
        probe.rate() == task.rate && probe.audio().channels == t.channels,
        "Channel count or sample rate changed"
    );
    if t.channels > 2 {
        let expected = t
            .channel_layout
            .as_deref()
            .context("Unknown source speaker layout")?;
        let actual = probe.audio().channel_layout.as_deref().unwrap_or("unknown");
        ensure!(
            actual == expected,
            "Speaker layout changed from {expected} to {actual}"
        );
    }
    if settings.format == Format::Mp3 && settings.quality > 9 {
        let expected = u32::from(settings.quality) * 1000;
        ensure!(
            probe
                .audio()
                .bit_rate
                .as_deref()
                .and_then(|v| v.parse::<u32>().ok())
                == Some(expected),
            "Encoded MP3 did not match the requested {} kbps",
            settings.quality
        );
    }
    if task.bits > 0 {
        ensure!(
            probe.depth() == task.bits,
            "Expected {} bit, got {}",
            task.bits,
            probe.depth()
        );
    }
    let decoded = pcm(temp, cancel)?;
    if task.wrap_adts {
        ensure!(
            tag::adts_payload(&t.path, cancel)? == tag::payload(temp, cancel)?
                && decoded == pcm(&t.path, cancel)?,
            "AAC copy changed packet data or decoded samples"
        );
    }
    let duration = decoded.0 as f64 / 4. / t.channels as f64 / task.rate as f64;
    ensure!(
        (duration - t.duration).abs() < 0.20_f64.max(t.duration * 0.002),
        "Duration changed from {:.3} s to {:.3} s",
        t.duration,
        duration
    );
    if task.bits >= t.bits
        && t.bits > 0
        && task.rate == t.rate
        && settings.format.lossless()
        && task.fidelity.allows_lossless()
    {
        ensure!(
            decoded == pcm(&t.path, cancel)?,
            "Unexpected decoded sample changes"
        );
    }
    Ok(())
}
pub fn convert(
    plan: &Plan,
    task: &Task,
    cancel: &Cancel,
    report: impl FnMut(Progress),
) -> Result<PathBuf> {
    convert_verified(plan, task, cancel, report)?;
    Ok(task.target.clone())
}
/// Record the published file identity for subsequent result checks.
pub fn convert_verified(
    plan: &Plan,
    task: &Task,
    cancel: &Cancel,
    mut report: impl FnMut(Progress),
) -> Result<media::Stamp> {
    cancel.check()?;
    let t = &task.item.track;
    t.stamp.check(&t.path)?;
    ensure!(
        !plan.needs_lossless_override(),
        "Lossless output from a lossy or unknown source needs approval for this queue"
    );
    if plan.settings.format.lossless() {
        let fidelity = media::probe(&t.path, cancel)?.fidelity(&t.path, cancel)?;
        ensure!(
            plan.tasks
                .iter()
                .any(|reviewed| reviewed.item.track.stamp == t.stamp
                    && reviewed.item.track.path == t.path
                    && reviewed.target == task.target
                    && reviewed.rate == task.rate
                    && reviewed.bits == task.bits)
                && fidelity == task.fidelity
                && (plan.exception.is_some() || fidelity.allows_lossless()),
            "Review this source before creating lossless output"
        );
    }
    #[cfg(target_os = "linux")]
    task.reviewed
        .as_ref()
        .context("Review the output directory first")?
        .check()?;
    let dir = storage::folder(&plan.root, &task.target, true)?;
    storage::local(&dir, false)?;
    ensure!(storage::missing(&task.target)?, "Output already exists");
    storage::space(&dir, task.required.saturating_mul(2))?;
    let staging = storage::Stage::new(&dir)?;
    let mut tmp = tag::temporary(&dir, plan.settings.format.extension())?;
    let identity = media::Stamp::read(tmp.path())?;
    task.check_headroom(&plan.settings, cancel)?;
    staging
        .observe(&mut tmp, |file| {
            encode(task, &plan.settings, file, cancel, &mut report)
        })?
        .context("Encoding failed")?;
    let after = media::Stamp::read(tmp.path())?;
    ensure!(
        identity.inode == after.inode && identity.device == after.device,
        "Temporary output changed"
    );
    staging.observe(&mut tmp, |_| report(Progress::Transferring))?;
    after.check(tmp.path())?;
    let mut tmp =
        transfer(tmp, task, &plan.settings, &dir, cancel).context("Metadata transfer failed")?;
    let before = media::Stamp::read(tmp.path())?;
    staging.observe(&mut tmp, |_| report(Progress::Checking))?;
    before.check(tmp.path())?;
    verify(tmp.path(), task, &plan.settings, cancel).context("Output verification failed")?;
    tmp.as_file().sync_all()?;
    t.stamp.check(&t.path)?;
    cancel.check()?;
    ensure!(
        storage::canonicalize(&dir)? == dir,
        "Destination folder changed"
    );
    staging.check(&mut tmp)?;
    before.check(tmp.path())?;
    storage::publish(tmp.path(), &task.target)?;
    #[cfg(target_os = "linux")]
    tmp.disable_cleanup(true);
    storage::sync_dir(&dir)?;
    let installed = media::Stamp::read(&task.target)?;
    ensure!(
        storage::matches(&task.target, before),
        "Published conversion was replaced"
    );
    Ok(installed)
}
