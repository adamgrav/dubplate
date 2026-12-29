use crate::{
    Layout, State,
    library::{self, COLUMNS, Column},
    prefs::Theme,
};
use rune::{
    Color, Cursor, Cx, Drag, El, Icon, Phase, PopupItem, PopupMenu, ScrollSpec, TextEdit,
    TextStyle, Tx, col, el, icon, row, text, text_input,
};
use std::borrow::Cow;
pub const TOOLBAR_HEIGHT: f32 = 59.;
const PAGE_HEADER_HEIGHT: f32 = 76.;
pub const ROW_HEIGHT: f32 = 32.;
mod art;
mod batch;
mod chart;
mod drafts;
mod fields;
mod guidance;
mod help;
mod icons;
mod operations;
mod player;
mod presets;
mod queue;
mod sidebar;
mod tags;
use icons::*;

mod theme;
mod updates;
use theme::{Browser, Palette, Panel, Paper, Player, Textured};
fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}
fn label(t: impl Into<String>, size: f32, weight: f32, ink: Color) -> El {
    text(t.into())
        .font(TextStyle::new(size, weight).tracking(if size >= 16. {
            -0.035 * size
        } else {
            -0.012 * size
        }))
        .color(ink)
        .truncate()
}
/// Write shortcuts the way the platform does: ⇧⌘S on a Mac, Ctrl+Shift+S elsewhere.
pub fn keys(text: &str) -> Cow<'_, str> {
    if cfg!(target_os = "macos") {
        Cow::Borrowed(text)
    } else {
        Cow::Owned(spelled(text))
    }
}
fn spelled(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut shift, mut command) = (false, false);
    for c in text.chars() {
        match c {
            '⇧' => shift = true,
            '⌘' => command = true,
            _ => {
                if std::mem::take(&mut command) {
                    out.push_str("Ctrl+");
                }
                if std::mem::take(&mut shift) {
                    out.push_str("Shift+");
                }
                out.push(c);
            }
        }
    }
    out
}
const SHOW_NOTICES: &str = if cfg!(target_os = "macos") {
    "Show notices in Finder"
} else {
    "Show notices in File Explorer"
};
const REVEAL_IN: &str = if cfg!(target_os = "macos") {
    "Reveal in Finder"
} else {
    "Show in File Explorer"
};
const SHOW_IN: &str = if cfg!(target_os = "macos") {
    "Show in Finder"
} else {
    "Show in File Explorer"
};
fn head(t: impl Into<String>, p: Palette) -> El {
    label(t.into().to_uppercase(), 10.5, 620., p.muted)
        .font(TextStyle::new(10.5, 620.).tracking(0.48))
}
fn spacer() -> El {
    el().grow(1.)
}
fn line(p: Palette) -> El {
    el().w_full().h(1.).fill(p.line)
}
fn click(key: &str, title: &str, p: Palette) -> El {
    row()
        .key(key)
        .label(title)
        .role("button")
        .focusable(true)
        .center()
        .gap(6.)
        .h(30.)
        .px(10.)
        .radius(6.)
        .cursor(Cursor::Pointer)
        .fill(p.control)
        .border(1., p.line)
        .hover(p.hover)
        .press(p.line)
        .focus_border(p.focus)
}
fn inactive(key: &str, title: &str, p: Palette) -> El {
    row()
        .key(key)
        .label(title)
        .role("button")
        .disabled(true)
        .center()
        .h(30.)
        .px(10.)
        .radius(6.)
        .fill(p.sub)
        .border(1., p.line)
        .child(label(title, 12., 530., p.muted))
}
fn button(key: &str, title: &str, p: Palette) -> El {
    click(key, title, p).child(label(title, 12., 550., p.ink))
}
fn menu_button(key: &str, value: &str, p: Palette) -> El {
    button(key, value, p)
        .gap(4.)
        .child(icon(&CHEVRON_DOWN, 11.).color(p.ink))
}
fn symbol(key: &str, title: &str, ic: &'static Icon, p: Palette) -> El {
    let title = &*keys(title);
    click(key, title, p)
        .w(30.)
        .px(0.)
        .fill(Color::TRANSPARENT)
        .border(0., p.line)
        .help(title)
        .child(icon(ic, 16.).color(p.ink))
}
fn pill(key: &str, title: &str, selected: bool, p: Palette) -> El {
    let b = click(key, title, p)
        .a11y_selected(selected)
        .h(27.)
        .border(0., p.paper)
        .px(12.);
    if selected {
        b.fill(p.selected)
            .hover(p.selected)
            .child(label(title, 12., 600., p.inverse))
    } else {
        b.fill(Color::TRANSPARENT)
            .child(label(title, 12., 500., p.muted))
    }
}
/// One line that scrolls sideways under the caret when the value is too long.
fn field(k: &str, title: &str, input: &TextEdit, p: Palette) -> El {
    growing_field(k, title, input, p).single_line().h(31.)
}
/// Wraps and grows with its value, keeping line breaks editable.
fn growing_field(k: &str, title: &str, input: &TextEdit, p: Palette) -> El {
    text_input(input, TextStyle::new(13., 450.))
        .key(k)
        .label(title)
        .placeholder(title, p.muted)
        .color(p.ink)
        .min_h(31.)
        .py(7.)
        .px(9.)
        .radius(6.)
        .fill(p.field)
        .border(1., p.line)
        .focus_border(p.focus)
}
// Allow for the wider system sharing indicator while the window is captured.
fn chrome_padding(inset: f32) -> f32 {
    if inset > 0. { inset + 26. } else { 18. }
}
fn welcome(s: &State) -> bool {
    s.library.roots.is_empty() && s.library.rows.is_empty() && s.scope.conversion.is_none()
}

