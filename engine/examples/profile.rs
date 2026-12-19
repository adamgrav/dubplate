//! Measure a local track using the same analyzer and rendering code as the app.
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    analysis::{self, Channel, Request},
    media,
    raster::{self, Axis},
    tools::Cancel,
};
use std::path::PathBuf;
use std::time::Instant;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().context("Pass an audio file")?).canonicalize()?;
    let reference = args.next().map(PathBuf::from);
    let cancel = Cancel::default();
    let track = media::read(&path, &cancel)?;
    let start = Instant::now();
    let request = if reference.is_some() {
        Request {
            channel: Channel::Left,
            ..Default::default()
        }
    } else {
        Request::default()
    };
    let mut reports = 0;
    let mut slowest = 0f64;
    let mut pixels = Vec::new();
    let s = analysis::analyze(&track, request, &cancel, |s| {
        let t = Instant::now();
        pixels = raster::render(&s, Axis::from_spectra(Default::default(), &s, None));
        slowest = slowest.max(t.elapsed().as_secs_f64() * 1000.);
        reports += 1;
    })?;
    std::hint::black_box(&pixels);
    let elapsed = start.elapsed().as_secs_f64();
    let t = Instant::now();
    std::hint::black_box(raster::render(
        &s,
        Axis::from_spectra(Default::default(), &s, None),
    ));
    let final_ms = t.elapsed().as_secs_f64() * 1000.;
    println!(
        "{:.2} s at {} Hz · {:.3} s analysis · {:.1}× realtime · {reports} updates · {:.2} ms slowest render · {final_ms:.2} ms final render",
        s.measured,
        s.rate,
        elapsed,
        s.measured / elapsed,
        slowest
    );
    ensure!(!s.short && s.complete, "Incomplete measurement");
    if let Some(reference) = reference {
        // Optional independent comparison. Input comprises 1600 columns of
        // 1024 little-endian f32 dB levels, excluding the Nyquist endpoint.
        let bytes = std::fs::read(reference)?;
        ensure!(
            bytes.len() == s.bins.len() * 4,
            "Reference dimensions differ"
        );
        let external: Vec<_> = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let data: Vec<_> = s.bins.iter().map(|&v| v as f32 * 0.625 - 150.).collect();
        // A Hann-windowed full-scale sine has a peak magnitude of N/4.
        // Spek 0.8.5 normalizes this by N. Compare relative levels.
        let bands = |v: &[f32]| {
            let mut bands = [-160f32; 4];
            for (i, &db) in v.iter().enumerate() {
                let hz = (i % s.rows()) * s.rate as usize / request.fft;
                let b = match hz {
                    0..10000 => 0,
                    10000..12000 => 1,
                    12000..16000 => 2,
                    _ => 3,
                };
                bands[b] = bands[b].max(db);
            }
            bands.map(|x| x - bands[0])
        };
        println!(
            "Band maxima relative to <10 kHz, split at 10/12/16 kHz · reference {:?} · Dubplate {:?}",
            bands(&external),
            bands(&data)
        );
        let strongest = |v: &[f32]| {
            v.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .unwrap()
                .0
        };
        let mut offsets: Vec<_> = external
            .chunks_exact(s.rows())
            .zip(data.chunks_exact(s.rows()))
            .filter(|(a, _)| a.iter().any(|&v| v > -65.))
            .map(|(a, b)| strongest(a).abs_diff(strongest(b)))
            .collect();
        if !offsets.is_empty() {
            offsets.sort();
            let near = offsets.iter().filter(|&&d| d <= 1).count();
            println!(
                "Dominant bin within one bin on {near}/{} active columns, median difference {} bins",
                offsets.len(),
                offsets[offsets.len() / 2]
            );
        }
    }
    Ok(())
}
