//! Dubplate native desktop.
#![forbid(unsafe_code)]
mod inspect;
mod jobs;
mod library;
mod prefs;
#[cfg(test)]
mod tests;
mod ui;
use dubplate_engine::analysis::Request;
use inspect::Inspect;
use jobs::Job;
use library::{Found, Library};
use prefs::Settings;
use rune::{
    App, AppSpec, FileDialogOptions, Key, KeyEvent, MenuItem, Shortcut, TextEdit, Tx, Waker,
};
use std::path::PathBuf;

pub struct State {
    pub library: Library,
    pub prefs: Settings,
    pub inspect: Inspect,
    pub search: TextEdit,
    pub status: String,
    pub wake: Waker,
    pub drag_over: bool,
    pub chart_only: bool,
    pub table_only: bool,

    pub started: bool,
    pub ephemeral: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            library: Library::default(),
            prefs: Settings::default(),
            inspect: Inspect::default(),
            search: TextEdit::new(""),
            status: String::new(),
            wake: std::sync::Arc::new(|| {}),
            drag_over: false,
            chart_only: false,
            table_only: false,
            started: false,
            ephemeral: true,
        }
    }
}
impl State {
    fn boot() -> Self {
        Self {
            prefs: Settings::load(),
            ephemeral: false,
            ..Self::default()
        }
    }
    fn persist(&self) {
        if !self.ephemeral {
            self.prefs.save()
        }
    }
    fn open(&mut self, paths: Vec<PathBuf>, demo: bool, tx: &mut Tx) {
        if paths.is_empty() {
            return;
        }
        self.started = true;
        self.inspect = Inspect::default();
        self.search = TextEdit::new("");
        self.status.clear();
        if !demo && let Some(p) = paths.first() {
            let folder = if p.is_dir() {
                Some(p.as_path())
            } else {
                p.parent()
            };
            if let Some(folder) = folder {
                self.prefs.remember(folder.into());
            }
        }
        self.library
            .open(paths, self.prefs.recursive, demo, &self.wake);
        tx.scroll_to_instant("viewport", 0., 0.);
        tx.instant();
    }
    fn choose(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Open audio files or folders".into(),
            allow_directories: true,
            ..Default::default()
        };
        tx.open_files(options, |s: &mut State, result, tx| match result {
            Ok(Some(paths)) => s.open(paths, false, tx),
            Ok(None) => {}
            Err(e) => s.status = e.to_string(),
        });
    }
    fn demo(&mut self, tx: &mut Tx) {
        self.open(vec![library::samples()], true, tx);
    }
    fn analyze(&mut self) {
        if let Some(t) = self.library.track() {
            let request = Request {
                fft: self.prefs.fft,
                channel: self.prefs.channel,
                ..Request::default()
            };
            self.inspect.start(t, request, &self.wake);
        } else {
            self.inspect = Inspect::default();
        }
    }
    fn refresh(&mut self) {
        if self.library.track().map(|t| &t.path) != self.inspect.path.as_ref() {
            self.analyze();
        }
    }
    fn select(&mut self, i: usize, tx: &mut Tx) {
        self.library.select(i, tx.mods().shift, tx.mods().cmd);
        self.refresh();
        tx.instant();
    }
    fn step(&mut self, by: isize, range: bool, tx: &mut Tx) {
        if let Some(pos) = self.library.step(by, range) {
            let i = self.library.order[pos];
            if by.unsigned_abs() > 4 {
                tx.scroll_to_instant(
                    "viewport",
                    0.,
                    pos.saturating_sub(1) as f32 * ui::ROW_HEIGHT,
                );
            }
            tx.scroll_into_view(format!("track-{i}"));
            self.refresh();
        }
    }
    fn cancel(&mut self) {
        if self.library.scan.take().is_some() {
            self.status = "Scan cancelled. Reopen to finish reading tags.".into();
        }
        self.inspect.cancel();
    }
    fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match ev.key {
            Key::Command('o') => self.choose(tx),
            Key::Command('f') => tx.focus("search", true),
            Key::Command('a') => self.library.select_all(),
            Key::Command('1') => {
                self.chart_only = false;
                self.table_only = false;
            }
            Key::Command('2') => {
                self.chart_only = true;
                self.table_only = false;
            }
            Key::Command('3') => {
                self.chart_only = false;
                self.table_only = true;
            }
            Key::Up => self.step(-1, ev.mods.shift, tx),
            Key::Down => self.step(1, ev.mods.shift, tx),
            Key::Home => self.step(isize::MIN, ev.mods.shift, tx),
            Key::End => self.step(isize::MAX, ev.mods.shift, tx),
            Key::Escape => {
                if !self.library.query.is_empty() {
                    self.search = TextEdit::new("");
                } else {
                    self.cancel()
                }
            }
            _ => return false,
        }
        true
    }
    fn poll(&mut self, _now: f64, tx: &mut Tx) -> bool {
        let mut changed = false;
        let scanning = self.library.scan.is_some();
        let updates = Job::drain(&mut self.library.scan, 32);
        if !updates.is_empty() || scanning && self.library.scan.is_none() {
            for update in updates {
                match update {
                    Found::Paths(batch) => {
                        for path in batch {
                            self.library.push(path);
                        }
                    }
                    Found::Tracks(batch) => {
                        for (index, track) in batch {
                            self.library.loaded(index, track);
                        }
                    }
                    Found::Error(message) => {
                        self.library.failed += 1;
                        self.status = message;
                    }
                }
            }
            if (self.library.scan.is_none() && self.library.sort.is_some())
                || !self.library.query.is_empty()
            {
                self.library.rebuild();
            }
            changed = true;
        }
        if self.search.text != self.library.query {
            self.library.query = self.search.text.clone();
            self.library.rebuild();
            tx.scroll_to_instant("viewport", 0., 0.);
            changed = true;
        }
        if changed {
            self.refresh();
        }
        changed |= self.inspect.poll(&self.prefs);
        if changed {
            tx.instant();
        }
        changed
    }
}

