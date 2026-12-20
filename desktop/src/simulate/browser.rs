use super::*;
use crate::jobs::Lane;

pub(super) struct Browser(Window);

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    FoldersOnly,
    ToggleRoot,
    Deliver,
    TogglePanel,
    ResizeArt,
    First,
    Last,
    Select,
    Edit,
    Undo,
}

impl Model for Browser {
    const ID: &'static str = "browser";
    const DESCRIPTION: &'static str =
        "Browse files as listings arrive, panels toggle and drafts change";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut window = Window::new(samples());
        let s = &mut window.rt.state;
        s.browser.show(&[library::samples()], true, false, &s.wake);
        window.tick();
        Ok(Self(window))
    }
    fn choices(v: &Value) -> Vec<Action> {
        use Action::*;
        let mut choices = vec![TogglePanel, First, Last, Edit, Undo];
        if v["busy"] == true {
            choices.push(Deliver);
        }
        if v["side"] == true {
            choices.extend([ToggleRoot, ResizeArt, FoldersOnly]);
            if v["items"] == 6 {
                choices.push(Select);
            }
        }
        choices
    }
    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.0;
        let s = &w.rt.state;
        let selected = s.library.active;
        let pending = s.editor.history.pending().len();
        let folder = s.browser.rows[0].node.key.clone();
        let expanded = s.browser.expanded(&library::samples());
        let only = s.prefs.folders_only;
        let busy = s.browser.busy();
        match action {
            TogglePanel => w.click("side")?,
            ResizeArt => w.click("album-details")?,
            ToggleRoot => w.click(&format!("toggle-{folder}"))?,
            FoldersOnly => w.click("folders-only")?,
            First => w.click("track-0")?,
            Last => w.click("track-4")?,
            Select => w.click(&format!("open-{}", s.browser.rows[2].node.key))?,
            Edit => {
                w.rt.state.set_field("ALBUM", vec!["New album".into()]);
                w.tick();
            }
            Undo => w.key(Key::Command('z')),
            Deliver => {
                check("directory job", w.workers.deliver(Lane::Browser), true)?;
                w.tick();
            }
        }
        let s = &w.rt.state;
        let expected = match action {
            First => Some(0),
            Last => Some(4),
            Select => Some(1),
            _ => selected,
        };
        check("album selection", s.library.active, expected)?;
        check("audio stays paused", s.transport.playing(), false)?;
        if !matches!(action, Edit | Undo) {
            check("draft count", s.editor.history.pending().len(), pending)?;
        }
        let open = expanded ^ matches!(action, ToggleRoot);
        let pending = match action {
            ToggleRoot => open,
            Deliver => false,
            _ => busy,
        };
        let hidden = only ^ matches!(action, FoldersOnly);
        check("listing pending", s.browser.busy(), pending)?;
        check("open state", s.browser.expanded(&library::samples()), open)?;
        check(
            "visible entries",
            s.browser.rows.len(),
            if open && !pending && !hidden { 6 } else { 1 },
        )?;
        check(
            "browser mounted",
            w.rt.find("file-tree").is_some(),
            s.prefs.show_side,
        )
    }
    fn observe(&self) -> Value {
        let s = &self.0.rt.state;
        json!({"busy":s.browser.busy(),"side":s.prefs.show_side,"items":s.browser.rows.len(),
            "folders":s.prefs.folders_only,"large":s.prefs.large_cover,
            "active":s.library.active,"drafts":s.editor.history.pending().len()})
    }
}
