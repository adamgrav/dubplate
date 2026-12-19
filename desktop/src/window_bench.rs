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

pub fn run(start: Instant) {
    let app = crate::app().with_state(State::default());
    let control = app.handle();
    let mut first = true;
    let mut rows = false;
    let mut loaded = false;
    let mut presented = false;
    let times = Arc::new(Mutex::new(Vec::new()));
    let output = times.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(2));
        sample("Idle begin");
        thread::sleep(Duration::from_secs(4));
        sample("Idle end");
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
                s.library.loaded(i, Ok(t));
            }
            tx.instant();
        });
        thread::sleep(Duration::from_millis(250));
        times.lock().unwrap().clear();
        let scroll = Instant::now();
        for n in 1..=240 {
            let deadline = scroll + Duration::from_secs_f64(n as f64 / 60.);
            thread::sleep(deadline.saturating_duration_since(Instant::now()));
            control.update(move |_, tx| {
                tx.scroll_to_instant("viewport", 0., n as f32 * 32.);
                tx.instant();
            });
        }
        thread::sleep(Duration::from_millis(250));
        let stamps = times.lock().unwrap();
        let mut gaps: Vec<f64> = stamps
            .windows(2)
            .map(|w: &[Instant]| w[1].saturating_duration_since(w[0]).as_secs_f64() * 1000.)
            .collect();
        gaps.sort_by(f64::total_cmp);
        if !gaps.is_empty() {
            println!(
                "{} presentations · 240 requests at 60 Hz · interval p50 {:.2} ms p95 {:.2} ms · {} gaps over 25 ms",
                stamps.len(),
                gaps[gaps.len() / 2],
                gaps[gaps.len() * 95 / 100],
                gaps.iter().filter(|v| **v > 25.).count()
            );
        } else {
            println!("No presentation clock available");
        }
        drop(stamps);
        sample("After scroll");
        control.quit();
    });
    app.on_frame_drawn(move |rt| {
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
            output.lock().unwrap().push(at);
        }
    })
    .run()
}
