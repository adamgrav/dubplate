//! Dubplate native desktop.
#![forbid(unsafe_code)]
// Keep a release build from opening a console window beside the app.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
mod artwork;
mod batch;
mod browser;
mod difference;
mod editor;
mod fields;
mod inspect;
mod jobs;
mod library;
mod operations;
mod output;
mod prefs;
mod queue;
#[cfg(any(test, feature = "snapshots"))]
mod scenes;
mod scope;
mod self_check;
mod session;
#[cfg(test)]
mod simulate;
#[cfg(test)]
mod tests;
mod transport;
mod ui;
mod update;
#[cfg(feature = "window-bench")]
mod window_bench;
use inspect::Inspect;
use jobs::Job;
use library::{Found, Library};
use prefs::Settings;
use rune::{
    App, AppSpec, FileDialogOptions, Key, KeyEvent, MenuItem, PopupItem, PopupMenu, Shortcut,
    TextEdit, Tx, Waker,
};
use scope::Scope;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    #[default]
    Split,
    Spectrum,
    Table,
}

pub struct State {
    pub library: Library,
    pub browser: browser::Browser,
    pub queue: queue::Queue,
    pub ops: operations::Operations,
    pub batch: batch::Batch,
    pub artwork: artwork::Artwork,
    pub editor: editor::Editor,
    pub prefs: Settings,
    pub inspect: Inspect,
    pub scope: Scope,
    pub transport: transport::Transport,
    pub updates: update::Updates,
    pub search: TextEdit,
    pub status: String,
    /// Said in the status line of the first album that opens.
    notice: Option<String>,
    pub wake: Waker,
    pub drag_over: bool,
    pub layout: Layout,
    #[cfg(feature = "window-bench")]
    measure_scroll: Option<std::time::Instant>,

