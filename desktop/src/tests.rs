use super::*;
use rune::{Env, Runtime};
use std::time::{Duration, Instant};
const DT: f64 = 1. / 60.;
fn wait(rt: &mut Runtime<State>, f: impl Fn(&State) -> bool) {
    let start = Instant::now();
    loop {
        rt.frame(DT);
        if f(&rt.state) {
            break;
        }
        assert!(
            start.elapsed() < Duration::from_secs(15),
            "timed out: {} {:?}",
            rt.state.status,
            rt.state.inspect.error
        );
        std::thread::sleep(Duration::from_millis(6));
    }
    rt.frame(DT);
}
fn open_demo(rt: &mut Runtime<State>) {
    rt.frame(DT);
    rt.click("demo");
    loaded(rt);
}

fn loaded(rt: &mut Runtime<State>) {
    wait(rt, |s| {
        s.library.loaded >= 5 && s.library.scan.is_none() && !s.inspect.busy()
    });
    assert!(
        rt.state.inspect.error.is_none(),
        "{:?}",
        rt.state.inspect.error
    );
}
#[test]
fn startup_leaves_recent_folders_closed_until_selected_or_resume_is_enabled() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    std::fs::write(folder.join("Recording.wav"), silent_wav()).unwrap();
    for resume in [false, true] {
        let mut state = State::default();
        state.prefs.remember(folder.clone());
        state.prefs.resume = resume;
        state.prefs.show_side = false;
        state.layout = Layout::Spectrum;
        let mut rt = app()
            .with_state(state)
            .headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
        rt.frame(DT);
        if !resume {
            assert!(rt.state.library.roots.is_empty() && rt.state.library.scan.is_none());
            assert!(rt.presented("welcome").is_some());
            assert!(rt.presented("open").is_some());
            assert!(rt.presented("demo").is_some());
            rt.click("recent-0");
        }
        wait(&mut rt, |s| {
            s.library.loaded == 1 && s.library.scan.is_none()
        });
        assert_eq!(rt.state.library.roots, std::slice::from_ref(&folder));
        assert!(!rt.state.library.demo);
        assert!(rt.presented("welcome").is_none());
    }
}

#[test]
fn resume_without_recent_folders_stays_empty_and_demo_is_optional() {
    let mut state = State::default();
    state.prefs.resume = true;
    let mut rt = app()
        .with_state(state)
        .headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    rt.frame(DT);
    assert!(rt.state.library.roots.is_empty() && rt.state.library.scan.is_none());
    assert!(rt.presented("recent").is_none());
    rt.key(KeyEvent {
        key: Key::Command('d'),
        mods: rune::Mods::SHIFT,
    });
    loaded(&mut rt);
    assert!(rt.state.library.demo && rt.state.prefs.recent.is_empty());
}

#[test]
fn browse_and_drop() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    assert!(rt.state.library.demo);
    assert_eq!(rt.state.library.active, Some(0));
    let rect = rt.presented("viewport").unwrap().0;
    assert!(rect[3] >= 160., "{rect:?}");
    let graph = rt.presented("graph").unwrap().0;
    assert!(graph[1] >= rect[1] + rect[3]);
    assert!(graph[3] > 120.);
    rt.click("track-1");
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(1));
    rt.key(KeyEvent {
        key: Key::Down,
        mods: rune::Mods::SHIFT,
    });
    rt.frame(DT);
    assert_eq!(rt.state.library.selected.len(), 2);
    rt.key(KeyEvent::from(Key::Up));
    loaded(&mut rt);
    let s = &rt.state;
    assert_eq!(s.library.active, Some(1));
    assert!(s.inspect.path.as_ref().unwrap().ends_with("02.flac"));
    let plot = s.inspect.plot.as_ref().unwrap();
    assert!(plot.spectrum.complete);
    assert!(plot.spectrum.level(15., 18000.).unwrap() < -70.);
    rt.click("chart-mode");
    rt.frame(DT);
    assert!(rt.state.layout == Layout::Spectrum);
    rt.key(KeyEvent::from(Key::Command('3')));
    rt.frame(DT);
    assert!(rt.state.layout == Layout::Table);
    rt.drop_files(vec![library::samples()], Some((500., 300.)));
    loaded(&mut rt);
    assert!(!rt.state.library.demo);
    assert_eq!(rt.state.library.active, Some(0));
}
#[test]
fn virtual_table_reaches_last_row() {
    let mut rt = app().headless_runtime((970., 660.), Env::new(true, 1.));
    for n in 0..10_000 {
        rt.state.library.push(format!("track {n}.wav").into());
    }
    rt.frame(DT);
    assert!(rt.find("track-0").is_some());
    assert!(rt.find("track-9999").is_none());
    rt.key(KeyEvent::from(Key::End));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(9999));
    assert!(rt.find("track-9999").is_some());
}

#[test]
fn compare_zoom_axis_and_export() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("compare");
    loaded(&mut rt);
    let p = rt.state.scope.reference.as_ref().unwrap();
    assert!(p.track.path.ends_with("01.flac"));
    assert!(rt.state.library.track().unwrap().path.ends_with("02.flac"));
    assert_eq!(
        p.view.plot.as_ref().unwrap().axis,
        rt.state.inspect.plot.as_ref().unwrap().axis
    );
    let [x, y, w, h] = rt.presented("graph").unwrap().0;
    assert!(h > 60., "graph height {h}");
    let y = y + h / 2.;
    rt.pointer_move(x + w * 0.25, y);
    rt.frame(DT);
    assert!(rt.state.scope.pointer.is_some());
    for graph in ["graph", "graph-a"] {
        let [gx, gy, gw, gh] = rt.presented(graph).unwrap().0;
        // The split layout shares a single time axis beneath B.
        if graph == "graph" {
            let [mid, _, tw, _] = rt.presented(&format!("{graph}-tick-3")).unwrap().0;
            assert!(
                tw > 12. && (mid + tw / 2. - gx - gw / 2.).abs() <= 1.,
                "time label width {tw} at {mid}"
            );
        }
        let [tick, _, _, _] = rt.presented(&format!("{graph}-time")).unwrap().0;
        let [_, freq, _, _] = rt.presented(&format!("{graph}-frequency")).unwrap().0;
        assert!((tick - gx - gw * 0.25).abs() <= 1.);
        assert!((freq - gy - gh * 0.5).abs() <= 1.);
    }
    rt.pointer_down(x + w * 0.25, y);
    rt.pointer_move(x + w * 0.5, y);
    rt.pointer_up(x + w * 0.5, y);
    wait(&mut rt, |s| !s.inspect.busy() && !s.scope.busy());
    let (a, t) = rt.state.scope.range.unwrap();
    assert!(a > 9. && a < 10. && (t - a).abs() < 0.1);
    rt.click("pan-right");
    rt.frame(DT);
    assert!(rt.state.scope.range.unwrap().0 > a);
    rt.click("reset");
    rt.frame(DT);
    assert!(rt.state.scope.range.is_none());
    rt.click("scale");
    rt.frame(DT);
    rt.resolve_popup(Some("log")).unwrap();
    wait(&mut rt, |s| !s.inspect.busy() && !s.scope.busy());
    assert!(
        rt.state
            .inspect
            .plot
            .as_ref()
            .unwrap()
            .axis
            .scale
            .logarithmic
    );
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("chart.png");
    rt.click("png");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    wait(&mut rt, |s| !s.scope.busy());
    assert!(path.exists(), "{}", rt.state.status);
}

#[test]
fn difference_switches_back_to_originals_and_exports_only_the_measured_view() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    let ready = |s: &State| !s.scope.busy() && !s.inspect.busy();
    rt.click("compare");
    wait(&mut rt, ready);
    rt.click("difference");
    wait(&mut rt, ready);
    let d = rt.state.scope.visible_difference().unwrap();
    assert!(d.view.error.is_none(), "{:?}", d.view.error);
    let m = d.measures.unwrap();
    assert!(m.correlation.unwrap() > 0.99);
    assert!((-35. ..-15.).contains(&m.relative_db.unwrap()));
    assert_eq!(m.delay_ms(), 0.);
    let snapshot = d.view.plot.as_ref().unwrap().spectrum.clone();
    assert!(rt.find("graph").is_none());
    assert!(rt.find("graph-difference").is_some());
    rt.click("difference");
    rt.frame(DT);
    assert!(rt.find("graph-a").is_some() && rt.find("graph").is_some());
    rt.click("difference");
    rt.frame(DT);
    assert!(ready(&rt.state));
    rt.click("scale");
    rt.frame(DT);
    rt.resolve_popup(Some("log")).unwrap();
    wait(&mut rt, ready);
    let d = rt.state.scope.visible_difference().unwrap();
    let plot = d.view.plot.as_ref().unwrap();
    assert!(plot.axis.scale.logarithmic && std::sync::Arc::ptr_eq(&snapshot, &plot.spectrum));
    rt.key(KeyEvent::from(Key::Command('=')));
    wait(&mut rt, ready);
    let d = rt.state.scope.visible_difference().unwrap();
    let duration = d.measures.unwrap().duration();
    assert!((duration - m.duration() / 2.).abs() < 0.01);
    let [x, _, w, _] = rt.presented("workspace").unwrap().0;
    let [bx, _, bw, _] = rt.presented("png").unwrap().0;
    assert!(
        bx + bw <= x + w,
        "export goes outside narrow zoomed controls"
    );
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("difference.png");
    rt.click("png");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(dest.clone())).unwrap();
    wait(&mut rt, ready);
    let png = std::fs::read(dest).unwrap();
    assert_eq!(u32::from_be_bytes(png[20..24].try_into().unwrap()), 950);
    rt.click("reset");
    rt.frame(DT);
    rt.click("track-2");
    wait(&mut rt, ready);
    assert!(rt.state.scope.difference.is_none());
    assert!(rt.find("graph").is_some() && rt.find("graph-difference").is_none());
    rt.click("difference");
    rt.frame(DT);
    rt.click("compare");
    rt.frame(DT);
    assert!(rt.state.scope.difference.is_none() && rt.state.scope.reference.is_none());
}

#[test]
fn mixed_custom_fields_distinguish_missing_and_cleared_values() {
    use crate::editor::TagAccess;
    let mut rt = app().headless_runtime_with_on_ready((1190., 755.), Env::new(false, 1.));
    open_demo(&mut rt);
    let s = &mut rt.state;
    let values = vec!["One".to_owned(), "Two".to_owned()];
    let track = s.library.rows[1].track.as_mut().unwrap();
    track.tags.insert("SESSION".into(), values.clone());
    track.read_only_reason = Some("Probe only".into());
    s.library.select(1, true, false);
    s.refresh();
    assert_eq!(s.library.selected.len(), 2);
    assert!(matches!(&s.editor.access, TagAccess::ConversionOnly(reason) if reason=="Probe only"));
    let name = "SESSION";
    let field = |e: &crate::editor::Editor| {
        let f = &e.fields[e.field(name).unwrap()];
        (f.mixed, f.dirty, f.text.text.clone())
    };
    assert_eq!(field(&s.editor), (true, false, String::new()));
    s.set_field(name, values);
    assert_eq!(field(&s.editor), (false, true, "One; Two".into()));
    s.set_field(name, vec![]);
    assert_eq!(field(&s.editor), (false, true, String::new()));
    s.library.select(0, false, false);
    s.refresh();
    assert!(s.editor.field(name).is_none());
    assert!(matches!(s.editor.access, TagAccess::CopyOnly(_)));
}

#[test]
fn edit_mixed_artist_and_keyboard_undo() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    assert_eq!(rt.state.library.selected.len(), 5);
    assert!(rt.state.editor.fields[0].mixed);
    rt.click("tag-ALBUMARTIST");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("Various Artists".into())));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.editor.history.pending().len(), 5);
    for row in &rt.state.library.rows {
        let t = row.shown().unwrap();
        assert_eq!(t.get("ALBUMARTIST"), "Various Artists");
        assert_eq!(t.get("ARTIST"), "North Pier");
        assert_eq!(t.title(), row.track.as_ref().unwrap().title());
    }
    rt.click("undo");
    rt.frame(DT);
    assert!(rt.state.editor.history.pending().is_empty());
    rt.click("redo");
    rt.frame(DT);
    assert_eq!(rt.state.editor.history.pending().len(), 5);
    rt.click("track-1");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Function(2)));
    rt.frame(DT);
    assert!(rt.find("inline").is_some());

    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    assert_eq!(rt.state.library.selected.len(), 1);
    assert!(rt.state.editor.fields[0].text.focused);
    rt.click("inline");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("Reprise".into())));
    rt.frame(DT);
    rt.frame(DT);

    assert_eq!(rt.state.library.track().unwrap().title(), "Reprise");
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(2));
}

#[test]
fn spreadsheet_paste_and_validation() {
    let mut rt = app().headless_runtime_with_on_ready((1160., 760.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: rune::Mods::SHIFT,
    });
    rt.frame(DT);
    rt.paste("1\tMissing row");
    rt.frame(DT);
    assert!(rt.state.editor.history.pending().is_empty());
    rt.paste("17\tCoda\tGuest; North Pier\n18\t\t-");
    rt.frame(DT);
    assert_eq!(
        rt.state.library.rows[0].shown().unwrap().tags["ARTIST"],
        ["Guest", "North Pier"]
    );
    let second = rt.state.library.rows[1].shown().unwrap();
    assert_eq!(second.title(), "Breakwater (12 kHz)");
    assert!(second.get("ARTIST").is_empty());
    rt.click("tag-DATE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("2026-02-29".into())));
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.state.editor.fields[8].error.is_some());
    assert_eq!(rt.state.library.track().unwrap().get("DATE"), "2026");
}

#[test]
fn artwork_preview_is_reversible_and_uses_the_shown_bytes() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.click("art");
    wait(&mut rt, |s| !s.artwork.busy());
    let original = rt.state.pictures()[0].clone();
    rt.click("resize-art");
    wait(&mut rt, |s| !s.artwork.busy());
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    assert_eq!(a.edge, 640);
    assert!(!a.changed());
    assert_eq!(a.options().jpeg_quality, None);
    assert!(std::sync::Arc::ptr_eq(
        &a.output.as_ref().unwrap().0.data,
        &original.data
    ));
    rt.click("art-percent");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("79".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    wait(&mut rt, |s| !s.artwork.busy());
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    assert!(a.changed());
    assert_eq!(a.options().jpeg_quality, Some(79));
    rt.click("art-original");
    rt.frame(DT);
    assert!(rt.presented("art-quality").is_none());
    assert!(!rt.state.artwork.adjustment.as_ref().unwrap().changed());
    rt.click("art-convert");
    rt.frame(DT);
    assert_eq!(rt.state.artwork.adjustment.as_ref().unwrap().quality, 79);
    rt.click("art-format");
    rt.frame(DT);
    rt.resolve_popup(Some("PNG")).unwrap();
    wait(&mut rt, |s| !s.artwork.busy());
    let (shown, cover) = rt
        .state
        .artwork
        .adjustment
        .as_ref()
        .unwrap()
        .output
        .as_ref()
        .unwrap();
    assert_eq!((cover.width, cover.height), (640, 640));
    assert_eq!(shown.mime, "image/png");
    let bytes = shown.data.clone();
    assert_eq!(rt.state.pictures()[0], original);
    assert!(rt.state.editor.history.pending().is_empty());
    rt.click("apply-resize");
    wait(&mut rt, |s| !s.artwork.busy());
    assert!(std::sync::Arc::ptr_eq(&rt.state.pictures()[0].data, &bytes));
    rt.key(KeyEvent::from(Key::Command('z')));
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.pictures()[0], original);
    rt.click("resize-art");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    assert!(rt.state.artwork.adjustment.is_none());
    rt.click("resize-art");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    assert!(rt.state.artwork.adjustment.is_none());
    assert!(rt.state.editor.history.pending().is_empty());
}

