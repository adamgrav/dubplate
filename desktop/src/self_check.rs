//! Run the installed application against its own demo album, without any devices.
use crate::library::samples;
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    analysis, art,
    convert::{self, FORMATS, Plan, Settings},
    edit::Patch,
    media, playback,
    save::Item,
    tag,
    tools::Cancel,
};

// No library preferences, recovery records or user files are loaded here.
pub fn check() -> Result<()> {
    let start = std::time::Instant::now();
    let app = crate::app().with_state(crate::State::default());
    let mut rt = app.headless_runtime((1280., 820.), rune::Env::new(false, 1.));
    rt.frame(1. / 60.);
    ensure!(
        rt.presented("window").is_some(),
        "Rune did not present a window"
    );
    let [logo_x, _, _, _] = rt.presented("logo").context("Missing toolbar")?.0;
    ensure!(
        !cfg!(target_os = "macos") || logo_x >= 95.,
        "Toolbar overlaps native window buttons"
    );
    println!(
        "Rune layout in {:.1} ms",
        start.elapsed().as_secs_f64() * 1000.
    );
    let folder = tempfile::tempdir()?;
    let cancel = Cancel::default();
    let root = dubplate_engine::save::storage::canonicalize(&samples())?;
    let source = media::read(&root.join("01.flac"), &cancel)?;
    let mut patch = Patch::default();
    patch.put(&source.tags, "ALBUMARTIST", vec!["Dubplate".into()])?;
    let mut plots = Vec::new();
    for name in ["01.flac", "02.flac", "03.m4a"] {
        let t = media::read(&root.join(name), &cancel)?;
        ensure!(t.get("ALBUM") == "Tidal Studies", "Invalid demo metadata");
        let preview = art::embedded(&t.path)?
            .first()
            .context("Missing artwork")?
            .thumbnail(160)?;
        ensure!(
            preview.width == 640 && preview.height == 640,
            "Invalid artwork"
        );
        let s = analysis::analyze(&t, analysis::Request::default(), &cancel, |_| {})?;
        ensure!(
            s.complete && s.measured >= 9.5,
            "Incomplete analysis of {name}"
        );
        if plots.len() < 2 {
            plots.push(dubplate_engine::png::Panel {
                title: t.title().into(),
                axis: dubplate_engine::raster::Axis::from_spectra(Default::default(), &s, None),
                data: std::sync::Arc::new(s.clone()),
            });
        }
        let frames = playback::decode(&t, 48000, 1., Some(1.25), &cancel, |_| Ok(()))?;
        ensure!(
            frames.abs_diff(12000) < 3,
            "Unexpected seek length for {name}"
        );
        let edit = tag::prepare(&t, &patch, folder.path(), &cancel)?;
        ensure!(
            media::read(edit.path(), &cancel)?.get("ALBUMARTIST") == "Dubplate",
            "Tag round trip failed"
        );
        println!(
            "{name} · {} · {:.2} s · analysis, seek and verified edit",
            t.codec, s.measured
        );
    }
    ensure!(
        plots[0].data.high_db.context("No reference spectrum")?
            > plots[1].data.high_db.context("No filtered spectrum")? + 35.,
        "Filtered demo spectrum does not match the reference"
    );
    let plot = folder.path().join("comparison.png");
    dubplate_engine::png::save(&plot, &plots, &cancel)?;
    ensure!(plot.metadata()?.len() > 8192, "Incomplete PNG comparison");
    println!("A/B spectra and PNG export verified");
    for &format in FORMATS {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.template = format!("{format:?}/{{title}}");
        let item = Item {
            track: source.clone(),
            patch: patch.clone(),
        };
        let plan = Plan::build(vec![item], folder.path(), settings, &cancel)?;
        let path = convert::convert(&plan, &plan.tasks[0], &cancel, |_| {})
            .with_context(|| format!("{} export", format.label()))?;
        let t = media::read(&path, &cancel)?;
        if format.tags() {
            ensure!(
                t.get("ALBUMARTIST") == "Dubplate" && !art::embedded(&t.path)?.is_empty(),
                "Export metadata mismatch"
            );
        }
        if matches!(format, convert::Format::Flac | convert::Format::Opus) {
            let zoom = analysis::Request {
                start: 2.5,
                length: Some(2.),
                ..Default::default()
            };
            let delta = analysis::difference::compare(&source, &t, zoom, &cancel, |_| {})?;
            let m = delta.measures;
            ensure!(
                m.correlation.is_some_and(|r| r > 0.95)
                    && m.identical == (format == convert::Format::Flac)
                    && (m.duration() - 2.).abs() < 0.001,
                "Unexpected {} difference",
                format.label()
            );
            println!("{} · decoded difference verified", format.label());
        }
        let frames = playback::decode(&t, 44100, 1., Some(1.5), &cancel, |_| Ok(()))?;
        ensure!(frames > 20000, "Insufficient audio from {}", format.label());
        println!("{} · verified and reopened", format.label());
    }
    source.stamp.check(&source.path)?;
    println!("Passed in {:.2} s", start.elapsed().as_secs_f64());
    Ok(())
}