    pub started: bool,
    pub ephemeral: bool,
}
impl Default for State {
    fn default() -> Self {
        Self {
            library: Library::default(),
            browser: browser::Browser::default(),
            queue: queue::Queue::default(),
            ops: operations::Operations::default(),
            batch: batch::Batch::default(),
            artwork: artwork::Artwork::default(),
            editor: editor::Editor::default(),
            prefs: Settings::default(),
            inspect: Inspect::default(),
            scope: Scope::default(),
            transport: Default::default(),
            updates: Default::default(),
            search: TextEdit::new(""),
            status: String::new(),
            notice: None,
            wake: std::sync::Arc::new(|| {}),
            drag_over: false,
            layout: Layout::Split,
            #[cfg(feature = "window-bench")]
            measure_scroll: None,
            started: false,
            ephemeral: true,
        }
    }
}
impl State {
    fn boot() -> Self {
        let (prefs, notice) = Settings::load();
        Self {
            prefs,
            notice,
            ops: operations::Operations::setup(),
            editor: editor::Editor::load(),
            ephemeral: false,
            ..Self::default()
        }
    }
    fn ready_to_leave(&mut self, tx: &mut Tx) -> bool {
        self.poll_edits();
        self.transport.pause();
        // A native close can overtake queued text events. Keep the editor
        // mounted through the next frame before requesting consent again.
        let resumed = std::mem::take(&mut self.ops.quit) == operations::Exit::Ready;
        let editing = tx
            .focused()
            .is_some_and(|k| k.starts_with("tag-") || k == "inline");
        if (!resumed && editing)
            || self.ops.writing
            || self.queue.running
            || self.artwork.pending()
            || self.editor.saving()
        {
            if self.queue.running {
                self.queue.stop();
            }
            if self.ops.writing {
                self.ops.cancel();
            }
            self.ops.quit = operations::Exit::Waiting;
            tx.wake_after(std::time::Duration::ZERO);
            return false;
        }
        if self.editor.safe_to_close() {
            return true;
        }
        self.drafts_page(tx);
        self.editor.confirm_exit = true;
        false
    }
    fn persist(&self) {
        if !self.ephemeral {
            self.prefs.save()
        }
    }
    fn open(&mut self, paths: Vec<PathBuf>, demo: bool, tx: &mut Tx) {
        if paths.is_empty() || self.ops.writing {
            return;
        }
        self.poll_edits();
        self.transport = Default::default();
        self.exit_review(tx);
        self.queue.cancel_validation();
        self.artwork.cancel_imports();
        self.scope.conversion = None;
        self.started = true;
        self.inspect = Inspect::default();
        self.scope.range = None;
        self.scope.reference = None;
        self.scope.difference = None;
        self.search = TextEdit::new("");
        self.batch.active = false;
        self.batch.invalidate();
        self.status = self.notice.take().unwrap_or_default();
        if self
            .browser
            .show(&paths, demo, self.prefs.folders_only, &self.wake)
        {
            tx.scroll_to_instant("file-tree", 0., 0.);
        }
        if !demo
            && let Some(folder) = &self.browser.current
            && (paths.len() == 1 || *folder != library::samples())
        {
            self.prefs.remember(folder.clone());
        }
        self.editor.bind(&Library::default(), true);
        self.library
            .open(paths, self.prefs.recursive, demo, &self.wake);
        tx.scroll_to_instant("viewport", 0., 0.);
        tx.instant();
    }
    fn reload(&mut self, tx: &mut Tx) {
        if self.ops.writing || self.library.roots.is_empty() {
            return;
        }
        // A reload that is still running has not brought its selection back yet.
        let selection = self
            .library
            .restore
            .take()
            .unwrap_or_else(|| self.library.selection());
        let query = self.search.text.clone();
        let sort = self.library.sort;
        self.open(self.library.roots.clone(), self.library.demo, tx);
        self.browser.refresh(&self.wake);
        self.library.restore = Some(selection);
        self.library.sort = sort;
        self.library.query = query.clone();
        self.search = TextEdit::new(&query);
    }
    /// Windows has no dialog for both files and folders, so its buttons ask which.
    pub fn choose_near(&mut self, button: &'static str, tx: &mut Tx) {
        if !cfg!(windows) {
            return self.choose(tx);
        }
        let menu = PopupMenu::new()
            .item(PopupItem::new("folder", "Open Folder…"))
            .item(PopupItem::new("files", "Open Files…"));
        tx.popup_menu(menu, button, |s: &mut State, pick, tx| match pick {
            Some("folder") => s.choose(tx),
            Some("files") => s.choose_files(tx),
            _ => {}
        });
    }
    fn choose(&mut self, tx: &mut Tx) {
        if !cfg!(windows) {
            return self.choose_files(tx);
        }
        let options = FileDialogOptions {
            title: "Open folders".into(),
            ..Default::default()
        };
        tx.open_folders(options, State::chosen);
    }
    fn choose_files(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: if cfg!(windows) {
                "Open audio files"
            } else {
                "Open audio files or folders"
            }
            .into(),
            allow_directories: !cfg!(windows),
            ..Default::default()
        };
        tx.open_files(options, State::chosen);
    }
    fn chosen(&mut self, result: rune::FileDialogFilesResult, tx: &mut Tx) {
        match result {
            Ok(Some(paths)) => self.open(paths, false, tx),
            Ok(None) => {}
            Err(e) => self.status = e.to_string(),
        }
    }
    fn demo(&mut self, tx: &mut Tx) {
        self.open(vec![library::samples()], true, tx);
    }
    fn analyze(&mut self) {
        let request = self.scope.request(&self.prefs);
        self.scope.pointer = None;
        if let Some(r) = &mut self.scope.reference {
            r.view.start(&r.track, request, &self.wake);
        }
        if let Some(t) = self
            .scope
            .conversion
            .as_ref()
            .map(|c| &c.output)
            .or_else(|| self.library.track())
        {
            self.inspect.start(t, request, &self.wake);
        } else {
            self.inspect = Inspect::default();
        }
        if self.scope.visible_difference().is_some() {
            self.start_difference();
        } else {
            self.scope.difference = None;
        }
        self.align();
    }
    fn refresh(&mut self) {
        self.library.prioritize(&self.wake);
        self.editor.bind(&self.library, false);
        if self.scope.conversion.is_some() {
            return;
        }
        if self.library.track().map(|t| &t.path) != self.inspect.path.as_ref() {
            self.transport = Default::default();
            self.scope.difference = None;
            if self.scope.reference.is_none() {
                self.scope.range = None;
            } else if self.fit_selection() {
                return; // the new range already restarted both analyses
            }
            self.scope.pointer = None;
            if let Some(t) = self.library.track() {
                self.inspect
                    .start(t, self.scope.request(&self.prefs), &self.wake);
            } else {
                self.inspect = Inspect::default();
            }
            self.align();
        }
    }
    fn select(&mut self, i: usize, tx: &mut Tx) {
        self.select_in(i, None, tx);
    }
    fn select_in(&mut self, i: usize, order: Option<&[usize]>, tx: &mut Tx) {
        self.editor.inline = None;
        self.library
            .select_in(i, tx.mods().shift, tx.mods().cmd, order);
        self.reveal_current(tx);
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
            self.reveal_current(tx);
            self.refresh();
        }
    }
    fn cancel(&mut self) {
        if self.library.scan.take().is_some() {
            self.library.cancelled = true;
            if self.library.sort.is_some() {
                self.library.rebuild();
            }
            self.library.finish_reload();
            self.library.stop_priority();
            self.refresh();
            self.status =
                ui::keys("Scan stopped. Select a track to read it or press ⌘R to reload all.")
                    .into();
        } else {
            self.library.stop_priority();
        }
        self.scope.cancel();
        self.inspect.cancel();
    }
    fn switch_layout(&mut self, layout: Layout, tx: &mut Tx) {
        if self.scope.conversion.is_some() {
            if layout == Layout::Spectrum {
                return;
            }
            self.end_comparison(tx);
        }
        self.poll_edits();
        self.editor.inline = None;
        self.batch.active = false;
        self.batch.invalidate();
        self.layout = layout;
        tx.blur();
        tx.instant();
    }
    fn key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if self.ops.page == operations::Page::Drafts && ev.key == Key::Command('z') {
            self.draft_history(ev.mods.shift, tx);
            return true;
        }
        if self.ops.page != operations::Page::Library {
            if ev.key == Key::Escape {
                if self.ops.page == operations::Page::Convert && self.queue.preset_edit.is_some() {
                    self.cancel_preset_edit(tx);
                } else if self.ops.writing {
                    self.ops.cancel()
                } else {
                    self.exit_review(tx);
                }
            }
            return true;
        }
        if self.scope.conversion.is_some() {
            match &ev.key {
                Key::Escape => {
                    self.end_comparison(tx);
                    return true;
                }
                Key::Left
                | Key::Right
                | Key::Text(_)
                | Key::Command(
                    'l' | '\\' | 'b' | 'e' | '=' | '+' | '-' | '0' | '1' | '2' | '3' | 'o',
                ) => {}
                _ => return true,
            }
        }
        match ev.key {
            Key::Text(ref t) if t == " " => self.play_pause(tx),
            Key::Command('l') => self.toggle_loop(),
            Key::Command('\\') => self.switch_source(),
            Key::Left | Key::Right if ev.mods.cmd && !ev.mods.alt && !ev.mods.shift => {
                self.skip_track(ev.key == Key::Right, tx)
            }
            Key::Left | Key::Right if ev.mods == rune::Mods::SHIFT => {
                self.pan(if ev.key == Key::Right { 1. } else { -1. })
            }
            Key::Left | Key::Right if ev.mods == rune::Mods::NONE => {
                self.seek(self.transport.position + if ev.key == Key::Right { 5. } else { -5. });
                tx.instant();
            }
            Key::Command('e') if ev.mods.shift => self.export_plot(tx),
            Key::Command('e') => self.show_queue(tx),
            Key::Command('d') if ev.mods.shift => self.demo(tx),
            Key::Command('/') => self.help(tx),
            Key::Command('s') if ev.mods.shift => self.drafts_page(tx),
            Key::Command('s') => self.show_review(tx),
            Key::Command('h') if ev.mods.shift => self.history_page(tx),
            Key::Command('=') | Key::Command('+') => self.zoom(0.5),
            Key::Command('-') => self.zoom(2.),
            Key::Command('0') => self.reset_scope(),
            Key::Command('b') => self.compare(tx),
            Key::Command('j') => self.batch_open(tx),
            Key::Escape if self.artwork.adjustment.is_some() => {
                self.cancel_adjustment();
                tx.instant();
            }
            Key::Escape if self.batch.active => self.batch_open(tx),
            Key::Command('o') if ev.mods.shift => self.reopen(tx),
            Key::Command('o') => self.choose(tx),
            Key::Command('r') => self.reload(tx),
            Key::Command('f') => tx.focus("search", true),
            Key::Command('c') => self.copy_table(tx),
            Key::Command('a') => {
                self.library.select_all();
                self.refresh();
            }
            Key::Command('z') => self.history(ev.mods.shift, tx),
            Key::Enter | Key::Function(2) if self.editor.inline.is_none() => {
                if let Some(i) = self.library.active {
                    if self.layout == Layout::Spectrum {
                        self.layout = Layout::Split;
                    }
                    let first = self.prefs.columns.iter().find_map(|c| c.tag());
                    let key = if self.prefs.columns.contains(&library::Column::Title) {
                        Some("TITLE")
                    } else {
                        first
                    };
                    if let Some(key) = key {
                        self.inline(i, key, tx);
                    } else {
                        self.prefs.show_inspector = true;
                        self.editor.tab = editor::Tab::Tags;
                        tx.focus_when_shown("tag-TITLE", true);
                        tx.instant();
                    }
                }
            }
            Key::Command('1') => self.switch_layout(Layout::Split, tx),
            Key::Command('2') => self.switch_layout(Layout::Spectrum, tx),
            Key::Command('3') => self.switch_layout(Layout::Table, tx),
            Key::Up if ev.mods.cmd => self.parent_folder(tx),
            Key::Up => self.step(-1, ev.mods.shift, tx),
            Key::Down => self.step(1, ev.mods.shift, tx),
            Key::Home => self.step(isize::MIN, ev.mods.shift, tx),
            Key::End => self.step(isize::MAX, ev.mods.shift, tx),
            Key::Escape => {
                if self.editor.inline.take().is_some() {
                    tx.blur();
                } else if !self.library.query.is_empty() {
                    self.search = TextEdit::new("");
                } else {
                    self.cancel()
                }
            }
            _ => return false,
        }
        true
    }
    fn poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        #[cfg(feature = "window-bench")]
        if let Some(start) = self.measure_scroll {
            window_bench::scroll(start, tx);
        }
        let mut changed = false;
        let scanning = self.library.scan.is_some();
        let mut updates = Job::drain(&mut self.library.priority, 2);
        updates.extend(Job::drain(&mut self.library.scan, 32));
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
                            self.library.rows[index].sync(&mut self.editor.history);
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
            if let Some(path) = &self.library.jump {
                if let Some(&i) = self.library.index.get(path) {
                    self.library.select(i, false, false);
                    tx.scroll_to_instant(
                        "viewport",
                        0.,
                        i.saturating_sub(2) as f32 * ui::ROW_HEIGHT,
                    );
                } else if self.library.scan.is_none() {
                    self.library.jump = None;
                    self.status =
                        "The selected file is no longer available. Reload the folder.".into();
                }
            }
            if self.library.scan.is_none()
                && let Some(n) = self.library.finish_reload()
            {
                tx.scroll_to_instant("viewport", 0., n.saturating_sub(1) as f32 * ui::ROW_HEIGHT);
            }
            changed = true;
        }
        if self.search.text != self.library.query {
            self.library.restore = None;
            self.library.query = self.search.text.clone();
            self.library.rebuild();
            tx.scroll_to_instant("viewport", 0., 0.);
            changed = true;
        }
        if changed {
            self.refresh();
        }
        changed |= self.browser.poll(self.prefs.folders_only, tx);
        changed |= self.poll_notice();
        changed |= self.poll_transport();
        changed |= self.poll_edits();
        changed |= self.poll_scope(now);
        if let Some(wait) = self.reveal_wake(now) {
            tx.wake_after(std::time::Duration::from_secs_f64(wait));
        }
        if self.scope.conversion.is_none() {
            changed |= self.poll_art();
        }
        changed |= self.poll_batch();
        changed |= self.poll_queue(tx);
        changed |= self.poll_ops(tx);
        changed |= self.poll_updates(tx);
        if changed {
            tx.instant();
        }
        // Outside the instant commit, so the toast can slide away.
        changed | self.poll_toast(tx)
    }
}

