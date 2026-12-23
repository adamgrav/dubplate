use super::*;
use crate::browser::HEIGHT;
use std::path::Path;

fn album(s: &State, p: Palette, width: f32, compact: bool) -> El {
    let big = s.prefs.large_cover;
    let size = if big {
        (width - 28.).min(if compact { 100. } else { 156. })
    } else {
        66.
    };
    let mut art = el()
        .size(size, size)
        .fill(p.line)
        .radius(7.)
        .clip_rounded(7.);
    if let Some(cover) = s.front() {
        art = art.pixels_fit(&cover.pixels, rune::SurfaceFit::Fit);
    } else {
        art = art
            .center()
            .child(icon(&DISC, size.min(95.) * 0.49).color(p.muted));
    }
    let art = art
        .key("sidebar-cover")
        .label("Edit album artwork")
        .role("button")
        .focusable(true)
        .focus_border(p.focus)
        .cursor(Cursor::Pointer)
        .help("Edit artwork")
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.editor.tab = crate::editor::Tab::Artwork;
            s.prefs.show_inspector = true;
            tx.scroll_to_instant("inspector", 0., 0.);
            tx.instant();
        });
    let get = |key: &str| s.library.track().map(|t| t.get(key)).unwrap_or_default();
    let folder = s
        .browser
        .current
        .as_deref()
        .and_then(Path::file_name)
        .map(|v| v.to_string_lossy())
        .unwrap_or_default();
    let name = match get("ALBUM") {
        "" if folder.is_empty() => "No album",
        "" => &folder,
        name => name,
    };
    let artist = match get("ALBUMARTIST") {
        "" => get("ARTIST"),
        a => a,
    };
    let details = [get("DATE"), get("GENRE")]
        .into_iter()
        .filter(|v| !v.is_empty())
        .collect::<Vec<_>>()
        .join("  ·  ");
    let action = if big {
        "Use compact artwork"
    } else {
        "Enlarge artwork"
    };
    let title = row()
        .w_full()
        .h(24.)
        .items_center()
        .key("album-details")
        .cursor(Cursor::Pointer)
        .label(format!("{name} · {artist} · {action}"))
        .help(format!("{name} · {artist}\n{action}"))
        .role("button")
        .focusable(true)
        .focus_border(p.focus)
        .expanded(big)
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.prefs.large_cover = !s.prefs.large_cover;
            tx.instant();
        })
        .child(label(name, 16., 650., p.ink).w_full());
    let mut info = col().gap(2.).child(title);
    if !artist.is_empty() {
        info = info.child(label(artist, 12., 540., p.muted).w_full());
    }
    if !details.is_empty() {
        info = info.child(label(details, 11., 450., p.muted).w_full());
    }
    if big {
        col()
            .w_full()
            .items_center()
            .padding(12.)
            .gap(8.)
            .child(art)
            .child(info.w_full())
    } else {
        row()
            .w_full()
            .items_center()
            .padding(14.)
            .gap(12.)
            .child(art)
            .child(info.w(0.).min_w(0.).grow(1.))
    }
}

