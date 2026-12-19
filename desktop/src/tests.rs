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
fn browse_and_drop() {
    let mut rt = app().headless_runtime_with_on_ready((1280., 820.), Env::new(false, 1.));
    loaded(&mut rt);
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
    assert!(rt.state.chart_only);
    rt.key(KeyEvent::from(Key::Command('3')));
    rt.frame(DT);
    assert!(rt.state.table_only);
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