#[test]
fn artwork_sliders_compare_and_commit_only_the_latest_preview() {
    use rune::rune_a11y::{Action, ActionData};
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("art");
    wait(&mut rt, |s| !s.artwork.busy());
    rt.click("resize-art");
    rt.frame(DT);
    let [x, y, w, h] = rt.presented("art-edge").unwrap().0;
    let at = x + 8. + (w - 16.) * (600. - 32.) / (640. - 32.) + 3.;
    rt.pointer_down(at, y + h / 2.);
    rt.pointer_up(at, y + h / 2.);
    rt.frame(DT);
    assert_eq!(rt.state.artwork.adjustment.as_ref().unwrap().edge, 600);
    assert!(rt.accessibility_action("art-edge", Action::Focus, None));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Right));
    rt.frame(DT);
    assert_eq!(rt.state.artwork.adjustment.as_ref().unwrap().edge, 601);
    assert!(rt.accessibility_action(
        "art-edge",
        Action::SetValue,
        Some(ActionData::NumericValue(4000.))
    ));
    rt.frame(DT);
    assert_eq!(rt.state.artwork.adjustment.as_ref().unwrap().edge, 640);
    assert!(!rt.state.artwork.adjustment.as_ref().unwrap().changed());
    rt.click("art-compare");
    wait(&mut rt, |s| !s.artwork.busy());
    let [x, y, w, h] = rt.presented("art-split").unwrap().0;
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_move(x + w * 0.75, y + h / 2.);
    rt.pointer_up(x + w * 0.75, y + h / 2.);
    rt.frame(DT);
    assert_eq!(rt.state.artwork.adjustment.as_ref().unwrap().divider, 75);
    rt.click("art-zoom");
    rt.frame(DT);
    assert!(rt.state.artwork.adjustment.as_ref().unwrap().zoom);
    rt.click("art-stop-320");
    rt.frame(DT);
    assert!(rt.accessibility_action(
        "art-quality",
        Action::SetValue,
        Some(ActionData::NumericValue(87.))
    ));
    rt.frame(DT);
    rt.state.apply_picture();
    assert!(rt.state.editor.history.pending().is_empty());
    wait(&mut rt, |s| !s.artwork.busy());
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    let (shown, c) = a.output.as_ref().unwrap();
    assert_eq!((c.width, c.height, a.quality), (320, 320, 87));
    assert_eq!(*shown, a.source.transform(a.options()).unwrap());
    let bytes = shown.data.clone();
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    assert!(!rt.state.artwork.adjustment.as_ref().unwrap().compare);
    assert!(rt.presented("art-split").is_none());
    assert!(rt.presented("graph").is_some());
    rt.click("apply-resize");
    wait(&mut rt, |s| !s.artwork.busy());
    assert!(std::sync::Arc::ptr_eq(&rt.state.pictures()[0].data, &bytes));
}

#[test]
fn artwork_large_landscape_defaults_to_a_1200_pixel_fit() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(true, 1.));
    open_demo(&mut rt);
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("landscape.png");
    image::RgbImage::new(1600, 1000).save(&path).unwrap();
    rt.drop_files(vec![path], Some((490., 260.)));
    wait(&mut rt, |s| !s.artwork.busy());
    rt.click("resize-art");
    wait(&mut rt, |s| !s.artwork.busy());
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    let (pic, cover) = a.output.as_ref().unwrap();
    assert_eq!((a.edge, cover.width, cover.height), (1200, 1200, 750));
    assert_eq!(pic.mime, "image/jpeg");
    rt.click("art-pixels");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("1800".into())));
    rt.frame(DT);
    assert!(!rt.state.artwork.adjustment.as_ref().unwrap().changed());
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    assert_eq!(a.edge, 1600);
    assert_eq!(a.options().longest_edge, None);
    rt.click("art-format");
    rt.frame(DT);
    rt.resolve_popup(Some("PNG")).unwrap();
    wait(&mut rt, |s| !s.artwork.busy());
    assert!(rt.presented("art-quality").is_none());
    assert!(!rt.state.artwork.adjustment.as_ref().unwrap().changed());
    rt.click("art-stop-1200");
    wait(&mut rt, |s| !s.artwork.busy());
    let a = rt.state.artwork.adjustment.as_ref().unwrap();
    let (pic, cover) = a.output.as_ref().unwrap();
    assert_eq!((cover.width, cover.height), (1200, 750));
    assert_eq!(pic.mime, "image/png");
}

#[test]
fn artwork_add_export_resize_and_undo() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("art");
    rt.frame(DT);
    rt.click("back");
    rt.frame(DT);
    rt.click("choose-art");
    rt.frame(DT);
    let pic = library::samples().join("cover.jpg");
    rt.resolve_file_dialog(Some(pic.clone())).unwrap();
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.pictures().len(), 2);
    assert_eq!(rt.state.artwork.preview().unwrap().width, 640);
    let temp = tempfile::tempdir().unwrap();
    let dest = temp.path().join("back.jpg");
    rt.click("extract-1");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(dest.clone())).unwrap();
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(std::fs::read(pic).unwrap(), std::fs::read(dest).unwrap());
    rt.click("resize-art");
    rt.frame(DT);
    rt.click("art-stop-320");
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.artwork.preview().unwrap().width, 640);
    rt.click("apply-resize");
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.artwork.preview().unwrap().width, 320);
    rt.click("remove-art");
    rt.frame(DT);
    assert_eq!(rt.state.pictures().len(), 1);
    rt.key(KeyEvent::from(Key::Command('z')));
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.pictures().len(), 2);
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    let row = rt
        .state
        .ops
        .lines
        .iter()
        .find(|line| line.field == "Back artwork")
        .unwrap();
    assert_eq!(row.before, "—");
    assert!(row.after.starts_with("320 × 320 · JPEG ·"));
}

#[test]
fn batch_number_and_rename() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    rt.click("batch");
    wait(&mut rt, |s| s.batch.changes.len() == 5);
    assert!(!rt.state.batch.changes[2].after.contains("TRACKTOTAL"));
    rt.click("set-total");
    wait(&mut rt, |s| s.batch.changes.len() == 5 && s.batch.set_total);
    assert!(rt.state.batch.changes[2].after.contains("TRACKTOTAL"));
    rt.click("stage-batch");
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().get("TRACKTOTAL"), "5");
    rt.click("batch");
    rt.frame(DT);
    rt.click("rename");
    wait(&mut rt, |s| s.batch.changes.len() == 5);
    assert_eq!(rt.state.batch.changes[0].after, "01 - Breakwater.flac");
    rt.click("stage-batch");
    rt.frame(DT);
    let path = rt.state.library.rows[2].path.clone();
    assert!(
        rt.state.editor.history.pending()[&path]
            .patch
            .name
            .is_some()
    );
    rt.click("undo");
    rt.frame(DT);
    assert!(
        rt.state.editor.history.pending()[&path]
            .patch
            .name
            .is_none()
    );
    rt.click("undo");
    rt.frame(DT);
    assert!(rt.state.editor.history.pending().is_empty());
}

#[test]
fn save_review_leaves_no_copy_and_undoes() {
    let temp = tempfile::tempdir().unwrap();
    let folder = temp.path().canonicalize().unwrap();
    let source = folder.join("01.flac");
    std::fs::copy(library::samples().join("01.flac"), &source).unwrap();
    let original = std::fs::read(&source).unwrap();
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    rt.state.ops.base = Some(folder.join("operations"));
    rt.frame(DT);
    rt.drop_files(vec![source.clone()], Some((510., 300.)));
    wait(&mut rt, |s| {
        s.library.track().is_some() && s.library.scan.is_none()
    });
    rt.click("tag-TITLE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("New title".into())));
    rt.frame(DT);
    rt.frame(DT);
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.plan.is_some(), "{:?}", rt.state.ops.error);
    assert_eq!(std::fs::read(&source).unwrap(), original);
    rt.click("write");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.error.is_none(), "{:?}", rt.state.ops.error);
    assert!(rt.state.editor.history.pending().is_empty());
    assert_eq!(rt.state.library.track().unwrap().title(), "New title");
    rt.click("done");
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Command('h'),
        mods: rune::Mods::SHIFT,
    });
    wait(&mut rt, |s| !s.ops.busy());
    // Only the saved file and the journal folder, without a hidden copy.
    let count = || std::fs::read_dir(&folder).unwrap().count();
    assert_eq!(count(), 2);
    assert!(rt.find("extract-backup-0").is_none());
    rt.click("restore-0");
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().title(), "New title");
    rt.click("confirm");
    wait(&mut rt, |s| !s.ops.busy());
    assert_eq!(std::fs::read(&source).unwrap(), original);
    assert_eq!(rt.state.library.track().unwrap().title(), "Breakwater");
    assert_eq!(
        rt.state.ops.archive.as_ref().unwrap().entries[0].phase,
        dubplate_engine::save::Phase::Restored
    );
    assert!(rt.find("restore-0").is_none() && rt.find("clean-all").is_none());
    assert_eq!(count(), 2);
}
#[test]
fn demo_exports_copies_only() {
    let temp = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    rt.state.ops.base = Some(temp.path().join("ops"));
    open_demo(&mut rt);
    rt.click("review-button");
    rt.frame(DT);
    assert!(!rt.state.ops.direct && !rt.state.can_update());
    rt.click("direct");
    rt.frame(DT);
    assert!(!rt.state.ops.direct);
    rt.click("copy-folder");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(temp.path().to_path_buf()))
        .unwrap();
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.plan.is_some(), "{:?}", rt.state.ops.error);
    rt.click("write");
    wait(&mut rt, |s| !s.ops.busy());
    assert_eq!(
        std::fs::read(temp.path().join("01.flac")).unwrap(),
        std::fs::read(library::samples().join("01.flac")).unwrap()
    );
}

#[test]
fn lossless_override_belongs_to_one_reviewed_queue() {
    let temp = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    rt.click("convert-button");
    rt.frame(DT);
    rt.state.set_format(dubplate_engine::convert::Format::Flac);
    rt.frame(DT);
    rt.click("destination");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(temp.path().to_path_buf()))
        .unwrap();
    wait(&mut rt, |s| s.queue.plan.is_some());
    assert!(rt.find("allow-lossless-once").is_some());
    rt.state.start_queue();
    assert!(!rt.state.queue.running);
    rt.click("allow-lossless-once");
    rt.frame(DT);
    assert!(rt.find("start-queue").is_some());
    assert!(!rt.state.queue.running);
    assert!(
        !rt.state
            .queue
            .plan
            .as_ref()
            .unwrap()
            .needs_lossless_override()
    );
    rt.state.set_format(dubplate_engine::convert::Format::Wav);
    rt.frame(DT);
    wait(&mut rt, |s| s.queue.plan.is_some());
    assert!(rt.find("allow-lossless-once").is_some());
    assert_eq!(std::fs::read_dir(temp.path()).unwrap().count(), 0);
}

#[test]
fn encode_and_compare_from_queue() {
    let temp = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("convert-button");
    wait(&mut rt, |s| !s.queue.busy());
    assert_eq!(rt.state.queue.tasks().len(), 1);
    assert_eq!(rt.state.queue.tasks()[0].target.to_str(), Some("01.m4a"));
    let sizes = rt.state.queue.sizes.as_ref().unwrap();
    assert_eq!(sizes[0], Ok(Some(1_228_800)));
    assert_eq!(sizes[1], Ok(Some(768_000)));
    assert_eq!(sizes[2], Ok(None));
    assert_eq!(sizes[3], Ok(None));
    assert_eq!(sizes[4], Ok(Some(7_372_800)));
    assert!(rt.find("preset-compact").is_none());
    assert!(rt.state.queue.plan.is_none());
    rt.state.start_queue();
    assert!(!rt.state.queue.running);
    rt.click("destination");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(temp.path().to_path_buf()))
        .unwrap();
    wait(&mut rt, |s| !s.queue.busy());
    assert!(rt.state.queue.plan.is_some(), "{:?}", rt.state.queue.error);
    rt.click("start-queue");
    rt.frame(DT);
    let stamp = rt.state.library.track().unwrap().stamp;
    assert!(
        rt.state
            .queue
            .sources()
            .contains(&(stamp.device, stamp.inode))
    );
    rt.click("back");
    rt.frame(DT);
    wait(&mut rt, |s| s.queue.finished);
    assert_eq!(
        rt.state.queue.completed(),
        1,
        "{:?}",
        rt.state.queue.statuses
    );
    assert!(rt.state.queue.sources().is_empty());
    assert!(temp.path().join("01.m4a").is_file());
    rt.click("convert-button");
    rt.frame(DT);
    assert!(!rt.state.queue.finished);
    assert!(rt.find("destination").is_some());
    rt.click("last-results");
    wait(&mut rt, |s| !s.queue.checking() && s.queue.finished);
    rt.click("ab-0");
    rt.frame(DT);
    wait(&mut rt, |s| {
        s.scope.reference.is_some() && !s.scope.busy() && !s.inspect.busy()
    });
    assert_eq!(
        rt.state.scope.reference.as_ref().unwrap().track.codec,
        "FLAC"
    );
    assert_eq!(rt.state.inspected_track().unwrap().codec, "AAC");
    assert_eq!(rt.state.library.track().unwrap().codec, "FLAC");
    assert_eq!(rt.state.library.rows.len(), 5);
    assert!(
        rt.state
            .scope
            .caption(&rt.state.scope.reference.as_ref().unwrap().track, true)
            .contains("Source · FLAC")
    );
    assert!(
        rt.state
            .scope
            .caption(rt.state.inspected_track().unwrap(), false)
            .contains("Converted · AAC")
    );
    rt.click("difference");
    wait(&mut rt, |s| !s.scope.busy());
    let d = rt.state.scope.visible_difference().unwrap();
    assert!(d.view.error.is_none(), "{:?}", d.view.error);
    let m = d.measures.unwrap();
    assert!(m.correlation.unwrap() > 0.95 && !m.identical);
    assert!(rt.find("graph-difference").is_some());
    rt.click("split");
    rt.frame(DT);
    assert!(rt.state.scope.reference.is_none() && rt.state.scope.conversion.is_none());
    assert_eq!(rt.state.library.chosen(), [0]);
    assert!(rt.find("track-4").is_some());
    rt.click("convert-button");
    rt.frame(DT);
    rt.click("last-results");
    wait(&mut rt, |s| s.queue.finished && !s.queue.checking());
    let output = temp.path().join("01.m4a");
    std::fs::write(&output, b"replaced externally").unwrap();
    rt.click("ab-0");
    wait(&mut rt, |s| !s.queue.checking());
    assert!(rt.state.scope.conversion.is_none());
    assert_eq!(rt.state.queue.statuses[0].label(), "Output changed");
    std::fs::remove_file(output).unwrap();
    rt.click("refresh-results");
    wait(&mut rt, |s| !s.queue.checking());
    assert_eq!(rt.state.queue.statuses[0].label(), "Output unavailable");
    assert_eq!(rt.state.queue.completed(), 0);
    assert!(rt.find("ab-0").is_none() && rt.find("locate-0").is_none());
    rt.click("reconvert-0");
    wait(&mut rt, |s| !s.queue.busy());
    let t = &rt.state.queue.plan.as_ref().unwrap().tasks[0];
    assert_eq!(t.item.track.path, library::samples().join("01.flac"));
    assert!(t.target.ends_with("01.m4a"));
}

#[test]
fn silent_transport_link_loop_pause_and_output_loss() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    assert!(!rt.state.transport.playing());
    rt.click("compare");
    wait(&mut rt, |s| !s.inspect.busy() && !s.scope.busy());
    rt.click("match");
    rt.frame(DT);
    assert!(rt.state.transport.matched);
    assert!(rt.state.match_gain().unwrap() <= 1.);
    let [x, y, w, h] = rt.presented("waveform").unwrap().0;
    let y = y + h / 2.;
    rt.pointer_down(x + w * 0.25, y);
    rt.pointer_move(x + w * 0.26, y);
    rt.pointer_up(x + w * 0.26, y);
    rt.frame(DT);
    let (lo, hi) = rt.state.transport.repeat.unwrap();
    assert!(
        (lo - 9.6).abs() < 0.05 && (hi - 9.984).abs() < 0.05,
        "{lo}–{hi}"
    );
    rt.key(KeyEvent::from(Key::Text(" ".into())));
    wait(&mut rt, |s| s.transport.position > lo + 0.18);
    assert!(rt.state.transport.playing());
    wait(&mut rt, |s| s.transport.position < lo + 0.12);
    wait(&mut rt, |s| s.transport.position > lo + 0.1);
    // Changing sides keeps the exact position. Playback only reports progress
    // between frames, so without one this can't depend on the machine's speed.
    let at = rt.state.transport.position;
    for reference in [true, false] {
        rt.state.switch_source();
        assert_eq!(rt.state.transport.reference, reference);
        assert!(rt.state.transport.playing());
        assert_eq!(rt.state.transport.position, at);
    }
    rt.click("listen-A");
    rt.frame(DT);
    assert!(rt.state.transport.reference && rt.state.transport.playing());
    assert!((lo..=hi).contains(&rt.state.transport.position));
    wait(&mut rt, |s| s.transport.position > lo + 0.16);
    rt.click("play");
    rt.frame(DT);
    assert!(!rt.state.transport.playing());
    let pos = rt.state.transport.position;
    assert!((lo..=hi).contains(&pos));
    rt.click("loop");
    rt.frame(DT);
    assert!(rt.state.transport.repeat.is_none());
    rt.click("play");
    wait(&mut rt, |s| s.transport.position > pos);
    rt.state
        .transport
        .disconnected
        .store(true, std::sync::atomic::Ordering::Release);
    wait(&mut rt, |s| !s.transport.playing());
    assert!(rt.state.status.contains("Output changed"));
    rt.state
        .transport
        .disconnected
        .store(false, std::sync::atomic::Ordering::Release);
    rt.frame(DT);
    assert!(!rt.state.transport.playing());
    rt.click("play");
    rt.frame(DT);
    assert!(rt.state.transport.playing());
    rt.click("track-2");
    rt.frame(DT);
    assert!(!rt.state.transport.playing());
    assert_eq!(rt.state.transport.position, 0.);
}