fn tree_row(s: &State, n: usize, p: Palette, width: f32) -> El {
    let b = &s.browser;
    let entry = &b.rows[n];
    let node = &entry.node;
    let path = &node.path;
    let folder = node.folder;
    let open = b.expanded(path);
    let active = if folder {
        Some(path) == b.current.as_ref()
    } else {
        s.library
            .index
            .get(path)
            .is_some_and(|i| s.library.selected.contains(i))
    };
    let focused = b.focused && b.cursor.as_ref().map_or(n == 0, |x| x == path);
    let edited = !folder && s.editor.history.pending().contains_key(path);
    let color = if active { p.accent_text } else { p.ink };
    let title = if s.library.demo && entry.depth == 0 {
        "Demo album"
    } else {
        &node.name
    };
    let hint = if folder {
        b.hint(path, s.prefs.folders_only)
    } else {
        None
    };
    let display = match hint {
        Some(h) => format!("{title}  ·  {h}"),
        None => title.to_owned(),
    };
    let tip = if s.library.demo {
        title.to_owned()
    } else {
        path.display().to_string()
    };
    let tip = if let Some(h) = hint {
        format!("{tip}\n{h}")
    } else {
        tip
    };
    let mut item = row()
        .w_full()
        .h(HEIGHT)
        .items_center()
        .pr(5.)
        .pl(3. + (entry.depth as f32 * 13.).min((width - 108.).max(0.)))
        .radius(5.)
        .border(
            1.,
            if focused {
                p.accent
            } else {
                Color::TRANSPARENT
            },
        )
        .fill(if active && (!folder || s.prefs.folders_only) {
            p.ink.alpha(0.12)
        } else {
            Color::TRANSPARENT
        })
        .hover(if active { p.ink.alpha(0.16) } else { p.hover })
        .role("treeitem")
        .label(&display)
        .level(entry.depth as u32 + 1)
        .a11y_selected(active);
    if folder {
        let path = path.clone();
        let action = if open { "Collapse" } else { "Expand" };
        item = item.expanded(open).child(
            el().key(format!("toggle-{}", node.key))
                .size(24., 24.)
                .cursor(Cursor::Pointer)
                .center()
                .label(format!("{action} {title}"))
                .role("button")
                .expanded(open)
                .help(format!("{action} folder"))
                .child(
                    icon(if open { &CHEVRON_DOWN } else { &RIGHT }, 13.).color(if active {
                        color
                    } else {
                        p.muted
                    }),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.tree_toggle(&path, tx);
                    tx.focus("file-tree", false);
                }),
        );
    } else {
        item = item.child(el().w(24.));
    }
    let target = node.clone();
    let mut open_item = row()
        .key(format!("open-{}", node.key))
        .h_full()
        .items_center()
        .gap(6.)
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .help(tip)
        .cursor(Cursor::Pointer)
        .label(format!("{display} · Open"))
        .role("button")
        .on_press(move |s: &mut State, tx: &mut Tx| s.tree_open(&target, tx))
        .child(
            icon(if folder { &FOLDER } else { &NOTE }, 14.).color(if active {
                color
            } else {
                p.muted
            }),
        )
        .child(
            label(
                display,
                12.,
                if folder || active { 600. } else { 500. },
                if folder { color } else { p.ink },
            )
            .truncate_middle()
            .min_w(0.)
            .grow(1.),
        );
    if edited {
        open_item = open_item.child(el().size(5., 5.).radius(3.).fill(p.accent));
    }
    item.child(open_item)
}

fn tree(s: &State, p: Palette, width: f32) -> El {
    let b = &s.browser;
    let starred = b
        .current
        .as_ref()
        .is_some_and(|path| s.prefs.favorites.contains(path));
    let star_title = if starred {
        "Remove current folder from Favorites"
    } else {
        "Add current folder to Favorites"
    };
    let toggle = if s.prefs.folders_only {
        "Show audio files"
    } else {
        "Show folders only"
    };
    let mut header = row()
        .w_full()
        .h(34.)
        .items_center()
        .px(7.)
        .gap(1.)
        .child(head("Files", p).ml(6.))
        .child(spacer());
    if !s.library.demo {
        header = header
            .child(
                symbol("parent-folder", "Browse parent folder · ⌘↑", &UP, p)
                    .w(26.)
                    .disabled(b.parent().is_none())
                    .on_press(State::parent_folder),
            )
            .child(
                symbol("favorite", star_title, &STAR, p)
                    .w(26.)
                    .fill(if starred {
                        p.accent.alpha(0.22)
                    } else {
                        Color::TRANSPARENT
                    })
                    .a11y_selected(starred)
                    .disabled(b.current.is_none())
                    .on_press(State::favorite),
            );
    }
    header = header
        .child(
            symbol("folders-only", toggle, &FOLDER_LIST, p)
                .w(26.)
                .a11y_selected(s.prefs.folders_only)
                .fill(if s.prefs.folders_only {
                    p.accent.alpha(0.22)
                } else {
                    Color::TRANSPARENT
                })
                .on_press(State::folders_only),
        )
        .child(
            symbol("folders", "Open files or folders… · ⌘O", &OPEN_FOLDER, p)
                .w(26.)
                .on_press(|s: &mut State, tx: &mut Tx| s.choose_near("folders", tx)),
        );
    let list = col()
        .key("directory-rows")
        .w_full()
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            b.rows.len(),
            HEIGHT,
            |s: &State, n| Cow::Borrowed(s.browser.rows[n].node.key.as_str()),
            move |s: &State, n| tree_row(s, n, p, width),
        );
    let viewport = col()
        .key("file-tree")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .role("tree")
        .label("Files and folders")
        .focusable(true)
        .on_key(State::tree_key)
        .on_focus_change(|s: &mut State, on, tx: &mut Tx| {
            s.browser.focused = on;
            if on && s.browser.cursor.is_none() {
                s.browser.cursor = s.browser.rows.first().map(|r| r.node.path.clone());
            }
            tx.instant();
        })
        .child(list);
    col()
        .key("browser")
        .w_full()
        .grow(1.)
        .min_h(0.)
        .child(header)
        .child(
            col()
                .w_full()
                .min_h(0.)
                .grow(1.)
                .px(6.)
                .pb(5.)
                .child(viewport),
        )
}

