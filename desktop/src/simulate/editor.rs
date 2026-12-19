use super::*;

type Values = Vec<Vec<String>>;

pub(super) struct Editor {
    window: Window,
    originals: Values,
    expected: Values,
    undo: Vec<Values>,
    redo: Vec<Values>,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    One,
    Two,
    All,
    ClearAll,
    Multi,
    Undo,
    Redo,
}

impl Model for Editor {
    const ID: &'static str = "edits";
    const DESCRIPTION: &'static str =
        "Mixed album credits, repeated values, explicit clears and history";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut tracks = samples();
        let originals: Values = tracks
            .iter_mut()
            .enumerate()
            .map(|(i, t)| {
                let artist = vec![if i % 2 == 0 { "North" } else { "South" }.to_owned()];
                t.tags.insert("ALBUMARTIST".into(), artist.clone());
                t.tags.insert("ARTIST".into(), vec![format!("Player {i}")]);
                artist
            })
            .collect();
        Ok(Self {
            window: Window::new(tracks),
            expected: originals.clone(),
            originals,
            undo: Vec::new(),
            redo: Vec::new(),
        })
    }

    fn choices(snapshot: &Value) -> Vec<Action> {
        use Action::*;
        let mut moves = vec![One, Two, All, ClearAll, Multi];
        if snapshot["undo"] == true {
            moves.push(Undo);
        }
        if snapshot["redo"] == true {
            moves.push(Redo);
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.window;
        match action {
            Undo => {
                w.click("undo")?;
                self.redo.push(std::mem::replace(
                    &mut self.expected,
                    self.undo.pop().unwrap(),
                ));
            }
            Redo => {
                w.click("redo")?;
                self.undo.push(std::mem::replace(
                    &mut self.expected,
                    self.redo.pop().unwrap(),
                ));
            }
            _ => {
                // Start a distinct edit from the table, with a known selection.
                w.key(Key::End);
                w.key(Key::Home);
                let mut next = self.expected.clone();
                let values: Vec<String> = match action {
                    One => vec!["Lumière".into()],
                    Two => vec!["East".into()],
                    All => vec!["North".into()],
                    Multi => vec!["West".into(), "海".into()],
                    _ => vec![],
                };
                match action {
                    One => next[0] = values.clone(),
                    Two => {
                        w.key(Key::Down);
                        next[1] = values.clone();
                    }
                    _ => {
                        w.key(Key::Command('a'));
                        next.fill(values.clone());
                    }
                }
                if next != self.expected {
                    if values.is_empty() {
                        w.click("clear-ALBUMARTIST")?;
                    } else {
                        w.replace("tag-ALBUMARTIST", &values.join("; "))?;
                    }
                    self.undo.push(std::mem::replace(&mut self.expected, next));
                    if self.undo.len() > 100 {
                        self.undo.remove(0);
                    }
                    self.redo.clear();
                }
            }
        }
        let s = &w.rt.state;
        let h = &s.editor.history;
        check("undo", h.can_undo(), !self.undo.is_empty())?;
        check("redo", h.can_redo(), !self.redo.is_empty())?;
        for (i, row) in s.library.rows.iter().enumerate() {
            let t = row.shown().unwrap();
            check(
                "individual-credit",
                t.get("ARTIST").to_owned(),
                format!("Player {i}"),
            )?;
            check(
                "album-credit",
                t.tags.get("ALBUMARTIST").cloned().unwrap_or_default(),
                self.expected[i].clone(),
            )?;
            check(
                "draft",
                h.pending().contains_key(&row.path),
                self.expected[i] != self.originals[i],
            )?;
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let s = &self.window.rt.state;
        json!({"selected": s.library.chosen(), "albumArtist": self.expected,
            "undo": s.editor.history.can_undo(), "redo": s.editor.history.can_redo()})
    }
}
