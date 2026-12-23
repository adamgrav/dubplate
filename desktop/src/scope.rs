//! Linked spectral view. A remains pinned while the active table row drives B.
use crate::{
    State,
    inspect::Inspect,
    jobs::{Job, Lane},
    prefs::Settings,
};
use dubplate_engine::{
    analysis::Request,
    media::Track,
    png::{self, Panel},
    raster::Axis,
};
use rune::{Drag, FileDialogOptions, Phase, Tx};

pub struct Reference {
    pub track: Track,
    pub view: Inspect,
}

/// A converted file is a temporary second signal, never a library row.
/// Keep the album's analysis and paused transport ready for the return trip.
pub struct Conversion {
    pub output: Track,
    previous: Scope,
    previous_request: Request,
    resume_analysis: bool,
    inspect: Inspect,
    transport: crate::transport::Transport,
    layout: crate::Layout,
    status: String,
}
#[derive(Default)]
pub struct Scope {
    pub reference: Option<Reference>,
    pub conversion: Option<Box<Conversion>>,
    pub difference: Option<Box<crate::difference::Difference>>,
    /// Absolute start and duration (seconds). None requests the entire track.
    pub range: Option<(f64, f64)>,
    pub drag: Option<(f32, f32)>,
    pub pointer: Option<(f32, f32)>,
    pub export: Option<Job<String>>,
}
impl Scope {
    pub fn caption(&self, track: &Track, reference: bool) -> String {
        if self.reference.is_none() {
            return track.title().into();
        }
        let side = if reference { "A" } else { "B" };
        let role = if self.conversion.is_some() {
            if reference {
                "Source · "
            } else {
                "Converted · "
            }
        } else {
            ""
        };
        format!(
            "{side}    {role}{} · {} kHz    {}",
            track.codec,
            f64::from(track.rate) / 1000.,
            track.title()
        )
    }
    pub fn request(&self, p: &Settings) -> Request {
        Request {
            fft: p.fft,
            channel: p.channel,
            start: self.range.map_or(0., |v| v.0),
            length: self.range.map(|v| v.1),
        }
    }
    pub fn busy(&self) -> bool {
        self.export.is_some()
            || self.difference.as_ref().is_some_and(|d| d.busy())
            || self.reference.as_ref().is_some_and(|r| r.view.busy())
    }
    pub fn cancel(&mut self) {
        if let Some(r) = &mut self.reference {
            r.view.cancel();
        }
        if let Some(d) = &mut self.difference {
            d.cancel();
        }
        if let Some(j) = &self.export {
            j.cancel.cancel();
        }
    }
}

