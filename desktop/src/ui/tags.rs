use super::*;
use crate::editor::{BASIC, Tab, TagAccess};

pub(super) fn input(s: &State, p: Palette, n: usize, inline: bool) -> El {
    let f = &s.editor.fields[n];
    if !inline && s.editor.inline.as_deref() == Some(&f.key) {
        return row()
            .items_center()
            .h(31.)
            .px(9.)
            .fill(p.field)
            .radius(6.)
            .child(label(&f.text.text, 13., 450., p.ink).w_full());
    }
    let key = if inline {
        "inline".into()
    } else {
        format!("tag-{}", f.key)
    };
    let title = if !f.mixed {
        ""
    } else if inline || matches!(n, 4..=9 | 12 | 13) {
        "Mixed"
    } else {
        "Mixed · unchanged"
    };
    // A single line would drop breaks from pasted text and hide existing ones.
    let long = matches!(f.key.as_str(), "COMMENT" | "DESCRIPTION" | "LYRICS")
        || f.text.text.contains(['\n', '\r']);
    let build = if long && !inline {
        growing_field
    } else {
        field
    };
    let mut input = build(&key, title, &f.text, p)
        .label(&f.label)
        .focusable(true)
        .on_edit_opt(move |s: &mut State| s.editor.fields.get_mut(n).map(|field| &mut field.text));
    if s.editor.rules.protected(&f.key) {
        return input
            .disabled(true)
            .help("Speaker layout is managed by the file format.");
    }
    if let Some(hint) = s.editor.rules.hint(&f.key) {
        input = input.help(hint);
    }
    if f.mixed {
        input = input.help("Different values. Leave blank to keep each track’s value.");
    }
    if f.error.is_some() {
        input = input.border(1., p.warning);
    }
    if inline {
        let active = s.library.active;
        input = input
            .h(27.)
            .py(5.)
            .on_submit(State::next_inline)
            .on_focus_change(move |s: &mut State, focused, tx: &mut Tx| {
                // Return can already have opened the next row by the time
                // the old cell reports losing focus.
                if !focused && s.library.active == active && s.editor.inline.take().is_some() {
                    s.poll_edits();
                    tx.instant();
                }
            });
    }
    input
}
fn item(s: &State, p: Palette, n: usize, raw: bool) -> El {
    let f = &s.editor.fields[n];
    let clear = f.key.clone();
    let name = if raw { &f.key } else { &f.label };
    let original = s
        .library
        .current()
        .and_then(|r| r.track.as_ref())
        .and_then(|t| t.tags.get(&f.key))
        .map(|v| v.join(" · "))
        .unwrap_or_else(|| "Empty".into());
    let mut title = row().w_full().h(24.).items_center().child(
        label(
            if raw {
                name.clone()
            } else {
                name.to_uppercase()
            },
            10.5,
            600.,
            if f.dirty { p.accent_text } else { p.muted },
        )
        .font(TextStyle::new(10.5, 600.).tracking(if raw { 0. } else { 0.45 }))
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .help(if f.dirty {
            format!("On disk · {original}")
        } else {
            f.key.clone()
        }),
    );
    if !s.editor.rules.protected(&f.key) && (f.mixed || !f.text.text.is_empty()) {
        title = title.child(
            symbol(
                &format!("clear-{}", f.key),
                &format!("Clear {name} for this selection"),
                &CLEAR,
                p,
            )
            .size(24., 24.)
            .on_press(move |s: &mut State| s.set_field(&clear, vec![])),
        );
    }
    let mut body = col()
        .key(format!("field-{}", f.key))
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .gap(1.)
        .child(title)
        .child(input(s, p, n, false).w_full());
    if let Some(msg) = &f.error {
        body = body.child(
            text(msg.clone())
                .font(TextStyle::new(11., 520.))
                .color(p.warning)
                .w_full()
                .wrap(),
        );
    }
    body
}

