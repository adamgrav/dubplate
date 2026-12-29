use super::*;
use crate::{jobs::Lane, queue::Status};
use dubplate_engine::convert::Format;

pub(super) struct Conversion {
    window: Window,
    dest: tempfile::TempDir,
    format: Format,
    folder: bool,
    template: String,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    AlbumTree,
    Originals,
    Duplicate,
    Opus,
    Mp3,
    Wav,
    Choose,
    Deliver,
    AllowOnce,
    Start,
    StopBeforeRun,
    Retry,
    Reset,
}

impl Model for Conversion {
    const ID: &'static str = "conversion";
    const DESCRIPTION: &'static str =
        "Refresh stale previews, require an output folder and stop before encoding";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut window = Window::new(samples());
        window.key(Key::Command('a'));
        window.key(Key::Command('e'));
        Ok(Self {
            window,
            dest: tempfile::tempdir().unwrap(),
            format: Format::Aac,
            folder: false,
            template: "{filename}".into(),
        })
    }

    fn choices(s: &Value) -> Vec<Action> {
        use Action::*;
        if s["running"] == true {
            return vec![StopBeforeRun];
        }
        if s["finished"] == true {
            return vec![Reset, Retry];
        }
        let mut moves = vec![AlbumTree, Originals, Duplicate, Opus, Mp3, Wav, Choose];
        if s["planning"] == true {
            moves.push(Deliver);
        }
        if s["blocked"] == true {
            moves.push(AllowOnce);
        } else if s["ready"] == true {
            moves.push(Start);
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.window;
        match action {
            AlbumTree => {
                self.template = "{albumartist}/{album}/{track:02} - {title}".into();
                w.click("album-tree")?;
            }
            Originals => {
                self.template = "{filename}".into();
                w.click("original")?;
            }
            Duplicate => {
                self.template = "{album}".into();
                w.replace("pattern", &self.template)?;
            }
            Opus | Mp3 | Wav => {
                self.format = match action {
                    Opus => Format::Opus,
                    Mp3 => Format::Mp3,
                    _ => Format::Wav,
                };
                w.click("format")?;
                w.rt.resolve_popup(Some(self.format.label())).unwrap();
                w.tick();
            }
            Choose => {
                w.click("destination")?;
                w.rt.resolve_file_dialog(Some(self.dest.path().to_path_buf()))
                    .unwrap();
                w.tick();
                self.folder = true;
            }
            Deliver => {
                check("preview-job", w.workers.deliver(Lane::Preview), true)?;
                w.tick();
                check("plan-delivered", w.rt.state.queue.busy(), false)?;
            }
            AllowOnce => w.click("allow-lossless-once")?,
            Start => w.click("start-queue")?,
            StopBeforeRun => {
                w.click("stop-convert")?;
                w.workers.deliver(Lane::Conversion);
                w.tick();
            }
            Retry => w.click("retry-queue")?,
            Reset => w.click("again")?,
        }
        let s = &w.rt.state;
        let q = &s.queue;
        check("format", s.prefs.encoding.format, self.format)?;
        check("template", &q.pattern.text, &self.template)?;
        check("destination", q.folder.is_some(), self.folder)?;
        check("no-output", self.dest.path().read_dir().unwrap().count(), 0)?;
        if matches!(action, Start | Retry) {
            check("starts", q.running, true)?;
        }
        if q.running || q.finished {
            check("validated-only", q.plan.is_some() && self.folder, true)?;
        }
        if q.finished {
            check("intentional-stop", q.error.is_none(), true)?;
            check(
                "cancelled",
                q.statuses.iter().all(|v| matches!(v, Status::Cancelled)),
                true,
            )?;
        }
        if q.busy() && !q.running {
            check("no-stale-preview", q.tasks().len(), 0)?;
        } else if self.template == "{album}" {
            check(
                "duplicates-rejected",
                q.plan.is_none() && q.error.is_some(),
                true,
            )?;
        } else {
            check("plan-after-checks", q.plan.is_some(), self.folder)?;
            check("all-files", q.tasks().len(), 5)?;
            for (i, t) in q.tasks().iter().enumerate() {
                let name = if self.template == "{filename}" {
                    format!("{:02}", i + 1)
                } else {
                    format!(
                        "North Pier/Tidal Studies/{:02} - {}",
                        i + 1,
                        t.item.track.title()
                    )
                };
                let expected = format!("{name}.{}", self.format.extension());
                check("latest-name", t.target.ends_with(&expected), true)?;
                check("relative-preview", t.target.is_absolute(), self.folder)?;
            }
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let q = &self.window.rt.state.queue;
        json!({"planning":q.busy() && !q.running, "ready":q.plan.is_some(), "blocked":q.plan.as_ref().is_some_and(|p| p.needs_lossless_override()),
            "format":self.format, "template":self.template, "folder":self.folder,
            "running":q.running, "finished":q.finished, "count":q.tasks().len()})
    }
}
