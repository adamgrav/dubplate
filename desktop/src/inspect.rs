//! Selection-scoped analysis and rendering. The presentation thread only
//! exchanges shared results, even at the largest FFT size.
use crate::jobs::{Job, Lane};
use dubplate_engine::{
    analysis::{self, COLUMNS, Channel, ROWS, Request, Spectrum},
    art::{self, Picture, Thumbnail},
    media::{Stamp, Track},
    raster::{self, Axis, WAVE_H, WAVE_W},
};
use rune::{Pixels, Waker};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

pub struct Cover {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub count: usize,
}
enum Update {
    Art(Option<Thumbnail>, Vec<Picture>),
    Data(Arc<Spectrum>),
    Failed(String),
}
pub struct Plot {
    pub spectrum: Arc<Spectrum>,
    pub image: Pixels,
    pub wave: Pixels,
    pub axis: Axis,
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
        Self {
            latest: Some(Arc::new(spectrum)),
            ..Self::default()
        }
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
        let artwork = !self.artwork_loaded;
        let track = t.clone();
        self.task = Some(Job::bounded(Lane::Inspect, wake, 2, move |out| {
            if artwork && !out.cancel.cancelled() {
                let pics = art::embedded(&track.path).unwrap_or_default();
                let thumb = pics
                    .iter()
                    .find(|p| p.kind == 3)
                    .or_else(|| pics.first())
                    .and_then(|pic| pic.thumbnail(520).ok());
                if !out.send(Update::Art(thumb, pics)) {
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
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if self.rendering.is_some() {
            if let Some(plot) = Job::drain(&mut self.rendering, 2).pop() {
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
                Update::Art(t, pics) => {
                    self.cover = t.map(|img| Cover::decode(img, pics.len()));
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
