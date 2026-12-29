//! Capture the synthetic album using real workers. Folder browsing and
//! codec comparison use disposable media in isolated temporary directories.
use crate::{State, TextEdit, batch, editor, library, operations::Page, scope};
use dubplate_engine::{edit::History, media, template::Template, tools::Cancel};
use std::time::{Duration, Instant};

type Scene = (&'static str, fn(&mut State));
pub const ALL: &[Scene] = &[
    ("album", album),
    ("updates", updates),
    ("spectrum", spectrum),
    ("reveal", reveal),
    ("classic", classic),
    ("inline", inline),
    ("compare", compare),
    ("collection", collection),
    ("difference", difference),
    ("bandwidth", bandwidth),
    ("table", table),
    ("artwork", artwork),
    ("art-preview", art_preview),
    ("art-split", art_split),
    ("fields", fields),
    ("batch-art", batch_art),
    ("rename", rename),
    ("review", review),
    ("drafts", drafts),
    ("retry", retry),
    ("convert", convert),
    ("lossless-review", lossless_review),
    ("save-preset", save_preset),
    ("collision", collision),
    ("history", history),
    ("help", help),
    ("empty", empty),
    ("recent", recent),
];

fn updates(s: &mut State) {
    album(s);
    s.updates.visible = true;
    s.updates.phase = crate::update::Phase::Available;
    s.updates.version = "0.1.3".into();
}

fn empty(s: &mut State) {
    *s = State {
        started: true,
        ..State::default()
    };
}

fn recent(s: &mut State) {
    empty(s);
    s.prefs.favorites = vec!["Recordings".into(), "Field notes".into()];
    s.prefs.recent = [
        "Tidal Studies",
        "Winter sessions",
        "Room tone",
        "Live sets",
        "Demos",
        "Archive",
    ]
    .map(Into::into)
    .into();
}

fn wait(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(30), "scene timed out");
        std::thread::sleep(Duration::from_millis(4));
    }
}

fn tracks(s: &mut State) {
    empty(s);
    s.library.demo = true;
    s.library.roots = vec![library::samples()];
    s.browser.show(&s.library.roots, true, false, &s.wake);
    wait(|| s.browser.poll(false, &mut rune::Tx::default()));
    let cancel = Cancel::default();
    let mut paths = Vec::new();
    media::discover(&[library::samples()], false, &cancel, |entry| {
        paths.push(entry.unwrap())
    });
    assert_eq!(paths.len(), 5, "generate the sample album first");
    for (i, p) in paths.into_iter().enumerate() {
        let t = media::read(&p, &cancel).unwrap();
        s.library.push(p);
        s.library.loaded(i, Ok((t, None)));
    }
}

fn settle(s: &mut State) {
    s.refresh();
    wait(|| {
        s.poll_scope(f64::INFINITY);
        s.poll_art();
        s.poll_batch();
        !s.inspect.busy()
            && !s.scope.busy()
            && s.reveal_wake(0.).is_none()
            && !s.artwork.busy()
            && !s.batch.busy()
    });
    assert!(s.inspect.error.is_none() && s.batch.error.is_none());
}

fn album(s: &mut State) {
    tracks(s);
    settle(s);
}

fn spectrum(s: &mut State) {
    album(s);
    s.layout = crate::Layout::Spectrum;
}

fn reveal(s: &mut State) {
    album(s);
    s.inspect.reveal.hold(0.55);
}

fn classic(s: &mut State) {
    tracks(s);
    s.prefs.scale.palette = dubplate_engine::raster::ColorMap::Classic;
    settle(s);
}

fn inline(s: &mut State) {
    album(s);
    s.inline(0, "TITLE", &mut rune::Tx::default());
}

fn compare(s: &mut State) {
    album(s);
    s.layout = crate::Layout::Spectrum;
    s.scope.reference = Some(scope::Reference {
        track: s.library.track().unwrap().clone(),
        view: std::mem::take(&mut s.inspect),
    });
    s.library.select(1, false, false);
    settle(s);
}