impl State {
    pub fn inspected_track(&self) -> Option<&Track> {
        self.scope
            .conversion
            .as_ref()
            .map(|c| &c.output)
            .or_else(|| self.library.track())
    }
    pub fn begin_comparison(&mut self, a: Track, b: Track, tx: &mut Tx) {
        self.end_comparison(tx);
        self.exit_review(tx);
        self.transport.pause();
        // A suspended decoder must never block a worker with a full
        // progress pipe. Completed plots can be reused without re-decoding.
        let resume_analysis = self.inspect.busy()
            || self.scope.difference.as_ref().is_some_and(|d| d.busy())
            || self.scope.reference.as_ref().is_some_and(|r| r.view.busy());
        self.inspect.cancel();
        if let Some(r) = &mut self.scope.reference {
            r.view.cancel();
        }
        if let Some(d) = &mut self.scope.difference {
            d.cancel();
        }
        let album = Box::new(Conversion {
            previous_request: self.scope.request(&self.prefs),
            resume_analysis,
            output: b,
            previous: std::mem::take(&mut self.scope),
            inspect: std::mem::take(&mut self.inspect),
            transport: std::mem::take(&mut self.transport),
            layout: self.layout,
            status: std::mem::take(&mut self.status),
        });
        self.scope.reference = Some(Reference {
            track: a,
            view: Inspect::default(),
        });
        self.scope.conversion = Some(album);
        self.layout = crate::Layout::Spectrum;
        self.analyze();
        tx.instant();
    }
    pub fn end_comparison(&mut self, tx: &mut Tx) {
        let Some(album) = self.scope.conversion.take() else {
            return;
        };
        self.transport = album.transport;
        self.scope = album.previous;
        self.inspect = album.inspect;
        self.layout = album.layout;
        self.status = album.status;
        self.refresh();
        if album.resume_analysis || album.previous_request != self.scope.request(&self.prefs) {
            self.analyze();
        } else {
            self.align();
        }
        self.restore_scroll(tx);
        tx.blur();
        tx.instant();
    }
    pub fn remember_scroll(&mut self, tx: &mut Tx) {
        if self.ops.page != crate::operations::Page::Library || self.scope.conversion.is_some() {
            return;
        }
        tx.read_scroll_offset("file-tree", |s: &mut State, position, _| {
            if let Some(pos) = position {
                s.browser.scroll = pos.offset[1];
            }
        });
        if self.layout == crate::Layout::Spectrum {
            return;
        }
        for (axis, name) in ["column-scroll", "viewport"].into_iter().enumerate() {
            tx.read_scroll_offset(name, move |s: &mut State, position, _| {
                if let Some(pos) = position {
                    s.library.scroll[axis] = pos.offset[axis];
                }
            });
        }
    }
    pub fn restore_scroll(&self, tx: &mut Tx) {
        tx.scroll_to_instant("file-tree", 0., self.browser.scroll);
        let [x, y] = self.library.scroll;
        tx.scroll_to_instant("column-scroll", x, 0.);
        tx.scroll_to_instant("viewport", 0., y);
    }
    fn duration(&self) -> f64 {
        let d = self.inspected_track().map_or(0., |t| t.duration);
        self.scope
            .reference
            .as_ref()
            .map_or(d, |r| r.track.duration.max(d))
    }
    pub fn compare(&mut self, tx: &mut Tx) {
        if self.scope.conversion.is_some() {
            self.end_comparison(tx);
            return;
        }
        self.transport = Default::default();
        self.scope.difference = None;
        if self.scope.reference.take().is_some() {
            self.fit_selection();
            self.align();
            return;
        }
        let Some(active) = self.library.active else {
            return;
        };
        let Some(track) = self.library.track().cloned() else {
            return;
        };
        let other = self
            .library
            .order
            .iter()
            .copied()
            .find(|&i| i != active && self.library.selected.contains(&i));
        if let Some(i) = other
            && let Some(other) = self.library.rows[i].track.clone()
        {
            let mut view = Inspect::default();
            view.start(&other, self.scope.request(&self.prefs), &self.wake);
            self.scope.reference = Some(Reference { track: other, view });
        } else {
            let view = std::mem::take(&mut self.inspect);
            self.scope.reference = Some(Reference { track, view });
            let by = if self.library.order.last() == Some(&active) {
                -1
            } else {
                1
            };
            self.step(by, false, tx);
        }
        if self.layout == crate::Layout::Table || self.batch.active {
            self.switch_layout(crate::Layout::Split, tx);
        }
        self.align();
        tx.instant();
    }
    pub fn align(&mut self) {
        let scale = self.prefs.scale;
        if let Some(d) = &mut self.scope.difference {
            d.align(scale, &self.wake);
        }
        let a = self
            .scope
            .reference
            .as_ref()
            .and_then(|r| r.view.spectrum());
        let b = self.inspect.spectrum();
        let Some(first) = b.or(a) else { return };
        let mut axis = Axis::from_spectra(scale, first, a);
        // Fix axes before either decoder finishes, even for an unmeasured reference.
        if let Some(r) = &self.scope.reference
            && let Some(t) = self.inspected_track()
        {
            axis.length = self.scope.range.map_or_else(|| self.duration(), |v| v.1);
            axis.max_hz = t.rate.max(r.track.rate) as f64 / 2.;
            if scale.ceiling > 0 {
                axis.max_hz = axis.max_hz.min(scale.ceiling as f64);
            }
        }
        self.inspect.align(axis, &self.wake);
        if let Some(r) = &mut self.scope.reference {
            r.view.align(axis, &self.wake);
        }
    }
    pub fn poll_scope(&mut self, now: f64) -> bool {
        let mut changed = self.inspect.poll(now);
        if let Some(d) = &mut self.scope.difference {
            changed |= d.poll(now);
        }
        if let Some(r) = &mut self.scope.reference {
            changed |= r.view.poll(now);
        }
        if changed {
            self.align();
        }
        let busy = self.scope.export.is_some();
        for msg in Job::drain(&mut self.scope.export, 10) {
            self.status = msg;
            changed = true;
        }
        changed || busy && self.scope.export.is_none()
    }
    /// Seconds until a spectrum on display needs the next step of its reveal.
    pub fn reveal_wake(&self, now: f64) -> Option<f64> {
        let scope = &self.scope;
        [
            Some(&self.inspect),
            scope.difference.as_ref().map(|d| &d.view),
            scope.reference.as_ref().map(|r| &r.view),
        ]
        .into_iter()
        .flatten()
        .filter_map(|v| v.reveal_wake(now))
        .reduce(f64::min)
    }
    // The longest visible track can change while comparing or unpinning.
    // Keep the zoom level when it fits, then move the left edge if needed.
    pub fn fit_selection(&mut self) -> bool {
        let before = self.scope.range;
        if let Some((start, len)) = before {
            self.focus_range(start, len);
        }
        self.scope.range != before
    }