fn start_page(s: &State, p: Palette) -> El {
    let mut content = col()
        .w(390.)
        .gap(14.)
        .items_center()
        .child(icon(&FOLDER, 44.).color(if s.drag_over { p.accent } else { p.brand }))
        .child(label("Drop audio files or a folder here", 22., 650., p.ink))
        .child(
            row()
                .gap(8.)
                .pb(10.)
                .child(
                    operations::primary("open", "Open files or folders…", p)
                        .help(keys("Open files or folders · ⌘O"))
                        .on_press(|s: &mut State, tx: &mut Tx| s.choose_near("open", tx)),
                )
                .child(
                    button("demo", "Try demo album", p)
                        .help(keys("Open the demo album · ⇧⌘D"))
                        .on_press(State::demo),
                ),
        );
    if !s.prefs.favorites.is_empty() {
        content = content.child(sidebar::bookmarks(s, p, true, 3));
    }
    if !s.prefs.recent.is_empty() {
        content = content.child(sidebar::bookmarks(s, p, false, 5));
    }
    col()
        .key("welcome")
        .w_full()
        .grow(1.)
        .center()
        .grain(Paper, p)
        .child(content)
}

fn toolbar(s: &State, p: Palette, insets: rune::ChromeInsets, width: f32) -> El {
    let show_name = width - insets.leading - insets.trailing >= 988.;
    let logo = icon(&GROOVES, 29.).key("logo").color(p.brand);
    let logo = if show_name {
        logo.role("presentation")
    } else {
        logo.label("Dubplate")
    };
    let mut identity = row().items_center().gap(7.).child(logo);
    if show_name {
        identity = identity.child(label("Dubplate", 20., 730., p.ink).key("wordmark"));
    }
    if welcome(s) {
        return row()
            .key("toolbar")
            .w_full()
            .h(TOOLBAR_HEIGHT)
            .window_drag()
            .pl(chrome_padding(insets.leading))
            .pr(chrome_padding(insets.trailing))
            .items_center()
            .gap(8.)
            .grain(Panel, p)
            .child(identity)
            .child(spacer())
            .child(button("history", "History", p).on_press(State::history_page))
            .child(button("help", "Help", p).on_press(State::help))
            .child(symbol("settings", "View options", &SETTINGS, p).on_press(settings_menu));
    }
    let mut group = row()
        .padding(3.)
        .gap(2.)
        .radius(8.)
        .fill(c(0x61766d).alpha(0.07))
        .border(1., p.line);
    for (mode, key, title, hint) in [
        (Layout::Split, "split", "Split", "Table and spectrum · ⌘1"),
        (
            Layout::Spectrum,
            "chart-mode",
            "Spectrum",
            "Spectrum only · ⌘2",
        ),
        (Layout::Table, "list-mode", "Table", "Table only · ⌘3"),
    ] {
        group = group.child(
            pill(key, title, s.layout == mode, p)
                .help(keys(hint))
                .on_press(move |s: &mut State, tx: &mut Tx| s.switch_layout(mode, tx)),
        );
    }
    if s.scope.conversion.is_some() {
        return row()
            .key("toolbar")
            .w_full()
            .h(TOOLBAR_HEIGHT)
            .window_drag()
            .pl(chrome_padding(insets.leading))
            .pr(chrome_padding(insets.trailing))
            .gap(12.)
            .items_center()
            .grain(Panel, p)
            .child(identity)
            .child(
                button("back-album", "Back to tracks", p)
                    .help("Return to your album · Esc")
                    .on_press(State::end_comparison),
            )
            .child(spacer())
            .child(group)
            .child(spacer())
            .child(button("last-results", "Conversion results", p).on_press(State::last_results))
            .child(button("convert-button", "Convert…", p).on_press(State::show_queue));
    }
    row()
        .key("toolbar")
        .w_full()
        .h(TOOLBAR_HEIGHT)
        .window_drag()
        .pl(chrome_padding(insets.leading))
        .pr(chrome_padding(insets.trailing))
        .items_center()
        .gap(8.)
        .grain(Panel, p)
        .child(identity)
        .child(symbol("side", "Toggle file browser", &SIDE, p).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.prefs.show_side = !s.prefs.show_side;
                tx.instant();
            },
        ))
        .child(
            click("open", "Open… · Files or folders", p)
                .help(keys("Open files or folders · ⌘O"))
                .on_press(|s: &mut State, tx: &mut Tx| s.choose_near("open", tx))
                .child(icon(&FOLDER, 16.).color(p.ink))
                .child(label("Open…", 12.5, 550., p.ink)),
        )
        .child(
            button("batch", "Batch…", p)
                .help(keys("Batch edit and rename · ⌘J"))
                .on_press(State::batch_open),
        )
        .child(
            if !s.editor.history.pending().is_empty()
                && s.library.rows.iter().any(|r| r.edited.is_some())
            {
                operations::primary("review-button", "Save…", p)
            } else {
                button("review-button", "Save…", p)
            }
            .help(keys("Review edits or export copies · ⌘S"))
            .on_press(State::show_review),
        )
        .child(
            button(
                "convert-button",
                if s.queue.running {
                    "Queue…"
                } else {
                    "Convert…"
                },
                p,
            )
            .help(keys("Audio conversion · ⌘E"))
            .on_press(State::show_queue),
        )
        .child(spacer())
        .child(group)
        .child(spacer())
        .child(
            field("search", "Filter tracks", &s.search, p)
                .w(143.)
                .on_edit(|s: &mut State| &mut s.search),
        )
        .child(symbol("inspect", "Toggle inspector", &INFO, p).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.prefs.show_inspector = !s.prefs.show_inspector;
                tx.instant();
            },
        ))
        .child(symbol("settings", "View options", &SETTINGS, p).on_press(settings_menu))
}
fn settings_menu(s: &mut State, tx: &mut Tx) {
    let mut menu = PopupMenu::new();
    for (id, name, theme) in [
        ("system", "System appearance", Theme::System),
        ("light", "Light", Theme::Light),
        ("dark", "Dark", Theme::Dark),
    ] {
        menu = menu.item(PopupItem::new(id, name).checked(s.prefs.theme == theme));
    }
    menu = menu
        .separator()
        .item(
            PopupItem::new("folder-view", "Show folders only in Files")
                .checked(s.prefs.folders_only),
        )
        .item(PopupItem::new("recursive", "Include subfolders on open").checked(s.prefs.recursive))
        .item(PopupItem::new("resume", "Reopen last folder at launch").checked(s.prefs.resume))
        .item(PopupItem::new("clear", "Clear recent folders"))
        .item(PopupItem::new("layout", "Reset layout"))
        .separator()
        .item(PopupItem::new("updates", "Check for Updates…"));
    if crate::update::SUPPORTED {
        menu = menu
            .item(
                PopupItem::new("daily-updates", "Check for updates daily")
                    .checked(s.prefs.auto_check),
            )
            .item(
                PopupItem::new("auto-download", "Download updates automatically")
                    .checked(s.prefs.auto_download),
            );
    }
    menu = menu
        .separator()
        .item(PopupItem::new("help", "Dubplate Help"));
    if cfg!(windows) {
        // The Mac keeps this in its Help menu.
        menu = menu.item(PopupItem::new("licenses", "Licenses & Acknowledgements"));
    }
    tx.popup_menu(menu, "settings", |s: &mut State, pick, tx| {
        match pick {
            Some("updates") => return s.check_updates(tx),
            Some("daily-updates") => {
                s.prefs.auto_check = !s.prefs.auto_check;
                s.prefs.auto_download &= s.prefs.auto_check;
                s.schedule_check(tx);
            }
            // Automatic downloads need the daily check.
            Some("auto-download") => {
                s.prefs.auto_download = !s.prefs.auto_download;
                s.prefs.auto_check |= s.prefs.auto_download;
                s.schedule_check(tx);
            }
            Some("help") => return s.help(tx),
            Some("licenses") => return crate::licenses(s, tx),
            Some("system") => s.prefs.theme = Theme::System,
            Some("light") => s.prefs.theme = Theme::Light,
            Some("dark") => s.prefs.theme = Theme::Dark,
            Some("folder-view") => return s.folders_only(tx),
            Some("recursive") => s.prefs.recursive = !s.prefs.recursive,
            Some("resume") => s.prefs.resume = !s.prefs.resume,
            Some("clear") => s.prefs.recent.clear(),
            Some("layout") => {
                let d = crate::Settings::default();
                s.prefs.sidebar = d.sidebar;
                s.prefs.inspector = d.inspector;
                s.prefs.list_height = d.list_height;
                s.prefs.large_cover = false;
                s.prefs.show_side = true;
                s.prefs.show_inspector = true;
                s.prefs.columns = d.columns;
                s.prefs.widths.clear();
                s.switch_layout(Layout::Split, tx);
            }
            _ => return,
        }
        s.persist();
    });
}

