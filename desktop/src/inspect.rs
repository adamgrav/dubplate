//! Selection-scoped analysis and rendering. The presentation thread only
//! exchanges shared results, even at the largest FFT size.
use crate::jobs::{Job, Lane};
use dubplate_engine::{
    analysis::{self, COLUMNS, Channel, ROWS, Request, Spectrum},
    art::{self, Picture, Thumbnail},
    media::{Stamp, Track},
    raster::{self, Axis, WAVE_H, WAVE_W},
};
use rune::{Live, Pixels, Waker};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

#[derive(Clone)]
pub struct Cover {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub count: usize,
}
enum Update {
    Art(Option<Cover>, Vec<Picture>),
    Data(Arc<Spectrum>),
    Failed(String),
}
pub struct Plot {
    pub spectrum: Arc<Spectrum>,
    pub image: Pixels,
    pub wave: Pixels,
    pub axis: Axis,
}
/// Uncovers a fresh measurement from left to right. The edge glides between
/// progress reports on the GPU, without rebuilding the view or its images.
pub struct Reveal {
    /// Uncovered share of the plot and waveform, up to `Reveal::WHOLE`.
    pub plot: Live<f32>,
    pub wave: Live<f32>,
    pub opacity: Live<f32>,
    phase: Phase,
    sweeps_wave: bool,
}
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    /// Nothing moves, so views draw without a clip.
    Rest,
    /// A measurement has started and has no plot yet.
    Waiting,
    /// The first plot must be drawn covered once before it can move.
    Covered,
    Moving,
    /// The whole plot is available. The motion ends by this time.
    Landing(f64),
}
impl Reveal {
    /// Width of the soft edge as a share of the plot.
    pub const EDGE: f32 = 0.12;
    /// Moves the soft edge out of view.
    const WHOLE: f32 = 1. + Self::EDGE;
    /// By then the spring in `uncover` is within 0.2% of its end.
    const SECONDS: f64 = 0.55;

    pub fn moving(&self) -> bool {
        !matches!(self.phase, Phase::Rest | Phase::Waiting)
    }
    /// Hold the edge still for a picture.
    #[cfg(any(test, feature = "snapshots"))]
    pub fn hold(&mut self, share: f32) {
        self.plot.snap(share);
        self.wave.snap(share);
        self.phase = Phase::Moving;
        self.sweeps_wave = true;
    }
    fn wait(&mut self, sweeps_wave: bool) {
        self.phase = Phase::Waiting;
        self.sweeps_wave = sweeps_wave;
    }
    fn cover(&mut self, s: &Spectrum) {
        // A zoom that is ready at once only fades.
        let fade = s.complete && s.request.length.is_some();
        self.plot.snap(if fade { Self::WHOLE } else { 0. });
        self.wave.snap(0.);
        self.opacity.snap(if fade { 0. } else { 1. });
        self.phase = Phase::Covered;
    }
    fn advance(&mut self, plot: &Plot, now: f64) {
        let s = &plot.spectrum;
        let share = |length: f64| {
            if s.complete {
                Self::WHOLE
            } else {
                (s.measured / length).clamp(0., 1.) as f32
            }
        };
        self.plot.set(share(plot.axis.length));
        self.wave.set(share(s.length));
        self.opacity.set(1.);
        self.phase = if s.complete {
            Phase::Landing(now + Self::SECONDS)
        } else {
            Phase::Moving
        };
    }
}
impl Default for Reveal {
    fn default() -> Self {
        Self {
            plot: Live::new(Self::WHOLE),
            wave: Live::new(Self::WHOLE),
            opacity: Live::new(1.),
            phase: Phase::Rest,
            sweeps_wave: false,
        }
    }
}
impl Plot {
    fn new(s: Arc<Spectrum>, axis: Axis) -> Self {
        Self {
            image: Pixels::from_rgba(COLUMNS as u32, ROWS as u32, raster::render(&s, axis)),
            wave: Pixels::from_rgba(WAVE_W as u32, WAVE_H as u32, raster::waveform(&s)),
            spectrum: s,
            axis,
        }
    }
    fn bytes(&self) -> usize {
        self.spectrum.bins.len() + (self.spectrum.wave.len() + COLUMNS * ROWS + WAVE_W * WAVE_H) * 4
    }
}
impl Cover {
    pub fn decode(t: Thumbnail, count: usize) -> Self {
        Self {
            width: t.width,
            height: t.height,
            pixels: Pixels::from_rgba(t.w, t.h, t.rgba),
            count,
        }
    }
}

// Tracks of an album usually share their cover. Decoding it is most of the
// work of changing tracks, so keep the last few by content. A preview takes up
// to 1 MiB.
const COVERS: usize = 8;
static RECENT: Covers = Covers(Mutex::new(VecDeque::new()));

