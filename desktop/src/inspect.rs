use crate::jobs::Job;
use crate::prefs::Settings;
use dubplate_engine::{
    analysis::{self, COLUMNS, Channel, ROWS, Request, Spectrum},
    art::{self, Thumbnail},
    media::Track,
    raster::{self, Axis, WAVE_H, WAVE_W},
};
use rune::{Pixels, Waker};
use std::path::PathBuf;
use std::sync::Arc;

pub struct Cover {
    pub pixels: Pixels,
    pub width: u32,
    pub height: u32,
    pub count: usize,
}
enum Update {
    Art(Thumbnail, usize),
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
    fn new(s: Arc<Spectrum>, settings: &Settings, other: Option<&Spectrum>) -> Self {
        let axis = Axis::from_spectra(settings.scale, &s, other);
        Self {
            image: Pixels::from_rgba(COLUMNS as u32, ROWS as u32, raster::render(&s, axis)),
            wave: Pixels::from_rgba(WAVE_W as u32, WAVE_H as u32, raster::waveform(&s)),
            spectrum: s,
            axis,
        }
    }
}
impl Cover {
    fn decode(t: Thumbnail, count: usize) -> Self {
        Self {
            width: t.width,
            height: t.height,
            pixels: Pixels::from_rgba(t.w, t.h, t.rgba),
            count,
        }
    }
}
#[derive(Default)]
pub struct Inspect {
    pub path: Option<PathBuf>,
    pub cover: Option<Cover>,
    pub plot: Option<Plot>,
    pub error: Option<String>,
    task: Option<Job<Update>>,
    pub hover: Option<(f32, f32)>,
}
impl Inspect {
    pub fn busy(&self) -> bool {
        self.task.is_some()
    }
    pub fn start(&mut self, t: &Track, request: Request, wake: &Waker) {
        let artwork = self.path.as_ref() != Some(&t.path);
        if artwork {
            self.cover = None
        }
        self.plot = None;
        self.hover = None;
        self.error = None;
        self.path = Some(t.path.clone());
        let track = t.clone();
        let mut request = request;
        if t.channels == 1 && request.channel != Channel::Left {
            request.channel = Channel::Max;
        }
        self.task = Some(Job::launch(crate::jobs::Lane::Inspect, wake, move |out| {
            if artwork
                && !out.cancel.cancelled()
                && let Ok(pics) = art::embedded(&track.path)
                && let Some(pic) = pics.iter().find(|p| p.kind == 3).or_else(|| pics.first())
                && let Ok(thumb) = pic.thumbnail(520)
            {
                out.send(Update::Art(thumb, pics.len()));
            }
            let result = analysis::analyze(&track, request, &out.cancel, |s| {
                out.send(Update::Data(Arc::new(s)));
            });
            out.send(match result {
                Ok(s) => Update::Data(Arc::new(s)),
                Err(e) => Update::Failed(format!("{e:#}")),
            });
        }));
    }
    pub fn cancel(&mut self) {
        if self.task.take().is_some() {
            self.error = Some("Analysis cancelled".into());
        }
    }
    pub fn poll(&mut self, settings: &Settings) -> bool {
        let was_busy = self.busy();
        let updates = Job::drain(&mut self.task, 10);
        let changed = !updates.is_empty() || self.busy() != was_busy;
        let mut latest = None;
        for update in updates {
            match update {
                Update::Art(t, n) => self.cover = Some(Cover::decode(t, n)),
                Update::Data(s) => latest = Some(s),
                Update::Failed(e) => self.error = Some(e),
            }
        }
        if let Some(s) = latest {
            self.plot = Some(Plot::new(s, settings, None));
        }
        if was_busy
            && !self.busy()
            && self.error.is_none()
            && self.plot.as_ref().is_none_or(|p| !p.spectrum.complete)
        {
            self.error = Some("The decoder stopped before analysis finished.".into());
        }
        changed
    }
}
