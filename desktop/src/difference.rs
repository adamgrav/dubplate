//! Explicit, cancellable B − A analysis. The native A/B plots and playback
//! retain their own gains, sample rates and file timelines.
use crate::{
    State,
    inspect::Inspect,
    jobs::{Job, Lane},
    scope::Scope,
};
use dubplate_engine::{
    analysis::{
        Channel, Request,
        difference::{self, Alignment, Measures},
    },
    media::Track,
    raster::{Axis, Scale},
};
use rune::{Tx, Waker};

enum Update {
    Progress(f32),
    Complete(Box<difference::Difference>),
    Failed(String),
}

pub struct Difference {
    pub view: Inspect,
    pub measures: Option<Measures>,
    pub progress: f32,
    shown: bool,
    task: Option<Job<Update>>,
}
impl Difference {
    fn start(a: Track, b: Track, mut request: Request, wake: &Waker) -> Self {
        if a.channels == 1 && request.channel != Channel::Left {
            request.channel = Channel::Max;
        }
        let task = Job::bounded(Lane::Difference, wake, 3, move |out| {
            let result = difference::compare(&a, &b, request, &out.cancel, |v| {
                out.try_send(Update::Progress(v))
            });
            out.send(match result {
                Ok(data) => Update::Complete(Box::new(data)),
                Err(e) => Update::Failed(format!("{e:#}")),
            });
        });
        Self {
            task: Some(task),
            shown: true,
            view: Inspect::default(),
            measures: None,
            progress: 0.,
        }
    }
    pub fn busy(&self) -> bool {
        self.task.is_some() || self.view.busy()
    }
    pub fn cancel(&mut self) {
        if self.busy() {
            self.task = None;
            self.view.cancel();
            self.view.error = Some("Comparison cancelled".into());
        }
    }
    pub fn poll(&mut self, now: f64) -> bool {
        let mut changed = self.view.poll(now);
        if self.task.is_none() {
            return changed;
        }
        for msg in Job::drain(&mut self.task, 4) {
            changed = true;
            match msg {
                Update::Progress(f) => self.progress = f,
                Update::Complete(result) => {
                    self.measures = Some(result.measures);
                    self.view = Inspect::measured(result.spectrum);
                    self.task = None;
                }
                Update::Failed(e) => {
                    self.view.error = Some(e);
                    self.task = None;
                }
            }
        }
        if self.task.is_none() && self.measures.is_none() && self.view.error.is_none() {
            self.view.error = Some("Comparison stopped before it finished.".into());
            changed = true;
        }
        changed
    }
    pub fn align(&mut self, scale: Scale, wake: &Waker) {
        if self.shown
            && let Some(s) = self.view.spectrum()
        {
            self.view.align(Axis::from_spectra(scale, s, None), wake);
        }
    }
    pub fn export_title(&self, a: &Track, b: &Track) -> String {
        let timing = match self.measures.map(|m| m.alignment) {
            Some(Alignment::Matched(d)) => format!("B {d:+} samples"),
            _ => "Uncertain delay".to_string(),
        };
        format!(
            "B − A    /    {timing}    /    {} − {}    /    {} − {}",
            b.codec,
            a.codec,
            b.title(),
            a.title()
        )
    }
}

impl Scope {
    pub fn visible_difference(&self) -> Option<&Difference> {
        self.difference.as_deref().filter(|d| d.shown)
    }
}
impl State {
    /// Difference is displayed on A's timeline. Playback positions and
    /// loops always belong to whichever file is actually playing.
    pub fn chart_offset(&self) -> f64 {
        if self.transport.reference {
            return 0.;
        }
        self.scope
            .visible_difference()
            .and_then(|d| d.measures)
            .map_or(0., |m| m.delay_ms() / 1000.)
    }
    pub fn start_difference(&mut self) {
        self.scope.difference = self
            .scope
            .reference
            .as_ref()
            .zip(self.inspected_track())
            .map(|(r, t)| {
                Box::new(Difference::start(
                    r.track.clone(),
                    t.clone(),
                    self.scope.request(&self.prefs),
                    &self.wake,
                ))
            });
    }
    pub fn toggle_difference(&mut self, tx: &mut Tx) {
        self.scope.drag = None;
        self.scope.pointer = None;
        if let Some(d) = &mut self.scope.difference {
            if d.busy() || d.view.error.is_some() {
                self.scope.difference = None;
            } else {
                // Reuse a completed measurement when flipping between
                // the two views of the same files and request.
                d.shown = !d.shown;
                self.align();
            }
        } else {
            self.start_difference();
        }
        tx.instant();
    }
}
