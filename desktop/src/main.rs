//! Silent Rune feasibility build. The pair is fixed so both plots share axes.
#![forbid(unsafe_code)]
use dubplate_engine::{HEIGHT, WIDTH, measure};
use rune::{AppSpec, Color, Cx, El, Pixels, TextStyle, col, el, row, text};
use std::path::Path;
use std::process::Command;

const INK: u32 = 0x202323;
const MUTED: u32 = 0x666967;
const PAPER: u32 = 0xf8f7f2;
const ORANGE: u32 = 0xff6236;
const WHITE: u32 = 0xfbfafa;

struct Track {
    pixels: Pixels,
    title: &'static str,
    peak: f32,
    high: f64,
    seconds: f32,
}
struct State {
    pair: Result<[Track; 2], String>,
    view: usize,
}

fn colour(value: u8) -> [u8; 4] {
    const STOPS: [[u8; 3]; 8] = [
        [8, 10, 26],
        [28, 22, 72],
        [74, 34, 120],
        [169, 47, 130],
        [237, 71, 79],
        [255, 143, 54],
        [255, 226, 137],
        [255, 253, 232],
    ];
    let x = value as f32 * 7. / 255.;
    let i = (x as usize).min(6);
    let mut out = [255; 4];
    for (j, component) in out[..3].iter_mut().enumerate() {
        let a = STOPS[i][j] as f32;
        *component = (a + (STOPS[i + 1][j] as f32 - a) * (x - i as f32)) as u8;
    }
    out
}

fn read(file: &str, title: &'static str) -> Result<Track, String> {
    let ff = Path::new(option_env!("DUBPLATE_FFMPEG").unwrap_or("")).join("ffmpeg");
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../samples")
        .join(file);
    let raw = Command::new(ff)
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            "flac",
            "-i",
        ])
        .arg(path)
        .args([
            "-map", "0:a:0", "-t", "45", "-ar", "48000", "-ac", "2", "-f", "f32le", "pipe:1",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !raw.status.success() || raw.stdout.is_empty() || !raw.stdout.len().is_multiple_of(8) {
        return Err(format!(
            "Could not read {file}. Generate the demo tracks with bash samples.sh."
        ));
    }
    let samples: Vec<_> = raw
        .stdout
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| f32::from_le_bytes(*p))
        .collect();
    let spectrum = measure(&samples, 2, 48000);
    let rgba = spectrum
        .pixels
        .into_iter()
        .flat_map(colour)
        .collect::<Vec<_>>();
    Ok(Track {
        title,
        pixels: Pixels::from_rgba(WIDTH as u32, HEIGHT as u32, rgba),
        peak: 20. * spectrum.peak.log10(),
        high: 10. * spectrum.high.unwrap_or(0.).log10(),
        seconds: samples.len() as f32 / 96000.,
    })
}
fn initial() -> State {
    let pair = read("01.flac", "Original")
        .and_then(|a| read("02.flac", "12 kHz low-pass").map(|b| [a, b]));
    State { pair, view: 0 }
}
fn label(t: impl Into<String>, size: f32, weight: f32, c: u32) -> El {
    text(t.into())
        .font(TextStyle::new(size, weight))
        .color(Color::srgb(c))
}
fn panel(t: &Track, letter: &str) -> El {
    let header = row()
        .w_full()
        .items_center()
        .gap(10.)
        .child(
            el().size(24., 24.)
                .radius(6.)
                .fill(Color::srgb(ORANGE))
                .center()
                .child(label(letter, 14., 700., INK)),
        )
        .child(label(t.title, 16., 600., WHITE))
        .child(el().grow(1.))
        .child(label(
            format!(
                "Peak  {:.1} dBFS      Above 16 kHz  {:.1} dB",
                t.peak, t.high
            ),
            13.,
            500.,
            0xdad7e3,
        ));
    let mut axis = col().w(46.).h_full();
    for freq in [24, 18, 12, 6, 0] {
        if freq != 24 {
            axis = axis.child(el().grow(1.))
        }
        axis = axis.child(label(format!("{freq} kHz"), 11., 500., 0xbab9c5));
    }
    let mut ticks = row().w_full().pl(56.);
    for i in 0..=6 {
        if i > 0 {
            ticks = ticks.child(el().grow(1.))
        }
        ticks = ticks.child(label(
            format!("{:.1} s", t.seconds * i as f32 / 6.),
            11.,
            500.,
            0xbab9c5,
        ));
    }
    col()
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .padding(17.)
        .gap(10.)
        .radius(12.)
        .fill(Color::srgb(0x191922))
        .child(header)
        .child(
            row()
                .w_full()
                .h(0.)
                .min_h(0.)
                .grow(1.)
                .gap(10.)
                .child(axis)
                .child(el().w(0.).min_w(0.).grow(1.).h_full().pixels(&t.pixels)),
        )
        .child(ticks)
}
fn view(s: &State, _: &mut Cx<State>) -> El {
    let mut modes = row()
        .gap(4.)
        .radius(9.)
        .padding(4.)
        .fill(Color::srgb(0xe9e8e2));
    for (i, name) in ["Both", "A", "B"].iter().copied().enumerate() {
        let selected = s.view == i;
        modes = modes.child(
            el().key(name)
                .role("button")
                .label(name)
                .focusable(true)
                .size(if i == 0 { 70. } else { 42. }, 30.)
                .radius(6.)
                .center()
                .fill(Color::srgb(if selected { INK } else { 0xe9e8e2 }))
                .on_press(move |s: &mut State| s.view = i)
                .child(label(name, 13., 600., if selected { WHITE } else { INK })),
        );
    }
    let mut body=col().w_full().h_full().padding(24.).gap(14.).fill(Color::srgb(PAPER))
        .child(row().w_full().items_center().gap(12.)
            .child(col().gap(4.).child(label("Breakwater",27.,700.,INK))
            .child(label("North Pier   /   Tidal Studies      •      FLAC   /   48 kHz   /   Stereo",13.,500.,MUTED)))
            .child(el().grow(1.)).child(modes));
    match &s.pair {
        Ok(pair) => {
            for (i, track) in pair.iter().enumerate() {
                if s.view == 0 || s.view == i + 1 {
                    body = body.child(panel(track, if i == 0 { "A" } else { "B" }))
                }
            }
        }
        Err(message) => body = body.child(label(message, 15., 500., INK)),
    }
    body.child(
        row()
            .w_full()
            .items_center()
            .key("footer")
            .child(label("Dubplate   /   Spectrum comparison", 13., 650., INK))
            .child(el().grow(1.))
            .child(label(
                "Hann   ·   2,048 FFT      /      −108 to 0 dBFS",
                12.,
                500.,
                MUTED,
            )),
    )
}
fn main() {
    rune::run(AppSpec::new(
        "Dubplate · Compare",
        (960., 740.),
        initial,
        view,
    ));
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_switches_without_playback() {
        let s = initial();
        let pair = s.pair.as_ref().unwrap();
        assert!(pair[0].high > pair[1].high + 30.);
        let mut rt = rune::Runtime::new(
            s,
            view,
            (960., 740.),
            rune::Env {
                system_dark: false,
                scale: 2.,
            },
        );
        for (key, index) in [("B", 2), ("A", 1), ("Both", 0)] {
            rt.frame(0.);
            assert!(rt.find("footer").unwrap().1 < 740.);
            let (x, y) = rt.find(key).unwrap();
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(1.0 / 60.0);
            assert_eq!(rt.state.view, index)
        }
    }
}