fn collection(s: &mut State) {
    empty(s);
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap().join("Recordings");
    let folder = root.join("Tidal Studies");
    for name in ["Field notes", "Tidal Studies", "Winter sessions"] {
        std::fs::create_dir_all(root.join(name)).unwrap();
    }
    let source = library::samples();
    for (file, title) in [
        ("01.flac", "01 Breakwater.flac"),
        ("02.flac", "02 Breakwater (12 kHz).flac"),
        ("03.m4a", "03 Low Water.m4a"),
        ("04.mp3", "04 Buoy Lines.mp3"),
        ("05.flac", "05 Overfall.flac"),
    ] {
        std::fs::copy(source.join(file), folder.join(title)).unwrap();
    }
    s.prefs.sidebar = 250.;
    s.prefs.large_cover = true;
    let mut tx = rune::Tx::default();
    s.open(vec![folder], false, &mut tx);
    wait(|| {
        s.poll(0., &mut tx);
        s.library.scan.is_none() && !s.browser.busy()
    });
    settle(s);
    s.parent_folder(&mut tx);
    wait(|| {
        s.browser.poll(false, &mut tx);
        !s.browser.busy()
    });
    assert_eq!(s.browser.rows.len(), 9);
    s.prefs.favorites.push(root);
    s.compare(&mut tx);
    s.layout = crate::Layout::Spectrum;
    settle(s);
}

fn difference(s: &mut State) {
    compare(s);
    s.start_difference();
    settle(s);
    assert!(s.scope.visible_difference().unwrap().view.plot.is_some());
}

fn bandwidth(s: &mut State) {
    use dubplate_engine::{
        convert::{self, Format, Plan, Settings},
        edit::Patch,
        save::Item,
    };
    album(s);
    let temp = tempfile::tempdir().unwrap();
    let token = Cancel::default();
    let encode = |track: &media::Track, format: Format, rate: u32| {
        let mut settings = Settings::default();
        settings.switch(format);
        settings.rate = rate;
        settings.template = "{filename}".into();
        let item = Item {
            track: track.clone(),
            patch: Patch::default(),
        };
        let plan = Plan::build(vec![item], temp.path(), settings, &token).unwrap();
        let output = convert::convert(&plan, &plan.tasks[0], &token, |_| {}).unwrap();
        media::read(&output, &token).unwrap()
    };
    let a = encode(s.library.track().unwrap(), Format::Flac, 44100);
    let b = encode(&a, Format::Opus, 48000);
    s.begin_comparison(a, b, &mut rune::Tx::default());
    settle(s);
    let a = s
        .scope
        .reference
        .as_ref()
        .unwrap()
        .view
        .plot
        .as_ref()
        .unwrap();
    let b = s.inspect.plot.as_ref().unwrap();
    assert_eq!(a.axis, b.axis);
    assert_eq!(a.axis.max_hz, 24000.);
    assert!(a.spectrum.level(1., 23000.).is_none());
    assert!(b.spectrum.level(1., 23000.).is_some());
}

fn fields(s: &mut State) {
    album(s);
    s.editor.tab = editor::Tab::Raw;
    s.editor.picker.open = true;
    s.editor.custom_key = TextEdit::new("date");
    s.editor.picker.cursor = Some(1);
}

fn artwork(s: &mut State) {
    tracks(s);
    s.editor.tab = editor::Tab::Artwork;
    settle(s);
}

fn art_preview(s: &mut State) {
    artwork(s);
    let front = s.pictures().into_iter().find(|p| p.kind == 3).unwrap();
    s.resize_picture(front, &mut rune::Tx::default());
    s.set_art_control(crate::artwork::Control::Edge, 600);
    settle(s);
    assert!(s.artwork.adjustment.as_ref().unwrap().changed());
}

fn art_split(s: &mut State) {
    art_preview(s);
    s.compare_artwork();
    settle(s);
}

fn batch_art(s: &mut State) {
    artwork(s);
    s.batch.active = true;
    settle(s);
}

fn table(s: &mut State) {
    tracks(s);
    s.layout = crate::Layout::Table;
    s.library.select_all();
    s.prefs.columns.extend([
        library::Column::AlbumArtist,
        library::Column::Date,
        library::Column::Genre,
    ]);
    settle(s);
}