struct Covers(Mutex<VecDeque<([u8; 32], Cover)>>);
impl Covers {
    fn recent(&self) -> MutexGuard<'_, VecDeque<([u8; 32], Cover)>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn preview(&self, pictures: &[Picture]) -> Option<Cover> {
        let picture = pictures
            .iter()
            .find(|p| p.kind == 3)
            .or_else(|| pictures.first())?;
        let key = picture.digest();
        let known = self
            .recent()
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, cover)| cover.clone());
        // Decode without holding the lock, so other covers don't wait.
        let mut cover = match known {
            Some(cover) => cover,
            None => Cover::decode(picture.thumbnail(520).ok()?, 0),
        };
        let mut recent = self.recent();
        recent.retain(|(k, _)| *k != key);
        recent.push_front((key, cover.clone()));
        recent.truncate(COVERS);
        cover.count = pictures.len();
        Some(cover)
    }
}

// One overview and the current plot stay resident. These are additional
// recently visited zoom ranges, per visible track, keyed by the exact request.
pub(crate) const DETAIL_BUDGET: usize = 24 * 1024 * 1024;

#[derive(Default)]
pub struct Inspect {
    pub path: Option<PathBuf>,
    stamp: Option<Stamp>,
    pub cover: Option<Cover>,
    pub pictures: Vec<Picture>,
    artwork_loaded: bool,
    pub plot: Option<Plot>,
    pub reveal: Reveal,
    overview: Option<Plot>,
    previous: Option<Plot>,
    detail: VecDeque<Arc<Spectrum>>,
    pub error: Option<String>,
    task: Option<Job<Update>>,
    latest: Option<Arc<Spectrum>>,
    rendering: Option<Job<Plot>>,
    target: Option<Axis>,
}
impl Inspect {
    pub fn measured(spectrum: Spectrum) -> Self {
        let mut view = Self {
            latest: Some(Arc::new(spectrum)),
            ..Self::default()
        };
        view.reveal.wait(false);
        view
    }
    pub fn overview(&self) -> Option<&Plot> {
        self.plot
            .as_ref()
            .filter(|p| p.spectrum.complete && p.spectrum.request.length.is_none())
            .or(self.overview.as_ref())
    }
    pub fn wave_plot(&self) -> Option<&Plot> {
        self.overview().or(self.plot.as_ref())
    }
    /// The waveform's motion, unless a complete one is already on display.
    pub fn wave_reveal(&self) -> Option<&Reveal> {
        let overview = self.plot.as_ref()?.spectrum.request.length.is_none();
        (overview && self.reveal.sweeps_wave && self.reveal.moving()).then_some(&self.reveal)
    }
    /// When the reveal next needs a poll, in seconds from now.
    pub fn reveal_wake(&self, now: f64) -> Option<f64> {
        match self.reveal.phase {
            Phase::Covered => Some(0.),
            Phase::Landing(end) => Some((end - now).max(0.)),
            _ => None,
        }
    }
    pub fn busy(&self) -> bool {
        self.task.is_some() || self.rendering.is_some()
    }
    pub(crate) fn detail_bytes(&self) -> usize {
        self.previous.as_ref().map_or(0, Plot::bytes)
            + self
                .detail
                .iter()
                .map(|s| s.bins.len() + std::mem::size_of_val(&*s.wave))
                .sum::<usize>()
    }
    fn remember(&mut self, plot: Plot) {
        if !plot.spectrum.complete {
            return;
        }
        if plot.spectrum.request.length.is_none() {
            self.overview = Some(plot);
        } else if plot.bytes() <= DETAIL_BUDGET {
            // Keep the most recent return instant. Older zooms can be
            // recoloured on the raster worker without decoding the file again.
            if let Some(previous) = self.previous.replace(plot) {
                self.detail.push_front(previous.spectrum);
            }
            while self.detail.len() > 3 || self.detail_bytes() > DETAIL_BUDGET {
                self.detail.pop_back();
            }
        }
    }
    pub fn start(&mut self, t: &Track, mut request: Request, wake: &Waker) {
        if t.channels == 1 && request.channel != Channel::Left {
            request.channel = Channel::Max;
        }
        if self.path.as_ref() != Some(&t.path) || self.stamp != Some(t.stamp) {
            *self = Self {
                path: Some(t.path.clone()),
                stamp: Some(t.stamp),
                ..Self::default()
            };
        }
        self.rendering = None;
        self.target = None;
        self.latest = None;
        self.task = None;
        self.error = None;
        self.reveal.phase = Phase::Rest;
        // Take hits before inserting the current plot so the oldest
        // reusable measurement can't be evicted during a return.
        let mut cached = self
            .overview
            .take_if(|p| p.spectrum.request == request)
            .or_else(|| self.previous.take_if(|p| p.spectrum.request == request));
        let measured = self
            .detail
            .iter()
            .position(|s| s.request == request)
            .and_then(|i| self.detail.remove(i));
        if let Some(plot) = self.plot.take() {
            if plot.spectrum.request == request && plot.spectrum.complete {
                cached = Some(plot);
            } else {
                self.remember(plot);
            }
        }
        if let Some(plot) = cached {
            self.latest = Some(plot.spectrum.clone());
            self.plot = Some(plot);
            return;
        }
        if let Some(spectrum) = measured {
            self.latest = Some(spectrum);
            return;
        }
        self.reveal.wait(self.overview.is_none());
        let artwork = !self.artwork_loaded;
        let track = t.clone();
        self.task = Some(Job::bounded(Lane::Inspect, wake, 2, move |out| {
            if artwork && !out.cancel.cancelled() {
                let pics = art::embedded(&track.path).unwrap_or_default();
                if !out.send(Update::Art(RECENT.preview(&pics), pics)) {
                    return;
                }
            }
            let result = analysis::analyze(&track, request, &out.cancel, |s| {
                // Progress can be superseded, but the final snapshot must arrive.
                out.try_send(Update::Data(Arc::new(s)));
            });
            out.send(match result {
                Ok(s) => Update::Data(Arc::new(s)),
                Err(e) => Update::Failed(format!("{e:#}")),
            });
        }));
    }
    pub fn cancel(&mut self) {
        if self.busy() {
            self.task = None;
            self.rendering = None;
            self.latest = None;
            self.error = Some("Analysis cancelled".into());
        }
    }
    pub fn spectrum(&self) -> Option<&Spectrum> {
        self.latest.as_deref()
    }
    pub fn align(&mut self, axis: Axis, wake: &Waker) {
        let Some(s) = &self.latest else { return };
        if self.error.is_some() || self.rendering.is_some() && self.target == Some(axis) {
            return;
        }
        self.rendering = None;
        if self
            .plot
            .as_ref()
            .is_some_and(|p| Arc::ptr_eq(&p.spectrum, s) && p.axis == axis)
        {
            return;
        }
        self.target = Some(axis);
        let spectrum = s.clone();
        self.rendering = Some(Job::launch(Lane::Raster, wake, move |out| {
            out.send(Plot::new(spectrum, axis));
        }));
    }
    pub fn poll(&mut self, now: f64) -> bool {
        let mut changed = false;
        match (self.reveal.phase, &self.plot) {
            // The view has drawn the covered plot since the last poll.
            (Phase::Covered, Some(plot)) => self.reveal.advance(plot, now),
            (Phase::Landing(end), _) if now >= end => {
                self.reveal.phase = Phase::Rest;
                changed = true;
            }
            _ => {}
        }
        if self.rendering.is_some() {
            if let Some(plot) = Job::drain(&mut self.rendering, 2).pop() {
                match self.reveal.phase {
                    Phase::Waiting => self.reveal.cover(&plot.spectrum),
                    Phase::Moving | Phase::Landing(_) => self.reveal.advance(&plot, now),
                    Phase::Rest | Phase::Covered => {}
                }
                self.plot = Some(plot);
                self.rendering = None;
                changed = true;
            } else if self.rendering.is_none() {
                self.error = Some("Could not draw the spectrum.".into());
                changed = true;
            }
        }
        let decoding = self.task.is_some();
        let updates = Job::drain(&mut self.task, 4);
        changed |= !updates.is_empty() || decoding && self.task.is_none();
        for update in updates {
            match update {
                Update::Art(cover, pics) => {
                    self.cover = cover;
                    self.pictures = pics;
                    self.artwork_loaded = true;
                }
                Update::Data(s) => {
                    self.latest = Some(s);
                    self.target = None;
                }
                Update::Failed(e) => self.error = Some(e),
            }
        }
        if decoding
            && self.task.is_none()
            && self.error.is_none()
            && self.latest.as_ref().is_none_or(|s| !s.complete)
        {
            self.error = Some("The decoder stopped before analysis finished.".into());
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn covers_are_shared_by_content_and_bounded() {
        // Other tests fill the shared one at the same time.
        let covers = Covers(Mutex::default());
        let cover = |pictures: &[Picture]| covers.preview(pictures);
        let source = crate::library::samples().join("cover.jpg");
        let front = Picture::from_file(&source, 3).unwrap();
        let first = cover(std::slice::from_ref(&front)).unwrap();
        // Another file with the same image, and a second picture beside it.
        let back = Picture {
            kind: 4,
            ..front.resized(64).unwrap()
        };
        let again = cover(&[back.clone(), front.clone()]).unwrap();
        assert_eq!((first.width, first.count, again.count), (640, 1, 2));
        let same = |a: &Cover, b: &Cover| Arc::ptr_eq(&a.pixels.source, &b.pixels.source);
        assert!(same(&first, &again), "decoded twice");
        // A different image never shows the earlier one.
        let other = cover(&[back]).unwrap();
        assert_eq!((other.width, other.height), (64, 64));
        assert!(!same(&first, &other));
        for side in 40..40 + COVERS as u32 + 2 {
            cover(&[front.resized(side).unwrap()]).unwrap();
        }
        assert_eq!(covers.recent().len(), COVERS);
        let broken = Picture {
            data: Arc::from(&b"not an image"[..]),
            ..front
        };
        assert!(cover(&[broken]).is_none() && cover(&[]).is_none());
    }
}