fn column_menu(s: &mut State, tx: &mut Tx) {
    let mut menu = PopupMenu::new();
    for &col in COLUMNS {
        menu = menu.item(
            PopupItem::new(
                col.label(),
                if col == Column::Number {
                    "Track number"
                } else {
                    col.label()
                },
            )
            .checked(s.prefs.columns.contains(&col)),
        );
    }
    menu = menu
        .separator()
        .item(PopupItem::new("reset-columns", "Reset columns"));
    tx.popup_menu(menu, "columns", |s: &mut State, choice, tx| {
        if choice == Some("reset-columns") {
            s.prefs.columns = crate::Settings::default().columns;
            s.prefs.widths.clear();
            tx.scroll_to_instant("column-scroll", 0., 0.);
            return;
        }
        let Some(&col) = COLUMNS.iter().find(|c| Some(c.label()) == choice) else {
            return;
        };
        if let Some(i) = s.prefs.columns.iter().position(|v| *v == col) {
            if s.prefs.columns.len() > 1 {
                s.prefs.columns.remove(i);
            }
        } else {
            s.prefs.columns.push(col);
            tx.scroll_to_instant("column-scroll", 20_000., 0.);
        }
    })
}
fn track_menu(s: &mut State, i: usize, point: rune::PointerPress, tx: &mut Tx) {
    s.poll_edits();
    if !s.library.selected.contains(&i) {
        s.library.select(i, false, false);
        s.editor.inline = None;
        s.refresh();
    }
    tx.blur();
    let path = s.library.rows[i].path.clone();
    let ready = s.library.rows[i].track.is_some();
    let menu = PopupMenu::new()
        .item(PopupItem::new("reveal", SHOW_IN))
        .item(PopupItem::new("path", "Copy Path"))
        .separator()
        .item(PopupItem::new("copy", "Copy Tag Columns").enabled(ready))
        .item(PopupItem::new("batch", "Batch Edit…").enabled(ready))
        .item(PopupItem::new("review", "Review Changes…").enabled(ready))
        .separator()
        .item(
            PopupItem::new(
                "compare",
                if s.scope.reference.is_some() {
                    "End Comparison"
                } else {
                    "Compare Tracks"
                },
            )
            .enabled(ready),
        )
        .item(PopupItem::new("convert", "Convert Audio…").enabled(ready));
    tx.popup_menu(menu, point, move |s: &mut State, pick, tx| {
        if !s.library.rows.get(i).is_some_and(|r| r.path == path)
            || s.ops.page != crate::operations::Page::Library
        {
            return;
        }
        match pick {
            Some("reveal") => {
                if let Err(e) = tx.reveal_path(&path) {
                    s.status = e.to_string();
                }
            }
            Some("path") => tx.copy(path.to_string_lossy()),
            Some("copy") => s.copy_table(tx),
            Some("batch") if !s.batch.active => s.batch_open(tx),
            Some("review") => s.show_review(tx),
            Some("convert") => s.show_queue(tx),
            Some("compare") => s.compare(tx),
            _ => {}
        }
    });
    tx.instant();
}

