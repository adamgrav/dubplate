use super::*;
use crate::queue::{PRESETS, Sizes};
use dubplate_engine::convert::{Estimate, Format, Metadata, Settings};

pub(super) fn presets(settings: &Settings, sizes: Option<&Sizes>, p: Palette) -> El {
    let mut group = row().key("presets").w_full().gap(7.);
    for (i, (key, title, format)) in PRESETS.into_iter().enumerate() {
        let detail = match format {
            Format::Aac | Format::Opus => format!(
                "{} · {} kbps",
                if format == Format::Aac { "AAC" } else { "Opus" },
                format.choices()[0].0
            ),
            Format::Mp3 => "MP3 · V0".into(),
            _ => format!("{} · Auto", format.label()),
        };
        let (size, hint) = match sizes.map(|v| &v[i]) {
            Some(Ok(Some(bytes))) => (
                format!("≈ {}", library::bytes(*bytes)),
                "Estimated audio only. Tags, artwork and container overhead add to the file size.",
            ),
            Some(Ok(None)) => (
                "Varies".into(),
                if format == Format::Flac {
                    "The size depends on how well the audio compresses."
                } else {
                    "V0 adjusts the bitrate to the music."
                },
            ),
            Some(Err(e)) => ("Check settings".into(), e.as_str()),
            None => ("—".into(), "Choose tracks to estimate the audio size."),
        };
        let on = format == settings.format
            && format.choices()[0].0 == settings.quality
            && format.rates()[0] == settings.rate;
        let ink = if on { p.inverse } else { p.ink };
        let bg = if on { p.selected } else { p.control };
        group = group.child(
            col()
                .key(format!("preset-{key}"))
                .role("button")
                .label(format!("{title} · {detail} · {size}"))
                .help(hint.to_owned())
                .focusable(true)
                .focus_border(p.focus)
                .a11y_selected(on)
                .cursor(Cursor::Pointer)
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .h(70.)
                .gap(3.)
                .center()
                .radius(7.)
                .border(1., if on { bg } else { p.line })
                .fill(bg)
                .hover(if on { bg } else { p.hover })
                .child(label(title, 13., 630., ink))
                .child(
                    label(detail, 11.5, 500., if on { p.inverse } else { p.muted }).a11y_hidden(),
                )
                .child(
                    label(size, 11.5, 560., if on { ink } else { p.muted })
                        .key(format!("size-{key}"))
                        .a11y_hidden(),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.set_format(format);
                    tx.instant();
                }),
        );
    }
    group
}

fn guidance(settings: &Settings, stats: &Estimate) -> String {
    use Format::*;
    let f = settings.format;
    let q = settings.quality;
    let first = match f {
        Opus if q <= 96 => {
            "Opus saves space at this bitrate. Complex passages can sound less clear."
        }
        Opus if q <= 160 => "Opus VBR saves space. Check that your player opens .opus files.",
        Opus => {
            "Higher Opus bitrates cost more space and can reduce artifacts. Encoding stays lossy."
        }
        Aac => "AAC in M4A works on most phones and computers. 256 kbps suits music.",
        Adts => {
            "Raw AAC is for players that require an .aac stream. Choose M4A for tags and cover art."
        }
        Mp3 if q == 0 => {
            "MP3 works on older players. V0 favors quality and spends more bits on complex passages."
        }
        Mp3 if q == 2 => {
            "MP3 V2 usually makes smaller files than V0. Both vary the bitrate with the music."
        }
        Mp3 => {
            "Fixed-rate MP3 works on older players. Higher rates make proportionally larger files."
        }
        Vorbis => {
            "Vorbis varies the bitrate with the music. Higher quality numbers generally make larger files."
        }
        Flac => "FLAC compresses audio without loss. Auto follows source depth up to 24 bits.",
        Alac => "ALAC stores losslessly compressed audio in M4A. Auto uses up to 24 bits.",
        Wav | Aiff => {
            "Uncompressed PCM is useful for editing. Higher rates and bit depths make larger files."
        }
    };
    let mut advice = vec![first];
    if f == Opus {
        advice.push("48 kHz is automatic. Opus never encodes above 20 kHz.");
    } else if stats.downsample {
        advice.push("A lower sample rate removes high frequencies and changes the samples.");
    } else if stats.upsample {
        advice.push("Upsampling changes the samples and adds no source detail.");
    } else if settings.rate == 0 {
        advice.push("Keep the source rate unless a player requires another.");
    }
    if stats.rounds_float {
        advice.push("Floating-point samples will be rounded to integers.");
    } else if stats.lower_depth {
        advice.push("Reducing bit depth loses precision.");
    }
    if stats.lossy_source {
        advice.push(if f.lossless() {
            "Lossless output cannot restore earlier losses."
        } else {
            "Re-encoding lossy audio can add artifacts."
        });
    }
    advice.join(" ")
}

pub(super) fn advice(settings: &Settings, stats: &Estimate, ready: bool, p: Palette) -> El {
    let f = settings.format;
    let (kind, size) = if ready {
        match stats.audio_bytes {
            Some(bytes) if matches!(f, Format::Flac | Format::Alac) => {
                ("Uncompressed", library::bytes(bytes))
            }
            Some(bytes) => ("Estimated audio", format!("≈ {}", library::bytes(bytes))),
            None => ("Audio size", "Varies with music".to_owned()),
        }
    } else {
        ("Audio size", "—".into())
    };
    let status = if f.lossless()
        && (stats.rounds_float || stats.lower_depth || stats.downsample || stats.upsample)
    {
        "Sample changes"
    } else if f.lossless() {
        "Lossless codec"
    } else {
        "Lossy codec"
    };
    let policy = match settings.metadata {
        Metadata::WithArt if matches!(f, Format::Aac | Format::Alac) => {
            "Descriptive tags and one cover. Opus keeps more custom FLAC fields."
        }
        Metadata::WithArt if matches!(f, Format::Flac | Format::Vorbis | Format::Opus) => {
            "Tags, artwork and compatible custom comments."
        }
        Metadata::WithArt => "Portable descriptive tags and artwork.",
        Metadata::TagsOnly => "Compatible text tags without artwork.",
        Metadata::AudioOnly => "No source tags or pictures.",
    };
    let note = if settings.metadata == Metadata::AudioOnly {
        "The encoder may add its own identification."
    } else {
        "Source measurements and cue sheets are omitted."
    };
    let copy = col()
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .gap(5.)
        .child(
            text(guidance(settings, stats))
                .key("conversion-guide")
                .w_full()
                .wrap()
                .color(p.ink)
                .font(TextStyle::new(12.5, 480.)),
        )
        .child(
            text(format!("{policy} {note}"))
                .w_full()
                .wrap()
                .color(p.muted)
                .font(TextStyle::new(11.5, 460.)),
        );
    let basis = if ready {
        format!(
            "Source  {}   ·   {}",
            library::bytes(stats.source_bytes),
            library::time(stats.seconds)
        )
    } else {
        "No estimate yet".to_string()
    };
    let tip = "Audio only. Tags, artwork and container overhead add space. Variable bitrate output may differ from the target.";
    let size = col()
        .key("estimate")
        .w(222.)
        .gap(4.)
        .radius(6.)
        .fill(p.panel)
        .py(9.)
        .px(12.)
        .help(tip)
        .child(head(format!("{status} · {}", f.label()), p))
        .child(label(format!("{kind}  {size}"), 12., 620., p.ink).w_full())
        .child(label(basis, 11.5, 480., p.muted).w_full());
    row()
        .key("advice")
        .w_full()
        .gap(14.)
        .items_center()
        .child(copy)
        .child(size)
}
