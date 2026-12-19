use super::*;
use crate::editor::{BASIC, Tab};

pub(super) fn input(s: &State, p: Palette, n: usize, inline: bool) -> El {
    let f = &s.editor.fields[n];
    if !inline && s.editor.inline.as_deref() == Some(&f.key) {
        return row()
            .items_center()
            .h(31.)
            .px(9.)
            .fill(p.control)
            .radius(6.)
            .child(label(&f.text.text, 13., 450., p.ink).w_full());
    }
    let key = if inline {
        "inline".into()
    } else {
        format!("tag-{}", f.key)
    };
    let title = if f.mixed { "Mixed · unchanged" } else { "" };
    let mut input = field(&key, title, &f.text, p)
        .label(&f.label)
        .focusable(true)
        .on_edit_opt(move |s: &mut State| s.editor.fields.get_mut(n).map(|field| &mut field.text));
    if f.error.is_some() {
        input = input.border(1., p.accent);
    }
    if inline {
        input = input.h(27.).py(5.).on_submit(State::next_inline);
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
    let mut title = row().w_full().h(17.).items_center().child(
        label(name, 11., 600., if f.dirty { p.accent } else { p.muted })
            .w(0.)
            .grow(1.)
            .min_w(0.)
            .help(if f.dirty {
                format!("On disk · {original}")
            } else {
                f.key.clone()
            }),
    );
    if f.mixed || !f.text.text.is_empty() {
        title = title.child(
            symbol(
                &format!("clear-{}", f.key),
                &format!("Clear {name} for this selection"),
                &CLEAR,
                p,
            )
            .size(18., 17.)
            .on_press(move |s: &mut State| s.set_field(&clear, vec![])),
        );
    }
    let mut body = col()
        .key(format!("field-{}", f.key))
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .gap(3.)
        .child(title)
        .child(input(s, p, n, false).w_full());
    if let Some(msg) = &f.error {
        body = body.child(
            text(msg.clone())
                .font(TextStyle::new(11., 520.))
                .color(p.accent)
                .w_full()
                .wrap(),
        );
    }
    body
}

fn form(s: &State, p: Palette, raw: bool) -> El {
    let editor = &s.editor;
    let mut body = col().w_full().gap(9.).px(14.).py(11.);
    if let Some(message) = &editor.load_error {
        body = body.child(
            text(message.clone())
                .font(TextStyle::new(12., 500.))
                .color(p.accent)
                .w_full()
                .wrap(),
        );
    }
    if editor.conflicts > 0 {
        return body.child(text("A source changed after editing. Its draft is separate. Discard the selected drafts to use the current tags.").w_full().wrap().color(p.accent)).child(button("discard","Discard selected drafts",p).on_press(State::discard));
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
        .child(label(title, 14., 620., p.ink))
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
            control.opacity(0.35)
        });
    }
    body = body.child(actions);
    if raw {
        body = body
            .child(
                row()
                    .w_full()
                    .items_center()
                    .gap(5.)
                    .child(
                        field("extra-name", "Field name", &editor.custom_key, p)
                            .w(0.)
                            .min_w(0.)
                            .grow(1.)
                            .on_edit(|s: &mut State| &mut s.editor.custom_key),
                    )
                    .child(button("extra-add", "Add", p).on_press(State::add_custom)),
            )
            .child(
                field("extra-value", "Value", &editor.custom_value, p)
                    .w_full()
                    .on_edit(|s: &mut State| &mut s.editor.custom_value)
                    .on_submit(|s: &mut State, _| s.add_custom()),
            )
            .child(line(p));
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
            .on_press(|s: &mut State| s.editor.open_more = !s.editor.open_more),
        );
    }
    body = body.child(
        text("Separate multiple artists, composers or genres with a semicolon and space.")
            .w_full()
            .wrap()
            .font(TextStyle::new(11., 450.))
            .color(p.muted),
    );
    if s.library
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
                    s.editor.tab = tab;
                    tx.scroll_to_instant("inspector", 0., 0.);
                    tx.instant();
                }),
        );
    }
    let body = match s.editor.tab {
        Tab::Info => super::info(s, p),
        Tab::Tags => form(s, p, false),
        Tab::Raw => form(s, p, true),
        Tab::Artwork => artwork(s, p, width),
    };
    col()
        .key("details")
        .w(width)
        .h_full()
        .fill(p.panel)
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
    let mut body = col().w_full().padding(16.).gap(12.);
    if let Some(art) = &s.inspect.cover {
        body = body
            .child(
                el().size(width - 32., width - 32.)
                    .pixels(&art.pixels)
                    .radius(9.),
            )
            .child(label(
                format!("{} × {} px · {} images", art.width, art.height, art.count),
                12.,
                500.,
                p.muted,
            ));
    } else {
        body = body.child(label("No embedded cover", 13., 500., p.muted));
    }
    body
}