fn rename(s: &mut State) {
    tracks(s);
    s.library.select_all();
    s.batch.active = true;
    s.batch.choose(batch::Mode::Rename);
    settle(s);
}

fn edited(s: &mut State) {
    tracks(s);
    s.library.select_all();
    let template = Template::parse("{track:02} - {title}").unwrap();
    s.apply_group(&s.library.chosen(), |_, t, patch| {
        patch.put(&t.tags, "ALBUM", vec!["Tidal Studies (Deluxe)".into()])?;
        patch.rename(&t.path, template.render(t, &media::extension(&t.path))?)
    })
    .unwrap();
}

fn review(s: &mut State) {
    edited(s);
    let mut tx = rune::Tx::default();
    s.show_review(&mut tx);
    wait(|| {
        s.poll_ops(&mut tx);
        !s.ops.busy()
    });
    assert_eq!(s.ops.lines.len(), 10);
}

fn drafts(s: &mut State) {
    edited(s);
    let drafts = s
        .editor
        .history
        .pending()
        .iter()
        .map(|(path, entry)| {
            let display = std::path::Path::new("Tidal Studies").join(path.file_name().unwrap());
            (display, entry.clone())
        })
        .collect();
    s.editor.history = History::restore(drafts);
    s.ops.page = Page::Drafts;
    s.refresh_drafts();
}

fn retry(s: &mut State) {
    drafts(s);
    s.editor.confirm_exit = true;
    s.editor.storage_error =
        Some("Drafts not saved. There is no space left on this volume.".into());
}

fn convert(s: &mut State) {
    tracks(s);
    s.library.select_all();
    let mut tx = rune::Tx::default();
    s.show_queue(&mut tx);
    s.queue.pattern = TextEdit::new("{albumartist}/{album}/{track:02} - {title}");
    wait(|| {
        s.poll_queue(&mut tx);
        !s.queue.busy()
    });
    assert_eq!(s.queue.tasks().len(), 5);
}

fn lossless_review(s: &mut State) {
    convert(s);
    let output = tempfile::tempdir().unwrap();
    s.set_format(dubplate_engine::convert::Format::Flac);
    s.queue.folder = Some(output.path().to_path_buf());
    let mut tx = rune::Tx::default();
    wait(|| {
        s.poll_queue(&mut tx);
        !s.queue.busy()
    });
    let plan = s.queue.plan.as_ref().expect("expected a reviewed queue");
    assert!(plan.needs_lossless_override());
    assert!(output.path().read_dir().unwrap().next().is_none());
    // Keep the host path and random temporary name out of the capture.
    s.queue.folder = Some("Tidal Studies/Working copies".into());
}

fn save_preset(s: &mut State) {
    convert(s);
    s.queue.preset_edit = Some(crate::queue::PresetEdit::Save);
    s.queue.preset_name = TextEdit::new("Portable library");
}
fn collision(s: &mut State) {
    convert(s);
    s.queue.pattern = TextEdit::new("{album}");
    let mut tx = rune::Tx::default();
    wait(|| {
        s.poll_queue(&mut tx);
        !s.queue.busy()
    });
    assert!(
        s.queue
            .error
            .as_deref()
            .is_some_and(|e| e.contains("Duplicate"))
    );
    assert!(s.queue.tasks().is_empty());
}

fn history(s: &mut State) {
    empty(s);
    s.ops.page = Page::History;
}

fn help(s: &mut State) {
    empty(s);
    s.ops.page = Page::Help;
}

#[test]
fn accessibility_of_synthetic_scenes() {
    let mut failures = Vec::new();
    for &(name, setup) in ALL {
        for (size, dark, scale) in [((970., 660.), false, 1.), ((1440., 900.), true, 2.)] {
            let mut rt = crate::app().headless_runtime(size, rune::Env::new(dark, scale));
            setup(&mut rt.state);
            rt.frame(1. / 60.);
            rt.frame(1. / 60.);
            for issue in rt.a11y_audit_with(&rune::A11yAuditOptions::all()) {
                failures.push(format!(
                    "{name}/{} {} {:?} {} {}",
                    size.0, issue.rule, issue.key, issue.role, issue.detail
                ));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "{} issues:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
