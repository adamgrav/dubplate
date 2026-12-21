//! Session entry points. Opening files or restoring retained originals always
//! goes through the normal library and review code paths.
use crate::{
    State,
    jobs::{Job, Lane},
    operations::Page,
};
use dubplate_engine::save;
use rune::Tx;

impl State {
    pub fn startup(&mut self, tx: &mut Tx) {
        self.schedule_check(tx);
        if let Some(base) = self.ops.base.clone() {
            self.ops.notice_job = Some(Job::launch(Lane::Storage, &self.wake, move |out| {
                out.send(save::latest_interruption(&base).map_err(|e| format!("{e:#}")));
            }));
        }
        if !self.started {
            if self.prefs.resume && !self.prefs.recent.is_empty() {
                self.reopen(tx);
            } else {
                self.demo(tx);
            }
        }
    }
    pub fn reopen(&mut self, tx: &mut Tx) {
        if let Some(folder) = self.prefs.recent.first().cloned() {
            self.open(vec![folder], false, tx);
        } else {
            self.status = "No recent folders".into();
        }
    }
    pub fn help(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.poll_edits();
        self.transport.pause();
        self.end_comparison(tx);
        self.exit_review(tx);
        self.ops.page = Page::Help;
        tx.scroll_to_instant("help-scroll", 0., 0.);
        tx.instant();
    }
    pub fn drafts_page(&mut self, tx: &mut Tx) {
        if self.ops.writing {
            return;
        }
        self.transport.pause();
        self.poll_edits();
        self.end_comparison(tx);
        self.exit_review(tx);
        self.ops.page = Page::Drafts;
        self.refresh_drafts();
        tx.scroll_to_instant("draft-scroll", 0., 0.);
        tx.instant();
    }
    pub fn refresh_drafts(&mut self) {
        self.ops.draft_paths = self.editor.history.pending().keys().cloned().collect();
    }
    pub fn draft_history(&mut self, redo: bool, tx: &mut Tx) {
        self.history(redo, tx);
        self.refresh_drafts();
    }
    pub fn poll_notice(&mut self) -> bool {
        let events = Job::drain(&mut self.ops.notice_job, 2);
        let changed = !events.is_empty();
        for event in events {
            match event {
                Ok(Some(name)) if self.prefs.reviewed.as_ref() != Some(&name) => {
                    self.ops.interrupted = Some(name)
                }
                Ok(_) => {}
                Err(message) => self.status = format!("Cannot read recovery log: {message}"),
            }
        }
        changed
    }
}
