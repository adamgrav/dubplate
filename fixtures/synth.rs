// Original loops at 100 BPM. Write interleaved stereo PCM to stdout.
use std::{
    f64::consts::TAU,
    io::{self, Write},
};
fn sin(x: f64) -> f64 {
    (TAU * x).sin()
}
fn hz(n: i32) -> f64 {
    440. * 2f64.powf((n - 69) as f64 / 12.)
}
fn main() {
    let song = std::env::args().nth(1).unwrap().parse::<usize>().unwrap();
    let mut seed = 9873u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed as f64 / 2147483648. - 1.
    };
    let mut buf = io::BufWriter::new(io::stdout());
    let rate = 48000;
    let mut old = 0.;
    let mut echo = vec![0.; 21600];
    let mut smooth = 0.;
    let bars = std::env::args()
        .nth(2)
        .map_or([16, 12, 8, 12][song], |n| n.parse().unwrap());
    for i in 0..(bars * rate * 24 / 10) {
        let time = i as f64 / rate as f64;
        let beat = time / 0.6;
        let step = (beat * 4.) as usize;
        let bar = step / 16;
        let chord = [
            [45, 52, 55, 60, 64, 71],
            [41, 48, 52, 57, 60, 67],
            [48, 55, 59, 62, 64, 67],
            [43, 50, 53, 57, 62, 69],
        ][(bar + song) % 4];
        let key = [0, 5, -2, 2][song];
        let a = beat.fract() * 0.6;
        let t = (beat * 4.).fract() * 0.15;
        let n = noise();
        let hp = n - old;
        old = n;
        smooth += 0.16 * (n - smooth);
        let groove = bar > 0 && bar != bars / 2 && bar < bars - 1;
        let kick = if groove {
            0.56 * sin(49. * a + 2.7 * (1. - (-39. * a).exp())) * (-10. * a).exp()
        } else {
            0.
        };
        let hat = if groove && (step % 4 == 2 || bar % 4 == 3 || (bar > 4 && step % 2 == 0)) {
            hp * if step % 4 == 2 { 0.056 } else { 0.021 }
                * (-if step % 4 == 2 { 32. } else { 90. } * t).exp()
        } else {
            0.
        };
        let snare = if groove && step / 4 % 2 == 1 {
            (0.39 * smooth + 0.052 * n + 0.14 * sin(184. * a)) * (-22. * a).exp()
        } else {
            0.
        };
        let arp = [1, 3, 4, 2, 5, 4, 3, 4, 2, 4, 5, 3, 4, 3, 2, 5][(step + song * 3) % 16];
        let f = hz(chord[arp] + key + 12);
        let mut bell = 0.;
        for k in 1..=16 {
            let p = k as f64;
            bell += sin(t * f * p + 0.3 * sin(t * f * 2.)) * 0.117 / p * (-t * (9. + p * 2.)).exp();
        }
        bell *= (t * 400.).min(1.)
            * ((0.15 - t) * 130.).min(1.)
            * if step % 2 == 0 { 1. } else { 0.32 };
        let bass =
            0.25 * sin(hz(chord[0] + key - 12) * a) * (a * 35.).min(1.) * ((0.6 - a) * 11.).min(1.);
        let idx = i % echo.len();
        let delay = echo[idx];
        echo[idx] = bell + 0.48 * delay;
        let rise = (beat / 4.).fract();
        let wash = (0.17 * smooth + 0.008 * n) * rise.powi(3);
        let fade = (time * 2.).min(1.) * ((bars as f64 * 2.4 - time) * 0.7).min(1.);
        for side in [0., 1.] {
            let mut pad = 0.;
            for &pitch in &chord[1..] {
                let phase = hz(pitch + key) * (time + 0.0007 * side * sin(time * 0.23));
                pad += (sin(phase) + 0.4 * sin(phase * 2.003) + 0.2 * sin(phase * 3.))
                    * 0.036
                    * sin(rise * 0.5);
            }
            let x = fade
                * (kick + hat + snare + bass + pad + bell + delay * (0.2 + side * 0.24) + wash);
            buf.write_all(&((x * 25500.).clamp(-32767., 32767.) as i16).to_le_bytes())
                .unwrap();
        }
    }
}