#[test]
fn text_spaces_do_not_trigger_playback() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Command('f')));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Text(" ".into())));
    rt.frame(DT);
    assert!(!rt.state.transport.playing());
    assert_eq!(rt.state.search.text, " ");
}

pub(crate) fn silent_wav() -> Vec<u8> {
    // A real mono WAV with 480 silent frames. No shared inodes or external library.
    let mut wav = Vec::from(b"RIFF".as_slice());
    wav.extend(996u32.to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend([1, 0, 1, 0]);
    wav.extend(48000u32.to_le_bytes());
    wav.extend(96000u32.to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(960u32.to_le_bytes());
    wav.resize(1004, 0);
    wav
}

#[test]
fn large_scan_keeps_metadata_and_failures_on_their_discovered_rows() {
    let dir = tempfile::tempdir().unwrap();
    let wav = silent_wav();
    for i in (0..145).rev() {
        let data = if i == 102 {
            &b"broken"[..]
        } else {
            wav.as_slice()
        };
        std::fs::write(dir.path().join(format!("Track {i}.wav")), data).unwrap();
    }
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![dir.path().to_path_buf()], Some((490., 260.)));
    wait(&mut rt, |s| s.library.scan.is_none() && !s.inspect.busy());
    let lib = &rt.state.library;
    assert_eq!((lib.rows.len(), lib.loaded, lib.failed), (145, 145, 1));
    for (i, row) in lib.rows.iter().enumerate() {
        assert_eq!(row.name(), format!("Track {i}.wav"));
        if i == 102 {
            assert!(row.error.is_some());
        } else {
            assert_eq!(row.track.as_ref().unwrap().path, row.path);
        }
    }
}

#[test]
#[ignore = "opt-in release measurement with 10,000 synthetic local files"]
fn measure_library() {
    let dir = tempfile::tempdir().unwrap();
    let wav = silent_wav();
    for i in 0..10_000 {
        std::fs::write(dir.path().join(format!("Track {i:05}.wav")), &wav).unwrap();
    }
    for pass in 1..=2 {
        let start = Instant::now();
        let mut rt = app().headless_runtime((1280., 820.), Env::new(false, 1.));
        rt.frame(DT);
        let init = start.elapsed().as_secs_f64() * 1000.;
        let opened = Instant::now();
        rt.drop_files(vec![dir.path().to_path_buf()], Some((500., 300.)));
        wait(&mut rt, |s| !s.library.rows.is_empty());
        assert!(rt.find("track-0").is_some());
        let first = opened.elapsed().as_secs_f64() * 1000.;
        wait(&mut rt, |s| s.library.scan.is_none() && !s.inspect.busy());
        let all = opened.elapsed().as_secs_f64() * 1000.;
        assert_eq!(rt.state.library.loaded, 10_000);
        wait(&mut rt, |s| !s.browser.busy());
        assert_eq!(rt.state.browser.rows.len(), 10_001);
        let last = rt.state.browser.rows.last().unwrap().node.key.clone();
        assert!(rt.find(&last).is_none());
        rt.key(KeyEvent::from(Key::End));
        rt.frame(DT);
        rt.frame(DT);
        assert!(rt.find(&last).is_some());
        rt.key(KeyEvent::from(Key::Home));
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(rt.state.library.failed, 0);
        let [x, y, w, h] = rt.presented("viewport").unwrap().0;
        let mut times = vec![];
        for i in 0..480 {
            let start = Instant::now();
            rt.wheel(x + w / 2., y + h / 2., if i < 240 { -32. } else { -1300. });
            rt.frame(DT);
            times.push(start.elapsed().as_secs_f64() * 1000.);
        }
        let offset = rt.scroll_offset_f64("viewport").unwrap().1;
        assert!(offset > 300_000., "viewport offset {offset}");
        times.sort_by(f64::total_cmp);
        let missed = times.iter().filter(|v| **v > 1000. / 60.).count();
        println!(
            "Pass {pass} · Rune layout {init:.2} ms · first rows {first:.2} ms · all {all:.2} ms · p50 {:.3} p95 {:.3} p99 {:.3} ms · {missed}/480 over 16.67 ms",
            times[240], times[456], times[475]
        );
    }
}

fn rss_kib() -> usize {
    let output = std::process::Command::new("/bin/ps")
        .args(["-p", &std::process::id().to_string(), "-o", "rss="])
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

#[test]
#[ignore = "opt-in release measurement with repeated selection and cancellation"]
fn measure_selections() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    let mut rss = vec![rss_kib()];
    let mut selections = Vec::new();
    let mut cancels = Vec::new();
    for i in 1..=100 {
        let start = Instant::now();
        rt.click(&format!("track-{}", i % 5));
        rt.frame(DT);
        assert_eq!(rt.state.library.active, Some(i % 5));
        selections.push(start.elapsed().as_secs_f64() * 1000.);
        if i % 10 == 0 {
            loaded(&mut rt);
            rss.push(rss_kib());
        } else {
            let start = Instant::now();
            rt.key(KeyEvent::from(Key::Escape));
            rt.frame(DT);
            assert!(!rt.state.inspect.busy());
            cancels.push(start.elapsed().as_secs_f64() * 1000.);
        }
    }
    selections.sort_by(f64::total_cmp);
    cancels.sort_by(f64::total_cmp);
    println!(
        "100 selections · p95 {:.2} ms · 90 cancellations · feedback p95 {:.2} ms max {:.2} ms",
        selections[95], cancels[85], cancels[89]
    );
    println!("RSS (KiB) at start and every ten selections · {rss:?}");

    // Time until the cover of the next track is there, as when browsing.
    let mut covers = Vec::new();
    for i in 1..=60 {
        let start = Instant::now();
        rt.click(&format!("track-{}", i % 5));
        while rt.state.inspect.cover.is_none() {
            assert!(start.elapsed() < Duration::from_secs(15), "no cover");
            std::thread::sleep(Duration::from_micros(200));
            rt.frame(DT);
        }
        covers.push(start.elapsed().as_secs_f64() * 1000.);
    }
    covers.sort_by(f64::total_cmp);
    println!(
        "60 track changes · cover median {:.2} ms p95 {:.2} ms",
        covers[30], covers[57]
    );
    loaded(&mut rt);

    rt.click("compare");
    let ready = |s: &State| !s.inspect.busy() && !s.scope.busy();
    wait(&mut rt, ready);
    let mut zoom_rss = vec![rss_kib()];
    let mut max_cache = 0;
    for i in 0..48 {
        let start = f64::from(i) * 0.65;
        rt.state.focus_range(start, 3.);
        wait(&mut rt, ready);
        for view in [
            &rt.state.inspect,
            &rt.state.scope.reference.as_ref().unwrap().view,
        ] {
            let plot = view.plot.as_ref().unwrap();
            assert!(plot.spectrum.complete);
            assert_eq!(plot.spectrum.request.start, start);
            assert_eq!(plot.spectrum.request.length, Some(3.));
            assert!(view.detail_bytes() <= inspect::DETAIL_BUDGET);
            max_cache = max_cache.max(view.detail_bytes());
        }
        if i % 6 == 5 {
            zoom_rss.push(rss_kib());
        }
    }
    assert!(max_cache > 0);
    rt.state.reset_scope();
    assert!(ready(&rt.state), "both overviews must be retained");
    rt.click("compare");
    rt.click("track-3");
    loaded(&mut rt);
    assert_eq!(rt.state.inspect.detail_bytes(), 0);
    assert!(rt.state.scope.reference.is_none());
    println!(
        "48 A/B zooms · RSS (KiB) every six ranges {zoom_rss:?} · max detail cache per pane {} KiB · new track RSS {} KiB",
        max_cache / 1024,
        rss_kib()
    );
}

#[test]
fn active_row_reads_ahead_of_a_busy_folder_scan() {
    let mut rt = app().headless_runtime((1280., 820.), Env::new(false, 1.));
    for n in 0..250 {
        rt.state.library.push(format!("track {n}.m4a").into());
    }
    rt.state.library.push(library::samples().join("03.m4a"));
    rt.state.library.scan = Some(Job::launch(
        jobs::Lane::Scan,
        &rt.state.wake,
        |out: jobs::Output<Found>| {
            for _ in 0..1000 {
                if out.cancel.cancelled() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        },
    ));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::End));
    wait(&mut rt, |s| s.library.track().is_some());
    let t = rt.state.library.track().unwrap().clone();
    assert_eq!(t.codec, "AAC");
    assert_eq!(t.title(), "Low Water");
    assert!(rt.state.library.scan.is_some());
    rt.state.library.loaded(250, Ok((t.clone(), None)));
    assert_eq!(rt.state.library.loaded, 1);
    assert_eq!(rt.state.library.bytes, t.stamp.size);
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    assert!(rt.state.library.scan.is_none());
}

#[test]
fn narrow_table_keeps_chosen_columns_visible_and_resizable() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    let at = rt.presented("columns").unwrap().0;
    let time = rt.presented("sort-Time").unwrap().0;
    assert!(time[0] + time[2] <= at[0]);
    rt.click("columns");
    rt.resolve_popup(Some("Composer")).unwrap();
    rt.frame(DT);
    rt.frame(DT);
    let header = rt.presented("sort-Composer").unwrap().0;
    let field = rt.presented("cell-0-COMPOSER").unwrap().0;
    assert!((header[0] - field[0]).abs() < 1., "{header:?} {field:?}");
    assert!(header[0] + header[2] <= at[0] + 3., "{header:?} {at:?}");
    assert_eq!(at, rt.presented("columns").unwrap().0);
    let [x, y, w, h] = rt.presented("resize-Time").unwrap().0;
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.pointer_move(x + w / 2. + 18., y + h / 2.);
    rt.pointer_up(x + w / 2. + 18., y + h / 2.);
    rt.frame(DT);
    assert!(
        (rt.state.prefs.widths[&library::Column::Duration] - (time[2] + 10. + 18.)).abs() < 0.5
    );
    rt.click("columns");
    rt.resolve_popup(Some("reset-columns")).unwrap();
    rt.frame(DT);
    assert!(rt.state.prefs.widths.is_empty());
    assert_eq!(rt.state.prefs.columns, Settings::default().columns);
}

#[test]
fn drafts_follow_files_and_can_be_reopened_or_discarded() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.set_field("ALBUMARTIST", vec!["Ensemble".into()]);
    rt.key(KeyEvent::from(Key::Down));
    rt.frame(DT);
    rt.click("drafts-page");
    rt.frame(DT);
    assert_eq!(rt.state.ops.page, operations::Page::Drafts);
    assert_eq!(rt.state.ops.draft_paths.len(), 1);
    rt.click("discard-draft-0");
    rt.frame(DT);
    assert!(rt.state.editor.history.pending().is_empty());
    rt.key(KeyEvent::from(Key::Command('z')));
    rt.frame(DT);
    assert_eq!(rt.state.ops.draft_paths.len(), 1);
    rt.click("open-draft-0");
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.scan.is_none()
    });
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUMARTIST"),
        "Ensemble"
    );
    assert!(!rt.state.can_update());
    rt.key(KeyEvent {
        key: Key::Command('o'),
        mods: rune::Mods::SHIFT,
    });
    loaded(&mut rt);
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUMARTIST"),
        "Ensemble"
    );
}

#[test]
fn drafts_are_listed_by_path() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    let source = rt.state.library.track().unwrap().clone();
    let tracks: Vec<_> = (0..40)
        .map(|n| dubplate_engine::media::Track {
            path: format!("/album {}/track {n:02}.flac", n % 3).into(),
            ..source.clone()
        })
        .collect();
    rt.state
        .editor
        .history
        .edit(tracks.iter().rev(), None, |_, t, patch| {
            patch.put(&t.tags, "ALBUM", vec!["Ordered".into()])
        })
        .unwrap();
    rt.state.refresh_drafts();
    let paths = &rt.state.ops.draft_paths;
    assert_eq!(paths.len(), 40);
    assert!(paths.is_sorted());
}

#[test]
fn invalid_date_does_not_commit_a_valid_prefix_on_navigation() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.set_field("DATE", vec!["2025-01-03".into()]);
    rt.click("tag-DATE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("2026-02".into())));
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().get("DATE"), "2026-02");
    rt.key(KeyEvent::from(Key::Text("-29".into())));
    rt.frame(DT);
    assert!(
        rt.state
            .editor
            .fields
            .iter()
            .any(|f| f.key == "DATE" && f.error.is_some())
    );
    assert!(rt.state.items(operations::Group::Selection).is_err());
    rt.click("track-1");
    rt.frame(DT);
    assert_eq!(
        rt.state.library.rows[0].shown().unwrap().get("DATE"),
        "2025-01-03"
    );
}

#[test]
fn stopped_discovery_forgets_a_pending_jump_and_allows_explicit_reads() {
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    let (job, out) = Job::pipe(&rt.state.wake, 1);
    let lib = &mut rt.state.library;
    lib.scan = Some(job);
    lib.focus_on_discovery(library::samples().join("03.m4a"));
    lib.push(library::samples().join("01.flac"));
    lib.push(library::samples().join("02.flac"));
    rt.state.cancel();
    rt.frame(DT);
    let l = &rt.state.library;
    assert!(l.cancelled && out.cancel.cancelled());
    assert!(l.jump.is_none() && l.priority.is_none() && l.active.is_none());
    rt.click("track-1");
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.priority.is_none()
    });
    let l = &rt.state.library;
    assert!(l.rows[0].track.is_none() && l.rows[1].track.is_some());
    assert!(rt.state.items(operations::Group::Folder).is_err());
    assert_eq!(
        rt.state.items(operations::Group::Selection).unwrap().len(),
        1
    );
    rt.update(|s, tx| {
        s.select(0, tx);
        s.cancel();
    });
    rt.frame(DT);
    assert!(rt.state.library.priority.is_none());
    rt.click("track-0");
    wait(&mut rt, |s| s.library.loaded == 2);
    assert!(rt.state.library.track().unwrap().path.ends_with("01.flac"));
}

#[test]
fn folder_export_does_not_silently_save_a_partial_scan() {
    use operations::Group;
    let mut rt = app().headless_runtime_with_on_ready((1120., 720.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.library.cancelled = true;
    assert!(rt.state.items(Group::Folder).is_err());
    assert_eq!(rt.state.items(Group::Selection).unwrap().len(), 1);
    rt.state.library.cancelled = false;
    rt.state.library.failed = 1;
    assert!(rt.state.items(Group::Folder).is_err());
    rt.state.library.failed = 0;
    assert_eq!(rt.state.items(Group::Folder).unwrap().len(), 5);
}

#[test]
fn returning_to_a_recent_zoom_reuses_its_spectrum_and_pixels() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.focus_range(2., 3.);
    wait(&mut rt, |s| !s.inspect.busy());
    let original = rt.state.inspect.plot.as_ref().unwrap().spectrum.clone();
    rt.state.focus_range(6., 3.);
    wait(&mut rt, |s| !s.inspect.busy());
    rt.state.focus_range(2., 3.);
    assert!(!rt.state.inspect.busy());
    assert!(std::sync::Arc::ptr_eq(
        &original,
        &rt.state.inspect.plot.as_ref().unwrap().spectrum
    ));
    rt.state.prefs.scale.floor = -144;
    rt.state.align();
    rt.state.prefs.scale.floor = -60;
    rt.state.align();
    wait(&mut rt, |s| !s.inspect.busy());
    assert_eq!(
        rt.state.inspect.plot.as_ref().unwrap().axis.scale.floor,
        -60
    );
    rt.state.reset_scope();
    wait(&mut rt, |s| !s.inspect.busy());
    assert!(
        rt.state
            .inspect
            .plot
            .as_ref()
            .unwrap()
            .spectrum
            .request
            .length
            .is_none()
    );
}

#[test]
fn older_zooms_reuse_measurements_at_the_current_scale() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.focus_range(2., 3.);
    wait(&mut rt, |s| !s.inspect.busy());
    let original = rt.state.inspect.plot.as_ref().unwrap().spectrum.clone();
    for start in [6., 10., 14., 18.] {
        rt.state.focus_range(start, 3.);
        wait(&mut rt, |s| !s.inspect.busy());
    }
    // With four previous 2048-point zooms only one copy of the large
    // RGBA textures should remain, alongside all four measurements.
    assert!(rt.state.inspect.detail_bytes() < 12 * 1024 * 1024);
    rt.state.prefs.scale.floor = -80;
    rt.state.focus_range(2., 3.);
    wait(&mut rt, |s| !s.inspect.busy());
    let plot = rt.state.inspect.plot.as_ref().unwrap();
    assert!(std::sync::Arc::ptr_eq(&original, &plot.spectrum));
    assert_eq!(plot.axis.scale.floor, -80);
    rt.state.reset_scope();
    wait(&mut rt, |s| !s.inspect.busy());
    assert!(rt.state.inspect.overview().is_some());
}

