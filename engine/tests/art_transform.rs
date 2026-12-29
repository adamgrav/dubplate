//! Public artwork transform behaviour on synthetic in-memory images.
use dubplate_engine::art::{Format, Picture, Transform};
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, Rgba, RgbaImage};
use std::io::Cursor;

fn settings(format: Format, edge: Option<u32>, quality: Option<u8>) -> Transform {
    Transform {
        format,
        longest_edge: edge,
        jpeg_quality: quality,
    }
}

fn jpeg(w: u32, h: u32, q: u8) -> Vec<u8> {
    let img = RgbImage::from_fn(w, h, |x, y| {
        Rgb([(x * 7) as u8, (y * 13) as u8, ((x + y) * 5) as u8])
    });
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q)
        .encode_image(&img)
        .unwrap();
    out
}

fn png(img: DynamicImage) -> Vec<u8> {
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .unwrap();
    out
}

fn opaque_png(w: u32, h: u32) -> Vec<u8> {
    png(DynamicImage::ImageRgb8(RgbImage::from_fn(w, h, |x, y| {
        Rgb([(x * 3) as u8, (y * 5) as u8, 90])
    })))
}

fn picture(data: Vec<u8>, mime: &str, kind: u8, description: &str) -> Picture {
    Picture {
        kind,
        description: description.into(),
        mime: mime.into(),
        data: data.into(),
    }
}

#[test]
fn aspect_ratio_and_no_upscale_identity() {
    let src = picture(jpeg(200, 100, 90), "image/jpeg", 4, "Back cover");
    let out = src
        .transform(settings(Format::Original, Some(64), None))
        .unwrap();
    assert_eq!(out.dimensions().unwrap(), (64, 32));
    assert_eq!(out.mime, "image/jpeg");
    assert_eq!((out.kind, out.description.as_str()), (4, "Back cover"));
    let small = picture(jpeg(48, 24, 90), "image/jpeg", 3, "Front");
    let same = small
        .transform(settings(Format::Original, Some(64), None))
        .unwrap();
    assert_eq!(same, small);
    assert!(std::sync::Arc::ptr_eq(&same.data, &small.data));
    assert_eq!(
        small.transform(settings(Format::Jpeg, None, None)).unwrap(),
        small
    );
}

#[test]
fn explicit_jpeg_quality_recompresses_at_same_size() {
    let src = picture(jpeg(96, 48, 95), "image/jpeg", 3, "");
    let out = src
        .transform(settings(Format::Jpeg, None, Some(10)))
        .unwrap();
    assert_eq!(out.dimensions().unwrap(), (96, 48));
    assert_eq!(out.mime, "image/jpeg");
    assert_ne!(out.data, src.data);
    assert!(out.data.len() < src.data.len());
}

#[test]
fn invalid_quality_and_dimensions_are_rejected() {
    let src = picture(jpeg(64, 64, 90), "image/jpeg", 3, "");
    for quality in [0u8, 101] {
        assert!(
            src.transform(settings(Format::Jpeg, None, Some(quality)))
                .is_err()
        );
    }
    for edge in [0u32, 31, 4097] {
        assert!(
            src.transform(settings(Format::Original, Some(edge), None))
                .is_err()
        );
    }
    for quality in [1u8, 100] {
        assert!(
            src.transform(settings(Format::Jpeg, None, Some(quality)))
                .is_ok()
        );
    }
}

#[test]
fn png_ignores_valid_jpeg_quality_but_not_range() {
    let src = picture(opaque_png(64, 32), "image/png", 3, "");
    let ok = src
        .transform(settings(Format::Png, Some(32), Some(5)))
        .unwrap();
    assert_eq!(ok.dimensions().unwrap(), (32, 16));
    assert_eq!(ok.mime, "image/png");
    for quality in [0u8, 101] {
        assert!(
            src.transform(settings(Format::Png, None, Some(quality)))
                .is_err()
        );
    }
}

#[test]
fn alpha_composites_white_for_jpeg_and_is_retained_for_png() {
    let img = RgbaImage::from_fn(64, 32, |x, _| {
        if x < 32 {
            Rgba([0, 0, 0, 0])
        } else {
            Rgba([0, 0, 0, 128])
        }
    });
    let src = picture(png(DynamicImage::ImageRgba8(img)), "image/png", 3, "");
    let to_jpeg = src
        .transform(settings(Format::Jpeg, Some(32), Some(95)))
        .unwrap();
    let jpeg = image::load_from_memory(&to_jpeg.data).unwrap().to_rgb8();
    let clear = jpeg.get_pixel(4, 8);
    assert!(
        clear.0.iter().all(|&v| v >= 240),
        "expected white over black, got {clear:?}"
    );
    let partial = jpeg.get_pixel(24, 8);
    assert!(
        partial.0.iter().all(|&v| (120..=135).contains(&v)),
        "expected blend, got {partial:?}"
    );
    let to_png = src
        .transform(settings(Format::Png, Some(32), None))
        .unwrap();
    let out = image::load_from_memory(&to_png.data).unwrap().to_rgba8();
    assert_eq!(out.dimensions(), (32, 16));
    assert_eq!(out.get_pixel(4, 8).0[3], 0);
    let alpha = out.get_pixel(24, 8).0[3];
    assert!(
        (120..=136).contains(&alpha),
        "expected retained fractional alpha, got {alpha}"
    );
}

#[test]
fn stale_mime_follows_actual_bytes_and_metadata_is_kept() {
    let src = picture(opaque_png(80, 40), "image/jpeg", 6, "Band photo");
    let out = src
        .transform(settings(Format::Original, Some(32), None))
        .unwrap();
    assert_eq!(out.mime, "image/png");
    assert_eq!(image::guess_format(&out.data).unwrap(), ImageFormat::Png);
    assert_eq!(out.dimensions().unwrap(), (32, 16));
    assert_eq!((out.kind, out.description.as_str()), (6, "Band photo"));
    let src = picture(jpeg(80, 40, 90), "image/png", 3, "");
    let out = src
        .transform(settings(Format::Original, Some(32), None))
        .unwrap();
    assert_eq!(out.mime, "image/jpeg");
    assert_eq!(image::guess_format(&out.data).unwrap(), ImageFormat::Jpeg);
}
