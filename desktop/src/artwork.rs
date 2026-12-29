use crate::{
    State,
    editor::Tab,
    inspect::Cover,
    jobs::{Job, Lane},
};
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    art::{Format, Picture, Thumbnail, Transform},
    media::Stamp,
};
use rune::{FileDialogOptions, TextEdit, Tx};
use std::path::PathBuf;
use std::sync::Arc;

type Target = Vec<(PathBuf, Stamp)>;

#[derive(Default)]
struct Preview {
    cover: Option<Cover>,
    error: Option<String>,
    wanted: Option<Arc<[u8]>>,
    thumb: Option<Job<Result<Thumbnail>>>,
}

impl Preview {
    fn update(&mut self, picture: Option<&Picture>, wake: &rune::Waker) -> bool {
        let same = match (&self.wanted, picture) {
            (Some(before), Some(p)) => Arc::ptr_eq(before, &p.data),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.cover = None;
            self.error = None;
            self.wanted = picture.map(|p| p.data.clone());
            self.thumb = picture.cloned().map(|p| {
                Job::launch(Lane::Artwork, wake, move |out| {
                    out.send(p.thumbnail(720));
                })
            });
        }
        let mut changed = !same;
        for item in Job::drain(&mut self.thumb, 8) {
            match item {
                Ok(t) => self.cover = Some(Cover::decode(t, 1)),
                Err(e) => self.error = Some(e.to_string()),
            }
            changed = true;
        }
        changed
    }
}

type Import = Job<Result<(Picture, Target)>>;

const DETAIL: u32 = 1600;
const INITIAL_QUALITY: u8 = 84;

#[derive(Clone, Copy, PartialEq)]
pub enum Control {
    Edge,
    Quality,
    Divider,
}

/// A preview never enters history. Each change starts from the same
/// source, and Apply uses the exact encoded bytes shown by this worker.
pub struct Adjustment {
    pub source: Picture,
    pub original: Cover,
    pub format: Format,
    pub convert: bool,
    pub compare: bool,
    pub zoom: bool,
    pub divider: u32,
    pub edge: u32,
    pub quality: u8,
    pub edge_text: TextEdit,
    pub quality_text: TextEdit,
    explicit_quality: bool,
    detail: Option<Job<Result<Thumbnail>>>,
    pub previous: Option<Cover>,
    pub output: Option<(Picture, Cover)>,
    pub error: Option<String>,
    job: Option<Job<Result<(Picture, Thumbnail)>>>,
    targets: Target,
    active: Option<usize>,
    revision: u64,
}

impl Adjustment {
    pub fn longest(&self) -> u32 {
        self.original.width.max(self.original.height)
    }

    pub fn range(&self, control: Control) -> (u32, u32, u32) {
        match control {
            Control::Edge => (
                32.min(self.longest()),
                self.edge.min(4096),
                self.longest().min(4096),
            ),
            Control::Quality => (1, self.quality.into(), 100),
            Control::Divider => (0, self.divider, 100),
        }
    }

    pub fn options(&self) -> Transform {
        // A fitting JPEG stays byte-for-byte intact until the user actually
        // adjusts quality. Keep the chosen quality across format switches.
        let encode = self.explicit_quality
            || self.edge < self.longest()
            || self.source.format().ok() != Some(Format::Jpeg);
        Transform {
            format: self.format,
            longest_edge: (self.edge < self.longest()).then_some(self.edge),
            jpeg_quality: (self.format == Format::Jpeg && encode).then_some(self.quality),
        }
    }

    pub fn editing(&self) -> bool {
        self.edge_text.text.parse::<u32>() != Ok(self.edge)
            || (self.format == Format::Jpeg
                && self.quality_text.text.parse::<u8>() != Ok(self.quality))
    }

    pub fn changed(&self) -> bool {
        self.convert
            && !self.editing()
            && self.output.as_ref().is_some_and(|(pic, _)| {
                !Arc::ptr_eq(&pic.data, &self.source.data) || pic.mime != self.source.mime
            })
    }

    fn current(&self, s: &State) -> bool {
        self.active == s.library.active
            && self.revision == s.editor.revision
            && s.editor.tab == Tab::Artwork
            && s.artwork.kind == self.source.kind
            && s.ops.page == crate::operations::Page::Library
            && !s.batch.active
            && !s.artwork.pending()
            && self.targets.len() == s.library.selected.len()
            && self
                .targets
                .iter()
                .zip(&s.library.selected)
                .all(|((path, stamp), &i)| {
                    s.library.rows[i]
                        .track
                        .as_ref()
                        .is_some_and(|t| t.path == *path && t.stamp == *stamp)
                })
            && s.pictures()
                .iter()
                .find(|p| p.kind == self.source.kind)
                .is_some_and(|p| Arc::ptr_eq(&p.data, &self.source.data))
    }
}