#[cfg(target_os = "macos")]
#[test]
fn mac_window_buttons_have_room_on_every_page() {
    use operations::Page;
    for width in [970., 1040., 1080., 1280.] {
        let mut rt = app().headless_runtime((width, 720.), Env::new(true, 2.));
        rt.frame(DT);
        rt.click("demo");
        for page in [
            Page::Library,
            Page::Review,
            Page::History,
            Page::Convert,
            Page::Drafts,
            Page::Help,
            Page::Library,
        ] {
            rt.frame(DT);
            if rt.state.ops.page != Page::Library {
                rt.click("back");
                rt.frame(DT);
            }
            match page {
                Page::Review => {
                    rt.click("review-button");
                }
                Page::History => {
                    rt.click("history");
                }
                Page::Convert => {
                    rt.click("convert-button");
                }
                Page::Drafts => {
                    rt.key(KeyEvent {
                        key: Key::Command('s'),
                        mods: rune::Mods::SHIFT,
                    });
                }
                Page::Help => {
                    rt.key(KeyEvent::from(Key::Command('/')));
                }
                Page::Library => {}
            }
            rt.frame(DT);
            assert_eq!(rt.state.ops.page, page);
            rt.frame(DT);
            let first = if page == Page::Library {
                "logo"
            } else {
                "back"
            };
            let [x, y, _, h] = rt
                .presented(first)
                .unwrap_or_else(|| panic!("Missing {first} on {page:?}"))
                .0;
            assert!(x >= 95., "{page:?} starts at {x} on {width}");
            let band = rt
                .presented(if page == Page::Library {
                    "toolbar"
                } else {
                    "page-header"
                })
                .unwrap()
                .0;
            assert!((y + h / 2. - band[3] / 2.).abs() < 1.1);
            if page == Page::Library {
                let [x, _, w, _] = rt.presented("settings").unwrap().0;
                assert!(x + w <= width - 12., "{x} + {w} at {width}");
            }
        }
    }
}

#[test]
fn reload_keeps_filter_order_selection_and_marks_external_edits() {
    let d = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime((1200., 760.), Env::new(false, 1.));
    rt.frame(DT);
    for f in ["01.flac", "02.flac", "03.m4a"] {
        std::fs::copy(library::samples().join(f), d.path().join(f)).unwrap();
    }
    rt.drop_files(vec![d.path().into()], Some((400., 300.)));
    wait(&mut rt, |s| {
        s.library.loaded == 3 && s.library.scan.is_none()
    });
    rt.state.search = TextEdit::new("Breakwater");
    rt.frame(DT);
    rt.click("sort-Title");
    rt.frame(DT);
    rt.click("track-1");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    assert_eq!(rt.state.library.selected.len(), 2);
    rt.state
        .set_field("ALBUMARTIST", vec!["Staged ensemble".into()]);
    let before = rt.state.library.current().unwrap().path.clone();
    // Rewrite the bytes. A Windows file copy also restores the old timestamps.
    let rewritten = d.path().join("02.flac");
    std::fs::write(&rewritten, std::fs::read(&rewritten).unwrap()).unwrap();
    std::fs::copy(library::samples().join("04.mp3"), d.path().join("04.mp3")).unwrap();
    rt.key(KeyEvent::from(Key::Command('r')));
    wait(&mut rt, |s| {
        s.library.loaded == 4 && s.library.scan.is_none()
    });
    assert_eq!(rt.state.library.sort, Some((library::Column::Title, false)));
    assert_eq!(rt.state.library.current().unwrap().path, before);
    assert_eq!(rt.state.library.query, "Breakwater");
    assert_eq!(rt.state.library.selected.len(), 2);
    assert_eq!(rt.state.editor.conflicts, 1);
    assert_eq!(rt.state.editor.history.pending().len(), 2);
}

#[test]
fn a_draft_survives_changes_that_leave_the_file_alone() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("01.flac");
    std::fs::copy(library::samples().join("01.flac"), &path).unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![d.path().into()], Some((400., 300.)));
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.scan.is_none()
    });
    rt.state.set_field("ALBUM", vec!["Draft".into()]);
    let stamp = rt
        .state
        .library
        .current()
        .unwrap()
        .track
        .as_ref()
        .unwrap()
        .stamp;
    // This moves the change time, like a new Finder tag would.
    let modified = path.metadata().unwrap().modified().unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    for time in [std::time::SystemTime::UNIX_EPOCH, modified] {
        file.set_modified(time).unwrap();
    }
    drop(file);
    rt.key(KeyEvent::from(Key::Command('r')));
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.scan.is_none()
    });
    let row = rt.state.library.current().unwrap();
    // Windows stamps leave out the change time.
    assert_eq!(row.track.as_ref().unwrap().stamp != stamp, cfg!(unix));
    assert_eq!(row.shown().unwrap().get("ALBUM"), "Draft");
    assert_eq!(rt.state.editor.conflicts, 0);
    rt.state.set_field("TITLE", vec!["Still editable".into()]);
    assert_eq!(rt.state.library.track().unwrap().title(), "Still editable");
}

#[test]
fn guide_preserves_the_working_album() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("track-2");
    rt.frame(DT);
    rt.click("settings");
    rt.resolve_popup(Some("help")).unwrap();
    rt.frame(DT);
    assert!(rt.presented("help-scroll").is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    assert_eq!(rt.state.ops.page, operations::Page::Library);
    assert_eq!(rt.state.library.active, Some(2));
}

#[test]
fn copy_and_context_menu_use_edited_rows_and_preserve_selection() {
    let mut rt = app().headless_runtime_with_on_ready((1160., 760.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: rune::Mods::SHIFT,
    });
    rt.frame(DT);
    rt.paste("8\tThe sea; part one\tNorth Pier; West\n9\tReturn\tHarbor");
    rt.frame(DT);
    assert_eq!(
        rt.state.library.rows[0].shown().unwrap().tags["TITLE"],
        ["The sea; part one"]
    );
    rt.key(KeyEvent::from(Key::Command('c')));
    rt.frame(DT);
    let copied = rt.take_copy_request().unwrap();
    assert_eq!(
        copied.content().text(),
        "8\tThe sea; part one\tNorth Pier; West\n9\tReturn\tHarbor\n"
    );
    let press = |rt: &mut Runtime<State>, n| {
        let [x, y, w, h] = rt.presented(&format!("cell-{n}-TITLE")).unwrap().0;
        rt.secondary_down(x + w / 2., y + h / 2.);
        rt.secondary_up(x + w / 2., y + h / 2.);
        rt.frame(DT);
    };
    press(&mut rt, 0);
    rt.resolve_popup(Some("copy")).unwrap();
    rt.frame(DT);
    assert_eq!(
        rt.take_copy_request().unwrap().content().text(),
        copied.content().text()
    );
    assert_eq!(rt.state.library.chosen(), [0, 1]);
    press(&mut rt, 2);
    rt.resolve_popup(Some("batch")).unwrap();
    rt.frame(DT);
    assert_eq!(rt.state.library.chosen(), [2]);
    assert!(rt.state.batch.active);
    rt.state.set_field("TITLE", vec!["-".into()]);
    rt.key(KeyEvent::from(Key::Command('c')));
    rt.frame(DT);
    assert!(rt.take_copy_request().is_none());
    assert!(
        rt.state.status.contains("Cannot copy TITLE"),
        "{}",
        rt.state.status
    );
}

#[test]
fn rapid_inspector_input_survives_a_row_change_before_the_next_frame() {
    let mut rt = app().headless_runtime_with_on_ready((1160., 760.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("tag-TITLE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("Afterglow".into())));
    rt.click("track-1");
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(1));
    assert_eq!(
        rt.state.library.rows[0].shown().unwrap().title(),
        "Afterglow"
    );
    assert_eq!(
        rt.state.library.rows[1].shown().unwrap().title(),
        "Breakwater (12 kHz)"
    );
    rt.click("tag-ARTIST");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("A New Artist".into())));
    rt.click("clear-ALBUM");
    rt.frame(DT);
    let track = rt.state.library.track().unwrap();
    assert_eq!(track.get("ARTIST"), "A New Artist");
    assert_eq!(track.get("ALBUM"), "");
}

#[test]
fn retry_queue_keeps_verified_files_and_rechecks_late_collisions() {
    use dubplate_engine::media::Stamp;
    let temp = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: rune::Mods::SHIFT,
    });
    rt.frame(DT);
    rt.click("convert-button");
    rt.frame(DT);
    rt.click("destination");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(temp.path().to_path_buf()))
        .unwrap();
    wait(&mut rt, |s| s.queue.plan.is_some());
    let first = temp.path().join("01.m4a");
    let second = temp.path().join("02.m4a");
    std::fs::write(&second, b"other file").unwrap();
    rt.click("start-queue");
    wait(&mut rt, |s| s.queue.finished);
    assert_eq!(
        rt.state.queue.completed(),
        1,
        "{:?}",
        rt.state.queue.statuses
    );
    let stamp = Stamp::read(&first).unwrap();
    assert_eq!(std::fs::read(&second).unwrap(), b"other file");
    std::fs::rename(&second, temp.path().join("other.txt")).unwrap();
    rt.click("retry-queue");
    wait(&mut rt, |s| s.queue.finished);
    assert_eq!(
        rt.state.queue.completed(),
        2,
        "{:?}",
        rt.state.queue.statuses
    );
    assert!(rt.presented("retry-queue").is_none());
    stamp.check(&first).unwrap();
    assert!(second.metadata().unwrap().len() > 1024);
}

#[test]
fn image_drops_stage_the_selection_without_reopening_the_album() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    let at = Some((404., 320.));
    let image = library::samples().join("cover.jpg");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    rt.drop_files(vec![image.clone(), image.clone()], at);
    rt.frame(DT);
    assert_eq!(rt.state.library.chosen().len(), 5);
    assert!(rt.state.editor.history.pending().is_empty());
    assert!(rt.state.status.contains("one JPEG"));
    rt.drop_files(vec![image.clone()], at);
    // A frame that rebuilds the page holds the drop until the next one.
    wait(&mut rt, |s| {
        s.status.contains("staged") && !s.artwork.busy()
    });
    assert!(rt.state.library.demo);
    assert_eq!(rt.state.editor.history.pending().len(), 5);
    assert_eq!(rt.state.front().unwrap().width, 640);
    rt.click("back");
    rt.frame(DT);
    assert!(rt.state.artwork.preview().is_none());
    assert_eq!(rt.state.front().unwrap().width, 640);
    assert!(rt.find("artwork-restriction").is_some());
    assert!(rt.find("choose-art").is_none());
    rt.drop_files(vec![image.clone()], at);
    wait(&mut rt, |s| s.status.contains("M4A"));
    assert!(!rt.state.artwork.pending());
    for e in rt.state.editor.history.pending().values() {
        assert_eq!(e.patch.art.keys().copied().collect::<Vec<_>>(), [3]);
    }
    rt.click("track-0");
    rt.frame(DT);
    rt.key(KeyEvent {
        key: Key::Down,
        mods: rune::Mods::SHIFT,
    });
    rt.frame(DT);
    assert_eq!(rt.state.library.chosen(), [0, 1]);
    assert!(rt.find("artwork-restriction").is_none());
    assert!(rt.find("choose-art").is_some());
    rt.state.status.clear();
    rt.drop_files(vec![image.clone()], at);
    // A frame that rebuilds the page holds the drop until the next one.
    wait(&mut rt, |s| {
        s.status.contains("staged") && !s.artwork.busy()
    });
    for (path, e) in rt.state.editor.history.pending() {
        let expected = if path.ends_with("01.flac") || path.ends_with("02.flac") {
            vec![3, 4]
        } else {
            vec![3]
        };
        assert_eq!(e.patch.art.keys().copied().collect::<Vec<_>>(), expected);
    }
    rt.key(KeyEvent::from(Key::Command('z')));
    wait(&mut rt, |s| !s.artwork.busy());
    assert_eq!(rt.state.front().unwrap().width, 640);
    assert!(rt.state.artwork.preview().is_none());
    rt.key(KeyEvent::from(Key::Command('z')));
    rt.frame(DT);
    assert!(rt.state.editor.history.pending().is_empty());
    rt.drop_files(vec![image, library::samples().join("02.flac")], at);
    wait(&mut rt, |s| {
        s.library.scan.is_none() && s.library.loaded == 1
    });
    assert!(
        rt.state
            .library
            .current()
            .unwrap()
            .path
            .ends_with("02.flac")
    );
    assert!(rt.state.editor.history.pending().is_empty());
}

fn draft_window(base: &std::path::Path) -> Runtime<State> {
    let rt = app().with_state(State {
        ephemeral: false,
        editor: editor::Editor::open_drafts(base),
        ..Default::default()
    });
    let mut rt = rt.headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt
}

#[cfg(target_os = "macos")]
#[test]
fn update_toast_keeps_drafts_and_defers_restart_after_a_write_error() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = draft_window(dir.path());
    std::fs::write(dir.path().join("artwork"), b"occupied").unwrap();
    rt.state.set_field("TITLE", vec!["Pending edit".into()]);
    wait(&mut rt, |s| s.editor.storage_error.is_some());
    rt.state.updates.phase = update::Phase::Ready;
    rt.frame(DT);
    rt.click("status-update");
    rt.frame(DT);
    assert!(rt.find("status-update").is_none());
    rt.click("restart-update");
    assert!(rt.state.updates.restarting);
    assert_eq!(
        rt.request_quit(rune::QuitReason::User),
        rune::QuitResponse::Defer
    );
    assert!(!rt.state.updates.restarting);
    assert!(rt.state.updates.detail.contains("drafts"));
    assert!(rt.state.editor.storage_error.is_some());
    rt.frame(DT);
    rt.click("update-close");
    rt.frame(DT);
    assert!(!rt.state.updates.visible);
    assert_eq!(rt.state.updates.phase, update::Phase::Ready);
    assert!(rt.find("status-update").is_some());
    assert!(rt.state.editor.storage_error.is_some());
}