fn menu(name: &str, key: &str, shortcut: &str, action: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    MenuItem::new(name, action)
        .id(key)
        .menu("File")
        .key_equivalent(shortcut.parse::<Shortcut>().unwrap())
}

fn about(s: &mut State, _: &mut Tx) {
    if let Err(error) = rune::AboutPanel::new()
        .name("Dubplate")
        .version(env!("CARGO_PKG_VERSION"))
        .build("")
        .copyright("© 2026 Dubplate contributors")
        .credits("MIT License · Built with Rune.\nUses FFmpeg under LGPL 2.1 or later.\nHelp → Licenses & Acknowledgements")
        .icon(include_bytes!("../assets/icons/icon.png").as_slice())
        .show()
    {
        s.status = error;
    }
}

/// The generated notices for this specific build, once it is packaged.
pub fn notices() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let folder = exe.parent()?;
    let dir = if cfg!(target_os = "macos") {
        folder
            .ends_with("Contents/MacOS")
            .then(|| folder.with_file_name("Resources/Notices"))?
    } else {
        folder.join("Notices")
    };
    dir.is_dir().then_some(dir)
}

pub fn licenses(s: &mut State, tx: &mut Tx) {
    let path = if let Some(dir) = notices() {
        dir.join("Dubplate-LICENSE.txt")
    } else {
        // The local build has its own license beside samples.
        let samples = library::samples();
        let Some(root) = samples.parent() else { return };
        root.join("LICENSE")
    };
    if let Err(error) = tx.reveal_path(&path) {
        s.status = error.to_string();
    }
}

