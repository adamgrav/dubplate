use super::*;

pub(super) struct Selection(Window);

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    Home,
    End,
    Up,
    Down,
    ShiftUp,
    ShiftDown,
    SelectAll,
    SortTitle,
    FilterBlue,
    FilterNone,
    Clear,
}

impl Model for Selection {
    const ID: &'static str = "selection";
    const DESCRIPTION: &'static str =
        "Keep the table, inspector and range anchor aligned while filtering";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut tracks = samples();
        for (i, track) in tracks.iter_mut().enumerate() {
            let group = if i % 2 == 0 { "Red" } else { "Blue" };
            track
                .tags
                .insert("TITLE".into(), vec![format!("{group} {i}")]);
        }
        Ok(Self(Window::new(tracks)))
    }

    fn choices(_: &Value) -> Vec<Action> {
        use Action::*;
        vec![
            Home, End, Up, Down, ShiftUp, ShiftDown, SelectAll, SortTitle, FilterBlue, FilterNone,
            Clear,
        ]
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.0;
        let before = &w.rt.state.library;
        let anchor = before.active.filter(|_| before.selected.len() == 1);
        let mut filter = before.query.clone();
        match action {
            Home => w.key(Key::Home),
            End => w.key(Key::End),
            Up => w.key(Key::Up),
            Down => w.key(Key::Down),
            ShiftUp | ShiftDown => {
                w.rt.key(KeyEvent {
                    key: if matches!(action, ShiftUp) {
                        Key::Up
                    } else {
                        Key::Down
                    },
                    mods: rune::Mods::SHIFT,
                });
                w.tick();
            }
            SelectAll => w.key(Key::Command('a')),
            SortTitle => w.click("sort-Title")?,
            FilterBlue | FilterNone | Clear => {
                filter = match action {
                    FilterBlue => "blue",
                    FilterNone => "nomatch",
                    _ => "",
                }
                .into();
                w.replace("search", &filter)?;
            }
        }
        let s = &w.rt.state;
        let l = &s.library;
        let mut visible = l.order.clone();
        visible.sort_unstable();
        let expected = match filter.as_str() {
            "blue" => vec![1, 3],
            "nomatch" => vec![],
            _ => (0..5).collect(),
        };
        check("filter", visible, expected)?;
        check("active", l.active.is_some(), !l.order.is_empty())?;
        check("visible-selection", l.chosen().len(), l.selected.len())?;
        if let Some(i) = l.active {
            check("selected", l.selected.contains(&i), true)?;
            check("inspection", s.inspect.path.as_ref(), Some(&l.rows[i].path))?;
        }
        if let Some(i) = anchor
            && matches!(action, ShiftUp | ShiftDown)
        {
            check("range-anchor", l.selected.contains(&i), true)?;
        }
        if matches!(action, SelectAll) {
            check("select-all", l.chosen(), l.order.clone())?;
        }
        if l.selected.is_empty() {
            check("empty-inspector", s.editor.fields.is_empty(), true)?;
        } else {
            let title = &s.editor.fields[s.editor.field("TITLE").unwrap()];
            check("mixed-title", title.mixed, l.selected.len() > 1)?;
            if !title.mixed {
                check(
                    "focused-title",
                    title.last.as_str(),
                    l.track().unwrap().title(),
                )?;
            }
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let l = &self.0.rt.state.library;
        json!({"active": l.active, "order": l.order, "selected": l.chosen(), "query": l.query})
    }
}