fn table(s: &State, p: Palette, width: f32) -> El {
    let l = &s.library;
    let columns = &s.prefs.columns;
    let elastic = columns
        .iter()
        .copied()
        .find(|c| matches!(c, Column::Title | Column::File))
        .unwrap_or(columns[0]);
    let mut columns: Vec<_> = columns
        .iter()
        .map(|&c| {
            (
                c,
                s.prefs
                    .widths
                    .get(&c)
                    .copied()
                    .unwrap_or_else(|| {
                        if width < 545. {
                            match c {
                                Column::Title => 108.,
                                Column::Artist => 94.,
                                Column::Duration => 54.,
                                Column::Format => 61.,
                                Column::Rate => 72.,
                                _ => c.width(),
                            }
                        } else {
                            c.width()
                        }
                    })
                    .clamp(34., 600.),
            )
        })
        .collect();
    let natural = columns.iter().map(|(_, w)| w).sum::<f32>() + 55.;
    let surface_width = natural.max(width);
    if !s.prefs.widths.contains_key(&elastic) {
        // Give artists room on wide windows without disturbing explicit widths.
        let mut extra = surface_width - natural;
        let share = extra.min(400.);
        for (col, w) in &mut columns {
            if *col != elastic && !s.prefs.widths.contains_key(col) {
                let add = (share
                    * match col {
                        Column::Artist | Column::AlbumArtist => 0.22,
                        Column::Format | Column::Rate => 0.07,
                        Column::Duration => 0.04,
                        _ => 0.,
                    })
                .round();
                *w += add;
                extra -= add;
            }
        }
        if let Some((_, w)) = columns.iter_mut().find(|(col, _)| *col == elastic) {
            *w += extra;
        }
    }
    let column_count = columns.len();
    let mut header = row()
        .role("row")
        .row_index(1)
        .w_full()
        .h(32.)
        .items_center()
        .pl(16.)
        .pr(9.)
        .grain(Panel, p);
    for (index, &(col, col_width)) in columns.iter().enumerate() {
        let text = match l.sort {
            Some((v, d)) if v == col => format!("{} {}", col.label(), if d { "↓" } else { "↑" }),
            _ => col.label().to_string(),
        };
        let b = row()
            .key(format!("sort-{}", col.label()))
            .role("columnheader")
            .row_index(1)
            .column_index(index + 1)
            .h_full()
            .items_center()
            .cursor(Cursor::Pointer)
            .hover(p.hover)
            .label(format!(
                "{} · Sort",
                if col == Column::Number {
                    "Track number"
                } else {
                    &text
                }
            ))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                s.library.sort(col);
                s.refresh();
                tx.scroll_to_instant("viewport", 0., 0.);
            })
            .child(label(text, 11.5, 600., p.muted).w_full());
        header = header
            .child(b.w(col_width - 10.))
            .child(col_resize(p, col, col_width).mr(4.));
    }
    let list = col()
        .key("track-rows")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            l.order.len(),
            ROW_HEIGHT,
            |s: &State, n| Cow::Owned(format!("track-{}", s.library.order[n])),
            move |s: &State, n| {
                let lib = &s.library;
                let i = lib.order[n];
                let item = &lib.rows[i];
                let selected = lib.selected.contains(&i);
                let active = lib.active == Some(i);
                let bg = if selected { p.selected } else { p.stripe(n) };
                let mut r = row()
                    .role("row")
                    .row_index(n + 2)
                    .h(ROW_HEIGHT)
                    .w_full()
                    .items_center()
                    .pl(16.)
                    .pr(39.)
                    .fill(bg)
                    .hover(if selected { bg } else { p.hover })
                    .help(item.path.display().to_string())
                    .a11y_selected(selected)
                    .on_secondary_press(move |s: &mut State, point, tx| track_menu(s, i, point, tx))
                    .label(item.shown().map_or_else(
                        || item.name(),
                        |track| {
                            format!(
                                "{} · {} · {}",
                                track.title(),
                                track.get("ARTIST"),
                                item.name()
                            )
                        },
                    ));
                if !active || s.editor.inline.is_none() {
                    r = r.on_press(move |s: &mut State, tx: &mut Tx| s.select(i, tx));
                }
                if item.edited.is_some() || item.conflict {
                    r = r.child(el().size(6., 6.).radius(3.).absolute(9., 13.).fill(
                        if item.conflict {
                            p.warning
                        } else if selected {
                            p.inverse
                        } else {
                            p.dirty
                        },
                    ));
                }
                if active {
                    r = r.child(
                        el().w(4.)
                            .h(ROW_HEIGHT - 8.)
                            .radius(1.5)
                            .absolute(4., 4.)
                            .fill(if p.dark { c(0xd34117) } else { c(0xff673a) }),
                    );
                }
                for (index, &(col, col_width)) in columns.iter().enumerate() {
                    let ink = if selected {
                        p.inverse
                    } else if item.error.is_some() {
                        p.warning
                    } else {
                        p.ink
                    };
                    let title = item.cell(col);
                    let text = |title: String| {
                        label(
                            title,
                            if col == elastic { 13. } else { 12. },
                            if col == elastic { 620. } else { 450. },
                            ink,
                        )
                        .pr(6.)
                    };
                    let node = if let Some(tag) = col.tag() {
                        // The first edit inserts a marker before the cells. Keep the
                        // text input attached to its column as siblings move.
                        let cell = row().key(format!("cell-{i}-{tag}")).h_full().items_center();
                        if active
                            && s.editor.inline.as_deref() == Some(tag)
                            && let Some(index) = s.editor.field(tag)
                        {
                            cell.pr(6.).child(tags::input(s, p, index, true).w_full())
                        } else {
                            let value = if title.is_empty() { "Empty" } else { &title };
                            let field = if col == Column::Number {
                                "Track"
                            } else {
                                col.label()
                            };
                            cell.label(format!("{value} · {field}"))
                                .on_press(move |s: &mut State, tx: &mut Tx| s.select(i, tx))
                                .on_double_press(move |s: &mut State, tx: &mut Tx| {
                                    s.inline(i, tag, tx)
                                })
                                .child(text(title).w_full())
                        }
                    } else {
                        text(title)
                    };
                    r = r.child(
                        node.role("cell")
                            .row_index(n + 2)
                            .column_index(index + 1)
                            .w(col_width),
                    );
                }
                r
            },
        );
    let content = if l.order.is_empty() {
        let message = if l.scan.is_some() {
            "Looking for audio…"
        } else if !l.query.is_empty() {
            "No matching tracks"
        } else {
            if l.roots.is_empty() {
                "Drop audio files or a folder here"
            } else {
                "No audio here. Open another folder in Files."
            }
        };
        col()
            .grow(1.)
            .min_h(0.)
            .w_full()
            .center()
            .child(label(message, 14., 500., p.muted))
    } else {
        col()
            .key("viewport")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .child(list)
    };
    let surface = col()
        .key("table-surface")
        .role("table")
        .label("Tracks")
        .row_count(l.order.len() + 1)
        .column_count(column_count)
        .h_full()
        .w(surface_width)
        .min_h(0.)
        .child(header)
        .child(line(p))
        .child(content);
    col()
        .key("table")
        .w_full()
        .min_h(0.)
        .child(
            row()
                .key("column-scroll")
                .w_full()
                .grow(1.)
                .min_h(0.)
                .scroll_x()
                .child(surface),
        )
        .child(
            row()
                .key("column-button")
                .absolute(width - 39., 0.)
                .h(32.)
                .w(39.)
                .items_center()
                .grain(Panel, p)
                .child(symbol("columns", "Choose columns", &COLUMNS_ICON, p).on_press(column_menu)),
        )
}