pub(super) fn bookmarks(s: &State, p: Palette, favorites: bool, cap: usize) -> El {
    let (key, title, paths, hide) = if favorites {
        (
            "favorites",
            "Favorites",
            &s.prefs.favorites,
            s.prefs.hide_favorites,
        )
    } else {
        (
            "recent",
            "Recent folders",
            &s.prefs.recent,
            s.prefs.hide_recent,
        )
    };
    let mut section = col().key(key).w_full().child(line(p)).child(
        click(
            &format!("{key}-header"),
            &format!("{title} {}", paths.len()),
            p,
        )
        .w_full()
        .border(0., p.line)
        .fill(Color::TRANSPARENT)
        .expanded(!hide)
        .gap(5.)
        .child(icon(if hide { &RIGHT } else { &CHEVRON_DOWN }, 12.).color(p.muted))
        .child(head(title, p))
        .child(spacer())
        .child(label(paths.len().to_string(), 11., 500., p.muted))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if favorites {
                s.prefs.hide_favorites = !s.prefs.hide_favorites;
            } else {
                s.prefs.hide_recent = !s.prefs.hide_recent;
            }
            tx.instant();
        }),
    );
    if !hide {
        let mut list = col()
            .key(format!("{key}-folders"))
            .w_full()
            .px(6.)
            .h(26. * paths.len().min(cap) as f32)
            .scroll(ScrollSpec::default());
        for (i, path) in paths.iter().enumerate() {
            let folder = path.to_owned();
            let saved = folder.clone();
            let name = folder
                .file_name()
                .unwrap_or(folder.as_os_str())
                .to_string_lossy()
                .to_string();
            list = list.child(
                click(&format!("{key}-{i}"), &name, p)
                    .w_full()
                    .h(26.)
                    .px(7.)
                    .border(0., p.line)
                    .fill(Color::TRANSPARENT)
                    .help(folder.display().to_string())
                    .on_secondary_press(move |_: &mut State, point, tx: &mut Tx| {
                        let path = saved.clone();
                        let menu = PopupMenu::new()
                            .item(PopupItem::new(
                                "remove",
                                if favorites {
                                    "Remove from Favorites"
                                } else {
                                    "Remove from Recent Folders"
                                },
                            ))
                            .item(PopupItem::new("reveal", SHOW_IN));
                        tx.popup_menu(menu, point, move |s: &mut State, pick, tx| match pick {
                            Some("remove") => {
                                let list = if favorites {
                                    &mut s.prefs.favorites
                                } else {
                                    &mut s.prefs.recent
                                };
                                list.retain(|p| p != &path);
                                s.persist();
                                tx.instant();
                            }
                            Some("reveal") => {
                                if let Err(e) = tx.reveal_path(&path) {
                                    s.status = e.to_string();
                                }
                            }
                            _ => {}
                        });
                    })
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        s.open(vec![folder.clone()], false, tx)
                    })
                    .child(icon(if favorites { &STAR } else { &FOLDER }, 14.).color(p.muted))
                    .child(label(name, 12., 450., p.ink).min_w(0.).grow(1.)),
            );
        }
        section = section.child(list).pb(5.);
    }
    section
}

pub(super) fn view(s: &State, p: Palette, width: f32, height: f32) -> El {
    let p = p.ocean();
    let compact = height < 660. && s.prefs.large_cover;
    let cap = if compact { 1 } else { 3 };
    let mut content = col()
        .key("sidebar")
        .clip_rounded(0.)
        .w(width)
        .h_full()
        .grain(Browser, p)
        .child(album(s, p, width, compact))
        .child(line(p))
        .child(tree(s, p, width));
    if !s.prefs.favorites.is_empty() {
        content = content.child(bookmarks(s, p, true, cap));
    }
    if !s.prefs.recent.is_empty() {
        content = content.child(bookmarks(s, p, false, cap));
    }
    let mut footer = col().w_full().padding(7.).gap(6.);
    let pending = s.editor.history.pending().len();
    if pending > 0 {
        footer = footer.child(
            button("drafts-page", &format!("Unsaved drafts  ·  {pending}"), p)
                .w_full()
                .on_press(State::drafts_page),
        );
    }
    let action = |key: &str, title: &str, glyph: &'static Icon| {
        click(key, title, p)
            .min_w(0.)
            .grow(1.)
            .px(4.)
            .gap(5.)
            .h(27.)
            .border(0., p.line)
            .fill(Color::TRANSPARENT)
            .child(icon(glyph, 14.).color(p.muted))
            .child(label(title, 12., 520., p.ink))
    };
    content.child(line(p)).child(
        footer.child(
            row()
                .w_full()
                .items_center()
                .gap(3.)
                .child(
                    action("demo", "Demo", &DISC)
                        .help(keys("Open the demo album · ⇧⌘D"))
                        .on_press(State::demo),
                )
                .child(
                    action("history", "History", &HISTORY)
                        .help(keys("History and recovery · ⇧⌘H"))
                        .on_press(State::history_page),
                ),
        ),
    )
}
