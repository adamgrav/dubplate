//! Stage a title change on one FLAC and convert it to a new Everyday AAC copy.
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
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
    let item = Item { track, patch };

    // Everyday is AAC in M4A at 256 kbps, keeping tags and artwork.
    let settings = Settings {
        format: Format::Aac,
        quality: 256,
        ..Settings::default()
    };
    let plan = Plan::build(vec![item], &output, settings, &cancel)?;
    let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})?;
    println!("{}", path.display());
    Ok(())
}