fn col_resize(p: Palette, col: Column, width: f32) -> El {
    row()
        .key(format!("resize-{}", col.label()))
        .w(6.)
        .h_full()
        .center()
        .cursor(Cursor::ResizeEw)
        .help(format!("Resize {}", col.label()))
        .hover(p.accent.alpha(0.35))
        .child(el().w(1.).h(12.).fill(p.line))
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            if d.phase == Phase::Down {
                d.data = width;
            }
            let target = if d.escaped || d.cancelled {
                d.data
            } else {
                d.data + d.dx
            };
            s.prefs.widths.insert(col, target.clamp(34., 600.));
        })
}
fn info(s: &State, p: Palette) -> El {
    let mut body = col().w_full().padding(16.).gap(12.).child(
        row()
            .w_full()
            .items_center()
            .child(label("Inspector", 16., 650., p.ink))
            .child(spacer())
            .child(symbol("reveal", REVEAL_IN, &REVEAL, p).on_press(
                |s: &mut State, tx: &mut Tx| {
                    if let Some(r) = s.library.current()
                        && let Err(e) = tx.reveal_path(&r.path)
                    {
                        s.status = e.to_string();
                    }
                },
            )),
    );
    if let Some(track) = s.library.track() {
        let name = track.path.file_name().unwrap_or_default().to_string_lossy();
        body = body
            .child(label(name.clone(), 13., 550., p.ink).help(name).w_full())
            .child(head("Audio", p).mt(5.));
        let values = [
            ("Codec", track.codec.clone()),
            ("Sample rate", format!("{} Hz", track.rate)),
            (
                "Channels",
                match track.channels {
                    1 => "Mono".into(),
                    2 => "Stereo".into(),
                    n => track
                        .channel_layout
                        .as_ref()
                        .map_or_else(|| n.to_string(), |layout| format!("{n} · {layout}")),
                },
            ),
            (
                "Bit depth",
                if track.bits > 0 {
                    format!("{} bit", track.bits)
                } else {
                    "—".into()
                },
            ),
            ("Bitrate", format!("{} kbps", track.kbps)),
            ("Size", library::bytes(track.stamp.size)),
        ];
        for (k, v) in values {
            body = body.child(
                row()
                    .w_full()
                    .items_center()
                    .child(label(k, 12., 450., p.muted))
                    .child(spacer())
                    .child(label(&v, 12., 550., p.ink).min_w(0.).help(v)),
            );
        }
        body = body.child(line(p).mt(3.)).child(head("Metadata", p));
        body = body.child(label(track.tag_types.join(" · "), 12., 480., p.muted).w_full());
        if let Some(reason) = &track.read_only_reason {
            body = body.child(
                text(format!("Read-only · {reason}"))
                    .color(p.muted)
                    .w_full()
                    .wrap(),
            );
        }
        for (key, values) in &track.tags {
            let value = values.join("  ·  ");
            body = body.child(
                col()
                    .w_full()
                    .gap(4.)
                    .child(label(key, 10., 600., p.muted).w_full())
                    .child(label(value.clone(), 13., 500., p.ink).w_full().help(value)),
            );
        }
    } else if let Some(error) = s.library.current().and_then(|r| r.error.as_ref()) {
        body = body.child(text(error.clone()).wrap().w_full().color(p.accent_text));
    } else {
        body = body.child(label("Select a track", 13., 480., p.muted));
    }
    body
}