pub struct Artwork {
    pub kind: u8,
    pub adjustment: Option<Adjustment>,
    front: Preview,
    other: Preview,
    inputs: std::collections::BTreeMap<u8, Option<Import>>,
    export: Option<Job<Result<String>>>,
}
impl Default for Artwork {
    fn default() -> Self {
        Self {
            kind: 3,
            adjustment: None,
            front: Preview::default(),
            other: Preview::default(),
            inputs: Default::default(),
            export: None,
        }
    }
}
impl Artwork {
    pub fn cancel_imports(&mut self) {
        self.adjustment = None;
        self.inputs.clear();
    }
    pub fn pending(&self) -> bool {
        !self.inputs.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.pending()
            || self
                .adjustment
                .as_ref()
                .is_some_and(|a| a.job.is_some() || a.detail.is_some())
            || self.export.is_some()
            || self.front.thumb.is_some()
            || self.other.thumb.is_some()
    }
    fn current(&self) -> &Preview {
        if self.kind == 3 {
            &self.front
        } else {
            &self.other
        }
    }
    pub fn preview(&self) -> Option<&Cover> {
        self.current().cover.as_ref()
    }
    pub fn error(&self) -> Option<&str> {
        self.current().error.as_deref()
    }
}
impl State {
    pub fn pictures(&self) -> Vec<Picture> {
        if let Some(row) = self.library.current()
            && row.edited.is_some()
            && let Some(entry) = self.editor.history.pending().get(&row.path)
        {
            return entry.patch.pictures(&self.inspect.pictures);
        }
        self.inspect.pictures.clone()
    }
    fn targets(&self, kind: u8) -> Result<Target> {
        if let Some(reason) = self.editor.rules.artwork_restriction(kind) {
            anyhow::bail!(reason);
        }
        // Sorting changes the display order, never the identity of a drop.
        let ids = &self.library.selected;
        ensure!(!ids.is_empty(), "Choose some tracks first");
        ids.iter()
            .copied()
            .map(|i| {
                let t = self.library.rows[i]
                    .track
                    .as_ref()
                    .context("Wait for the selection to load")?;
                Ok((t.path.clone(), t.stamp))
            })
            .collect()
    }
    pub fn set_picture(&mut self, kind: u8, pic: Option<Picture>) {
        self.artwork.adjustment = None;
        self.artwork.inputs.remove(&kind);
        let ids = self.library.chosen();
        let count = ids.len();
        self.status = match self.apply_group(&ids, |_, track, p| {
            if let Some(reason) =
                dubplate_engine::edit::FieldRules::for_tracks([track]).artwork_restriction(kind)
            {
                anyhow::bail!(reason);
            }
            p.art.insert(kind, pic.clone());
            Ok(())
        }) {
            Ok(()) => format!("Artwork staged for {count} tracks"),
            Err(e) => e.to_string(),
        };
    }
    pub fn dropped(&mut self, files: &[PathBuf], tx: &mut Tx) {
        let (images, audio): (Vec<_>, Vec<_>) = files.iter().cloned().partition(|p| {
            matches!(
                dubplate_engine::media::extension(p).as_str(),
                "jpg" | "jpeg" | "png" | "gif" | "tiff" | "tif" | "webp" | "heic"
            ) && !p.is_dir()
        });
        if !audio.is_empty() {
            // Opening an album with an adjacent cover must never apply it.
            self.open(audio, false, tx);
            return;
        }
        if images.len() != 1 {
            self.status = "Drop one JPEG or PNG at a time.".into();
            return;
        }
        let path = images.into_iter().next().unwrap();
        let kind = if self.prefs.show_inspector && self.editor.tab == Tab::Artwork {
            self.artwork.kind
        } else {
            3
        };
        self.poll_edits();
        match self.targets(kind) {
            Ok(targets) => {
                self.artwork.kind = kind;
                self.editor.tab = Tab::Artwork;
                self.prefs.show_inspector = true;
                self.import_image(path, kind, targets);
                tx.blur();
                tx.instant();
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn import_image(&mut self, path: PathBuf, kind: u8, targets: Target) {
        self.status = "Reading artwork…".into();
        self.artwork.inputs.insert(
            kind,
            Some(Job::launch(Lane::Artwork, &self.wake, move |out| {
                out.send(Picture::from_file(&path, kind).map(|p| (p, targets)));
            })),
        );
    }
    pub fn choose_image(&mut self, tx: &mut Tx) {
        let kind = self.artwork.kind;
        let targets = match self.targets(kind) {
            Ok(t) => t,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        tx.open_file(
            FileDialogOptions {
                title: "Choose local artwork".into(),
                filters: vec![(
                    "JPEG or PNG".into(),
                    vec!["jpg".into(), "jpeg".into(), "png".into()],
                )],
                ..Default::default()
            },
            move |s: &mut State, result, _| match result {
                Ok(Some(path)) => {
                    s.import_image(path, kind, targets);
                }
                Err(e) => s.status = e.to_string(),
                _ => {}
            },
        );
    }
    pub fn resize_picture(&mut self, pic: Picture, tx: &mut Tx) {
        let targets = match self.targets(pic.kind) {
            Ok(t) => t,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        let Some(original) = self.artwork.preview().cloned() else {
            return;
        };
        let edge = original.width.max(original.height).min(1200);
        self.artwork.adjustment = Some(Adjustment {
            source: pic,
            original,
            targets,
            active: self.library.active,
            revision: self.editor.revision,
            format: Format::Jpeg,
            edge,
            quality: INITIAL_QUALITY,
            edge_text: TextEdit::new(edge.to_string()),
            quality_text: TextEdit::new(INITIAL_QUALITY.to_string()),
            explicit_quality: false,
            convert: true,
            compare: false,
            zoom: false,
            divider: 50,
            detail: None,
            previous: None,
            output: None,
            error: None,
            job: None,
        });
        self.render_picture();
        tx.scroll_to_instant("inspector", 0., 0.);
    }

    pub fn compare_artwork(&mut self) {
        let Some(a) = &mut self.artwork.adjustment else {
            return;
        };
        a.compare = !a.compare;
        let (w, h) = a.original.pixels.size();
        let side = a.longest().min(DETAIL);
        if a.compare && w.max(h) != side && a.detail.is_none() {
            let source = a.source.clone();
            a.detail = Some(Job::launch(Lane::Artwork, &self.wake, move |out| {
                out.send(source.thumbnail(side));
            }));
        }
    }

    pub fn cancel_adjustment(&mut self) {
        if let Some(a) = &mut self.artwork.adjustment
            && a.compare
            && a.convert
        {
            a.compare = false;
        } else {
            self.artwork.adjustment = None;
        }
    }

    pub fn adjust_picture(&mut self, change: impl FnOnce(&mut Adjustment)) {
        let Some(a) = &mut self.artwork.adjustment else {
            return;
        };
        let old = a.options();
        change(a);
        if a.options() != old {
            self.render_picture();
        }
    }

    pub fn set_art_control(&mut self, control: Control, value: u32) {
        self.adjust_picture(|a| {
            let (min, _, max) = a.range(control);
            let n = value.clamp(min, max);
            match control {
                Control::Edge => {
                    a.edge = if value == a.longest() { value } else { n };
                    a.edge_text = TextEdit::new(a.edge.to_string());
                }
                Control::Quality => {
                    a.explicit_quality = true;
                    a.quality = n as u8;
                    a.quality_text = TextEdit::new(n.to_string());
                }
                Control::Divider => a.divider = n,
            }
        });
    }

    pub fn finish_art_value(&mut self, control: Control) {
        let Some(a) = &mut self.artwork.adjustment else {
            return;
        };
        let (field, old) = match control {
            Control::Edge => (&mut a.edge_text, a.edge),
            Control::Quality => (&mut a.quality_text, u32::from(a.quality)),
            Control::Divider => return,
        };
        let n = field.text.trim().parse().unwrap_or(old);
        if n == old {
            *field = TextEdit::new(old.to_string());
        } else {
            self.set_art_control(control, n);
        }
    }

    fn render_picture(&mut self) {
        let Some(a) = &mut self.artwork.adjustment else {
            return;
        };
        if let Some((_, cover)) = a.output.take() {
            a.previous = Some(cover);
        }
        a.error = None;
        let source = a.source.clone();
        let options = a.options();
        if options.longest_edge.is_none()
            && options.jpeg_quality.is_none()
            && source.format().ok() == Some(options.format)
            && matches!(
                (source.mime.as_str(), options.format),
                ("image/jpeg", Format::Jpeg) | ("image/png", Format::Png)
            )
        {
            a.job = None;
            a.previous = None;
            a.output = Some((source, a.original.clone()));
            return;
        }
        let side = a.edge.min(DETAIL);
        a.job = Some(Job::launch(Lane::Artwork, &self.wake, move |out| {
            crate::jobs::debounce(75);
            if out.cancel.cancelled() {
                return;
            }
            let result = source.transform(options).and_then(|picture| {
                out.cancel.check()?;
                let thumb = picture.thumbnail(side)?;
                Ok((picture, thumb))
            });
            out.send(result);
        }));
    }

    pub fn apply_picture(&mut self) {
        if !self
            .artwork
            .adjustment
            .as_ref()
            .is_some_and(Adjustment::changed)
        {
            return;
        }
        let Some(a) = self.artwork.adjustment.take() else {
            return;
        };
        if !a.current(self) {
            self.status = "Artwork or selection changed. Preview again.".into();
            return;
        }
        if let Some((picture, _)) = a.output {
            self.set_picture(picture.kind, Some(picture));
        }
    }
    pub fn export_image(&mut self, pic: Picture, tx: &mut Tx) {
        let ext = match pic.mime.as_str() {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/gif" => "gif",
            "image/webp" => "webp",
            _ => "bin",
        };
        tx.save_file(
            FileDialogOptions {
                title: "Extract embedded artwork".into(),
                file_name: Some(format!("{}.{ext}", pic.name().to_ascii_lowercase())),
                filters: vec![(pic.mime.clone(), vec![ext.to_string()])],
                ..Default::default()
            },
            move |s: &mut State, result, _| match result {
                Ok(Some(path)) => {
                    s.artwork.export = Some(Job::launch(Lane::Artwork, &s.wake, move |out| {
                        out.send(
                            pic.export(&path)
                                .map(|_| format!("Saved {}", path.display())),
                        );
                    }));
                }
                Err(e) => s.status = e.to_string(),
                _ => {}
            },
        );
    }
    pub fn poll_art(&mut self) -> bool {
        let busy = self.artwork.busy();
        let mut changed = false;
        if let Some(a) = &self.artwork.adjustment
            && !a.current(self)
        {
            self.artwork.adjustment = None;
            changed = true;
        }
        if let Some(a) = &mut self.artwork.adjustment {
            // The regular preview remains available if a larger decode fails.
            for thumb in Job::drain(&mut a.detail, 2).into_iter().flatten() {
                a.original = Cover::decode(thumb, 1);
                if let Some((pic, cover)) = &mut a.output
                    && Arc::ptr_eq(&pic.data, &a.source.data)
                {
                    *cover = a.original.clone();
                }
                changed = true;
            }
            for result in Job::drain(&mut a.job, 2) {
                a.previous = None;
                match result {
                    Ok((pic, thumb)) => a.output = Some((pic, Cover::decode(thumb, 1))),
                    Err(error) => a.error = Some(format!("{error:#}")),
                }
                changed = true;
            }
        }
        let results = self
            .artwork
            .inputs
            .values_mut()
            .flat_map(|job| Job::drain(job, 2))
            .collect::<Vec<_>>();
        self.artwork.inputs.retain(|_, slot| slot.is_some());
        for result in results {
            match result {
                Ok((pic, expected)) if self.targets(pic.kind).is_ok_and(|t| t == expected) => {
                    self.set_picture(pic.kind, Some(pic));
                }
                Ok(_) => self.status = "Selection changed. Choose the artwork again.".into(),
                Err(e) => self.status = format!("Cannot add artwork. {e:#}"),
            }
            changed = true;
        }
        for result in Job::drain(&mut self.artwork.export, 8) {
            self.status = result.unwrap_or_else(|e| format!("{e:#}"));
            changed = true;
        }
        let staged = self
            .library
            .current()
            .filter(|row| row.edited.is_some())
            .and_then(|row| self.editor.history.pending().get(&row.path));
        let current = |kind| match staged.and_then(|e| e.patch.art.get(&kind)) {
            Some(pic) => pic.as_ref(),
            None if self.editor.tab == Tab::Artwork && self.artwork.kind == kind => {
                self.inspect.pictures.iter().find(|p| p.kind == kind)
            }
            None => None,
        };
        // A staged front also belongs to the sidebar while the inspector
        // is showing the back or booklet.
        changed |= self.artwork.front.update(current(3), &self.wake);
        let other = if self.editor.tab == Tab::Artwork && self.artwork.kind != 3 {
            current(self.artwork.kind)
        } else {
            None
        };
        changed |= self.artwork.other.update(other, &self.wake);
        changed || busy != self.artwork.busy()
    }
    pub fn front(&self) -> Option<&Cover> {
        let edited = self
            .library
            .current()
            .filter(|r| r.edited.is_some())
            .and_then(|r| self.editor.history.pending().get(&r.path))
            .is_some_and(|e| e.patch.art.contains_key(&3));
        if edited {
            self.artwork.front.cover.as_ref()
        } else {
            self.inspect.cover.as_ref()
        }
    }
}