fn form(s: &State, p: Palette, raw: bool) -> El {
    let editor = &s.editor;
    let mut body = col().w_full().gap(4.).px(14.).py(11.);
    if let Some(message) = &editor.storage_error {
        body = body.child(
            text(message.clone())
                .key("draft-error")
                .font(TextStyle::new(12., 500.))
                .color(p.warning)
                .w_full()
                .wrap(),
        );
    }
    if editor.conflicts > 0 {
        return body.child(text("A source changed after editing. Its draft is separate. Discard the selected drafts to use the current tags.").w_full().wrap().color(p.warning)).child(button("discard","Discard selected drafts",p).on_press(State::discard));
    }
    if editor.fields.is_empty() {
        let message = if s.library.scan.is_some() {
            "Reading metadata…"
        } else {
            "Select readable tracks to edit their tags."
        };
        return body.child(text(message).w_full().wrap().color(p.muted));
    }
    let count = s.library.selected.len();
    let title = if count == 1 {
        "Track details".into()
    } else {
        format!("{count} tracks")
    };
    let mut actions = row()
        .key("edit-actions")
        .items_center()
        .w_full()
        .gap(2.)
        .child(label(title, 16., 620., p.ink))
        .child(spacer());
    for (flag, key, icon, desc, can) in [
        (
            false,
            "undo",
            &UNDO,
            "Undo edits · ⌘Z",
            editor.history.can_undo(),
        ),
        (
            true,
            "redo",
            &REDO,
            "Redo edits · ⇧⌘Z",
            editor.history.can_redo(),
        ),
    ] {
        let control = symbol(key, desc, icon, p).size(26., 26.);
        actions = actions.child(if can {
            control.on_press(move |s: &mut State, tx: &mut Tx| s.history(flag, tx))
        } else {
            control.disabled(true).opacity(0.35)
        });
    }
    body = body.child(actions);
    if let TagAccess::ConversionOnly(reason) = &editor.access {
        let message = if count == 1 {
            "Tag edits are available for conversion only."
        } else {
            "Some tracks only support tag edits during conversion."
        };
        body = body.child(
            text(message)
                .key("tag-capability")
                .color(p.muted)
                .font(TextStyle::new(12., 500.))
                .w_full()
                .wrap()
                .help(reason),
        );
    } else if let TagAccess::CopyOnly(reason) = &editor.access {
        body = body.child(
            text(if s.library.demo {
                "Demo album · Export copies only".to_owned()
            } else {
                format!("Export copies only · {reason}")
            })
            .key("copy-capability")
            .font(TextStyle::new(12., 500.))
            .w_full()
            .wrap()
            .color(p.muted),
        );
    }
    if raw {
        body = body.child(super::fields::picker(s, p)).child(line(p));
    }
    let mut i = 0;
    while i < editor.fields.len() {
        if raw {
            if !editor.fields[i].mixed
                && !editor.fields[i].dirty
                && editor.fields[i].text.text.is_empty()
            {
                i += 1;
                continue;
            }
        } else if i >= BASIC.len() || !editor.open_more && i >= 12 {
            break;
        }
        let mut r = row()
            .key(format!("field-row-{i}"))
            .w_full()
            .gap(10.)
            .child(item(s, p, i, raw));
        if !raw && matches!(i, 4 | 6 | 8 | 12) {
            i += 1;
            r = r.child(item(s, p, i, false));
        }
        body = body.child(r);
        i += 1;
    }
    if !raw {
        body = body.child(
            button(
                "more-tags",
                if editor.open_more {
                    "Fewer fields"
                } else {
                    "More fields"
                },
                p,
            )
            .w_full()
            .mt(5.)
            .on_press(|s: &mut State| s.editor.open_more = !s.editor.open_more),
        );
    }
    body = body.child(
        text("Separate multiple artists, composers or genres with a semicolon and space.")
            .mt(8.)
            .w_full()
            .wrap()
            .font(TextStyle::new(11., 450.))
            .color(p.muted),
    );
    if !editor.history.pending().is_empty()
        && s.library
            .selected
            .iter()
            .any(|&i| s.library.rows[i].edited.is_some())
    {
        body = body.child(
            button("discard", "Discard selected drafts", p)
                .w_full()
                .on_press(State::discard),
        );
    }
    body
}
pub(super) fn view(s: &State, p: Palette, width: f32) -> El {
    let mut tabs = row().w_full().gap(1.).px(9.).h(46.).items_center();
    for (k, name, tab) in [
        ("tags", "Tags", Tab::Tags),
        ("raw", "Fields", Tab::Raw),
        ("art", "Art", Tab::Artwork),
        ("info", "Info", Tab::Info),
    ] {
        tabs = tabs.child(
            pill(k, name, s.editor.tab == tab, p)
                .px(1.)
                .w(0.)
                .grow(1.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.editor.picker = Default::default();
                    s.editor.tab = tab;
                    tx.scroll_to_instant("inspector", 0., 0.);
                    tx.instant();
                }),
        );
    }
    let body = match s.editor.tab {
        Tab::Info => super::info(s, p).key("info-panel"),
        Tab::Tags => form(s, p, false).key("tag-form"),
        Tab::Raw => form(s, p, true).key("raw-form"),
        Tab::Artwork => artwork(s, p, width).key("artwork-panel"),
    };
    col()
        .key("details")
        .clip_rounded(0.)
        .w(width)
        .h_full()
        .grain(Panel, p)
        .child(tabs)
        .child(line(p))
        .child(
            col()
                .key("inspector")
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(body),
        )
}
fn artwork(s: &State, p: Palette, width: f32) -> El {
    let mut body = col().w_full().padding(15.).gap(10.);
    let art = &s.artwork;
    if let Some(adjustment) = &art.adjustment {
        return adjust_art(s, p, width, adjustment);
    }
    let kind = art.kind;
    let mut tabs = row().w_full().gap(4.);
    for (id, name, n) in [
        ("front", "Front", 3),
        ("back", "Back", 4),
        ("leaflet", "Booklet", 5),
    ] {
        tabs = tabs.child(
            pill(id, name, n == kind, p)
                .px(1.)
                .w(0.)
                .grow(1.)
                .on_press(move |s: &mut State| s.artwork.kind = n),
        );
    }
    body = body.child(tabs);
    let restriction = s.editor.rules.artwork_restriction(kind);
    if let Some(reason) = restriction {
        body = body.child(
            text(reason)
                .key("artwork-restriction")
                .w_full()
                .wrap()
                .font(TextStyle::new(12., 500.))
                .color(p.muted),
        );
    }
    let pics = s.pictures();
    let pic = pics.iter().find(|p| p.kind == kind);
    let side = width - 30.;
    let mut panel = el().size(side, side).radius(9.).fill(p.line).center();
    if let Some(preview) = art.preview() {
        panel = panel
            .pixels_fit(&preview.pixels, rune::SurfaceFit::Fit)
            .clip_rounded(9.);
    } else {
        let message = if let Some(error) = art.error() {
            error
        } else if art.busy() {
            "Reading…"
        } else if restriction.is_some() {
            "Front cover only"
        } else {
            "Drop a JPEG or PNG here"
        };
        panel = panel.child(label(message, 12., 550., p.muted).shrink());
    }
    body = body.child(
        panel
            .key("image-well")
            .label("Choose artwork")
            .help(restriction.unwrap_or("Choose an image or drop a JPEG or PNG onto the window"))
            .disabled(restriction.is_some())
            .cursor(if restriction.is_some() {
                Cursor::Default
            } else {
                Cursor::Pointer
            })
            .on_press(State::choose_image),
    );
    if let Some(preview) = art.preview()
        && let Some(pic) = pic
    {
        body = body.child(
            label(
                format!(
                    "{} × {} px    ·    {}",
                    preview.width,
                    preview.height,
                    library::bytes(pic.data.len() as u64)
                ),
                12.,
                500.,
                p.muted,
            )
            .key("artwork-size"),
        );
    }
    let count = s.library.selected.len();
    let apply = if count > 1 {
        format!(" for {count} tracks")
    } else {
        String::new()
    };
    if restriction.is_none() {
        body = body.child(
            button("choose-art", &format!("Choose{apply}…"), p)
                .w_full()
                .on_press(State::choose_image),
        );
        if let Some(pic) = pic.cloned() {
            if count > 1 {
                let copy = pic.clone();
                body = body.child(
                    button("apply-art", "Apply to selection", p)
                        .w_full()
                        .on_press(move |s: &mut State| s.set_picture(kind, Some(copy.clone()))),
                );
            }
            let resize = button("resize-art", "Resize & convert…", p)
                .px(6.)
                .grow(1.)
                .help("Resize or convert this artwork")
                .disabled(art.pending())
                .on_press(move |s: &mut State, tx: &mut Tx| s.resize_picture(pic.clone(), tx));
            body = body.child(
                row()
                    .key("artwork-actions")
                    .w_full()
                    .gap(5.)
                    .child(resize)
                    .child(
                        button("remove-art", "Remove", p)
                            .px(7.)
                            .on_press(move |s: &mut State| s.set_picture(kind, None)),
                    ),
            );
        }
        body = body.child(
        text("Changes replace all images of this type on the selected tracks. Other types stay intact.").key("artwork-policy")
            .font(TextStyle::new(11.,440.)).w_full().wrap().color(p.muted));
    }
    if !pics.is_empty() {
        body = body
            .child(line(p).key("artwork-divider"))
            .child(head("Images on active track", p).key("artwork-list-title"));
        for (i, pic) in pics.into_iter().enumerate() {
            let name = format!("{} · {}", pic.name(), library::bytes(pic.data.len() as u64));
            body = body.child(
                row()
                    .key(format!("picture-{i}"))
                    .w_full()
                    .items_center()
                    .child(label(name, 12., 500., p.ink).w(0.).grow(1.).min_w(0.))
                    .child(
                        symbol(&format!("extract-{i}"), "Extract image", &EXPORT, p).on_press(
                            move |s: &mut State, tx: &mut Tx| s.export_image(pic.clone(), tx),
                        ),
                    ),
            );
        }
    }
    body
}

