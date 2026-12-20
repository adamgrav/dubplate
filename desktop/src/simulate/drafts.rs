use super::*;
use crate::{
    editor::Editor,
    jobs::{Job, Lane},
    library::Found,
    operations::Exit,
};
use dubplate_engine::drafts::Session;
use rune::{QuitReason, QuitResponse};

type Titles = [Option<&'static str>; 2];

// The saved copy only changes when the storage worker succeeds or a
// requested retry succeeds. Relaunch with a fresh editor and replay the
// library scan so this also tests attaching saved changes to the right file.
pub(super) struct Drafts {
    window: Window,
    folder: tempfile::TempDir,
    edits: Titles,
    saved: Titles,
    pending: bool,
    failed: bool,
    quitting: bool,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
pub(super) enum Action {
    First,
    Second,
    Discard,
    Write,
    Locked,
    Quit,
    TypeAndQuit,
    Stay,
    Retry,
    Abandon,
    Restart,
}

impl Drafts {
    fn reopen(&mut self) {
        self.edits = self.saved;
        self.pending = false;
        self.failed = false;
        self.quitting = false;
        let w = &mut self.window;
        w.rt = app()
            .with_state(State {
                editor: Editor::open_drafts(self.folder.path()),
                ephemeral: false,
                ..State::default()
            })
            .headless_runtime((1280., 820.), Env::new(false, 1.));
        w.tick();
        let tracks: Vec<_> = samples().into_iter().take(2).collect();
        let paths: Vec<_> = tracks.iter().map(|t| t.path.clone()).collect();
        w.rt.drop_files(paths.clone(), Some((440., 300.)));
        w.tick();
        let (job, out) = Job::pipe(&w.rt.state.wake, 2);
        w.rt.state.library.scan = Some(job);
        out.finish(Found::Paths(paths));
        out.finish(Found::Tracks(
            tracks
                .into_iter()
                .enumerate()
                .map(|(i, t)| (i, Ok((t, None))))
                .collect(),
        ));
        drop(out);
        w.tick();
    }

    fn quit(&mut self) -> Result<(), Failure> {
        self.quitting = true;
        let w = &mut self.window;
        let mut result = w.rt.request_quit(QuitReason::User);
        w.tick();
        // The native host repeats a deferred quit once any queued input
        // has landed. No worker will wake a window without a pending write.
        if !self.pending && w.rt.state.ops.quit == Exit::Ready {
            check(
                "input-delivered",
                w.rt.core_mut().take_quit_consent().is_some(),
                true,
            )?;
            result = w.rt.request_quit(QuitReason::User);
            w.tick();
        }
        if self.pending || self.failed {
            check("hold-quit", result, QuitResponse::Defer)?;
        } else {
            check("allow-quit", result, QuitResponse::Quit)?;
            self.reopen();
        }
        Ok(())
    }

    fn deliver(&mut self, fail: bool) -> Result<(), Failure> {
        let lock = if fail {
            let file = std::fs::File::open(self.folder.path().join("drafts.lock")).unwrap();
            file.try_lock().unwrap();
            Some(file)
        } else {
            None
        };
        let w = &mut self.window;
        // A superseded worker can still be queued ahead of the live one.
        while w.workers.deliver(Lane::Storage) {}
        drop(lock);
        w.tick();
        self.pending = false;
        self.failed = fail;
        if !fail {
            self.saved = self.edits;
        }
        if self.quitting {
            check("resume", w.rt.state.ops.quit == Exit::Ready, true)?;
            check(
                "quit-request",
                w.rt.core_mut().take_quit_consent().is_some(),
                true,
            )?;
            self.quit()?;
        }
        Ok(())
    }

    fn verify(&self) -> Result<(), Failure> {
        let s = &self.window.rt.state;
        let disk = Session::open(self.folder.path()).unwrap().1;
        check(
            "saved-count",
            disk.len(),
            self.saved.iter().flatten().count(),
        )?;
        check(
            "draft-count",
            s.editor.history.pending().len(),
            self.edits.iter().flatten().count(),
        )?;
        check("autosave", s.editor.saving(), self.pending)?;
        check(
            "storage-error",
            s.editor.storage_error.is_some(),
            self.failed,
        )?;
        check(
            "confirm",
            s.editor.confirm_exit,
            self.quitting && !self.pending,
        )?;
        check("rows", s.library.rows.len(), 2)?;
        for (i, row) in s.library.rows.iter().enumerate() {
            let saved = disk
                .get(&row.path)
                .map(|d| d.patch.fields["TITLE"][0].as_str());
            check("saved-title", saved, self.saved[i])?;
            let original = row.track.as_ref().unwrap().get("TITLE");
            check(
                "visible-title",
                row.shown().unwrap().get("TITLE"),
                self.edits[i].unwrap_or(original),
            )?;
        }
        Ok(())
    }
}

impl Model for Drafts {
    const ID: &'static str = "drafts";
    const DESCRIPTION: &'static str = "Edit while autosave is delayed or blocked, quit and reopen";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut model = Self {
            window: Window::new(Vec::new()),
            folder: tempfile::tempdir().unwrap(),
            edits: [None; 2],
            saved: [None; 2],
            pending: false,
            failed: false,
            quitting: false,
        };
        model.reopen();
        model.verify()?;
        Ok(model)
    }

    fn choices(s: &Value) -> Vec<Action> {
        use Action::*;
        if s["quitting"] == true {
            return if s["pending"] == true {
                vec![Write, Locked]
            } else {
                vec![Stay, Retry, Abandon]
            };
        }
        let mut moves = vec![First, Second, TypeAndQuit];
        if s["pending"] == true {
            moves.extend([Write, Locked]);
        }
        if s["edits"] != json!([null, null]) {
            moves.push(Discard);
        }
        if s["pending"] == true || s["failed"] == true || s["saved"] != json!([null, null]) {
            moves.extend([Quit, Restart]);
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.window;
        match action {
            First | Second | TypeAndQuit => {
                let i = usize::from(matches!(action, Second));
                // Keep editing can return focus to a text field. Select a row
                // explicitly rather than sending navigation to that field.
                w.click(&format!("track-{i}"))?;
                check("active-track", w.rt.state.library.active, Some(i))?;
                let title = if self.edits[i] == Some("潮") {
                    "Lumière"
                } else {
                    "潮"
                };
                self.edits[i] = Some(title);
                self.pending = true;
                if matches!(action, TypeAndQuit) {
                    // Let the platform request overtake the last keystroke.
                    w.click("tag-TITLE")?;
                    w.rt.key(KeyEvent::from(Key::Command('a')));
                    w.rt.key(KeyEvent::from(Key::Text(title.into())));
                    self.quit()?;
                } else {
                    w.replace("tag-TITLE", title)?;
                    let s = &w.rt.state;
                    let field = &s.editor.fields[s.editor.field("TITLE").unwrap()];
                    check(
                        "applied",
                        (field.last.as_str(), s.library.track().unwrap().get("TITLE")),
                        (title, title),
                    )?;
                }
            }
            Discard => {
                w.click("drafts-page")?;
                w.click("discard-draft-0")?;
                w.key(Key::Escape);
                let first = self.edits.iter().position(Option::is_some).unwrap();
                self.edits[first] = None;
                self.pending = true;
            }
            Write | Locked => self.deliver(matches!(action, Locked))?,
            Quit => self.quit()?,
            Stay => {
                w.click("draft-stay")?;
                check(
                    "cancel",
                    w.rt.core_mut().take_quit_consent().is_some(),
                    true,
                )?;
                self.quitting = false;
            }
            Retry => {
                w.click("draft-retry")?;
                check("retry", w.rt.core_mut().take_quit_consent().is_some(), true)?;
                self.failed = false;
                self.saved = self.edits;
                self.quit()?;
            }
            Abandon => {
                w.click("draft-abandon")?;
                check(
                    "abandon",
                    w.rt.take_shell_request(),
                    Some(rune::Shell::Quit),
                )?;
                self.failed = false;
                self.quit()?;
            }
            // Drop this instance before the next write, as after a crash.
            Restart => self.reopen(),
        }
        self.verify()
    }

    fn observe(&self) -> Value {
        json!({"edits":self.edits, "saved":self.saved, "pending":self.pending,
            "failed": self.failed, "quitting":self.quitting})
    }
}