    pub fn focus_range(&mut self, start: f64, seconds: f64) {
        let max = self.duration();
        if max <= 0. {
            self.scope.range = None;
            return;
        }
        let length = seconds.clamp(0.1_f64.min(max), max);
        let range = if length >= max - 1e-5 {
            None
        } else {
            Some((start.clamp(0., max - length), length))
        };
        if range != self.scope.range {
            self.scope.range = range;
            self.analyze();
        }
    }
    pub fn pan(&mut self, dir: f64) {
        if let Some((a, len)) = self.scope.range {
            self.focus_range(a + dir * len * 0.75, len)
        }
    }
    pub fn zoom(&mut self, factor: f64) {
        let (a, len) = self.scope.range.unwrap_or((0., self.duration()));
        self.focus_range(a + (1. - factor) * len * 0.5, len * factor);
    }
    pub fn reset_scope(&mut self) {
        self.focus_range(0., self.duration())
    }
    pub fn chart_drag(&mut self, d: &mut Drag, tx: &mut Tx) {
        if d.cancelled || d.escaped {
            self.scope.drag = None;
            return;
        }
        let a = (d.start_x / d.w).clamp(0., 1.);
        let b = (d.x / d.w).clamp(0., 1.);
        let (x, width) = (a.min(b), (a - b).abs());
        if d.phase == Phase::Up {
            self.scope.drag = None;
            let (start, len) = self.scope.range.unwrap_or((0., self.duration()));
            if width * d.w >= 5. {
                self.focus_range(start + len * x as f64, len * width as f64);
            } else if d.clicks >= 2 {
                self.reset_scope()
            } else {
                self.seek(start + len * x as f64 + self.chart_offset());
            }
        } else {
            self.scope.drag = Some((x, width));
        }
        tx.instant();
    }
    pub fn export_plot(&mut self, tx: &mut Tx) {
        if self.scope.export.is_some() {
            return;
        }
        let mut panels = vec![];
        let Some(track) = self.inspected_track() else {
            return;
        };
        let mut add = |title: String, inspect: &Inspect| {
            if let Some(p) = &inspect.plot
                && !inspect.busy()
                && inspect.error.is_none()
                && p.spectrum.complete
            {
                panels.push(Panel {
                    title,
                    data: p.spectrum.clone(),
                    axis: p.axis,
                });
                true
            } else {
                false
            }
        };
        let reference = self.scope.reference.as_ref();
        let difference = self.scope.visible_difference();
        let ready = if let (Some(d), Some(r)) = (difference, reference) {
            add(d.export_title(&r.track, track), &d.view)
        } else if let Some(r) = reference {
            add(self.scope.caption(&r.track, true), &r.view)
                && add(self.scope.caption(track, false), &self.inspect)
        } else {
            add(
                format!("{}   ·   {}", track.title(), track.format()),
                &self.inspect,
            )
        };
        if !ready {
            self.status = "Wait for analysis to finish before exporting".into();
            return;
        }
        let suffix = if difference.is_some() {
            "difference"
        } else {
            "spectrum"
        };
        let stem = track.path.file_stem().unwrap_or_default().to_string_lossy();
        tx.save_file(
            FileDialogOptions {
                title: "Export spectrogram".into(),
                file_name: Some(format!("{stem}-{suffix}.png")),
                filters: vec![("PNG".into(), vec!["png".into()])],
                ..Default::default()
            },
            move |s: &mut State, result, _| match result {
                Ok(Some(path)) => {
                    s.scope.export = Some(Job::launch(Lane::Output, &s.wake, move |out| {
                        let msg = match png::save(&path, &panels, &out.cancel) {
                            Ok(()) => format!("Saved {}", path.display()),
                            Err(e) => format!("{e:#}"),
                        };
                        out.send(msg);
                    }));
                }
                Ok(None) => {}
                Err(e) => s.status = e.to_string(),
            },
        )
    }
}