fn app() -> App<State> {
    let spec = AppSpec {
        min_size: Some((970., 660.)),
        setup: Some(|s: &mut State, wake| s.wake = wake),
        poll: Some(State::poll),
        on_key: Some(State::key),
        #[cfg(feature = "snapshots")]
        scenes: scenes::ALL,
        ..AppSpec::new("Dubplate", (1280., 820.), State::boot, ui::view)
    };
    let app = App::new(spec)
        .titlebar(rune::Titlebar::new(ui::TOOLBAR_HEIGHT))
        .menu_item(MenuItem::new("Check for Updates…", State::check_updates).id("check-updates"))
        .menu_item(MenuItem::about("About Dubplate", about).id("about"))
        .menu_item(menu(
            "Open Files or Folder…",
            "open",
            "mod+o",
            State::choose,
        ))
        .menu_item(menu("Reload Files", "reload", "mod+r", State::reload))
        .menu_item(menu(
            "Reopen Last Folder",
            "reopen",
            "mod+shift+o",
            State::reopen,
        ))
        .menu_item(menu(
            "Unsaved Drafts…",
            "all-drafts",
            "mod+shift+s",
            State::drafts_page,
        ))
        .menu_item(menu("Open Demo Album", "demo", "mod+shift+d", State::demo))
        .menu_item(menu(
            "Export Spectrogram…",
            "export-plot",
            "mod+shift+e",
            State::export_plot,
        ))
        .menu_item(menu(
            "Review Changes…",
            "review",
            "mod+s",
            State::show_review,
        ))
        .menu_item(menu(
            "History & Recovery…",
            "recovery",
            "mod+shift+h",
            State::history_page,
        ))
        .menu_item(menu(
            "Convert Audio…",
            "convert-menu",
            "mod+e",
            State::show_queue,
        ))
        .menu_item(
            MenuItem::new("Dubplate Help", State::help)
                .id("guide")
                .menu("Help")
                .key_equivalent("mod+/".parse::<Shortcut>().unwrap()),
        )
        .menu_item(
            MenuItem::new("Licenses & Acknowledgements", licenses)
                .id("licenses")
                .menu("Help"),
        )
        .on_open_files(|s, paths, tx| s.open(paths.to_vec(), false, tx))
        .on_quit_request(|s, tx| {
            if s.updates.restarting {
                return s.quit_for_update(tx);
            }
            if s.ready_to_leave(tx) {
                rune::QuitResponse::Quit
            } else {
                rune::QuitResponse::Defer
            }
        })
        .on_close_request(|s, tx| {
            if !s.ready_to_leave(tx) {
                return rune::CloseResponse::Defer;
            }
            s.persist();
            rune::CloseResponse::Close
        })
        .on_quit(|s, _| {
            s.transport.pause();
            s.persist();
            s.editor.flush();
        });
    let handle = app.handle();
    app.on_ready(move |_| handle.update(State::startup))
}

fn main() {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--apply-update")) {
        update::supervise();
    }

    #[cfg(windows)]
    update::launch();

    #[cfg(not(feature = "snapshots"))]
    if std::env::args_os().skip(1).any(|flag| {
        matches!(
            flag.to_str(),
            Some("--scene" | "--snap" | "--list-scenes" | "--tree")
        )
    }) {
        eprintln!("Use just snapshot or just ui-gallery for Rune captures.");
        std::process::exit(2);
    }
    #[cfg(not(feature = "window-bench"))]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|flag| flag == "--measure-window")
    {
        eprintln!("Use just bench-window to run the window benchmark.");
        std::process::exit(2);
    }
    #[cfg(feature = "window-bench")]
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--measure-window")
    {
        return window_bench::run(std::time::Instant::now());
    }
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--self-check")
    {
        if let Err(e) = self_check::check() {
            eprintln!("Dubplate self-check failed: {e:#}");
            std::process::exit(1);
        }
        return;
    }
    // The first icon that build.rs embeds, for the window and taskbar.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    app().run()
}