#[test]
fn update_toast_leaves_the_page_usable_and_clear_of_its_controls() {
    use operations::Page;
    let mut rt = app().headless_runtime((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.updates.version = "10.20.30".into();
    rt.state.updates.visible = true;
    for phase in [
        update::Phase::Checking,
        update::Phase::Available,
        update::Phase::Downloading(100),
        update::Phase::Ready,
        update::Phase::Manual,
        update::Phase::Failed,
    ] {
        rt.state.updates.phase = phase;
        for _ in 0..60 {
            rt.frame(DT);
        }
        let [x, y, w, h] = rt.presented("update-toast").unwrap().0;
        let close = rt.presented("update-close").unwrap().0;
        assert!(x >= 0. && x + w <= 970.);
        assert!(close[0] + close[2] <= x + w);
        assert!(y + h <= rt.presented("player").unwrap().0[1]);
    }
    // Its own surface keeps clicks from the fields it covers.
    let [x, y, w, _] = rt.presented("update-toast").unwrap().0;
    for step in 0..40 {
        let point = (x + w * step as f32 / 40., y + 3.);
        rt.pointer_down(point.0, point.1);
        rt.pointer_up(point.0, point.1);
        rt.frame(DT);
        assert!(rt.state.editor.fields.iter().all(|f| !f.text.focused));
    }
    // The album underneath still takes clicks and keys.
    rt.click("track-1");
    rt.frame(DT);
    assert!(rt.state.library.selected.contains(&1));
    assert!(rt.state.updates.visible);
    // Other pages keep the toast.
    rt.state.ops.page = Page::Help;
    rt.frame(DT);
    assert!(rt.find("update-toast").is_some());
    rt.click("update-close");
    rt.frame(DT);
    assert_eq!(rt.state.updates.phase, update::Phase::Idle);
    assert_eq!(rt.state.ops.page, Page::Help);
}

#[cfg(target_os = "macos")]
#[test]
fn update_preferences_live_in_the_settings_menu() {
    let mut rt = app().headless_runtime((970., 660.), Env::new(false, 1.));
    rt.frame(DT);
    for (pick, check, download) in [
        ("auto-download", true, true),
        ("daily-updates", false, false),
        ("daily-updates", true, false),
    ] {
        rt.click("settings");
        rt.frame(DT);
        rt.resolve_popup(Some(pick)).unwrap();
        rt.frame(DT);
        assert_eq!(rt.state.prefs.auto_check, check);
        assert_eq!(rt.state.prefs.auto_download, download);
        assert!(!rt.state.updates.visible);
    }
}

#[test]
fn failed_draft_write_keeps_the_window_open_and_retries_the_latest_input() {
    use dubplate_engine::drafts::Session;
    use rune::{CloseResponse, QuitReason, QuitResponse};
    let temp = tempfile::tempdir().unwrap();
    let base = temp.path();
    let mut rt = draft_window(base);
    // A non-directory in place of the cache prevents publication.
    std::fs::write(base.join("artwork"), b"occupied").unwrap();
    rt.state.set_field("TITLE", vec!["First edit".into()]);
    wait(&mut rt, |s| s.editor.storage_error.is_some());
    assert_eq!(rt.request_close(), CloseResponse::Defer);
    rt.frame(DT);
    assert!(!rt.window_closed());
    assert_eq!(rt.state.ops.page, operations::Page::Drafts);
    assert!(rt.find("draft-retry").is_some());
    rt.click("draft-stay");
    rt.frame(DT);
    assert_eq!(rt.state.ops.page, operations::Page::Library);
    assert!(!rt.state.editor.confirm_exit);
    assert!(rt.core_mut().take_quit_consent().is_some());
    rt.click("tag-TITLE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("Second edit".into())));
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Defer);
    assert!(!rt.quitted());
    assert_eq!(finish_deferred_quit(&mut rt), QuitResponse::Defer);
    rt.frame(DT);
    assert!(rt.state.editor.confirm_exit);
    assert_eq!(
        rt.state
            .editor
            .history
            .pending()
            .values()
            .next()
            .unwrap()
            .patch
            .fields["TITLE"],
        ["Second edit"]
    );
    assert!(Session::open(base).unwrap().1.is_empty());
    std::fs::rename(base.join("artwork"), base.join("occupied")).unwrap();
    rt.click("draft-retry");
    rt.frame(DT);
    // Headless Runtime queues the shell request. Drive the same hook
    // the platform host calls when it receives that request.
    assert!(rt.core_mut().take_quit_consent().is_some());
    assert_eq!(rt.request_quit(QuitReason::User), QuitResponse::Quit);
    assert!(rt.quitted());
    let restored = Session::open(base).unwrap().1;
    assert_eq!(restored.len(), 1);
    assert_eq!(
        restored.values().next().unwrap().patch.fields["TITLE"],
        ["Second edit"]
    );
    assert_eq!(std::fs::read(base.join("occupied")).unwrap(), b"occupied");
}

#[test]
fn stale_window_cannot_replace_newer_drafts_even_when_quitting() {
    use dubplate_engine::drafts::Session;
    use rune::{QuitReason, QuitResponse};
    let temp = tempfile::tempdir().unwrap();
    let mut a = draft_window(temp.path());
    let mut b = draft_window(temp.path());
    a.state.set_field("TITLE", vec!["Newest".into()]);
    assert_eq!(a.request_quit(QuitReason::User), QuitResponse::Defer);
    assert_eq!(finish_deferred_quit(&mut a), QuitResponse::Quit);
    b.state.set_field("TITLE", vec!["Stale".into()]);
    assert_eq!(b.request_quit(QuitReason::User), QuitResponse::Defer);
    assert_eq!(finish_deferred_quit(&mut b), QuitResponse::Defer);
    b.frame(DT);
    assert!(
        b.state
            .editor
            .storage_error
            .as_ref()
            .unwrap()
            .contains("another session")
    );
    b.click("draft-abandon");
    b.frame(DT);
    assert_eq!(b.take_shell_request(), Some(rune::Shell::Quit));
    assert_eq!(b.request_quit(QuitReason::User), QuitResponse::Quit);
    assert!(b.quitted());
    let restored = Session::open(temp.path()).unwrap().1;
    assert_eq!(
        restored.values().next().unwrap().patch.fields["TITLE"],
        ["Newest"]
    );
}

// The headless host doesn't consume app requests automatically. Deliver
// deferred requests after the input queue and the storage worker have run.
fn finish_deferred_quit(rt: &mut Runtime<State>) -> rune::QuitResponse {
    for _ in 0..4 {
        wait(rt, |s| s.ops.quit == operations::Exit::Ready);
        assert!(rt.core_mut().take_quit_consent().is_some());
        let response = rt.request_quit(rune::QuitReason::User);
        if response == rune::QuitResponse::Quit || rt.state.editor.confirm_exit {
            return response;
        }
    }
    panic!("quit never settled");
}

#[test]
fn closing_the_window_keeps_text_queued_in_an_inline_edit() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = draft_window(dir.path());
    rt.key(KeyEvent::from(Key::Function(2)));
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.find("inline").is_some());
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("High Tide".into())));
    assert_eq!(rt.request_close(), rune::CloseResponse::Defer);
    assert_eq!(finish_deferred_quit(&mut rt), rune::QuitResponse::Quit);
    let restored = dubplate_engine::drafts::Session::open(dir.path())
        .unwrap()
        .1;
    assert_eq!(
        restored.values().next().unwrap().patch.fields["TITLE"],
        ["High Tide"]
    );
}

#[test]
fn quitting_with_an_incoming_cover_finishes_the_draft() {
    let dir = tempfile::tempdir().unwrap();
    let mut rt = draft_window(dir.path());
    let pic = library::samples().join("cover.jpg");
    rt.drop_files(vec![pic.clone()], Some((400., 280.)));
    rt.frame(DT);
    assert_eq!(
        rt.request_quit(rune::QuitReason::User),
        rune::QuitResponse::Defer
    );
    assert_eq!(finish_deferred_quit(&mut rt), rune::QuitResponse::Quit);
    let restored = dubplate_engine::drafts::Session::open(dir.path())
        .unwrap()
        .1;
    let cover = restored.values().next().unwrap().patch.art[&3]
        .as_ref()
        .unwrap();
    assert_eq!(cover.data.as_ref(), std::fs::read(pic).unwrap());
}

#[test]
fn first_edit_marker_keeps_the_inline_field_focused() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Function(2)));
    rt.frame(DT);
    rt.frame(DT);
    for (piece, expected) in [("潮", "潮"), ("汐", "潮汐")] {
        rt.key(KeyEvent::from(Key::Text(piece.into())));
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(rt.state.library.track().unwrap().title(), expected);
        assert!(rt.find("inline").is_some());
        assert!(rt.state.editor.fields[0].text.focused);
    }
}

#[test]
fn leaving_an_inline_edit_restores_the_inspector_and_another_keyboard_edit() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    for (n, title) in ["First", "Second", "Third"].into_iter().enumerate() {
        rt.key(KeyEvent::from(Key::Function(2)));
        rt.frame(DT);
        rt.frame(DT);
        assert!(rt.find("inline").is_some(), "F2 on pass {n}");
        rt.key(KeyEvent::from(Key::Text(title.into())));
        rt.frame(DT);
        match n {
            0 => {
                rt.pointer_down(4., 810.);
                rt.pointer_up(4., 810.);
            }
            1 => {
                rt.key(KeyEvent::from(Key::Escape));
            }
            _ => {
                rt.key(KeyEvent::from(Key::Command('2')));
            }
        }
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(rt.state.library.track().unwrap().title(), title);
        assert!(rt.state.editor.inline.is_none(), "stuck on pass {n}");
        assert!(rt.find("tag-TITLE").is_some());
    }
    assert!(rt.state.layout == Layout::Spectrum);
}

#[test]
fn preview_explains_mono_limits_and_rechecks_when_quality_changes() {
    let dir = tempfile::tempdir().unwrap();
    let source = dir.path().join("mono.wav");
    std::fs::write(&source, silent_wav()).unwrap();
    let mut rt = app().headless_runtime((970., 660.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![source.clone()], Some((400., 280.)));
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.scan.is_none()
    });
    rt.click("convert-button");
    wait(&mut rt, |s| !s.queue.busy());
    rt.click("preset-efficient");
    rt.frame(DT);
    rt.click("quality");
    rt.frame(DT);
    rt.resolve_popup(Some("320")).unwrap();
    wait(&mut rt, |s| !s.queue.busy() && s.queue.error.is_some());
    let msg = rt.state.queue.error.as_ref().unwrap();
    assert!(
        msg.contains("256 kbps") && msg.contains("mono.wav"),
        "{msg}"
    );
    assert!(rt.find("queue-problem").is_some());
    assert!(rt.state.queue.tasks().is_empty());
    rt.click("quality");
    rt.frame(DT);
    rt.resolve_popup(Some("256")).unwrap();
    wait(&mut rt, |s| !s.queue.busy() && !s.queue.tasks().is_empty());
    assert!(rt.find("queue-problem").is_none());
    assert!(rt.state.queue.error.is_none());
    assert_eq!(rt.state.queue.tasks()[0].target.to_str(), Some("mono.opus"));
    assert_eq!(std::fs::read(source).unwrap(), silent_wav());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn accessibility_exposes_track_positions_and_selection_actions() {
    use rune::rune_a11y::{Action, Role};
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.frame(DT);
    let tree = rt.accessibility_tree();
    let node = |key: &str| {
        &tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some(key))
            .unwrap_or_else(|| panic!("Missing accessible element {key}"))
            .1
    };
    let table = node("table-surface");
    assert_eq!(table.role(), Role::Table);
    assert_eq!(table.row_count(), Some(6));
    assert_eq!(table.column_count(), Some(6));
    assert_eq!(node("sort-Title").role(), Role::ColumnHeader);
    assert_eq!(node("track-3").role(), Role::Row);
    let cell = node("cell-3-TITLE");
    assert_eq!(cell.role(), Role::Cell);
    // AccessKit reports zero-based indices, including the header row.
    assert_eq!((cell.row_index(), cell.column_index()), (Some(4), Some(1)));
    assert!(rt.accessibility_action("track-3", Action::Click, None));
    rt.frame(DT);
    assert_eq!(rt.state.library.chosen(), [3]);
    assert!(rt.accessibility_action("sort-Title", Action::Click, None));
    rt.frame(DT);
    assert_eq!(rt.state.library.sort, Some((library::Column::Title, false)));
    let updated = rt.accessibility_tree();
    let row = &updated
        .nodes
        .iter()
        .find(|(_, n)| n.author_id() == Some("track-3"))
        .unwrap()
        .1;
    assert_eq!(row.is_selected(), Some(true));
    let position = rt.state.library.order.iter().position(|&i| i == 3).unwrap();
    assert_ne!(position, 3);
    assert_eq!(row.row_index(), Some(position + 1));
}

#[test]
fn accessibility_can_seek_and_adjust_volume_without_starting_audio() {
    use rune::rune_a11y::{Action, ActionData};
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.frame(DT);
    let initial = rt.state.library.chosen();
    assert!(rt.accessibility_action(
        "volume",
        Action::SetValue,
        Some(ActionData::NumericValue(35.))
    ));
    assert!(rt.accessibility_action("volume", Action::Decrement, None));
    assert!(rt.accessibility_action("volume", Action::Decrement, None));
    rt.frame(DT);
    assert!((rt.state.prefs.volume - 0.25).abs() < 0.0001);
    assert!(rt.accessibility_action("volume", Action::Focus, None));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Up));
    rt.frame(DT);
    assert!((rt.state.prefs.volume - 0.30).abs() < 0.0001);
    assert!(rt.accessibility_action(
        "waveform",
        Action::SetValue,
        Some(ActionData::NumericValue(3.25))
    ));
    assert!(rt.accessibility_action("waveform", Action::Increment, None));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 8.25);
    assert!(rt.accessibility_action("waveform", Action::Focus, None));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Right));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 13.25);
    rt.key(KeyEvent::from(Key::End));
    rt.frame(DT);
    assert_eq!(
        rt.state.transport.position,
        rt.state.library.track().unwrap().duration
    );
    assert_eq!(rt.state.library.chosen(), initial);
    assert!(!rt.state.transport.playing());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Down));
    rt.frame(DT);
    assert_eq!(rt.state.library.chosen(), [1]);
}

// Exercise the handoff between batch previews, drafts, review and the next
// folder scan. The originals must stay unchanged, even after reopening copies.
#[test]
fn two_disc_paste_rename_restart_and_export() -> anyhow::Result<()> {
    use dubplate_engine::art;
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().canonicalize()?;
    let (source, output) = (root.join("Source"), root.join("Listening copies"));
    fs::create_dir(&source)?;
    fs::create_dir(&output)?;
    let names = ["01.flac", "02.flac", "03.m4a", "04.mp3"];
    for name in names {
        fs::copy(library::samples().join(name), source.join(name))?;
    }
    let cover = art::embedded(&source.join(names[0]))?[0].resized(320)?;
    let image = root.join("Cover.jpg");
    fs::write(&image, &cover.data)?;
    let open = || {
        let mut rt = app()
            .with_state(State {
                ephemeral: false,
                editor: editor::Editor::open_drafts(&root),
                ..Default::default()
            })
            .headless_runtime((1120., 720.), Env::new(false, 1.));
        rt.state.ops.base = Some(root.join("Operations"));
        rt.frame(DT);
        rt.drop_files(vec![source.clone()], Some((400., 300.)));
        wait(&mut rt, |s| {
            s.library.loaded == 4 && s.library.scan.is_none()
        });
        rt
    };
    let replace = |rt: &mut Runtime<State>, id: &str, text: &str| {
        rt.click(id);
        rt.key(KeyEvent::from(Key::Command('a')));
        rt.key(KeyEvent::from(Key::Text(text.into())));
        rt.frame(DT);
        rt.frame(DT);
    };
    let choose = |rt: &mut Runtime<State>, mode: &str| {
        rt.click("batch");
        rt.frame(DT);
        rt.click(mode);
        rt.frame(DT);
    };
    let stage = |rt: &mut Runtime<State>| {
        wait(rt, |s| !s.batch.busy());
        assert_eq!(
            rt.state.batch.changes.len(),
            4,
            "{:?} · {:?}",
            rt.state.batch.error,
            rt.state.batch.input.text
        );
        rt.click("stage-batch");
        rt.frame(DT);
        assert!(!rt.state.batch.active);
    };

    let mut rt = open();
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    choose(&mut rt, "tsv");
    replace(&mut rt, "batch-key", "DISCNUMBER ARTIST");
    rt.click("batch-input");
    rt.paste("01\tRiver\r\n1\tTide\r\n2\tDelta\r\n02\tBay\r\n");
    rt.frame(DT);
    rt.frame(DT);
    stage(&mut rt);
    replace(&mut rt, "tag-ALBUMARTIST", "North Pier Collective");
    rt.drop_files(vec![image], Some((400., 300.)));
    wait(&mut rt, |s| !s.artwork.busy());
    choose(&mut rt, "number");
    rt.click("set-total");
    rt.frame(DT);
    stage(&mut rt);
    choose(&mut rt, "rename");
    replace(
        &mut rt,
        "batch-input",
        "Disc {disc:01}/{track:02} - {title}",
    );
    stage(&mut rt);
    let mut quit = rt.request_quit(rune::QuitReason::User);
    if quit == rune::QuitResponse::Defer {
        quit = finish_deferred_quit(&mut rt);
    }
    assert_eq!(quit, rune::QuitResponse::Quit);
    drop(rt);

    let mut rt = open();
    assert_eq!(rt.state.editor.history.pending().len(), 4);
    rt.key(KeyEvent::from(Key::Command('s')));
    rt.frame(DT);
    rt.click("copies");
    rt.frame(DT);
    rt.click("copy-folder");
    rt.frame(DT);
    rt.resolve_file_dialog(Some(output.clone())).unwrap();
    wait(&mut rt, |s| !s.ops.busy());
    assert_eq!(rt.state.ops.count, 4);
    assert!(
        rt.state.ops.plan.as_ref().is_some_and(|p| !p.update),
        "{:?}",
        rt.state.ops.error
    );
    rt.click("write");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.error.is_none(), "{:?}", rt.state.ops.error);
    assert_eq!(rt.state.editor.history.pending().len(), 4);

    rt.click("done");
    rt.frame(DT);
    rt.click("settings");
    rt.resolve_popup(Some("recursive")).unwrap();
    rt.frame(DT);
    rt.drop_files(vec![output.clone()], Some((400., 300.)));
    rt.frame(DT);
    wait(&mut rt, |s| s.library.scan.is_none());
    assert_eq!(
        rt.state.library.roots.as_slice(),
        std::slice::from_ref(&output)
    );
    assert_eq!(rt.state.library.loaded, 4, "{}", rt.state.status);
    for (i, row) in rt.state.library.rows.iter().enumerate() {
        let t = row.track.as_ref().unwrap();
        assert_eq!(t.get("ARTIST"), ["River", "Tide", "Delta", "Bay"][i]);
        assert_eq!(t.get("ALBUMARTIST"), "North Pier Collective");
        assert_eq!(t.get("TRACKTOTAL"), "2");
        assert_eq!(t.get("TRACKNUMBER").parse::<usize>()?, i % 2 + 1);
        let stem = format!("Disc {}/{:02} - {}", i / 2 + 1, i % 2 + 1, t.title());
        let ext = names[i].split_once('.').unwrap().1;
        assert_eq!(t.path, output.join(format!("{stem}.{ext}")));
        assert_eq!(art::embedded(&t.path)?[0].data, cover.data);
        assert_eq!(
            fs::read(source.join(names[i]))?,
            fs::read(library::samples().join(names[i]))?
        );
        assert!(!row.conflict && row.edited.is_none());
    }
    Ok(())
}

