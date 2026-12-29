//! Reproducible artwork size and fidelity comparison, entirely in memory.
use anyhow::Result;
use dubplate_engine::art::{Format, Picture, Transform};
use image::{
    Rgb, RgbImage,
    imageops::{FilterType::Lanczos3, resize},
};
use std::io::Cursor;

fn master(style: &str) -> RgbImage {
    let mut seed = 504_u32;
    RgbImage::from_fn(1800, 1800, |x, y| {
        let u = x as f64 / 1800.;
        let v = y as f64 / 1800.;
        let r = (u - 0.53).hypot(v - 0.45);
        let sun = r < 0.32;
        let wave = (13. * u + 2. * v).sin();
        let water = v > 0.60 + 0.06 * wave;
        let color = match (water, sun) {
            (true, _) => [18., 88., 107.],
            (_, true) => [235., 94., 39.],
            _ => [236., 219., 167.],
        };
        let shade = match style {
            "gradient" => 25. * wave * v - 38. * r,
            "linework" => {
                if (sun && x % 13 < 3) || (water && (y + (wave * 120. + 120.) as u32) % 17 < 3) {
                    -88.
                } else {
                    0.
                }
            }
            _ => {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                (seed >> 24) as f64 * 0.36 - 46. + 12. * wave
            }
        };
        Rgb(color.map(|c| (c + shade) as u8))
    })
}

// Compare both encodes at the same display resolution, in 8-bit RGB.
fn psnr(reference: &RgbImage, decoded: &RgbImage) -> f64 {
    let side = reference.width();
    let shown = resize(decoded, side, side, Lanczos3);
    let error = reference
        .iter()
        .zip(shown.iter())
        .map(|(&a, &b)| (f64::from(a) - f64::from(b)).powi(2))
        .sum::<f64>();
    10. * (255. * 255. * reference.len() as f64 / error).log10()
}

fn main() -> Result<()> {
    println!("style,edge,quality,bytes,bytes_12_tracks,psnr_600,psnr_1200");
    for style in ["gradient", "linework", "grain"] {
        let master = master(style);
        let mut png = Cursor::new(Vec::new());
        master.write_to(&mut png, image::ImageFormat::Png)?;
        let source = Picture {
            kind: 3,
            description: String::new(),
            mime: "image/png".into(),
            data: png.into_inner().into(),
        };
        let small = resize(&master, 600, 600, Lanczos3);
        let large = resize(&master, 1200, 1200, Lanczos3);
        for edge in [600, 1200] {
            for quality in [76, 84, 92] {
                let pic = source.transform(Transform {
                    format: Format::Jpeg,
                    longest_edge: Some(edge),
                    jpeg_quality: Some(quality),
                })?;
                let decoded = image::load_from_memory(&pic.data)?.into_rgb8();
                assert_eq!(decoded.dimensions(), (edge, edge));
                let bytes = pic.data.len();
                println!(
                    "{style},{edge},{quality},{bytes},{},{:.2},{:.2}",
                    bytes * 12,
                    psnr(&small, &decoded),
                    psnr(&large, &decoded)
                );
            }
        }
    }
    Ok(())
}
