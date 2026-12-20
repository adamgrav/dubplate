use super::*;
use crate::{batch::Mode, jobs::Lane};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
struct Row {
    track: String,
    total: String,
    name: Option<String>,
}

type Album = Vec<Row>;

pub(super) struct Batch {
    window: Window,
    expected: Album,
    undo: Vec<Album>,
    redo: Vec<Album>,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    All,
    First,
    Last,
    Sort,
    Seven,
    Invalid,
    Number,
    Rename,
    Deliver,
    Apply,
    Undo,
    Redo,
    ToggleTotal,
}

// Calculate each visible row independently of the preview and draft code.
// A rename is frozen when applied and must survive subsequent numbering.
impl Batch {
    fn plan(&self) -> Option<Album> {
        let s = &self.window.rt.state;
        let mut next = self.expected.clone();
        let indices = s.library.chosen();
        for (pos, &i) in indices.iter().enumerate() {
            if s.batch.mode == Mode::Rename {
                let t = s.library.rows[i].track.as_ref().unwrap();
                let n: u16 = next[i].track.parse().unwrap();
                let extension = t.path.extension().unwrap().to_str().unwrap();
                next[i].name = Some(format!("{n:02} - {}.{extension}", t.title()));
            } else {
                let start = s
                    .batch
                    .input
                    .text
                    .parse::<usize>()
                    .ok()
                    .filter(|n| *n > 0)?;
                let disc_count = |ids: &[usize]| ids.iter().filter(|&&id| id % 2 == i % 2).count();
                next[i].track = format!("{:02}", start + disc_count(&indices[..pos]));
                if s.batch.set_total {
                    next[i].total = (start + disc_count(&indices) - 1).to_string();
                }
            }
        }
        Some(next)
    }
}

impl Model for Batch {
    const ID: &'static str = "batch";
    const DESCRIPTION: &'static str =
        "Two-disc numbering and renaming while selection, sort order and undo change";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut tracks = samples();
        let expected = tracks
            .iter_mut()
            .enumerate()
            .map(|(i, t)| {
                t.tags.insert(
                    "DISCNUMBER".into(),
                    vec![format!("{:0width$}", 1 + i % 2, width = 1 + i / 2)],
                );
                t.tags
                    .insert("TRACKNUMBER".into(), vec![(11 + i).to_string()]);
                t.tags.remove("TRACKTOTAL");
                Row {
                    track: t.get("TRACKNUMBER").to_owned(),
                    ..Default::default()
                }
            })
            .collect();
        let mut window = Window::new(tracks);
        window.key(Key::Command('a'));
        window.key(Key::Command('j'));
        Ok(Self {
            window,
            expected,
            undo: vec![],
            redo: vec![],
        })
    }

    fn choices(v: &Value) -> Vec<Action> {
        use Action::*;
        let mut moves = vec![All, First, Last, Sort];
        if v["rename"] == true {
            moves.push(Number);
        } else {
            moves.extend([Rename, Seven, Invalid, Number, ToggleTotal]);
        }
        if v["undo"] == true {
            moves.push(Undo);
        }
        if v["redo"] == true {
            moves.push(Redo);
        }
        if v["pending"] == true {
            moves.extend([Deliver; 6]);
        } else if v["ready"] == true {
            moves.extend([Apply; 6]);
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let plan = self.plan();
        let w = &mut self.window;
        match action {
            ToggleTotal => w.click("set-total")?,
            All => w.key(Key::Command('a')),
            First => w.key(Key::Home),
            Last => w.key(Key::End),
            Sort => w.click("sort-Title")?,
            Number => {
                if w.rt.state.batch.mode == Mode::Number {
                    w.replace("batch-input", "1")?;
                } else {
                    w.click("number")?;
                }
            }
            Seven => w.replace("batch-input", "7")?,
            Invalid => w.replace("batch-input", "0")?,
            Rename => w.click("rename")?,
            Deliver => {
                check("preview-job", w.workers.deliver(Lane::Preview), true)?;
                w.tick();
                let s = &w.rt.state;
                check("preview-delivered", s.batch.busy(), false)?;
                check(
                    "preview-validation",
                    s.batch.error.is_none(),
                    plan.is_some(),
                )?;
            }
            Apply => {
                let next = plan.ok_or_else(|| Failure::assert("apply", "invalid preview"))?;
                w.click("stage-batch")?;
                check("applied", w.rt.state.batch.active, false)?;
                if next != self.expected {
                    self.undo.push(std::mem::replace(&mut self.expected, next));
                    if self.undo.len() > 100 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
                w.key(Key::Command('j'));
            }
            Undo => {
                w.key(Key::Command('z'));
                self.redo.push(std::mem::replace(
                    &mut self.expected,
                    self.undo.pop().unwrap(),
                ));
            }
            Redo => {
                w.rt.key(KeyEvent {
                    key: Key::Command('z'),
                    mods: rune::Mods::SHIFT,
                });
                w.tick();
                self.undo.push(std::mem::replace(
                    &mut self.expected,
                    self.redo.pop().unwrap(),
                ));
            }
        }
        let s = &self.window.rt.state;
        check("batch-panel", s.batch.active, true)?;
        let h = &s.editor.history;
        check("undo", h.can_undo(), !self.undo.is_empty())?;
        check("redo", h.can_redo(), !self.redo.is_empty())?;
        for (i, row) in s.library.rows.iter().enumerate() {
            let t = row.shown().unwrap();
            let name = h
                .pending()
                .get(&row.path)
                .and_then(|d| d.patch.name.as_ref())
                .map(|n| n.to_string_lossy().into_owned());
            check(
                "draft",
                Row {
                    track: t.get("TRACKNUMBER").into(),
                    total: t.get("TRACKTOTAL").into(),
                    name,
                },
                self.expected[i].clone(),
            )?;
        }
        let b = &s.batch;
        if b.busy() || b.error.is_some() {
            check("stale-preview", b.changes.is_empty(), true)?;
        } else {
            let preview = self
                .plan()
                .ok_or_else(|| Failure::assert("preview", "invalid input was accepted"))?;
            let indices = s.library.chosen();
            check("preview-length", b.changes.len(), indices.len())?;
            for (&i, change) in indices.iter().zip(&b.changes) {
                if b.mode == Mode::Rename {
                    check(
                        "preview-name",
                        Some(&change.after),
                        preview[i].name.as_ref(),
                    )?;
                } else if self.expected[i] == preview[i] {
                    check("preview-unchanged", change.after.as_str(), "Unchanged")?;
                } else {
                    for (field, old, new) in [
                        ("TRACKNUMBER", &self.expected[i].track, &preview[i].track),
                        ("TRACKTOTAL", &self.expected[i].total, &preview[i].total),
                    ] {
                        if new != old {
                            check(
                                "preview-number",
                                change.after.contains(&format!("{field}  {new}")),
                                true,
                            )?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let s = &self.window.rt.state;
        json!({"selected":s.library.chosen(),"rows":self.expected,
          "rename":s.batch.mode == Mode::Rename, "input": s.batch.input.text,
          "undo":s.editor.history.can_undo(),"redo":s.editor.history.can_redo(),
          "pending":s.batch.busy(),"ready":!s.batch.changes.is_empty()})
    }
}
