//! Opt-in measurement of a real desktop window. No state persists after this run.
use crate::State;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

fn sample(label: &str) {
    if let Ok(result) = std::process::Command::new("/bin/ps")
        .args([
            "-p",
            &std::process::id().to_string(),
            "-o",
            "time=",
            "-o",
            "rss=",
        ])
        .output()
    {
        println!(
            "{label} · CPU time and RSS (KiB) {}",
            String::from_utf8_lossy(&result.stdout).trim()
        );
    }
}

#[derive(Default)]
struct Measurement {
    draws: usize,
    presentations: Vec<Instant>,
    dispatch: Vec<f64>,
}

impl Measurement {
    fn report(&mut self, label: &str) {
        let Self {
            draws,
            mut presentations,
            mut dispatch,
        } = std::mem::take(self);
        if !dispatch.is_empty() {
            dispatch.sort_by(f64::total_cmp);
            println!(
                "{label} · {} requests received · delivery p95 {:.2} ms · max {:.2} ms",
                dispatch.len(),
                dispatch[dispatch.len() * 95 / 100],
                dispatch.last().unwrap()
            );
        }
        presentations.sort_unstable();
        let mut gaps: Vec<_> = presentations
            .windows(2)
            .map(|w| (w[1] - w[0]).as_secs_f64() * 1000.)
            .collect();
        gaps.sort_by(f64::total_cmp);
        if gaps.is_empty() {
            println!("{label} · {draws} draws · No presentation clock available");
        } else {
            println!(
                "{label} · {draws} draws · {} presentations · interval p50 {:.2} ms p95 {:.2} ms · {} gaps over 25 ms",
                presentations.len(),
                gaps[gaps.len() / 2],
                gaps[gaps.len() * 95 / 100],
                gaps.iter().filter(|v| **v > 25.).count()
            );
        }
    }
}

// Continuous motion and a separately timed stream of input can produce
// different presentation counts even at the same scrolling speed.
pub fn scroll(start: Instant, tx: &mut rune::Tx) {
    let rows = 240. + start.elapsed().as_secs_f32() * 60.;
    tx.scroll_to_instant("viewport", 0., (rows * crate::ui::ROW_HEIGHT).round());
    tx.wake_after(Duration::ZERO);
    tx.instant();
}

pub fn run(start: Instant) {
    let app = crate::app().with_state(State::default());
    let control = app.handle();
    let demo = app.handle();
    let app = app.on_ready(move |_| demo.update(State::demo));
    let mut first = true;
    let mut rows = false;
    let mut loaded = false;
    let mut presented = false;
    let times = Arc::new(Mutex::new(Measurement::default()));
    let rendered = times.clone();
    let output = times.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        sample("Idle begin");
        thread::sleep(Duration::from_secs(4));
        sample("Idle end");
        // Each track is new to the inspector, so every change measures and draws it.
        sample("Before track changes");
        *times.lock().unwrap() = Measurement::default();
        for n in 1..=8 {
            control.update(move |s, tx| {
                s.library.select(n % 5, false, false);
                s.refresh();
                tx.instant();
            });
            thread::sleep(Duration::from_millis(1000));
        }
        times.lock().unwrap().report("Track changes 8 s");
        sample("After track changes");
        control.update(|s, tx| {
            let Some(template) = s.library.track().cloned() else {
                return;
            };
            s.layout = crate::Layout::Table;
            for i in s.library.rows.len()..10_000 {
                let mut t = template.clone();
                let title = format!("Test recording {i:05}");
                t.path.set_file_name(format!("{title}.flac"));
                t.tags.insert("TITLE".into(), vec![title]);
                s.library.push(t.path.clone());
                s.library.loaded(i, Ok((t, None)));
            }
            tx.instant();
        });
        thread::sleep(Duration::from_millis(250));
        *times.lock().unwrap() = Measurement::default();
        let scroll = Instant::now();
        for n in 1..=240 {
            let deadline = scroll + Duration::from_secs_f64(n as f64 / 60.);
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
            let events = times.clone();
            control.update(move |_, tx| {
                events
                    .lock()
                    .unwrap()
                    .dispatch
                    .push(deadline.elapsed().as_secs_f64() * 1000.);
                tx.scroll_to_instant("viewport", 0., n as f32 * crate::ui::ROW_HEIGHT);
                tx.instant();
            });
        }
        thread::sleep(Duration::from_millis(250));
        times.lock().unwrap().report("External 60 Hz");
        sample("After input");
        control.update(|s, tx| {
            s.measure_scroll = Some(Instant::now());
            tx.wake_after(Duration::ZERO);
        });
        thread::sleep(Duration::from_millis(250));
        *times.lock().unwrap() = Measurement::default();
        thread::sleep(Duration::from_secs(4));
        times.lock().unwrap().report("Continuous 4 s");
        sample("After scroll");
        control.quit();
    });
    app.on_frame_drawn(move |rt| {
        rendered.lock().unwrap().draws += 1;
        if first {
            println!(
                "First frame drawn {:.1} ms",
                start.elapsed().as_secs_f64() * 1000.
            );
            first = false;
        }
        if !rows && rt.state.library.loaded > 0 {
            println!(
                "First track {:.1} ms",
                start.elapsed().as_secs_f64() * 1000.
            );
            rows = true;
        }
        if !loaded
            && rt
                .state
                .inspect
                .plot
                .as_ref()
                .is_some_and(|p| p.spectrum.complete)
        {
            println!(
                "Spectrum ready {:.1} ms",
                start.elapsed().as_secs_f64() * 1000.
            );
            loaded = true;
        }
    })
    .on_frame_presented(move |p| {
        if let Some(at) = p.presented_at() {
            if !presented {
                println!(
                    "First presentation {:.1} ms",
                    at.saturating_duration_since(start).as_secs_f64() * 1000.
                );
                presented = true;
            }
            output.lock().unwrap().presentations.push(at);
        }
    })
    .run()
}
