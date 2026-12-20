use crate::{
    State,
    inspect::Inspect,
    jobs::{Job, Lane},
    output::{self, Event, Request},
};
use dubplate_engine::media::Track;
use rune::{Drag, Phase, Tx};
use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

#[derive(Default)]
pub struct Transport {
    job: Option<Job<Event>>,
    pub position: f64,
    pub repeat: Option<(f64, f64)>,
    pub drag: Option<(f64, f64)>,
    pub reference: bool,
    pub matched: bool,
    gain: Arc<AtomicU32>,
    #[cfg(test)]
    pub disconnected: Arc<std::sync::atomic::AtomicBool>,
}
impl Transport {
    pub fn playing(&self) -> bool {
        self.job.is_some()
    }
    pub fn pause(&mut self) {
        self.job = None;
    }
    pub fn stop(&mut self) {
        self.pause();
        self.position = self.repeat.map_or(0., |r| r.0);
    }
}

impl State {
    pub fn listening(&self) -> Option<(&Track, &Inspect)> {
        if self.transport.reference
            && let Some(r) = &self.scope.reference
        {
            return Some((&r.track, &r.view));
        }
        self.inspected_track().map(|t| (t, &self.inspect))
    }
    pub fn loudness_adjustment(&self) -> Option<(&'static str, f64)> {
        let a = self
            .scope
            .reference
            .as_ref()?
            .view
            .overview()?
            .spectrum
            .lufs?;
        let b = self.inspect.overview()?.spectrum.lufs?;
        if !a.is_finite() || !b.is_finite() {
            return None;
        }
        Some(if a > b { ("A", b - a) } else { ("B", a - b) })
    }
    pub fn match_gain(&self) -> Option<f32> {
        let (side, db) = self.loudness_adjustment()?;
        Some(if self.transport.reference == (side == "A") {
            10f64.powf(db / 20.) as f32
        } else {
            1.
        })
    }
    pub fn adjust_gain(&mut self, volume: f32) {
        self.prefs.volume = volume.clamp(0., 1.);
        let factor = if self.transport.matched {
            self.match_gain().unwrap_or(1.)
        } else {
            1.
        };
        self.transport
            .gain
            .store((self.prefs.volume * factor).to_bits(), Ordering::Release);
    }
    pub fn match_levels(&mut self) {
        if !self.transport.matched && self.match_gain().is_none() {
            self.status = "Measure both complete tracks before matching loudness".into();
            return;
        }
        self.transport.matched = !self.transport.matched;
        self.adjust_gain(self.prefs.volume);
    }
    pub fn play_pause(&mut self, tx: &mut Tx) {
        if self.transport.playing() {
            self.transport.pause();
        } else {
            self.start_audio();
        }
        tx.instant();
    }
    fn start_audio(&mut self) {
        self.transport.pause();
        let Some((track, _)) = self.listening() else {
            return;
        };
        let track = track.clone();
        let t = &mut self.transport;
        let (lo, hi) = t.repeat.unwrap_or((0., track.duration));
        if hi > track.duration + 1e-4 || lo >= track.duration {
            self.status = "The loop exceeds this track’s duration".into();
            return;
        }
        if t.position < lo || t.position >= hi {
            t.position = lo;
        }
        self.adjust_gain(self.prefs.volume);
        let req = Request {
            track,
            start: self.transport.position,
            repeat: self.transport.repeat,
            gain: self.transport.gain.clone(),
            #[cfg(test)]
            disconnected: self.transport.disconnected.clone(),
        };
        self.status.clear();
        self.transport.job = Some(Job::launch(Lane::Playback, &self.wake, move |out| {
            let result = output::play(req, &out);
            out.finish(match result {
                Ok(()) => Event::Ended,
                Err(e) => Event::Failed(format!("{e:#}")),
            });
        }));
    }
    pub fn poll_transport(&mut self) -> bool {
        let playing = self.transport.playing();
        let events = Job::drain(&mut self.transport.job, 16);
        let changed = !events.is_empty();
        for event in events {
            match event {
                Event::Position(at) => self.transport.position = at,
                Event::Ended => self.transport.stop(),
                Event::Failed(msg) => {
                    self.transport.pause();
                    self.status = msg;
                }
            }
        }
        changed || playing != self.transport.playing()
    }
    pub fn switch_source(&mut self) {
        if self.scope.reference.is_none() {
            return;
        }
        let old_offset = self.chart_offset();
        self.transport.reference = !self.transport.reference;
        let delta = self.chart_offset() - old_offset;
        self.transport.position = (self.transport.position + delta).max(0.);
        if let Some((lo, hi)) = self.transport.repeat {
            self.transport.repeat = (hi + delta > 0.).then_some(((lo + delta).max(0.), hi + delta));
        }
        let duration = self.listening().map_or(0., |(t, _)| t.duration);
        if self.transport.position >= duration
            || self.transport.repeat.is_some_and(|(_, hi)| hi > duration)
        {
            self.transport.pause();
            self.transport.repeat = None;
            self.transport.position = self.transport.position.min(duration);
            self.status = "The other track ends earlier. Choose a position to resume.".into();
        }
        if self.transport.playing() {
            self.start_audio();
        }
    }
    pub fn skip_track(&mut self, next: bool, tx: &mut Tx) {
        if self.library.order.is_empty() && self.scope.conversion.is_none() {
            return;
        }
        if !next
            && (self.transport.position >= 3.
                || self.scope.conversion.is_some()
                || self.library.order.first() == self.library.active.as_ref())
        {
            self.transport.repeat = None;
            self.seek(0.);
            tx.instant();
            return;
        }
        if self.scope.conversion.is_some() {
            self.status = "Return to tracks to change songs.".into();
            return;
        }
        if next && self.library.order.last() == self.library.active.as_ref() {
            self.status = "Last track in this view".into();
            return;
        }
        let playing = self.transport.playing();
        self.step(if next { 1 } else { -1 }, false, tx);
        if playing {
            self.start_audio();
        }
        tx.instant();
    }
    pub fn seek(&mut self, at: f64) {
        let max = self.listening().map_or(0., |(t, _)| t.duration);
        let at = at.clamp(0., max);
        if self
            .transport
            .repeat
            .is_some_and(|(lo, hi)| at < lo || at >= hi)
        {
            self.transport.repeat = None;
        }
        self.transport.position = at;
        if self.transport.playing() {
            if at >= max {
                self.transport.pause();
            } else {
                self.start_audio();
            }
        }
    }
    pub fn toggle_loop(&mut self) {
        let Some((track, _)) = self.listening() else {
            return;
        };
        let max = track.duration;
        if self.transport.repeat.is_none() {
            let (start, length) = self.scope.range.unwrap_or((0., max));
            let offset = if self.scope.range.is_some() {
                self.chart_offset()
            } else {
                0.
            };
            let hi = (start + length + offset).min(max);
            let start = (start + offset).max(0.);
            if hi - start < 0.08 {
                return;
            }
            self.transport.repeat = Some((start, hi));
            if self.transport.position < start || self.transport.position >= hi {
                self.transport.position = start;
            }
        } else {
            self.transport.repeat = None;
        }
        if self.transport.playing() {
            self.start_audio();
        }
    }
    pub fn wave_range(&self) -> (f64, f64) {
        let max = self.listening().map_or(0., |(t, _)| t.duration);
        self.listening()
            .and_then(|(_, v)| v.wave_plot())
            .map_or((0., max), |p| (p.spectrum.request.start, p.spectrum.length))
    }
    pub fn wave_drag(&mut self, d: &mut Drag, tx: &mut Tx) {
        if d.cancelled || d.escaped {
            self.transport.drag = None;
            return;
        }
        let (start, span) = self.wave_range();
        let time = |x: f32| start + (x / d.w).clamp(0., 1.) as f64 * span;
        let (a, b) = (time(d.start_x), time(d.x));
        let (lo, hi) = (a.min(b), a.max(b));
        if d.phase == Phase::Up {
            self.transport.drag = None;
            if (d.x - d.start_x).abs() > 4. && hi - lo >= 0.08 {
                self.transport.repeat = Some((lo, hi));
                self.seek(lo);
            } else {
                self.seek(b);
            }
        } else {
            self.transport.drag = Some((lo, hi));
        }
        tx.instant();
    }
}
