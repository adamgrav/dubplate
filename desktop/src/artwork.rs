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
enum Event {
    Applied(Picture, Target),
    Exported(String),
}
pub struct Artwork {
    pub kind: u8,
    pub preview: Option<Cover>,
    pub error: Option<String>,
    wanted: Option<Arc<[u8]>>,
    thumb: Option<Job<Result<Thumbnail>>>,
    work: Option<Job<Result<Event>>>,
}
impl Default for Artwork {
    fn default() -> Self {
        Self {
            kind: 3,
            preview: None,
            error: None,
            wanted: None,
            thumb: None,
            work: None,
        }
    }
}
impl Artwork {
    pub fn busy(&self) -> bool {
        self.work.is_some() || self.thumb.is_some()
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
    fn targets(&self) -> Result<Target> {
        let ids = self.library.chosen();
        ensure!(!ids.is_empty(), "Choose some tracks first");
        ids.into_iter()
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
        let ids = self.library.chosen();
        let count = ids.len();
        self.status = match self.apply_group(&ids, |_, _, p| {
            p.art.insert(kind, pic.clone());
            Ok(())
        }) {
            Ok(()) => format!("Artwork staged for {count} tracks"),
            Err(e) => e.to_string(),
        };
    }
    pub fn choose_image(&mut self, tx: &mut Tx) {
        let kind = self.artwork.kind;
        let targets = match self.targets() {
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
                    s.artwork.work = Some(Job::launch(Lane::Artwork, &s.wake, move |out| {
                        out.send(
                            Picture::from_file(&path, kind).map(|p| Event::Applied(p, targets)),
                        );
                    }));
                }
                Err(e) => s.status = e.to_string(),
                _ => {}
            },
        );
    }
    pub fn resize_picture(&mut self, pic: Picture, side: u32) {
        let targets = match self.targets() {
            Ok(t) => t,
            Err(e) => {
                self.status = e.to_string();
                return;
            }
        };
        self.artwork.work = Some(Job::launch(Lane::Artwork, &self.wake, move |out| {
            out.send(pic.resized(side).map(|p| Event::Applied(p, targets)));
        }));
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
                    s.artwork.work = Some(Job::launch(Lane::Artwork, &s.wake, move |out| {
                        out.send(
                            pic.export(&path)
                                .map(|_| Event::Exported(format!("Saved {}", path.display()))),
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
        for result in Job::drain(&mut self.artwork.work, 8) {
            match result {
                Ok(Event::Applied(pic, expected)) => {
                    if self.targets().is_ok_and(|t| t == expected) {
                        self.set_picture(pic.kind, Some(pic));
                    } else {
                        self.status = "Selection changed. Choose the artwork again.".into();
                    }
                }
                Ok(Event::Exported(msg)) => self.status = msg,
                Err(e) => self.status = format!("{e:#}"),
            }
            changed = true;
        }
        let kind = if self.editor.tab == Tab::Artwork {
            self.artwork.kind
        } else {
            3
        };
        let staged = self
            .library
            .current()
            .filter(|row| row.edited.is_some())
            .and_then(|row| self.editor.history.pending().get(&row.path))
            .and_then(|e| e.patch.art.get(&kind));
        let pic = match staged {
            Some(p) => p.as_ref(),
            None if self.editor.tab == Tab::Artwork => {
                self.inspect.pictures.iter().find(|p| p.kind == kind)
            }
            None => None,
        };
        let same = match (self.artwork.wanted.as_ref(), pic) {
            (Some(before), Some(p)) => Arc::ptr_eq(before, &p.data),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.artwork.preview = None;
            self.artwork.error = None;
            self.artwork.wanted = pic.map(|p| p.data.clone());
            self.artwork.thumb = pic.cloned().map(|p| {
                Job::launch(Lane::Artwork, &self.wake, move |out| {
                    out.send(p.thumbnail(720));
                })
            });
            changed = true;
        }
        for item in Job::drain(&mut self.artwork.thumb, 8) {
            match item {
                Ok(t) => self.artwork.preview = Some(Cover::decode(t, 1)),
                Err(e) => self.artwork.error = Some(e.to_string()),
            }
            changed = true;
        }
        changed || busy != self.artwork.busy()
    }
    pub fn front(&self) -> Option<&Cover> {
        let edited = self
            .library
            .current()
            .filter(|r| r.edited.is_some())
            .and_then(|r| self.editor.history.pending().get(&r.path))
            .is_some_and(|e| e.patch.art.contains_key(&3));
        if !edited {
            return self.inspect.cover.as_ref();
        }
        if self.editor.tab != Tab::Artwork || self.artwork.kind == 3 {
            self.artwork.preview.as_ref()
        } else {
            None
        }
    }
}