fn adjust_art(s: &State, p: Palette, width: f32, a: &crate::artwork::Adjustment) -> El {
    use dubplate_engine::art::Format;
    let side = (width - 30.).min(196.);
    let mut image = el().size(side, side).radius(8.).fill(p.line).center();
    let summary = if let Some((pic, cover)) = &a.output {
        image = image
            .pixels_fit(&cover.pixels, rune::SurfaceFit::Fit)
            .clip_rounded(8.);
        let format = if a.jpeg() { "JPEG" } else { "PNG" };
        format!(
            "{format}  ·  {} × {} px  ·  {} bytes",
            cover.width,
            cover.height,
            pic.data.len()
        )
    } else if let Some(error) = &a.error {
        error.clone()
    } else {
        "Preparing preview…".into()
    };
    let mut formats = row().w_full().gap(3.);
    for (id, name, format) in [
        ("art-original", "Original", Format::Original),
        ("art-jpeg", "JPEG", Format::Jpeg),
        ("art-png", "PNG", Format::Png),
    ] {
        formats = formats.child(
            pill(id, name, a.options.format == format, p)
                .px(1.)
                .w(0.)
                .grow(1.)
                .on_press(move |s: &mut State| s.adjust_picture(|o| o.format = format)),
        );
    }
    let edge = a.options.longest_edge;
    let value = edge.map_or_else(|| "Original".into(), |n| format!("{n} px"));
    let size = menu_button("art-edge", &value, p)
        .w_full()
        .label(format!("Longest edge · {value}"))
        .help("Fit within this edge without enlarging the picture")
        .on_press(move |_: &mut State, tx: &mut Tx| {
            let items = [0, 320, 600, 800, 1000, 1200, 1600, 2000, 2400, 3000, 4096]
                .into_iter()
                .map(|n| {
                    (
                        n.to_string(),
                        if n == 0 {
                            "Original size".to_owned()
                        } else {
                            format!("{n} px")
                        },
                    )
                });
            tx.popup_menu(
                PopupMenu::picker(items, &edge.unwrap_or(0).to_string()),
                "art-edge",
                |s: &mut State, id, _| {
                    if let Some(n) = id.and_then(|v| v.parse().ok()) {
                        s.adjust_picture(|o| o.longest_edge = (n != 0).then_some(n));
                    }
                },
            );
        });
    let count = s.library.selected.len();
    let title = format!("{} · Resize & convert", a.source.name());
    let body = col()
        .w_full()
        .padding(15.)
        .gap(8.)
        .child(head(title, p))
        .child(
            row().w_full().center().child(
                image
                    .key("art-preview")
                    .label(format!("{} artwork preview · {summary}", a.source.name())),
            ),
        )
        .child(
            text(summary)
                .key("art-result")
                .w_full()
                .wrap()
                .font(TextStyle::new(12., 550.))
                .color(p.ink),
        )
        .child(line(p))
        .child(head("Format", p))
        .child(formats);
    let control = |title: &str, picker: El| {
        col()
            .w(0.)
            .grow(1.)
            .gap(5.)
            .child(head(title, p))
            .child(picker)
    };
    let mut settings = row().w_full().gap(6.).child(control("Longest edge", size));
    if a.jpeg() {
        let q = a.options.jpeg_quality;
        let name = q.map_or_else(|| "Auto".into(), |n| n.to_string());
        let quality = menu_button("art-quality",&name,p).w_full().label(format!("JPEG quality · {name}"))
            .help("Auto keeps the original JPEG when possible and uses 92 for a new encode. A number forces recompression.")
            .on_press(move |_: &mut State, tx:&mut Tx| {
                let items = [0,50,60,70,76,80,84,88,90,92,95,98,100].into_iter()
                    .map(|n| (n.to_string(), if n == 0 {"Auto".to_owned()} else {n.to_string()}));
                tx.popup_menu(PopupMenu::picker(items,&q.unwrap_or(0).to_string()), "art-quality",
                    |s:&mut State,id,_| {
                        if let Some(n) = id.and_then(|v| v.parse().ok()) {
                            s.adjust_picture(|o|o.jpeg_quality=(n!=0).then_some(n));
                        }
                    });
            });
        settings = settings.child(control("JPEG quality", quality));
    }
    let note = if a.output.is_some() && !a.changed() {
        "Already fits. The original bytes are unchanged."
    } else if a.jpeg() && a.source.format().ok() == Some(Format::Png) {
        "JPEG places transparent areas on white."
    } else if a.jpeg() && a.options.jpeg_quality.is_some() {
        "Choosing a quality creates a new JPEG even at original size."
    } else if a.jpeg() {
        "Auto keeps the original JPEG when it fits. New JPEGs use quality 92."
    } else {
        "PNG keeps transparency. Pictures are never enlarged."
    };
    let caption = if count == 1 {
        "Apply".into()
    } else {
        format!("Apply to {count}")
    };
    let apply = if a.changed() {
        operations::primary("apply-resize", &caption, p).on_press(State::apply_picture)
    } else {
        inactive("apply-resize", &caption, p)
    };
    body.child(settings)
        .child(
            text(note)
                .w_full()
                .wrap()
                .font(TextStyle::new(11., 480.))
                .color(p.muted),
        )
        .child(
            row()
                .w_full()
                .gap(6.)
                .child(
                    button("cancel-resize", "Cancel", p)
                        .on_press(|s: &mut State| s.artwork.adjustment = None),
                )
                .child(apply.grow(1.)),
        )
}