fn menu(name: &str, key: &str, shortcut: &str, action: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    MenuItem::new(name, action)
        .id(key)
        .menu("File")
        .key_equivalent(shortcut.parse::<Shortcut>().unwrap())
}

fn app() -> App<State> {
    let spec = AppSpec {
        min_size: Some((970., 660.)),
        setup: Some(|s: &mut State, wake| s.wake = wake),
        poll: Some(State::poll),
        on_key: Some(State::key),
        scenes: &[("album", scene)],
        ..AppSpec::new("Dubplate", (1280., 820.), State::boot, ui::view)
    };
    let app = App::new(spec)
        .menu_item(menu(
            "Open Files or Folder…",
            "open",
            "mod+o",
            State::choose,
        ))
        .menu_item(menu("Open Demo Album", "demo", "mod+shift+d", State::demo))
        .on_open_files(|s, paths, tx| s.open(paths.to_vec(), false, tx))
        .on_close_request(|s, _| {
            s.persist();
            rune::CloseResponse::Close
        })
        .on_quit(|s, _| s.persist());
    let handle = app.handle();
    app.on_ready(move |_| {
        handle.update(|s, tx| {
            if !s.started {
                s.demo(tx);
            }
        })
    })
}

fn main() {
    app().run()
}

fn scene(s: &mut State) {
    *s = State {
        started: true,
        ..State::default()
    };
    s.library.demo = true;
    let cancel = dubplate_engine::tools::Cancel::default();
    let mut paths = Vec::new();
    dubplate_engine::media::discover(&[library::samples()], false, &cancel, |entry| {
        if let Ok(p) = entry {
            paths.push(p)
        }
    });
    for (i, p) in paths.into_iter().enumerate() {
        s.library.push(p.clone());
        s.library.loaded(
            i,
            dubplate_engine::media::read(&p, &cancel).map_err(|e| e.to_string()),
        );
    }
    s.refresh();
    while s.inspect.busy() {
        s.inspect.poll(&s.prefs);
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}