#[test]
fn shared_album_artist_and_cover_survive_a_direct_album_save() -> anyhow::Result<()> {
    use dubplate_engine::{
        art, media, tag,
        tools::{self, Cancel},
    };
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let album = root.join("Album");
    std::fs::create_dir(&album)?;
    let token = Cancel::default();
    let source = root.join("Signal.flac");
    let mut cmd = tools::command("ffmpeg");
    tools::input(&mut cmd, &library::samples().join("01.flac"))?;
    cmd.args([
        "-t",
        "1",
        "-map",
        "0:a:0",
        "-map_metadata",
        "-1",
        "-c:a",
        "flac",
        "-metadata",
        "artist=Solo",
    ])
    .arg(&source);
    tools::output(&mut cmd, &token, 1024)?;
    let original = std::fs::read(&source)?;
    let payload = tag::payload(&source, &token)?;
    for n in 1..=11 {
        std::fs::copy(&source, album.join(format!("{n:02} - Recording.flac")))?;
    }
    let mut rt = app().headless_runtime((1120., 720.), Env::new(true, 1.));
    rt.state.ops.base = Some(root.join("History"));
    rt.frame(DT);
    rt.drop_files(vec![album.clone()], Some((490., 260.)));
    wait(&mut rt, |s| s.library.scan.is_none() && !s.inspect.busy());
    assert_eq!(rt.state.library.loaded, 11);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    rt.click("tag-ALBUMARTIST");
    rt.key(KeyEvent::from(Key::Text("North Pier Collective".into())));
    rt.frame(DT);
    rt.drop_files(
        vec![library::samples().join("cover.jpg")],
        Some((490., 260.)),
    );
    wait(&mut rt, |s| !s.artwork.busy());
    rt.click("resize-art");
    rt.frame(DT);
    rt.click("art-stop-600");
    wait(&mut rt, |s| !s.artwork.busy());
    rt.click("apply-resize");
    wait(&mut rt, |s| !s.artwork.busy());
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    let ops = &rt.state.ops;
    assert!(ops.direct && ops.plan.is_some(), "{:?}", ops.error);
    assert_eq!((ops.count, ops.lines.len(), ops.grouped.len()), (11, 22, 2));
    assert_eq!(ops.visible_line(0).unwrap().count, 11);
    assert_eq!(ops.visible_line(1).unwrap().count, 11);
    for row in &rt.state.library.rows {
        assert_eq!(std::fs::read(&row.path)?, original);
    }
    rt.click("write");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.error.is_none(), "{:?}", rt.state.ops.error);
    assert!(rt.state.editor.history.pending().is_empty());
    assert_eq!(rt.state.ops.archive.as_ref().unwrap().entries.len(), 11);
    for row in &rt.state.library.rows {
        let saved = media::read(&row.path, &token)?;
        assert_eq!(saved.get("ALBUMARTIST"), "North Pier Collective");
        assert_eq!(saved.get("ARTIST"), "Solo");
        let images = art::embedded(&saved.path)?;
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].dimensions()?, (600, 600));
        assert_eq!(tag::payload(&saved.path, &token)?, payload);
        assert!(row.copy_only.is_none());
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_mixed_selection_explains_copy_only_before_editing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().canonicalize().unwrap();
    for file in ["01.flac", "02.flac"] {
        std::fs::copy(library::samples().join(file), folder.join(file)).unwrap();
    }
    std::fs::set_permissions(
        folder.join("02.flac"),
        std::fs::Permissions::from_mode(0o444),
    )
    .unwrap();
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![folder.clone()], Some((490., 260.)));
    wait(&mut rt, |s| {
        s.library.loaded == 2 && s.library.scan.is_none()
    });
    assert!(rt.state.library.selection_restriction().is_none());
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    assert!(rt.find("copy-capability").is_some());
    rt.state.set_field("ALBUMARTIST", vec!["Ensemble".into()]);
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(!rt.state.ops.direct && !rt.state.can_update());
    assert_eq!(rt.state.ops.count, 2);
    assert!(rt.state.ops.error.is_none());
    assert!(rt.find("copy-folder").is_some());
    rt.click("direct");
    rt.frame(DT);
    assert!(!rt.state.ops.direct);
    assert_eq!(rt.state.editor.history.pending().len(), 2);
}

#[test]
fn shared_edits_collapse_without_losing_the_individual_review() {
    let mut rt = app().headless_runtime_with_on_ready((1120., 720.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    rt.state
        .set_field("ALBUMARTIST", vec!["Common credit".into()]);
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    assert_eq!(rt.state.ops.lines.len(), 5);
    assert_eq!(rt.state.ops.grouped.len(), 1);
    assert_eq!(rt.state.ops.lines[0].count, 5);
    rt.click("show-changes");
    rt.frame(DT);
    assert!(rt.state.ops.by_file);
    assert_eq!(rt.state.ops.visible_line(4).unwrap().after, "Common credit");
}

#[test]
fn read_only_metadata_offers_conversion_without_an_invalid_save() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("short.wav");
    std::fs::write(&path, silent_wav()).unwrap();
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![path.clone()], Some((490., 260.)));
    wait(&mut rt, |s| {
        s.library.loaded == 1 && s.library.scan.is_none()
    });
    assert!(rt.find("tag-capability").is_some());
    rt.state.set_field("TITLE", vec!["For a new file".into()]);
    rt.click("review-button");
    wait(&mut rt, |s| !s.ops.busy());
    assert!(rt.state.ops.needs_conversion && !rt.state.ops.direct && rt.state.ops.plan.is_none());
    rt.click("convert-edits");
    rt.frame(DT);
    assert_eq!(rt.state.ops.page, operations::Page::Convert);
    assert_eq!(rt.state.queue.group, operations::Group::Edits);
    assert_eq!(std::fs::read(path).unwrap(), silent_wav());
}

#[test]
fn numbering_one_song_preserves_totals_unless_explicitly_set() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.set_field("TRACKTOTAL", vec!["11".into()]);
    rt.click("batch");
    wait(&mut rt, |s| !s.batch.changes.is_empty());
    assert!(!rt.state.batch.changes[0].after.contains("TRACKTOTAL"));
    rt.click("set-total");
    rt.frame(DT);
    rt.click("batch-total");
    rt.key(KeyEvent::from(Key::Text("0".into())));
    wait(&mut rt, |s| s.batch.error.is_some());
    assert!(rt.state.batch.changes.is_empty());
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("12".into())));
    wait(&mut rt, |s| !s.batch.changes.is_empty());
    assert!(rt.state.batch.changes[0].after.contains("TRACKTOTAL  12"));
    rt.click("stage-batch");
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().get("TRACKTOTAL"), "12");
    rt.click("batch");
    rt.frame(DT);
    assert!(!rt.state.batch.set_total);
}

#[test]
fn panes_move_as_one_and_covers_stay_in_their_panes_on_every_frame() {
    let mut rt = app().headless_runtime_with_on_ready((1440., 900.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.click("art");
    wait(&mut rt, |s| {
        s.artwork.preview().is_some() && !s.artwork.busy()
    });
    rt.click("batch");
    wait(&mut rt, |s| !s.batch.changes.is_empty());
    // Identify the actual images even if a stale draw lands under a different
    // element. The paper tile also has square source dimensions.
    #[cfg(feature = "snapshots")]
    let artwork = [
        rt.state.front().unwrap().pixels.rgba(),
        rt.state.artwork.preview().unwrap().pixels.rgba(),
    ];
    for key in [
        "inspect", "inspect", "side", "side", "side", "inspect", "side", "inspect",
    ] {
        rt.click(key);
        for frame in 0..8 {
            #[cfg(feature = "snapshots")]
            let paint = rt.frame_snapshot(DT).snapshot;
            #[cfg(not(feature = "snapshots"))]
            rt.frame(DT);
            let left = if rt.state.prefs.show_side {
                rt.state.prefs.sidebar + 5.
            } else {
                0.
            };
            let right = if rt.state.prefs.show_inspector {
                1440. - rt.state.prefs.inspector - 5.
            } else {
                1440.
            };
            for panel in ["table", "batch-panel"] {
                let [x, _, width, _] = rt.presented(panel).unwrap().0;
                assert!(
                    (x - left).abs() < 1. && (x + width - right).abs() < 1.,
                    "{key} frame {frame}: {panel} [{x}, {}] expected [{left}, {right}]",
                    x + width
                );
            }
            #[cfg(feature = "snapshots")]
            {
                let mut covers = 0;
                for command in &paint.commands {
                    if let rune::PaintCommand::Image {
                        rect: [x, _, w, h],
                        rgba8,
                        ..
                    } = command
                        && artwork.iter().any(|a| a.as_slice() == rgba8.as_ref())
                    {
                        covers += 1;
                        assert!(
                            (*w - *h).abs() < 1. && (*x + *w <= left || *x >= right),
                            "cover outside a pane at {key} {frame}: {x} + {w} ({left}..{right})"
                        );
                    }
                }
                assert_eq!(
                    covers,
                    usize::from(rt.state.prefs.show_side)
                        + usize::from(rt.state.prefs.show_inspector)
                );
            }
        }
    }
}

#[test]
fn comparing_preserves_filtered_album_scroll_selection_and_drafts() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    for n in 0..30 {
        std::fs::write(root.join(format!("Track {n:02}.wav")), silent_wav())?;
    }
    std::fs::copy(
        library::samples().join("01.flac"),
        root.join("Track 99.flac"),
    )?;
    std::fs::write(root.join("other.wav"), silent_wav())?;
    let mut rt = app().headless_runtime((1120., 720.), Env::new(false, 1.));
    rt.frame(DT);
    rt.drop_files(vec![root.clone()], Some((490., 260.)));
    wait(&mut rt, |s| {
        s.library.loaded == 32 && s.library.scan.is_none()
    });
    rt.click("search");
    rt.key(KeyEvent::from(Key::Text("Track".into())));
    rt.frame(DT);
    rt.click("sort-Time");
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::End));
    wait(&mut rt, |s| !s.inspect.busy());
    assert_eq!(rt.state.library.track().unwrap().codec, "FLAC");
    rt.state.set_field("ARTIST", vec!["Unwritten".into()]);
    rt.state.seek(7.);
    rt.frame(DT);
    let pos = rt.scroll_offset_f64("viewport").unwrap().1;
    assert!(pos > 100.);
    let chosen = rt.state.library.chosen();
    let sort = rt.state.library.sort;
    let original = rt.state.library.track().unwrap().clone();
    let output =
        dubplate_engine::media::read(&library::samples().join("02.flac"), &Default::default())?;
    rt.click("convert-button");
    rt.frame(DT);
    rt.update(move |s, tx| s.begin_comparison(original, output, tx));
    rt.frame(DT);
    assert!(rt.find("back-album").is_some());
    rt.key(KeyEvent::from(Key::Down));
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    rt.frame(DT);
    assert!(rt.state.scope.conversion.is_none());
    assert_eq!(rt.state.library.roots, [root]);
    assert_eq!(rt.state.library.query, "Track");
    assert_eq!(rt.state.library.order.len(), 31);
    assert_eq!(rt.state.library.sort, sort);
    assert_eq!(rt.state.library.chosen(), chosen);
    assert_eq!(rt.state.editor.history.pending().len(), 1);
    assert_eq!(rt.state.library.track().unwrap().get("ARTIST"), "Unwritten");
    assert_eq!(rt.state.transport.position, 7.);
    assert_eq!(rt.scroll_offset_f64("viewport").unwrap().1, pos);
    Ok(())
}

#[test]
fn transport_keys_follow_visible_order_and_respect_text_edits() {
    use rune::Mods;
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.state.library.order = vec![2, 0, 4];
    rt.key(KeyEvent::from(Key::Right));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 5.);
    rt.state.transport.repeat = Some((4., 7.));
    let cmd = |key| KeyEvent {
        key,
        mods: Mods::CMD,
    };
    rt.key(cmd(Key::Left));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 0.);
    assert!(rt.state.transport.repeat.is_none());
    assert_eq!(rt.state.library.active, Some(0));
    rt.key(cmd(Key::Left));
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(2));
    assert!(!rt.state.transport.playing());
    rt.click("play");
    rt.frame(DT);
    rt.key(cmd(Key::Right));
    rt.frame(DT);
    assert!(rt.state.transport.playing());
    assert_eq!(rt.state.library.active, Some(0));
    rt.click("play");
    rt.frame(DT);
    rt.key(cmd(Key::Right));
    rt.key(cmd(Key::Right));
    rt.frame(DT);
    assert_eq!(rt.state.library.active, Some(4));
    assert!(!rt.state.transport.playing());
    rt.key(cmd(Key::Command('=')));
    rt.frame(DT);
    let initial = rt.state.scope.range.unwrap();
    rt.key(KeyEvent::from(Key::Right));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 5.);
    assert_eq!(rt.state.scope.range.unwrap(), initial);
    rt.key(KeyEvent {
        key: Key::Left,
        mods: Mods::SHIFT,
    });
    rt.frame(DT);
    assert!(rt.state.scope.range.unwrap().0 < initial.0);
    rt.key(cmd(Key::Command('f')));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Left));
    rt.key(cmd(Key::Left));
    rt.frame(DT);
    assert_eq!(rt.state.transport.position, 5.);
    assert_eq!(rt.state.library.active, Some(4));
}

#[cfg(unix)]
fn link_folder(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(target, link)
}
/// Junctions need no special privileges, unlike symbolic links.
#[cfg(windows)]
fn link_folder(target: &std::path::Path, link: &std::path::Path) -> std::io::Result<()> {
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([link, target])
        .stdout(std::process::Stdio::null())
        .status()?;
    assert!(status.success());
    Ok(())
}

fn tree_button(s: &State, action: &str, name: &str) -> String {
    let entry = s.browser.rows.iter().find(|r| r.node.name == name).unwrap();
    format!("{action}-{}", entry.node.key)
}

