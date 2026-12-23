use super::*;
use crate::{
    jobs::{Job, Output},
    library::Found,
};
use std::{collections::BTreeSet, path::PathBuf};

// Deliver the discovery and tag batches separately. A focused read may win
// against the background scan, and an obsolete producer may reply late.
pub(super) struct Scan {
    window: Window,
    tracks: Vec<Track>,
    scan: Option<Output<Found>>,
    stale: Option<Output<Found>>,
    listed: bool,
    next: usize,
    loaded: BTreeSet<usize>,
    /// What a reload has to bring back once it finishes or is cancelled.
    kept: Option<Marked>,
}

/// The active track and every selected track, by path.
type Marked = (Option<PathBuf>, BTreeSet<PathBuf>);

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    Open,
    Reload,
    Paths,
    Tags,
    Focused,
    Finish,
    Late,
    Cancel,
    Down,
    End,
    All,
    Sort,
}

impl Scan {
    fn marked(&self) -> Marked {
        let l = &self.window.rt.state.library;
        let path = |i: usize| l.rows[i].path.clone();
        (
            l.active.map(path),
            l.selected.iter().copied().map(path).collect(),
        )
    }
    fn begin(&mut self, reload: bool) {
        // A second reload keeps what the first one has yet to bring back.
        self.kept = reload.then(|| self.kept.take().unwrap_or_else(|| self.marked()));
        if self.scan.is_some() {
            self.stale = self.scan.take();
        }
        let w = &mut self.window;
        if reload {
            w.key(Key::Command('r'));
        } else {
            self.tracks.reverse();
            let paths = self.tracks.iter().map(|t| t.path.clone()).collect();
            w.rt.drop_files(paths, Some((440., 300.)));
            w.tick();
        }
        let (job, out) = Job::pipe(&w.rt.state.wake, 8);
        w.rt.state.library.scan = Some(job);
        self.scan = Some(out);
        self.next = 0;
        self.loaded.clear();
        self.listed = false;
    }
}

impl Model for Scan {
    const ID: &'static str = "scan";
    const DESCRIPTION: &'static str =
        "Interleave discovery, priority reads and late replies with reload and cancel";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut model = Self {
            window: Window::new(Vec::new()),
            tracks: samples(),
            scan: None,
            stale: None,
            listed: false,
            next: 0,
            loaded: BTreeSet::new(),
            kept: None,
        };
        model.begin(false);
        Ok(model)
    }

    fn choices(s: &Value) -> Vec<Action> {
        use Action::*;
        let mut moves = vec![Open, Reload];
        if s["stale"] == true {
            moves.push(Late);
        }
        if s["listed"] == true {
            moves.extend([Down, End, Sort, All]);
        }
        if s["scan"] == true {
            if s["listed"] == false {
                return vec![Paths];
            } else {
                if s["next"].as_u64().unwrap() < 5 {
                    moves.push(Tags);
                }
                if s["priority"] == true {
                    moves.push(Focused);
                }
                moves.extend([Finish, Cancel]);
            }
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let before = self.marked();
        let w = &mut self.window;
        match action {
            Open | Reload => self.begin(matches!(action, Reload)),
            Paths => {
                let paths = self.tracks.iter().map(|t| t.path.clone()).collect();
                check(
                    "path-delivery",
                    self.scan.as_ref().unwrap().send(Found::Paths(paths)),
                    true,
                )?;
                self.listed = true;
                w.tick();
            }
            Tags | Finish => {
                let finish = matches!(action, Finish);
                let end = if finish {
                    self.tracks.len()
                } else {
                    self.next + 1
                };
                let rows = (self.next..end)
                    .map(|i| (i, Ok((self.tracks[i].clone(), None))))
                    .collect();
                check(
                    "tag-delivery",
                    self.scan.as_ref().unwrap().send(Found::Tracks(rows)),
                    true,
                )?;
                self.loaded.extend(self.next..end);
                self.next = end;
                if finish {
                    self.scan = None;
                }
                w.tick();
            }
            Focused => {
                let i = w.rt.state.library.active.unwrap();
                let (job, out) = Job::pipe(&w.rt.state.wake, 1);
                w.rt.state.library.priority = Some(job);
                out.finish(Found::Tracks(vec![(i, Ok((self.tracks[i].clone(), None)))]));
                self.loaded.insert(i);
                drop(out);
                w.tick();
            }
            Late => {
                let old = self.stale.take().unwrap();
                check("stale-cancel", old.cancel.cancelled(), true)?;
                old.finish(Found::Error("stale read".into()));
                w.tick();
            }
            Cancel => {
                w.key(Key::Escape);
                self.stale = self.scan.take();
            }
            Down => w.key(Key::Down),
            End => w.key(Key::End),
            All => w.key(Key::Command('a')),
            Sort => w.click("sort-Title")?,
        }
        match action {
            // A choice made during a reload replaces the earlier selection.
            Down | End | All => self.kept = None,
            Open | Reload | Paths | Sort => {}
            Tags | Focused | Late | Finish | Cancel => {
                let ended = matches!(action, Finish | Cancel);
                let expected = self.kept.take_if(|_| ended).unwrap_or(before);
                check("selection-kept", self.marked(), expected)?;
            }
        }
        let s = &self.window.rt.state;
        let l = &s.library;
        check("one-scan", l.scan.is_some(), self.scan.is_some())?;
        check(
            "rows",
            l.rows.len(),
            if self.listed { self.tracks.len() } else { 0 },
        )?;
        check("counts", (l.loaded, l.failed), (self.loaded.len(), 0))?;
        for (i, row) in l.rows.iter().enumerate() {
            check("order", &row.path, &self.tracks[i].path)?;
            check("read-once", row.track.is_some(), self.loaded.contains(&i))?;
        }
        let bound = !l.selected.is_empty() && l.selected.iter().all(|i| self.loaded.contains(i));
        check("inspector-bound", !s.editor.fields.is_empty(), bound)?;
        check(
            "analysis-bound",
            s.inspect.path.as_ref(),
            l.track().map(|t| &t.path),
        )?;
        if bound && l.selected.len() == 1 {
            let field = &s.editor.fields[s.editor.field("TITLE").unwrap()];
            check(
                "inspector-title",
                field.last.as_str(),
                l.track().unwrap().title(),
            )?;
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let l = &self.window.rt.state.library;
        json!({"active":l.active, "selected":l.chosen(), "next":self.next, "loaded":l.loaded,
            "scan":self.scan.is_some(), "listed":self.listed, "stale":self.stale.is_some(),
            "priority":l.priority.is_some()})
    }
}
