//! Stage a title and a trial JPEG cover on one FLAC and convert it to a new Everyday AAC copy.
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    art::{self, Transform},
    convert::{self, Format, Plan, Settings},
    edit::Patch,
    media,
    save::Item,
    tools::Cancel,
};
use std::path::PathBuf;

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let source = PathBuf::from(args.next().context("Pass an absolute FLAC path")?);
    let output = PathBuf::from(args.next().context("Pass an existing output directory")?);
    ensure!(
        args.next().is_none(),
        "Usage: edition <absolute.flac> <existing-directory>"
    );
    ensure!(source.is_absolute(), "Pass an absolute FLAC path");
    ensure!(
        source
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("flac")),
        "Pass a FLAC file"
    );
    ensure!(output.is_dir(), "Output directory does not exist");

    let cancel = Cancel::default();
    let track = media::read(&source, &cancel)?;
    let mut patch = Patch::default();
    patch.put(
        &track.tags,
        "TITLE",
        vec![format!("{} (Everyday)", track.title())],
    )?;
    let mut staged_digest = None;
    if let Some(front) = art::embedded(&source)?.into_iter().find(|p| p.kind == 3) {
        let trial = front.transform(Transform {
            format: art::Format::Jpeg,
            longest_edge: Some(600),
            jpeg_quality: Some(84),
        })?;
        let (width, height) = trial.dimensions()?;
        println!(
            "Front artwork · {} bytes · {width} × {height}",
            trial.data.len()
        );
        staged_digest = Some(trial.digest());
        patch.art.insert(trial.kind, Some(trial));
    }
    let item = Item { track, patch };

    // Everyday is AAC in M4A at 256 kbps, keeping tags and artwork.
    let settings = Settings {
        format: Format::Aac,
        quality: 256,
        ..Settings::default()
    };
    let plan = Plan::build(vec![item], &output, settings, &cancel)?;
    let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
    if let Some(digest) = staged_digest {
        let pictures = art::embedded(&path)?;
        let front = pictures
            .iter()
            .find(|p| p.kind == 3)
            .context("Converted M4A has no front artwork")?;
        ensure!(
            front.mime == "image/jpeg",
            "Converted front artwork is {} instead of image/jpeg",
            front.mime
        );
        ensure!(front.digest() == digest, "Converted front artwork changed");
    }
    println!("{}", path.display());
    Ok(())
}
