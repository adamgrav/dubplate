use super::*;

/// A non-modal list lives with the text field. Keeping it in the inspector's
/// scroll area makes mouse and keyboard interaction independent of window size.
pub(super) fn picker(s: &State, p: Palette) -> El {
    let e = &s.editor;
    let (key, values) = e.proposed_field();
    let options = if e.picker.open {
        e.suggestions()
    } else {
        Vec::new()
    };
    let expanded = !options.is_empty();
    let mut name = field("extra-name", "Field name", &e.custom_key, p)
        .role("combobox")
        .expanded(expanded)
        .auto_complete(rune::AutoComplete::List)
        .has_popup(rune::HasPopup::Listbox)
        .help("Search by name or type a custom tag. Use ↓ and Return to choose.")
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .on_key_preview(State::picker_key)
        .on_focus_change(|s: &mut State, on, tx: &mut Tx| {
            if on {
                s.editor.picker.open = true;
                tx.instant();
            }
        })
        .on_edit(|s: &mut State| &mut s.editor.custom_key);
    if expanded {
        name = name.controls("field-options");
        if let Some((id, _)) = e.picker.cursor.and_then(|n| options.get(n)) {
            name = name.active_descendant(format!("suggest-{id}"));
        }
    }
    let mut picker = col()
        .key("field-picker")
        .gap(3.)
        .w_full()
        .on_focus_within_change(|s: &mut State, within, tx: &mut Tx| {
            if !within && s.editor.picker.open {
                s.editor.picker = Default::default();
                tx.instant();
            }
        })
        .child(
            row().w_full().items_center().gap(4.).child(name).child(
                symbol("field-list", "Browse common fields", &CHEVRON_DOWN, p)
                    .preserve_focus_on_press(true)
                    .expanded(expanded)
                    .fill(p.control)
                    .border(1., p.line)
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        if s.editor.picker.open {
                            s.editor.picker = Default::default();
                        } else {
                            s.editor.picker.open = true;
                            tx.focus("extra-name", true);
                            tx.scroll_to_instant("field-options", 0., 0.);
                        }
                        tx.instant();
                    }),
            ),
        );
    if expanded {
        let mut list = col()
            .key("field-options")
            .w_full()
            .h(4. + options.len().min(5) as f32 * 27.)
            .padding(2.)
            .radius(6.)
            .fill(p.control)
            .border(1., p.line)
            .role("listbox")
            .label("Common fields")
            .scroll(ScrollSpec::default());
        for (i, (id, title)) in options.into_iter().enumerate() {
            let selected = e.picker.cursor == Some(i);
            let ink = if selected { p.inverse } else { p.ink };
            let bg = if selected {
                p.selected
            } else {
                Color::TRANSPARENT
            };
            let mut item = row()
                .key(format!("suggest-{id}"))
                .w_full()
                .h(27.)
                .items_center()
                .px(7.)
                .gap(6.)
                .radius(4.)
                .fill(bg)
                .hover(if selected { bg } else { p.hover })
                .cursor(Cursor::Pointer)
                .label(format!("{title} · {id}"))
                .help(id)
                .role("option")
                .a11y_selected(selected)
                .preserve_focus_on_press(true)
                .on_press(move |s: &mut State, tx: &mut Tx| s.choose_field(id, tx))
                .child(label(title, 12., 530., ink).min_w(0.).grow(1.));
            if e.field(id)
                .is_some_and(|n| e.fields[n].mixed || !e.fields[n].text.text.is_empty())
            {
                item = item.child(icon(&TICK, 13.).color(ink));
            }
            list = list.child(item);
        }
        picker = picker.child(list);
    }
    let exists = e
        .field(&key)
        .is_some_and(|n| e.fields[n].mixed || !e.fields[n].text.text.is_empty());
    let issue = if key.is_empty() {
        None
    } else {
        s.check_field(&key, &values).err()
    };
    let ready = !values.is_empty() && !key.is_empty() && issue.is_none();
    let value = field("extra-value", "Value", &e.custom_value, p)
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .on_edit(|s: &mut State| &mut s.editor.custom_value)
        .on_submit(State::add_custom);
    let mut content = col().w_full().gap(4.).child(picker).child(
        row().w_full().gap(4.).items_center().child(value).child(
            button("extra-add", if exists { "Replace" } else { "Add" }, p)
                .disabled(!ready)
                .on_press(State::add_custom),
        ),
    );
    let explanation = if let Some(error) = &issue {
        error.to_string()
    } else if key.is_empty() {
        "Choose a field or type a custom name.".into()
    } else if let Some(hint) = e.rules.hint(&key) {
        hint.into()
    } else if exists {
        "Replaces this field on the selection.".into()
    } else if key == "ISRC" {
        "Example · USABC2600001".into()
    } else {
        format!("Tag name · {key}")
    };
    content = content.child(
        text(explanation)
            .key("field-hint")
            .font(TextStyle::new(11.5, 480.))
            .w_full()
            .wrap()
            .color(if issue.is_some() {
                p.accent_text
            } else {
                p.muted
            }),
    );
    content
}
