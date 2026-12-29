use anyhow::Result;
use dubplate_engine::{
    art::{self, Format, Picture, Transform},
    edit::Patch,
    media, tag,
    tools::{self, Cancel},
};
use std::{io::Cursor, path::Path};

#[test]
fn prepared_artwork_keeps_audio_and_other_metadata() -> Result<()> {
    let cancel = Cancel::default();
    let dir = tempfile::tempdir()?;
    let samples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../target/samples");
    let mut bytes = Cursor::new(Vec::new());
    let img = image::RgbImage::from_fn(1200, 1200, |x, y| {
        image::Rgb([(x / 6) as u8, (y / 5) as u8, 95])
    });
    img.write_to(&mut bytes, image::ImageFormat::Png)?;
    let png = Picture {
        kind: 3,
        description: String::new(),
        mime: "image/png".into(),
        data: bytes.into_inner().into(),
    };
    let jpeg = |edge| {
        png.transform(Transform {
            format: Format::Jpeg,
            longest_edge: Some(edge),
            jpeg_quality: Some(84),
        })
    };
    let front = [
        jpeg(600)?,
        jpeg(1200)?,
        Picture::from_file(&samples.join("cover.jpg"), 3)?.transform(Transform {
            format: Format::Png,
            ..Default::default()
        })?,
    ];
    assert_eq!(front[0].dimensions()?, (600, 600));
    assert_eq!(front[1].dimensions()?, (1200, 1200));
    for name in ["01.flac", "03.m4a"] {
        let original = samples.join(name);
        let payload = tag::payload(&original, &cancel)?;
        let track = media::read(&original, &cancel)?;
        for expected in &front {
            let mut patch = Patch::default();
            patch.art.insert(3, Some(expected.clone()));
            let stage = tag::prepare(&track, &patch, dir.path(), &cancel)?;
            let embedded = art::embedded(stage.path())?;
            assert_eq!(embedded.len(), 1);
            assert_eq!(&embedded[0], expected);
            // Check another reader can find exactly the reviewed bytes.
            let mut cmd = tools::command("ffmpeg");
            tools::input(&mut cmd, stage.path())?;
            cmd.args(["-map", "0:v:0", "-c:v", "copy", "-f", "data", "pipe:1"]);
            let extracted = tools::output(&mut cmd, &cancel, art::MAX_PICTURE_BYTES as u64)?;
            assert_eq!(blake3::hash(&extracted).as_bytes(), &expected.digest());
            let out = media::read(stage.path(), &cancel)?;
            assert_eq!(out.tags, track.tags, "{name}");
            assert_eq!(tag::payload(stage.path(), &cancel)?, payload);
        }
    }
    let original = samples.join("01.flac");
    let payload = tag::payload(&original, &cancel)?;
    let tags = media::read(&original, &cancel)?.tags;
    let back = Picture {
        kind: 4,
        description: "Back cover".into(),
        ..front[2].clone()
    };
    let seed = Patch {
        art: [(4, Some(back.clone()))].into(),
        ..Default::default()
    };
    let seeded_path = dir.path().join("seeded.flac");
    tag::prepare(
        &media::read(&original, &cancel)?,
        &seed,
        dir.path(),
        &cancel,
    )?
    .persist_noclobber(&seeded_path)?;
    let seeded = media::read(&seeded_path, &cancel)?;
    let replace = Patch {
        art: [(3, Some(front[0].clone()))].into(),
        ..Default::default()
    };
    let replaced = tag::prepare(&seeded, &replace, dir.path(), &cancel)?;
    let mut embedded = art::embedded(replaced.path())?;
    embedded.sort_by_key(|p| p.kind);
    assert_eq!(embedded.len(), 2);
    assert_eq!(&embedded[0], &front[0]);
    assert_eq!(&embedded[1], &back);
    let out = media::read(replaced.path(), &cancel)?;
    assert_eq!(out.tags, tags);
    assert_eq!(tag::payload(replaced.path(), &cancel)?, payload);
    Ok(())
}
