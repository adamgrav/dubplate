//! Exercise the fast path for naming consecutive tracks. Cover the transition
//! to an unreadable row without asking the filesystem to decode a broken file.
use super::*;

pub(super) struct Inline {
    window: Window,
    titles: Vec<String>,
    active: usize,
    editing: bool,
    selected_text: bool,
    spectrum: bool,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    First,
    Next,
    Begin,
    Type,
    Replace,
    Return,
    Preview,
    Split,
    Inspector,
}

impl Model for Inline {
    const ID: &'static str = "inline";
    const DESCRIPTION: &'static str = "Fast title entry, view switches and an unreadable next row";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut tracks = samples();
        tracks.truncate(3);
        let titles: Vec<_> = tracks.iter().map(|t| t.title().to_string()).collect();
        let mut window = Window::new(tracks);
        let lib = &mut window.rt.state.library;
        lib.push(library::samples().join("unreadable.flac"));
        lib.loaded(titles.len(), Err("Unreadable audio".into()));
        window.tick();
        Ok(Self {
            window,
            titles,
            active: 0,
            editing: false,
            selected_text: false,
            spectrum: false,
        })
    }

    fn choices(s: &Value) -> Vec<Action> {
        use Action::*;
        let mut moves = vec![Preview];
        if s["editing"] == true {
            moves.extend([Type, Replace, Return]);
        } else {
            moves.extend([First, Next, Split]);
            if s["readable"] == true {
                moves.extend([Begin, Inspector]);
            }
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.window;
        let i = self.active;
        let last = self.titles.len();
        match action {
            First => {
                w.key(Key::Home);
                self.active = 0;
            }
            Next => {
                w.key(Key::Down);
                self.active = (i + 1).min(last);
            }
            Begin => {
                w.key(Key::Function(2));
                self.spectrum = false;
                self.editing = true;
                self.selected_text = true;
            }
            Return => {
                w.key(Key::Enter);
                self.active = i + 1;
                self.editing = self.active < last;
                self.selected_text = true;
            }
            Type | Replace => {
                let piece = if matches!(action, Replace) {
                    w.rt.key(KeyEvent::from(Key::Command('a')));
                    self.selected_text = true;
                    "Dawn"
                } else {
                    "潮"
                };
                if self.selected_text {
                    self.titles[i].clear();
                }
                self.titles[i].push_str(piece);
                self.selected_text = false;
                w.key(Key::Text(piece.into()));
            }
            Inspector => {
                self.titles[i] = format!("Mix {i}");
                w.replace("tag-TITLE", &self.titles[i])?;
            }
            Preview | Split => {
                self.spectrum = matches!(action, Preview);
                w.click(if self.spectrum { "chart-mode" } else { "split" })?;
                self.editing = false;
            }
        }
        w.tick();
        let s = &w.rt.state;
        check("view", s.layout == crate::Layout::Spectrum, self.spectrum)?;
        check("active", s.library.active, Some(self.active))?;
        check(
            "inline-visible",
            w.rt.find("inline").is_some(),
            self.editing,
        )?;
        check("inline-binding", s.editor.inline.is_some(), self.editing)?;
        check(
            "inspector",
            w.rt.find("tag-TITLE").is_some(),
            !self.editing && self.active < last,
        )?;
        for (row, title) in s.library.rows.iter().zip(&self.titles) {
            check("edited-title", row.shown().unwrap().title(), title.as_str())?;
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        json!({"active": self.active, "readable": self.active < self.titles.len(),
            "titles": self.titles, "editing": self.editing, "spectrum": self.spectrum})
    }
}