#[test]
fn tree_expands_independently_and_selects_siblings_without_losing_drafts() -> anyhow::Result<()> {
    use std::fs;
    let temp = tempfile::tempdir()?;
    let root = temp.path().canonicalize()?;
    let album = root.join("Local recordings");
    let disc = album.join("Disc 2");
    let other = album.join("Disc 10");
    fs::create_dir_all(&disc)?;
    fs::create_dir_all(&other)?;
    link_folder(&album, &album.join("link"))?;
    fs::create_dir_all(album.join(".skip"))?;
    fs::write(album.join("notes.txt"), b"")?;
    for path in [
        album.join("First.flac"),
        disc.join("2.flac"),
        disc.join("10.flac"),
        other.join("03.flac"),
    ] {
        fs::copy(library::samples().join("01.flac"), path)?;
    }
    let mut rt = app().headless_runtime((970., 660.), Env::new(true, 1.));
    rt.frame(DT);
    rt.drop_files(vec![album.clone()], Some((400., 300.)));
    let ready = |s: &State| s.library.scan.is_none() && !s.browser.busy();
    wait(&mut rt, ready);
    assert_eq!(
        rt.state
            .browser
            .rows
            .iter()
            .map(|r| r.node.name.as_str())
            .collect::<Vec<_>>(),
        ["Local recordings", "Disc 2", "Disc 10", "First.flac"]
    );
    rt.state.set_field("ALBUM", vec!["Draft title".into()]);
    rt.frame(DT);
    rt.click("favorite");
    rt.frame(DT);
    assert_eq!(rt.state.prefs.favorites, std::slice::from_ref(&album));
    rt.click(&tree_button(&rt.state, "toggle", "Disc 2"));
    wait(&mut rt, ready);
    assert_eq!(rt.state.browser.rows[2].node.name, "2.flac");
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUM"),
        "Draft title"
    );
    rt.click("folders-only");
    rt.frame(DT);
    assert_eq!(rt.state.browser.rows.len(), 3);
    assert!(rt.state.browser.rows.iter().all(|r| r.node.folder));
    assert!(rt.state.browser.expanded(&disc));
    rt.click("folders-only");
    rt.frame(DT);
    rt.click(&tree_button(&rt.state, "open", "10.flac"));
    wait(&mut rt, ready);
    assert_eq!(rt.state.library.track().unwrap().path, disc.join("10.flac"));
    assert_eq!(rt.state.library.rows.len(), 2);
    assert_eq!(rt.state.browser.rows.len(), 6);
    let names = |s: &State| {
        s.library
            .order
            .iter()
            .map(|&i| s.library.rows[i].name())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&rt.state), ["2.flac", "10.flac"]);
    rt.state.library.sort(library::Column::File);
    assert_eq!(names(&rt.state), ["2.flac", "10.flac"]);
    rt.state.library.select_all();
    rt.frame(DT);
    rt.click("batch");
    wait(&mut rt, |s| s.batch.changes.len() == 2);
    rt.click("stage-batch");
    rt.frame(DT);
    for (name, expected) in [("2.flac", "01"), ("10.flac", "02")] {
        let i = rt.state.library.index[&disc.join(name)];
        assert_eq!(
            rt.state.library.rows[i].shown().unwrap().get("TRACKNUMBER"),
            expected
        );
    }
    rt.key(KeyEvent::from(Key::Command('z')));
    rt.frame(DT);
    assert_eq!(rt.state.editor.history.pending().len(), 1);
    rt.state.search = TextEdit::new("10.flac");
    rt.frame(DT);
    rt.click(&tree_button(&rt.state, "open", "2.flac"));
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().path, disc.join("2.flac"));
    assert!(rt.state.library.query.is_empty());
    rt.click("favorites-0");
    wait(&mut rt, ready);
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUM"),
        "Draft title"
    );
    rt.click("parent-folder");
    wait(&mut rt, ready);
    assert_eq!(rt.state.browser.rows[0].node.path, root);
    assert!(rt.state.browser.expanded(&disc));
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUM"),
        "Draft title"
    );
    rt.click("favorite");
    rt.frame(DT);
    assert!(rt.state.prefs.favorites.is_empty());
    rt.click(&tree_button(&rt.state, "toggle", "Disc 2"));
    rt.frame(DT);
    assert!(!rt.state.browser.expanded(&disc));
    rt.key(KeyEvent::from(Key::Right));
    wait(&mut rt, ready);
    assert!(rt.state.browser.expanded(&disc));
    rt.key(KeyEvent::from(Key::Down));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    wait(&mut rt, ready);
    assert_eq!(rt.state.library.track().unwrap().path, disc.join("2.flac"));
    assert_eq!(rt.state.library.rows.len(), 2);
    assert!(!rt.state.transport.playing());
    Ok(())
}

#[test]
fn tree_ranges_follow_filenames_when_the_table_is_sorted() {
    use rune::{Mods, PhysicalInput};
    let mut rt = app().headless_runtime_with_on_ready((1120., 800.), Env::new(false, 1.));
    open_demo(&mut rt);
    wait(&mut rt, |s| !s.browser.busy());
    rt.click("sort-Time");
    rt.frame(DT);
    let order = rt.state.library.order.clone();
    assert_ne!(order, [0, 1, 2, 3, 4]);
    let pick = |rt: &mut Runtime<State>, name: &str, mods: Mods| {
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.click(&tree_button(&rt.state, "open", name));
        rt.physical_input(PhysicalInput::Modifiers(Mods::NONE));
        rt.frame(DT);
    };
    let selected = |s: &State| s.library.selected.iter().copied().collect::<Vec<_>>();
    pick(&mut rt, "01.flac", Mods::NONE);
    pick(&mut rt, "03.m4a", Mods::SHIFT);
    assert_eq!(selected(&rt.state), [0, 1, 2]);
    assert_eq!(rt.state.library.order, order);
    pick(&mut rt, "02.flac", Mods::CMD);
    assert_eq!(selected(&rt.state), [0, 2]);
    rt.state.search = TextEdit::new("flac");
    rt.frame(DT);
    pick(&mut rt, "01.flac", Mods::NONE);
    pick(&mut rt, "05.flac", Mods::SHIFT);
    assert_eq!(selected(&rt.state), [0, 1, 4]);
    assert_eq!(rt.state.library.query, "flac");
    assert_eq!(rt.state.library.chosen().len(), 3);
}

#[test]
fn parent_listing_and_folder_filter_keep_the_album_in_view() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    for n in 1..=140 {
        std::fs::create_dir(root.join(format!("Album {n}")))?;
    }
    let folder = root.join("Album 120");
    std::fs::write(folder.join("Part 1.wav"), silent_wav())?;
    let mut rt = app().headless_runtime((970., 660.), Env::new(true, 1.));
    rt.frame(DT);
    rt.drop_files(vec![folder.clone()], Some((490., 260.)));
    let ready = |s: &State| !s.browser.busy() && s.library.scan.is_none();
    wait(&mut rt, ready);
    let visible = |rt: &Runtime<State>, name: &str| {
        let [_, top, _, h] = rt.presented("file-tree").unwrap().0;
        let key = tree_button(&rt.state, "open", name);
        let [_, y, _, row] = rt
            .presented(&key)
            .unwrap_or_else(|| panic!("{name} outside virtual list"))
            .0;
        assert!(
            y >= top - 0.1 && y + row <= top + h + 0.1,
            "{name}: {y} vs {top}..{}",
            top + h
        );
    };
    rt.click("parent-folder");
    wait(&mut rt, ready);
    assert_eq!(rt.state.browser.rows.len(), 142);
    visible(&rt, "Album 120");
    visible(&rt, "Part 1.wav");
    rt.click("folders-only");
    rt.frame(DT);
    visible(&rt, "Album 120");
    rt.click("folders-only");
    rt.frame(DT);
    visible(&rt, "Part 1.wav");
    assert_eq!(rt.state.library.roots, [folder]);
    Ok(())
}

#[test]
fn tree_keeps_room_for_files_in_a_compact_window() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.library.demo = false;
    rt.state.set_field("ALBUM", vec!["Draft".into()]);
    for n in 0..8 {
        rt.state
            .prefs
            .favorites
            .push(format!("Recordings {n}").into());
        rt.state.prefs.recent.push(format!("Listening {n}").into());
    }
    for large in [true, false] {
        rt.state.prefs.large_cover = large;
        for _ in 0..8 {
            rt.frame(DT);
        }
        let [_, _, _, h] = rt.presented("file-tree").unwrap().0;
        assert!(h >= 77., "tree has {h} points, large cover {large}");
        let [_, y, _, height] = rt.presented("history").unwrap().0;
        assert!(y + height < rt.presented("player").unwrap().0[1]);
    }
}

#[test]
fn field_picker_accepts_clicks_keyboard_and_unlisted_names() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("raw");
    rt.frame(DT);
    rt.click("field-list");
    rt.frame(DT);
    assert!(rt.find("field-options").is_some());
    rt.click("suggest-ALBUMARTIST");
    rt.frame(DT);
    assert_eq!(rt.state.editor.custom_key.text, "ALBUMARTIST");
    assert!(rt.find("field-options").is_none());
    rt.key(KeyEvent::from(Key::Text("Collection credit".into())));
    rt.frame(DT);
    rt.click("extra-add");
    rt.frame(DT);
    assert_eq!(
        rt.state.library.track().unwrap().get("ALBUMARTIST"),
        "Collection credit"
    );
    rt.click("raw");
    rt.frame(DT);
    rt.click("extra-name");
    rt.key(KeyEvent::from(Key::Text("orig".into())));
    rt.frame(DT);
    assert!(rt.find("suggest-ORIGINALDATE").is_some());
    rt.key(KeyEvent::from(Key::Down));
    rt.frame(DT);
    assert_eq!(rt.state.editor.picker.cursor, Some(0));
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert_eq!(rt.state.editor.custom_key.text, "ORIGINALDATE");
    rt.key(KeyEvent::from(Key::Text("2026-02-29".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().get("ORIGINALDATE"), "");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("2024-02-29".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert_eq!(
        rt.state.library.track().unwrap().get("ORIGINALDATE"),
        "2024-02-29"
    );
    rt.click("raw");
    rt.frame(DT);
    rt.click("extra-name");
    rt.key(KeyEvent::from(Key::Text("shelf number".into())));
    rt.frame(DT);
    assert!(rt.find("field-options").is_none());
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Text("B-12".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert_eq!(
        rt.state.library.track().unwrap().get("SHELF NUMBER"),
        "B-12"
    );
    rt.key(KeyEvent::from(Key::Command('z')));
    rt.frame(DT);
    assert_eq!(rt.state.library.track().unwrap().get("SHELF NUMBER"), "");
    assert_eq!(
        rt.state.library.track().unwrap().get("ORIGINALDATE"),
        "2024-02-29"
    );
}

#[test]
fn long_values_stay_inside_their_fields() {
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    let long = "Experimental; Hip Hop; Rock; Experimental Hip Hop; Industrial";
    rt.state
        .set_field("GENRE", long.split("; ").map(Into::into).collect());
    rt.state.set_field("DATE", vec!["2011-01-01 ".repeat(8)]);
    rt.state.set_field("TITLE", vec!["Tide ".repeat(40)]);
    rt.frame(DT);
    rt.frame(DT);
    for key in ["tag-GENRE", "tag-DATE", "tag-TITLE"] {
        assert_eq!(rt.presented(key).unwrap().0[3], 31., "{key}");
        assert!(
            rt.text_line(key, 0).unwrap().next.is_none(),
            "{key} wrapped"
        );
    }
    rt.click("tag-GENRE");
    rt.key(KeyEvent::from(Key::End));
    rt.key(KeyEvent::from(Key::Text("!".into())));
    rt.frame(DT);
    assert_eq!(
        rt.state.library.track().unwrap().tags["GENRE"].join("; "),
        format!("{long}!")
    );

    // Comments keep their line breaks, so the field grows around them.
    let comment = "First side\nSecond side\nRunout";
    rt.state.set_field("COMMENT", vec![comment.into()]);
    rt.frame(DT);
    rt.frame(DT);
    let ([_, y, _, h], _) = rt.presented("tag-COMMENT").unwrap();
    let last = rt.text_line("tag-COMMENT", comment.len()).unwrap();
    assert!(last.rect[1] + last.rect[3] <= y + h, "{last:?} {y} {h}");
    assert_eq!(rt.state.library.track().unwrap().get("COMMENT"), comment);

    // Pasted tables keep their rows and scroll inside a box of limited height.
    rt.click("batch");
    rt.frame(DT);
    rt.click("tsv");
    rt.frame(DT);
    assert_eq!(rt.presented("paste-rows").unwrap().0[3], 58.);
    let rows = vec!["01\tTide\tNorth Pier"; 40].join("\n");
    rt.click("batch-input");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text(rows.clone())));
    rt.frame(DT);
    rt.frame(DT);
    assert_eq!(rt.state.batch.input.text, rows);
    let ([_, top, _, height], _) = rt.presented("paste-rows").unwrap();
    assert_eq!(height, 120.);
    let caret = rt.text_line("batch-input", rows.len()).unwrap().rect;
    assert!(caret[1] >= top && caret[1] + caret[3] <= top + height);
}

#[test]
fn field_rules_follow_the_strictest_selected_writer() {
    let mut rt = app().headless_runtime_with_on_ready((1150., 780.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.state.set_field("BPM", vec!["128.5".into()]);
    assert_eq!(rt.state.library.track().unwrap().get("BPM"), "128.5");
    rt.state.library.rows[3].track.as_mut().unwrap().tag_types = vec!["ID3v2.3".into()];
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    let r = rt.state.editor.rules;
    assert!(r.check("BPM", &["128.5".into()]).is_err());
    assert!(r.check("DATE", &["2026-12".into()]).is_err());
    assert!(r.check("DATE", &["2026".into()]).is_ok());
    assert!(r.check("ARTIST", &["A".into(), "B".into()]).is_err());
    assert!(
        r.check("WAVEFORMATEXTENSIBLE_CHANNEL_MASK", &["1".into()])
            .is_err()
    );
    let drafts = rt.state.editor.history.pending().clone();
    rt.state.set_field("BPM", vec!["92.75".into()]);
    assert_eq!(rt.state.editor.history.pending(), &drafts);
    rt.click("tag-DATE");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Text("2026".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Text("-12".into())));
    rt.frame(DT);
    assert!(
        rt.state
            .editor
            .fields
            .iter()
            .any(|f| f.key == "DATE" && f.error.is_some())
    );
    assert_eq!(rt.state.editor.history.pending(), &drafts);
}

#[test]
fn id3_checks_pairs_in_the_inspector_and_accepts_a_number_with_its_total() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("track-3");
    loaded(&mut rt);
    assert_eq!(rt.state.library.track().unwrap().codec, "MP3");
    rt.click("clear-TRACKNUMBER");
    rt.frame(DT);
    rt.click("tag-TRACKTOTAL");
    rt.key(KeyEvent::from(Key::Text("12".into())));
    rt.frame(DT);
    let issue = |s: &State, k: &str| s.editor.fields[s.editor.field(k).unwrap()].error.clone();
    assert!(issue(&rt.state, "TRACKTOTAL").unwrap().contains("MP3"));
    assert!(
        rt.state
            .library
            .track()
            .unwrap()
            .get("TRACKTOTAL")
            .is_empty()
    );
    rt.click("tag-TRACKNUMBER");
    rt.key(KeyEvent::from(Key::Text("3".into())));
    rt.frame(DT);
    assert!(issue(&rt.state, "TRACKTOTAL").is_none());
    assert_eq!(rt.state.library.track().unwrap().get("TRACKTOTAL"), "12");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Backspace));
    rt.frame(DT);
    assert!(issue(&rt.state, "TRACKNUMBER").is_some());
    let shown = rt.state.library.track().unwrap();
    assert!(!shown.get("TRACKNUMBER").is_empty() && shown.get("TRACKTOTAL") == "12");
    rt.click("tag-TRACKTOTAL");
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.key(KeyEvent::from(Key::Backspace));
    rt.frame(DT);
    assert!(issue(&rt.state, "TRACKNUMBER").is_none());
    let shown = rt.state.library.track().unwrap();
    assert!(shown.get("TRACKNUMBER").is_empty() && shown.get("TRACKTOTAL").is_empty());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    rt.update(|s, _| {
        s.library.select(0, false, true);
        s.refresh();
    });
    let before = rt.state.editor.history.pending().clone();
    rt.state.set_field("TRACKTOTAL", vec!["10".into()]);
    assert_eq!(rt.state.editor.history.pending(), &before);
    assert!(rt.state.status.contains("MP3"));
    rt.state
        .apply_group(&[0, 3], |_, t, p| {
            p.put(&t.tags, "TRACKTOTAL", vec!["10".into()])?;
            p.put(&t.tags, "TRACKNUMBER", vec!["4".into()])
        })
        .unwrap();
    for i in [0, 3] {
        let t = rt.state.library.rows[i].shown().unwrap();
        assert_eq!((t.get("TRACKNUMBER"), t.get("TRACKTOTAL")), ("4", "10"));
    }
}

