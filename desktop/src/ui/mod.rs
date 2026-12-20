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
mod batch;
mod chart;
mod drafts;
mod help;
mod icons;
mod operations;
mod player;
mod queue;
mod tags;
use icons::*;

#[derive(Clone, Copy)]
struct Palette {
    paper: Color,
    panel: Color,
    control: Color,
    ink: Color,
    muted: Color,
    line: Color,
    hover: Color,
    accent: Color,
    accent_text: Color,
    inverse: Color,
    selected: Color,
    sub: Color,
}
fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}
impl Palette {
    fn new(dark: bool) -> Self {
        let pair = |a, b| if dark { c(b) } else { c(a) };
        Self {
            paper: pair(0xfaf9f6, 0x191b1d),
            panel: pair(0xf1f1ec, 0x202225),
            control: pair(0xfffefa, 0x2a2d31),
            ink: pair(0x202321, 0xf4f3ef),
            muted: pair(0x646760, 0xadafac),
            line: pair(0xddded8, 0x373a3d),
            hover: pair(0xe5e6df, 0x34373a),
            accent: pair(0xeb4c1b, 0xff784d),
            accent_text: pair(0xb9380a, 0xff835b),
            inverse: pair(0xffffff, 0x161b1b),
            selected: pair(0x252928, 0xe2e5e0),
            sub: pair(0xf4f4ef, 0x1e2022),
        }
    }
}
fn label(t: impl Into<String>, size: f32, weight: f32, ink: Color) -> El {
    text(t.into())
        .font(TextStyle::new(size, weight))
        .color(ink)
        .truncate()
}
fn head(t: impl Into<String>, p: Palette) -> El {
    label(t.into().to_uppercase(), 10.5, 650., p.muted)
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
        .focus_border(p.accent)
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
fn field(k: &str, title: &str, input: &TextEdit, p: Palette) -> El {
    text_input(input, TextStyle::new(13., 450.))
        .key(k)
        .label(title)
        .placeholder(title, p.muted)
        .color(p.ink)
        .h(31.)
        .py(7.)
        .px(9.)
        .radius(6.)
        .fill(p.control)
        .border(1., p.line)
        .focus_border(p.accent)
}
// Allow for the wider system sharing indicator while the window is captured.
fn chrome_padding(inset: f32) -> f32 {
    if inset > 0. { inset + 26. } else { 18. }
}
fn toolbar(s: &State, p: Palette, insets: rune::ChromeInsets, width: f32) -> El {
    let mut logo = row().key("logo").gap(2.5).items_center().h(32.);
    for h in [9., 18., 26., 14., 21., 10.] {
        logo = logo.child(el().w(3.).h(h).radius(1.5).fill(p.accent));
    }
    let mut identity = row().items_center().gap(8.).child(logo);
    if width - insets.leading - insets.trailing >= 988. {
        identity = identity.child(label("Dubplate", 20., 730., p.ink).key("wordmark"));
    }
    let mut group = row()
        .padding(3.)
        .gap(2.)
        .radius(8.)
        .fill(p.panel)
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
                .help(hint)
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
            .fill(p.paper)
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
        .fill(p.paper)
        .child(identity)
        .child(symbol("side", "Toggle album sidebar", &SIDE, p).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.prefs.show_side = !s.prefs.show_side;
                tx.instant();
            },
        ))
        .child(
            click("open", "Open… · Files or folders", p)
                .help("Open files or folders · ⌘O")
                .on_press(State::choose)
                .child(icon(&FOLDER, 16.).color(p.ink))
                .child(label("Open…", 12.5, 550., p.ink)),
        )
        .child(
            button("batch", "Batch…", p)
                .help("Batch edit and rename · ⌘J")
                .on_press(State::batch_open),
        )
        .child(
            if s.library.rows.iter().any(|r| r.edited.is_some()) {
                operations::primary("review-button", "Save…", p)
            } else {
                button("review-button", "Save…", p)
            }
            .help("Review edits or export copies · ⌘S")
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
            .help("Audio conversion · ⌘E")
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
        .item(PopupItem::new("recursive", "Include subfolders on open").checked(s.prefs.recursive))
        .item(PopupItem::new("resume", "Reopen last folder at launch").checked(s.prefs.resume))
        .item(PopupItem::new("clear", "Clear recent folders"))
        .item(PopupItem::new("layout", "Reset layout"))
        .separator()
        .item(PopupItem::new("help", "Dubplate Help"));
    tx.popup_menu(menu, "settings", |s: &mut State, pick, tx| {
        match pick {
            Some("help") => return s.help(tx),
            Some("system") => s.prefs.theme = Theme::System,
            Some("light") => s.prefs.theme = Theme::Light,
            Some("dark") => s.prefs.theme = Theme::Dark,
            Some("recursive") => s.prefs.recursive = !s.prefs.recursive,
            Some("resume") => s.prefs.resume = !s.prefs.resume,
            Some("clear") => s.prefs.recent.clear(),
            Some("layout") => {
                let d = crate::Settings::default();
                s.prefs.sidebar = d.sidebar;
                s.prefs.inspector = d.inspector;
                s.prefs.list_height = d.list_height;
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

fn sidebar(s: &State, p: Palette, width: f32) -> El {
    let size = width - 32.;
    let lib = &s.library;
    let track = lib.track();
    let folder = lib
        .roots
        .first()
        .and_then(|path| path.file_name())
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let get = |key: &str| track.map(|t| t.get(key)).unwrap_or_default();
    let mut art = el()
        .size(size, size)
        .fill(p.line)
        .radius(8.)
        .clip_rounded(8.);
    if let Some(cover) = s.front() {
        art = art
            .pixels_fit(&cover.pixels, rune::SurfaceFit::Fit)
            .help(format!(
                "{} × {} · {} embedded",
                cover.width, cover.height, cover.count
            ));
    } else {
        art = art.center().child(icon(&DISC, 50.).color(p.muted));
    }
    let album = if get("ALBUM").is_empty() {
        folder.to_string()
    } else {
        get("ALBUM").into()
    };
    let artist = if get("ALBUMARTIST").is_empty() {
        get("ARTIST")
    } else {
        get("ALBUMARTIST")
    };
    let mut content = col()
        .w_full()
        .padding(16.)
        .gap(8.)
        .child(
            art.key("sidebar-cover")
                .label("Edit album artwork")
                .cursor(Cursor::Pointer)
                .help("Edit artwork")
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.editor.tab = crate::editor::Tab::Artwork;
                    s.prefs.show_inspector = true;
                    tx.scroll_to_instant("inspector", 0., 0.);
                    tx.instant();
                }),
        )
        .child(
            label(
                if album.is_empty() { "No album" } else { &album },
                17.,
                660.,
                p.ink,
            )
            .w_full()
            .mt(5.),
        )
        .child(label(artist, 13., 540., p.muted).w_full())
        .child(
            label(
                [get("DATE"), get("GENRE")]
                    .into_iter()
                    .filter(|v| !v.is_empty())
                    .collect::<Vec<_>>()
                    .join("   ·   "),
                12.,
                450.,
                p.muted,
            )
            .w_full(),
        )
        .child(line(p).mt(9.).mb(8.))
        .child(head("Sources", p))
        .child(
            click("demo", "Demo album", p)
                .w_full()
                .border(0., p.line)
                .fill(if lib.demo {
                    p.hover
                } else {
                    Color::TRANSPARENT
                })
                .on_press(State::demo)
                .child(icon(&DISC, 15.).color(p.accent))
                .child(label("Demo album", 12.5, 550., p.ink))
                .child(spacer()),
        )
        .child(
            click("folders", "Open folder…", p)
                .w_full()
                .border(0., p.line)
                .fill(Color::TRANSPARENT)
                .on_press(State::choose)
                .child(icon(&FOLDER, 15.).color(p.muted))
                .child(label("Open folder…", 12.5, 500., p.ink))
                .child(spacer()),
        );
    let pending = s.editor.history.pending().len();
    if pending > 0 {
        content = content.child(
            button("drafts-page", &format!("Unsaved drafts  ·  {pending}"), p)
                .w_full()
                .on_press(State::drafts_page),
        );
    }
    content = content.child(
        click("history", "History and recovery", p)
            .w_full()
            .border(0., p.line)
            .fill(Color::TRANSPARENT)
            .on_press(State::history_page)
            .child(icon(&HISTORY, 15.).color(p.muted))
            .child(label("History", 12.5, 500., p.ink))
            .child(spacer()),
    );
    if !s.prefs.recent.is_empty() {
        content = content.child(head("Recent folders", p).mt(11.));
    }
    for (i, path) in s.prefs.recent.iter().enumerate() {
        let folder = path.to_owned();
        let name = folder
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        content = content.child(
            click(&format!("recent-{i}"), &name, p)
                .w_full()
                .border(0., p.line)
                .fill(Color::TRANSPARENT)
                .help(folder.display().to_string())
                .on_press(move |s: &mut State, tx: &mut Tx| s.open(vec![folder.clone()], false, tx))
                .child(icon(&FOLDER, 15.).color(p.muted))
                .child(label(name, 12.5, 450., p.ink).grow(1.).min_w(0.)),
        );
    }
    col()
        .key("sidebar")
        .clip_rounded(0.)
        .w(width)
        .h_full()
        .fill(p.panel)
        .scroll(ScrollSpec::default())
        .child(content)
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
        .item(PopupItem::new("reveal", "Show in Finder"))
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
    if !s.prefs.widths.contains_key(&elastic)
        && let Some((_, w)) = columns.iter_mut().find(|(c, _)| *c == elastic)
    {
        *w += surface_width - natural;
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
        .fill(p.sub);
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
                let bg = if selected {
                    p.selected
                } else if n % 2 == 1 {
                    p.sub
                } else {
                    p.paper
                };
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
                    r = r.child(
                        el().size(6., 6.)
                            .radius(3.)
                            .absolute(8., 13.)
                            .fill(p.accent),
                    );
                }
                if active {
                    r = r.child(
                        el().w(3.)
                            .h(ROW_HEIGHT - 8.)
                            .radius(1.5)
                            .absolute(5., 4.)
                            .fill(p.accent),
                    );
                }
                for (index, &(col, col_width)) in columns.iter().enumerate() {
                    let ink = if selected {
                        p.inverse
                    } else if item.error.is_some() {
                        p.accent_text
                    } else if col == elastic {
                        p.ink
                    } else {
                        p.muted
                    };
                    let title = item.cell(col);
                    let text = |title: String| {
                        label(
                            title,
                            if col == elastic { 13. } else { 12. },
                            if col == elastic { 550. } else { 450. },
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
                            cell.child(tags::input(s, p, index, true).w_full())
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
            "Drop audio files or a folder here"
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
                .fill(p.sub)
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
            .child(symbol("reveal", "Reveal in Finder", &REVEAL, p).on_press(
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
                (d.data + d.dx).clamp(170., 320.)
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
        .fill(p.panel);
    let summary = format!(
        "{} tracks   ·   {}   ·   {}",
        l.rows.len(),
        library::time(l.seconds),
        library::bytes(l.bytes)
    );
    bar = bar.child(label(summary, 11.5, 480., p.muted));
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
                .help("Unsaved drafts · ⇧⌘S")
                .on_press(State::drafts_page),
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
    let busy = l.scan.is_some() || s.inspect.busy() || s.scope.busy();
    let mut help = None;
    let message = if s.drag_over {
        "Drop audio to open or an image to stage artwork".into()
    } else if l.scan.is_some() {
        format!("Reading tags   {}/{}", l.loaded, l.rows.len())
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
    } else if l
        .selected
        .iter()
        .filter_map(|&i| l.rows[i].track.as_ref())
        .any(|t| !dubplate_engine::tag::supported(t))
    {
        "Read-only tags · Convert to apply edits".into()
    } else if let Some(reason) = l.selection_restriction() {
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
    // Pointer presses on buttons should leave Space and arrow keys with
    // the workbench. Tab, text fields and accessibility retain focus.
    cx.keyboard_focus_only();
    let p = Palette::new(match s.prefs.theme {
        Theme::Light => false,
        Theme::Dark => true,
        Theme::System => cx.system_dark(),
    });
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
    if s.scope.conversion.is_some() {
        return col().key("comparison").w_full().h_full().fill(p.paper)
            .child(toolbar(s,p,insets,w)).child(line(p))
            .child(chart::view(s,p,w,h-145.))
            .child(line(p)).child(player::view(s,p,w)).child(line(p))
            .child(row().w_full().h(32.).items_center().px(16.).fill(p.panel)
               .child(label(if !s.status.is_empty(){ s.status.clone() }
                 else {format!("Comparing conversion   ·   {} tracks in the original view   ·   Esc to return",s.library.order.len())},11.5,500.,p.muted).w_full()))
            .on_drop_files(|s:&mut State,files,tx| {
                s.end_comparison(tx);
                s.dropped(files,tx);
            });
    }
    let right = if s.prefs.show_inspector {
        s.prefs.inspector.clamp(236., (w * 0.34).clamp(236., 440.))
    } else {
        0.
    };
    let left = if s.prefs.show_side {
        s.prefs
            .sidebar
            .clamp(170., (w - right - 500.).clamp(170., 320.))
    } else {
        0.
    };
    let width =
        w - right - left - if left > 0. { 5. } else { 0. } - if right > 0. { 5. } else { 0. };
    let mut body = row().key("panes").w_full().grow(1.).min_h(0.);
    if left > 0. {
        body = body.child(sidebar(s, p, left)).child(splitter(p, true));
    }
    // Keep the table, batch editor and graph in the same subtree when
    // either optional sibling is removed or reinstated.
    let mut center = col()
        .key("workspace")
        .h_full()
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .clip_rounded(0.);
    if s.layout != Layout::Spectrum {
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
                        .fill(p.sub)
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
    } else if s.layout != Layout::Table {
        center = center.child(chart::view(
            s,
            p,
            width,
            h - 145.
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
            .child(tags::view(s, p, right));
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
