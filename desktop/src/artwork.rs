use crate::{
    State,
    editor::Tab,
    inspect::Cover,
    jobs::{Job, Lane},
};
use anyhow::{Context, Result, ensure};
use dubplate_engine::{
    art::{Picture, Thumbnail},
    media::Stamp,
};
use rune::{FileDialogOptions, Tx};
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
pub struct Artwork {
    pub kind: u8,
    front: Preview,
    other: Preview,
    inputs: std::collections::BTreeMap<u8, Option<Import>>,
    export: Option<Job<Result<String>>>,
}
impl Default for Artwork {
    fn default() -> Self {
        Self {
            kind: 3,
            front: Preview::default(),
            other: Preview::default(),
            inputs: Default::default(),
            export: None,
        }
    }
}
impl Artwork {
    pub fn cancel_imports(&mut self) {
        self.inputs.clear();
    }
    pub fn pending(&self) -> bool {
        !self.inputs.is_empty()
    }
    pub fn busy(&self) -> bool {
        self.pending()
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
    pub fn resize_picture(&mut self, pic: Picture, side: u32) {
        let targets = match self.targets(pic.kind) {
            Ok(t) => t,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        self.artwork.inputs.insert(
            pic.kind,
            Some(Job::launch(Lane::Artwork, &self.wake, move |out| {
                out.send(pic.resized(side).map(|p| (p, targets)));
            })),
        );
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