#[test]
fn guided_presets_keep_destination_pattern_and_deliberate_tag_policy() -> anyhow::Result<()> {
    use dubplate_engine::convert::{Format, Metadata};
    let temp = tempfile::tempdir()?;
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.state.prefs.encoding.metadata = Metadata::AudioOnly;
    rt.click("convert-button");
    rt.frame(DT);
    rt.click("album-tree");
    rt.frame(DT);
    rt.click("destination");
    rt.resolve_file_dialog(Some(temp.path().to_owned()))
        .unwrap();
    let mut first = 0;
    for (name, fmt, quality) in [
        ("everyday", Format::Aac, 256),
        ("efficient", Format::Opus, 160),
        ("compatible", Format::Mp3, 0),
        ("studio", Format::Wav, 0),
        ("archive", Format::Flac, 0),
    ] {
        rt.click(&format!("preset-{name}"));
        wait(&mut rt, |s| !s.queue.busy());
        let plan = rt.state.queue.plan.as_ref().expect("ready to convert");
        assert_eq!(
            (plan.settings.format, plan.settings.quality),
            (fmt, quality)
        );
        assert_eq!(plan.settings.metadata, Metadata::AudioOnly);
        assert!(plan.settings.template.contains("{albumartist}"));
        assert!(plan.tasks[0].target.starts_with(&plan.root));
        let bytes = rt.state.queue.estimate.audio_bytes;
        match name {
            "everyday" => first = bytes.unwrap(),
            "efficient" => assert!(bytes.unwrap().abs_diff(first * 5 / 8) < 2),
            "compatible" => assert_eq!(bytes, None),
            _ => assert!(bytes.is_some()),
        }
    }
    assert_eq!(std::fs::read_dir(temp.path())?.count(), 0);
    Ok(())
}

#[test]
fn preset_sizes_follow_selection_and_survive_naming_errors() {
    use dubplate_engine::convert::Format;
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.click("convert-button");
    wait(&mut rt, |s| s.queue.sizes.is_some() && !s.queue.busy());
    let first = rt.state.queue.sizes.clone().unwrap();
    rt.click("folder");
    wait(&mut rt, |s| s.queue.tasks().len() == 5);
    let all = rt.state.queue.sizes.clone().unwrap();
    assert!(all[0].as_ref().unwrap() > first[0].as_ref().unwrap());
    assert_eq!(all[0], Ok(rt.state.queue.estimate.audio_bytes));
    rt.state.queue.pattern = TextEdit::new("{album}");
    wait(&mut rt, |s| s.queue.error.is_some() && !s.queue.busy());
    assert_eq!(rt.state.queue.sizes.as_ref(), Some(&all));
    rt.click("original");
    rt.click("preset-efficient");
    rt.click("quality");
    rt.resolve_popup(Some("96")).unwrap();
    wait(&mut rt, |s| s.queue.tasks().len() == 5 && !s.queue.busy());
    let restored: Settings =
        serde_json::from_slice(&serde_json::to_vec(&rt.state.prefs).unwrap()).unwrap();
    assert_eq!(restored.encoding.format, Format::Opus);
    assert_eq!(restored.encoding.quality, 96);
    assert_eq!(restored.encoding.rate, 48000);
    assert_eq!(rt.state.queue.sizes.unwrap(), all);
}

#[test]
fn my_presets_recall_settings_and_default_without_a_destination() {
    use dubplate_engine::convert::{Format, Metadata};
    fn menu(rt: &mut Runtime<State>, pick: &str) {
        rt.click("my-presets");
        rt.resolve_popup(Some(pick)).unwrap();
        rt.frame(DT);
    }
    let dir = tempfile::tempdir().unwrap();
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(false, 1.));
    open_demo(&mut rt);
    rt.click("convert-button");
    rt.click("destination");
    rt.resolve_file_dialog(Some(dir.path().to_owned())).unwrap();
    rt.frame(DT);
    rt.click("preset-efficient");
    rt.click("album-tree");
    rt.click("quality");
    rt.resolve_popup(Some("96")).unwrap();
    rt.click("policy");
    rt.resolve_popup(Some("Audio only")).unwrap();
    wait(&mut rt, |s| s.queue.plan.is_some());
    let saved = rt.state.conversion_settings();
    assert_eq!(saved.format, Format::Opus);
    assert_eq!(saved.quality, 96);
    assert_eq!(saved.metadata, Metadata::AudioOnly);
    menu(&mut rt, "save");
    rt.key(KeyEvent::from(Key::Text("Travel".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert!(rt.state.queue.preset_edit.is_none());
    assert_eq!(rt.state.prefs.presets["Travel"], saved);
    menu(&mut rt, "pin");
    rt.click("preset-everyday");
    rt.click("original");
    assert_eq!(rt.state.prefs.encoding.format, Format::Aac);
    menu(&mut rt, "save");
    rt.key(KeyEvent::from(Key::Text("travel".into())));
    rt.frame(DT);
    rt.key(KeyEvent::from(Key::Enter));
    rt.frame(DT);
    assert!(rt.state.queue.preset_edit.is_some());
    rt.key(KeyEvent::from(Key::Escape));
    rt.frame(DT);
    assert!(rt.state.queue.preset_edit.is_none());
    assert_eq!(rt.state.prefs.presets.len(), 1);
    let json = serde_json::to_string(&rt.state.prefs).unwrap();
    assert!(!json.contains(&dir.path().to_string_lossy().to_string()));
    let mut rt = app().headless_runtime_with_on_ready((970., 660.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.state.prefs = serde_json::from_str(&json).unwrap();
    rt.click("convert-button");
    wait(&mut rt, |s| !s.queue.busy());
    assert_eq!(rt.state.conversion_settings(), saved);
    assert!(rt.state.queue.folder.is_none());
    rt.click("preset-everyday");
    menu(&mut rt, "use-0");
    assert_eq!(rt.state.conversion_settings(), saved);
    menu(&mut rt, "remember");
    assert!(rt.state.prefs.conversion_default.is_none());
    menu(&mut rt, "remove");
    rt.click("cancel-preset");
    assert_eq!(rt.state.prefs.presets.len(), 1);
    menu(&mut rt, "remove");
    rt.click("confirm-preset");
    assert!(rt.state.prefs.presets.is_empty());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

fn tagged_workspace() -> Runtime<State> {
    let mut rt = app()
        .with_state(State::default())
        .headless_runtime_with_on_ready((1280., 820.), Env::new(true, 1.));
    open_demo(&mut rt);
    let lib = &mut rt.state.library;
    let source = lib.track().unwrap().clone();
    for i in lib.rows.len()..10_000 {
        let mut t = source.clone();
        let title = format!("Test recording {:05}", (i * 7919) % 10_000);
        t.path.set_file_name(format!("{title}.flac"));
        t.tags.insert("TITLE".into(), vec![title]);
        lib.push(t.path.clone());
        lib.loaded(i, Ok((t, None)));
    }
    rt.frame(DT);
    rt
}

#[test]
#[ignore = "opt-in release measurement with 1,000 in-memory drafts"]
fn measure_editing() {
    let mut rt = tagged_workspace();
    rt.state.library.sort(library::Column::Title);
    let mut measurements = vec![];
    for query in [
        "a nonexistent recording",
        "north pier",
        "recording 02",
        "test recording",
        "recording 02",
    ] {
        rt.state.library.query = query.to_owned();
        let start = Instant::now();
        rt.state.library.rebuild();
        measurements.push(start.elapsed().as_secs_f64() * 1000.);
    }
    measurements.sort_by(f64::total_cmp);
    rt.state.search = TextEdit::new("recording 02");
    rt.state.library.select_all();
    rt.state.refresh();
    assert!(rt.state.ephemeral);
    assert_eq!(rt.state.library.selected.len(), 1000);
    rt.frame(DT);
    rt.click("tag-ALBUM");
    rt.key(KeyEvent::from(Key::Command('a')));
    let mut edit_times = vec![];
    for letter in ["N", "o", "r", "t", "h"] {
        let start = Instant::now();
        rt.key(KeyEvent::from(Key::Text(letter.into())));
        rt.frame(DT);
        edit_times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    assert_eq!(rt.state.editor.history.pending().len(), 1000);
    assert_eq!(rt.state.library.track().unwrap().get("ALBUM"), "North");
    let start = Instant::now();
    rt.click("undo");
    rt.frame(DT);
    let undo = start.elapsed().as_secs_f64() * 1000.;
    assert!(rt.state.editor.history.pending().is_empty());

    // The same edits as in the app, where each one also schedules an autosave.
    let drafts = tempfile::tempdir().unwrap();
    rt.state.editor = editor::Editor::open_drafts(drafts.path());
    rt.state.ephemeral = false;
    rt.state.refresh();
    rt.frame(DT);
    rt.click("tag-ALBUM");
    rt.key(KeyEvent::from(Key::Command('a')));
    let mut saved_times = vec![];
    for letter in "Northern Harbor".chars() {
        let start = Instant::now();
        rt.key(KeyEvent::from(Key::Text(letter.to_string())));
        rt.frame(DT);
        saved_times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    assert_eq!(rt.state.editor.history.pending().len(), 1000);
    assert!(rt.state.editor.saving());
    saved_times.sort_by(f64::total_cmp);

    // One track, while a whole library of drafts waits to be saved.
    rt.state.search = TextEdit::new("");
    rt.frame(DT);
    rt.state.library.select_all();
    rt.state.set_field("GENRE", vec!["Dub".into()]);
    assert_eq!(rt.state.editor.history.pending().len(), 10_000);
    rt.state.library.select(0, false, false);
    rt.state.refresh();
    rt.frame(DT);
    rt.click("tag-ALBUM");
    let mut single_times = vec![];
    for letter in "Northern Harbor".chars() {
        let start = Instant::now();
        rt.key(KeyEvent::from(Key::Text(letter.to_string())));
        rt.frame(DT);
        single_times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    single_times.sort_by(f64::total_cmp);
    edit_times.sort_by(f64::total_cmp);
    println!(
        "10,000 rows · filter & sort median {:.2} ms · 1,000 drafts · keystroke median {:.2} ms · with autosave {:.2} ms · undo {:.2} ms · one track with 10,000 drafts {:.2} ms",
        measurements[2], edit_times[2], saved_times[7], undo, single_times[7]
    );
}

/// Keep every track selected while the viewport changes. The rows have
/// realistic tags but never trigger file access outside the demo album.
#[test]
#[ignore = "opt-in release measurement with 10,000 selected tracks"]
fn measure_workspace() {
    let mut rt = tagged_workspace();
    let start = Instant::now();
    rt.key(KeyEvent::from(Key::Command('a')));
    rt.frame(DT);
    let select = start.elapsed().as_secs_f64() * 1000.;
    assert_eq!(rt.state.library.selected.len(), 10_000);
    let start = Instant::now();
    rt.click("sort-Title");
    rt.frame(DT);
    let sort = start.elapsed().as_secs_f64() * 1000.;
    let [x, y, w, h] = rt.presented("viewport").unwrap().0;
    let mut times = Vec::new();
    for _ in 0..240 {
        let start = Instant::now();
        rt.wheel(x + w / 2., y + h / 2., -32.);
        rt.frame(DT);
        times.push(start.elapsed().as_secs_f64() * 1000.);
    }
    assert!(rt.scroll_offset_f64("viewport").unwrap().1 > 5000.);
    assert_eq!(rt.state.library.selected.len(), 10_000);
    times.sort_by(f64::total_cmp);
    println!(
        "10,000 tagged rows · select all {select:.2} ms · sort title {sort:.2} ms · selected scroll p50 {:.3} p95 {:.3} ms",
        times[120], times[228]
    );
}

#[test]
fn appearance_changes_keep_the_active_edit_and_analysis() {
    use crate::prefs::Theme;
    let mut rt = app().headless_runtime_with_on_ready((1390., 875.), Env::new(false, 2.));
    open_demo(&mut rt);
    rt.state.set_field("TITLE", vec!["Harbour lights".into()]);
    rt.frame(DT);
    let draft = rt.state.editor.history.pending().clone();
    assert_eq!(draft.len(), 1);
    let original = rt.state.inspect.plot.as_ref().unwrap().spectrum.clone();
    let controls = ["logo", "wordmark", "tag-TITLE", "waveform", "graph"];
    let positions = controls.map(|k| rt.presented(k).unwrap().0);
    for (choice, theme) in [
        ("dark", Theme::Dark),
        ("light", Theme::Light),
        ("system", Theme::System),
    ] {
        rt.click("settings");
        rt.resolve_popup(Some(choice)).unwrap();
        rt.frame(DT);
        rt.frame(DT);
        assert_eq!(rt.state.prefs.theme, theme);
        assert_eq!(rt.state.editor.history.pending(), &draft);
        assert_eq!(rt.state.library.track().unwrap().title(), "Harbour lights");
        assert_eq!(positions, controls.map(|k| rt.presented(k).unwrap().0));
        assert!(!rt.state.inspect.busy());
        assert!(std::sync::Arc::ptr_eq(
            &original,
            &rt.state.inspect.plot.as_ref().unwrap().spectrum
        ));
    }
}

#[test]
fn palette_switch_reuses_both_analyses_and_keeps_db_scale() {
    use dubplate_engine::raster::{ColorMap, Scale};
    use std::sync::Arc;
    let old: Scale =
        serde_json::from_str(r#"{"logarithmic":true,"floor":-80,"ceiling":8000}"#).unwrap();
    assert_eq!(old.palette, ColorMap::Breakwater);
    let mut rt = app().headless_runtime_with_on_ready((1190., 755.), Env::new(true, 1.));
    open_demo(&mut rt);
    rt.click("compare");
    let ready = |s: &State| !s.inspect.busy() && !s.scope.busy();
    wait(&mut rt, ready);
    let source = |s: &State| {
        s.scope
            .reference
            .as_ref()
            .unwrap()
            .view
            .plot
            .as_ref()
            .unwrap()
            .spectrum
            .clone()
    };
    let b = rt.state.inspect.plot.as_ref().unwrap().spectrum.clone();
    let a = source(&rt.state);
    let scale = rt.state.prefs.scale;
    for (name, palette) in [
        ("classic", ColorMap::Classic),
        ("breakwater", ColorMap::Breakwater),
    ] {
        rt.click("scale");
        rt.resolve_popup(Some(name)).unwrap();
        wait(&mut rt, ready);
        let expected = Scale { palette, ..scale };
        assert_eq!(rt.state.prefs.scale, expected);
        assert!(Arc::ptr_eq(&a, &source(&rt.state)));
        assert!(Arc::ptr_eq(
            &b,
            &rt.state.inspect.plot.as_ref().unwrap().spectrum
        ));
        for pane in [
            &rt.state.inspect,
            &rt.state.scope.reference.as_ref().unwrap().view,
        ] {
            assert_eq!(pane.plot.as_ref().unwrap().axis.scale, expected);
        }
    }
}

#[test]
fn a_new_spectrum_is_uncovered_and_then_rests() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    rt.frame(DT);
    rt.click("demo");
    wait(&mut rt, |s| s.inspect.plot.is_some());
    let full = rt.presented("graph").unwrap().0[2];
    for key in ["graph-image", "waveform-image"] {
        assert!(rt.presented(key).is_none_or(|r| r.0[2] < full * 0.5));
    }
    let mut last = 0.;
    let mut steps = 0;
    for _ in 0..600 {
        rt.frame(DT);
        if !rt.state.inspect.reveal.moving() {
            break;
        }
        let width = rt.presented("graph-image").map_or(0., |r| r.0[2]);
        assert!(width >= last - 0.5, "moved back from {last} to {width}");
        steps += usize::from(width > last + 0.5);
        last = width;
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(steps > 5, "{steps} steps");
    assert!(last >= full, "{last} of {full}");
    // Afterwards nothing keeps the window drawing, and the images fill their areas.
    assert!(!rt.state.inspect.reveal.moving());
    rt.frame(DT);
    assert_eq!(rt.presented("graph-image").unwrap().0[2], full);
    // A zoom leaves the complete waveform alone. Going back to the overview,
    // which is still in memory, shows it at once.
    rt.state.focus_range(5., 3.);
    wait(&mut rt, |s| s.inspect.plot.is_some());
    assert!(rt.state.inspect.wave_reveal().is_none());
    wait(&mut rt, |s| !s.inspect.reveal.moving());
    rt.state.reset_scope();
    rt.frame(DT);
    assert!(rt.state.inspect.plot.is_some() && !rt.state.inspect.reveal.moving());
    assert_eq!(rt.presented("graph-image").unwrap().0[2], full);
    // Another track sweeps.
    rt.click("track-1");
    wait(&mut rt, |s| s.inspect.plot.is_some());
    assert!(rt.state.inspect.reveal.moving());
}

#[test]
fn reduced_motion_shows_the_spectrum_without_a_sweep() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    rt.set_system_reduced_motion(true);
    rt.frame(DT);
    rt.click("demo");
    let mut widths = Vec::new();
    wait(&mut rt, |s| s.inspect.plot.is_some());
    while rt.state.inspect.reveal.moving() {
        rt.frame(DT);
        widths.extend(rt.presented("graph-image").map(|r| r.0[2].round() as i32));
        std::thread::sleep(Duration::from_millis(2));
    }
    widths.dedup();
    // One step per progress report at most, with nothing in between.
    assert!(widths.len() <= 4, "{widths:?}");
}