fn splitter(p: Palette, left: bool) -> El {
    el().w(5.)
        .h_full()
        .key(if left {
            "divider-left"
        } else {
            "divider-right"
        })
        .fill(p.panel)
        .hover(p.accent)
        .cursor(Cursor::ResizeEw)
        .child(
            el().w(1.)
                .h_full()
                .absolute(if left { 4. } else { 0. }, 0.)
                .fill(p.line),
        )
        .on_drag(move |s: &mut State, d: &mut Drag, _| {
            let side = if left {
                &mut s.prefs.sidebar
            } else {
                &mut s.prefs.inspector
            };
            if d.phase == Phase::Down {
                d.data = *side;
            }
            *side = if left {
                (d.data + d.dx).clamp(170., 440.)
            } else {
                (d.data - d.dx).clamp(236., 440.)
            };
        })
}

fn status(s: &State, p: Palette) -> El {
    let l = &s.library;
    let mut bar = row()
        .w_full()
        .items_center()
        .h(32.)
        .px(16.)
        .gap(12.)
        .grain(Panel, p);
    let summary = format!(
        "{} tracks   ·   {}   ·   {}",
        l.rows.len(),
        library::time(l.seconds),
        library::bytes(l.bytes)
    );
    if !welcome(s) {
        bar = bar.child(label(summary, 11.5, 480., p.muted));
    }
    if l.selected.len() > 1 {
        bar = bar.child(label(
            format!("{} selected", l.selected.len()),
            11.5,
            600.,
            p.ink,
        ));
    }
    let pending = s.editor.history.pending().len();
    if pending > 0 {
        bar = bar.child(
            button("status-drafts", &format!("{pending} drafts"), p)
                .h(24.)
                .help(keys("Unsaved drafts · ⇧⌘S"))
                .on_press(State::drafts_page),
        );
    }
    if let Some(title) = updates::pending(s) {
        bar = bar.child(
            button("status-update", &title, p)
                .h(24.)
                .on_press(State::show_updates),
        );
    }
    if s.ops.interrupted.is_some() {
        bar = bar.child(
            button("interrupted", "Review interrupted save", p)
                .h(24.)
                .border(1., p.accent)
                .on_press(State::history_page),
        );
    }
    if l.failed > 0 {
        bar = bar.child(label(
            format!("{} skipped", l.failed),
            11.5,
            600.,
            p.accent_text,
        ));
    }
    let busy = l.scan.is_some() || l.priority.is_some() || s.inspect.busy() || s.scope.busy();
    let mut help = None;
    let message = if s.drag_over && welcome(s) {
        "Drop to open".into()
    } else if s.drag_over {
        "Drop audio to open or an image to stage artwork".into()
    } else if l.scan.is_some() {
        format!("Reading tags   {}/{}", l.loaded, l.rows.len())
    } else if l.priority.is_some() {
        "Reading selected track…".into()
    } else if s.scope.export.is_some() {
        "Writing PNG…".into()
    } else if s.inspect.busy() || s.scope.busy() {
        "Analyzing…".into()
    } else if s.queue.running {
        s.queue.summary()
    } else if !s.status.is_empty() {
        s.status.clone()
    } else if l.current().is_none() {
        String::new()
    } else if matches!(s.editor.access, crate::editor::TagAccess::ConversionOnly(_)) {
        "Read-only tags · Convert to apply edits".into()
    } else if let crate::editor::TagAccess::CopyOnly(reason) = &s.editor.access {
        help = Some(reason);
        "Export copies only".into()
    } else {
        "Editable".into()
    };
    bar = bar.child(spacer()).child(
        label(message.clone(), 11.5, 500., p.muted)
            .help(help.unwrap_or(&message))
            .shrink(),
    );
    if busy {
        bar = bar.child(button("cancel", "Cancel", p).h(24.).on_press(State::cancel))
    }
    bar
}
pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    // The toast sits over whichever page is open without replacing it.
    let page = page(s, cx);
    page.children(updates::toast(s, palette(s, cx), cx.window_size().0))
}
fn palette(s: &State, cx: &Cx<State>) -> Palette {
    Palette::new(match s.prefs.theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => cx.system_dark(),
    })
}
fn page(s: &State, cx: &mut Cx<State>) -> El {
    // Pointer presses on buttons should leave Space and arrow keys with
    // the workbench. Tab, text fields and accessibility retain focus.
    cx.keyboard_focus_only();
    let p = palette(s, cx);
    // macOS draws native controls over a full-size content view. Rune
    // provides the current reservation including full-screen transitions.
    let insets = cx.chrome_insets();
    cx.titlebar_height(if s.ops.page == crate::operations::Page::Library {
        TOOLBAR_HEIGHT
    } else {
        PAGE_HEADER_HEIGHT
    });
    match s.ops.page {
        crate::operations::Page::Review => return operations::review(s, p, insets),
        crate::operations::Page::History => return operations::activity(s, p, insets),
        crate::operations::Page::Convert => return queue::view(s, p, insets),
        crate::operations::Page::Drafts => return drafts::view(s, p, insets),
        crate::operations::Page::Help => return help::view(s, p, insets),
        crate::operations::Page::Library => {}
    }
    let (w, h) = cx.window_size();
    let body_height = h - TOOLBAR_HEIGHT - player::HEIGHT - 32. - 3.;
    if s.scope.conversion.is_some() {
        return col().key("comparison").w_full().h_full().grain(Paper,p)
            .child(toolbar(s,p,insets,w)).child(line(p))
            .child(chart::view(s,p,w,body_height))
            .child(line(p)).child(player::view(s,p,w)).child(line(p))
            .child(row().w_full().h(32.).items_center().px(16.).grain(Panel,p)
               .child(label(if !s.status.is_empty(){ s.status.clone() }
                 else {format!("Comparing conversion   ·   {} tracks in the original view   ·   Esc to return",s.library.order.len())},11.5,500.,p.muted).w_full()))
            .on_drop_files(|s:&mut State,files,tx| {
                s.end_comparison(tx);
                s.dropped(files,tx);
            });
    }
    if welcome(s) {
        return col()
            .key("window")
            .w_full()
            .h_full()
            .fill(p.paper)
            .child(toolbar(s, p, insets, w))
            .child(line(p))
            .child(start_page(s, p))
            .child(line(p))
            .child(status(s, p))
            .on_drop_hover_within(|s: &mut State, over, _| s.drag_over = over)
            .on_drop_files(|s: &mut State, files, tx| s.dropped(files, tx));
    }
    let right = if s.prefs.show_inspector {
        s.prefs.inspector.clamp(236., (w * 0.34).clamp(236., 440.))
    } else {
        0.
    };
    let left = if s.prefs.show_side {
        s.prefs
            .sidebar
            .clamp(170., (w - right - 500.).clamp(170., 440.))
    } else {
        0.
    };
    let width =
        w - right - left - if left > 0. { 5. } else { 0. } - if right > 0. { 5. } else { 0. };
    let mut body = row().key("panes").w_full().grow(1.).min_h(0.);
    if left > 0. {
        body = body
            .child(sidebar::view(s, p, left, body_height))
            .child(splitter(p, true));
    }
    // Keep the table, batch editor and graph in the same subtree when
    // either optional sibling is removed or reinstated.
    let mut center = col()
        .key("workspace")
        .grain(Paper, p)
        .h_full()
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .clip_rounded(0.);
    let comparison = s.artwork.adjustment.as_ref().filter(|a| {
        right > 0.
            && a.compare
            && a.convert
            && !s.batch.active
            && s.editor.tab == crate::editor::Tab::Artwork
    });
    if let Some(a) = comparison {
        center = center.child(art::comparison(a, p, width, body_height));
    } else if s.layout != Layout::Spectrum {
        let rows = table(s, p, width);
        if s.layout == Layout::Table {
            center = center.child(rows.grow(1.))
        } else {
            center = center
                .child(rows.h(s.prefs.list_height.clamp(102., (h - 460.).max(102.))))
                .child(
                    el().key("table-split")
                        .w_full()
                        .h(6.)
                        .cursor(Cursor::ResizeNs)
                        .fill(Color::TRANSPARENT)
                        .hover(p.accent)
                        .child(line(p))
                        .on_drag(move |s: &mut State, d: &mut Drag, _| {
                            if d.phase == Phase::Down {
                                d.data = s.prefs.list_height.min(h - 460.);
                            }
                            s.prefs.list_height = (d.data + d.dy).clamp(102., (h - 460.).max(102.));
                        }),
                );
        }
    }
    if s.batch.active {
        center = center.child(batch::view(s, p));
    } else if comparison.is_none() && s.layout != Layout::Table {
        center = center.child(chart::view(
            s,
            p,
            width,
            body_height
                - if s.layout == Layout::Spectrum {
                    0.
                } else {
                    s.prefs.list_height.clamp(102., (h - 460.).max(102.)) + 6.
                },
        ));
    }
    body = body.child(center);
    if right > 0. {
        body = body
            .child(splitter(p, false))
            .child(tags::view(s, p, right, body_height));
    }
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(p.paper)
        .child(toolbar(s, p, insets, w))
        .child(line(p))
        .child(body)
        .child(line(p))
        .child(player::view(s, p, w))
        .child(line(p))
        .child(status(s, p))
        .on_paste(|s: &mut State, tsv, tx| {
            s.paste_table(tsv);
            tx.instant();
        })
        .on_drop_hover_within(|s: &mut State, over, _| s.drag_over = over)
        .on_drop_files(|s: &mut State, files, tx| s.dropped(files, tx))
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcuts_are_spelled_out_away_from_the_mac() {
        for (mac, other) in [
            ("Save · ⇧⌘S", "Save · Ctrl+Shift+S"),
            ("⌘1  ⌘2", "Ctrl+1  Ctrl+2"),
            ("⌘Z  /  ⇧⌘Z", "Ctrl+Z  /  Ctrl+Shift+Z"),
            ("⌘+  or ⇧→", "Ctrl++  or Shift+→"),
            ("Esc", "Esc"),
        ] {
            assert_eq!(super::spelled(mac), other);
        }
    }
}
