//! Named conversion settings contain no source paths, selections or destination.
use super::*;
use crate::queue::PresetEdit;
use dubplate_engine::convert::Settings;

fn description(settings: &Settings) -> String {
    format!(
        "{} · {} · {}",
        settings.format.label(),
        settings.quality_name(),
        settings.metadata.name()
    )
}

pub(super) fn button_for_presets(s: &State, p: Palette) -> El {
    let title = if s.prefs.conversion_default.is_some() {
        "My presets · Default set"
    } else {
        "My presets"
    };
    button("my-presets", title, p)
        .help("Save conversion settings or choose how each new conversion starts")
        .on_press(menu)
}

fn menu(s: &mut State, tx: &mut Tx) {
    let current = s.conversion_settings();
    let mut list = PopupMenu::new();
    let mut active = None;
    for (i, (name, settings)) in s.prefs.presets.iter().enumerate() {
        let on = settings == &current;
        if on {
            active = Some(name.clone());
        }
        list = list.item(
            PopupItem::new(
                format!("use-{i}"),
                format!("{name}  ·  {}", description(settings)),
            )
            .checked(on),
        );
    }
    if !s.prefs.presets.is_empty() {
        list = list.separator();
    }
    let valid = dubplate_engine::template::Template::parse(&current.template).is_ok();
    list = list.item(PopupItem::new("save", "Save current settings as…").enabled(valid));
    if let Some(name) = &active {
        list = list.item(PopupItem::new("remove", format!("Remove “{name}”…")));
    }
    list = list.separator();
    if let Some(default) = &s.prefs.conversion_default {
        list = list.item(PopupItem::new(
            "recall",
            format!("Load default  ·  {}", description(default)),
        ));
    }
    list = list
        .item(
            PopupItem::new("pin", "Use current settings as default")
                .enabled(valid)
                .checked(s.prefs.conversion_default.as_ref() == Some(&current)),
        )
        .item(
            PopupItem::new("remember", "Remember last settings")
                .checked(s.prefs.conversion_default.is_none()),
        );
    tx.popup_menu(list, "my-presets", move |s: &mut State, pick, tx| {
        if s.queue.running || s.queue.finished || s.ops.page != crate::operations::Page::Convert {
            return;
        }
        match pick {
            Some("save") if valid => {
                s.queue.preset_edit = Some(PresetEdit::Save);
                s.queue.preset_name = TextEdit::new("");
                tx.focus("preset-name", true);
            }
            Some("remove") => s.queue.preset_edit = active.clone().map(PresetEdit::Remove),
            Some("pin") if valid => {
                s.prefs.conversion_default = Some(current.clone());
                s.persist();
            }
            Some("remember") => {
                s.prefs.conversion_default = None;
                s.persist();
            }
            Some(id) => {
                let saved = if id == "recall" {
                    s.prefs.conversion_default.clone()
                } else {
                    id.strip_prefix("use-")
                        .and_then(|n| n.parse::<usize>().ok())
                        .and_then(|i| s.prefs.presets.values().nth(i))
                        .cloned()
                };
                if let Some(settings) = saved {
                    s.load_conversion(settings);
                }
            }
            None => return,
        }
        tx.instant();
    });
}

fn problem(s: &State) -> Option<&'static str> {
    let name = s.queue.preset_name.text.trim();
    if name.is_empty() {
        return Some("Choose a name for these settings.");
    }
    if name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Some("Use up to 60 characters on one line.");
    }
    if s.prefs
        .presets
        .keys()
        .any(|k| k.to_lowercase() == name.to_lowercase())
    {
        return Some("That name is already in use.");
    }
    let current = s.conversion_settings();
    if s.prefs.presets.values().any(|v| v == &current) {
        return Some("These settings are already saved.");
    }
    if dubplate_engine::template::Template::parse(&s.queue.pattern.text).is_err() {
        return Some("Correct the filename pattern first.");
    }
    None
}

fn finish(s: &mut State, tx: &mut Tx) {
    match &s.queue.preset_edit {
        Some(PresetEdit::Save) if problem(s).is_none() => {
            let name = s.queue.preset_name.text.trim().to_owned();
            let settings = s.conversion_settings();
            s.prefs.presets.insert(name, settings);
        }
        Some(PresetEdit::Remove(name)) => {
            s.prefs.presets.remove(name);
        }
        _ => return,
    }
    s.persist();
    s.cancel_preset_edit(tx);
}

pub(super) fn edit(s: &State, mode: &PresetEdit, p: Palette) -> El {
    let mut bar = row()
        .key("edit-preset")
        .w_full()
        .h(70.)
        .gap(10.)
        .items_center()
        .px(14.)
        .radius(7.)
        .fill(p.panel);
    let action = match mode {
        PresetEdit::Save => {
            let error = problem(s);
            bar = bar
                .child(
                    field("preset-name", "Preset name", &s.queue.preset_name, p)
                        .w(220.)
                        .on_edit(|s: &mut State| &mut s.queue.preset_name)
                        .on_key_preview(|s: &mut State, ev, tx| {
                            if ev.key != rune::Key::Escape {
                                return false;
                            }
                            s.cancel_preset_edit(tx);
                            true
                        })
                        .on_submit(finish),
                )
                .child(
                    label(
                        error.unwrap_or(
                            "Includes format, quality, rate, metadata and filename pattern.",
                        ),
                        12.,
                        500.,
                        p.muted,
                    )
                    .min_w(0.)
                    .grow(1.),
                );
            if error.is_some() {
                inactive("confirm-preset", "Save preset", p)
            } else {
                operations::primary("confirm-preset", "Save preset", p).on_press(finish)
            }
        }
        PresetEdit::Remove(name) => {
            bar = bar.child(
                label(
                    format!("Remove “{name}” from My presets?"),
                    13.,
                    550.,
                    p.ink,
                )
                .min_w(0.)
                .grow(1.),
            );
            operations::primary("confirm-preset", "Remove", p).on_press(finish)
        }
    };
    bar.child(button("cancel-preset", "Cancel", p).on_press(State::cancel_preset_edit))
        .child(action)
}
