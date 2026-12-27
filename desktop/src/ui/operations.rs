use super::*;
use crate::operations::{Action, Group, Page};
use dubplate_engine::save::Phase;

pub(super) fn primary(key: &str, title: &str, p: Palette) -> El {
    click(key, title, p)
        .fill(c(0xff6035))
        .border(0., p.accent)
        .hover(c(0xff7546))
        .press(c(0xdc4b20))
        .child(label(title, 12., 650., c(0x1b1716)))
}
pub(super) fn header(
    s: &State,
    p: Palette,
    insets: rune::ChromeInsets,
    title: &str,
    sub: &str,
) -> El {
    let mut bar = row()
        .w_full()
        .key("page-header")
        .h(PAGE_HEADER_HEIGHT)
        .window_drag()
        .items_center()
        .gap(14.)
        .pl(chrome_padding(insets.leading))
        .pr(chrome_padding(insets.trailing))
        .grain(Panel, p);
    if !s.ops.writing {
        bar = bar
            .child(symbol("back", "Back to tracks · Esc", &LEFT, p).on_press(State::exit_review));
    }
    bar = bar.child(
        col()
            .w(0.)
            .min_w(0.)
            .grow(1.)
            .gap(5.)
            .child(label(title, 20., 650., p.ink))
            .child(label(sub, 12., 450., p.muted).help(sub).w_full()),
    );
    if s.ops.page == Page::Convert
        && !s.queue.running
        && !s.queue.finished
        && s.queue.preset_edit.is_none()
    {
        bar = bar.child(super::presets::button_for_presets(s, p));
    }
    if !s.ops.writing && s.ops.page != Page::History {
        bar = bar.child(button("activity", "History & recovery", p).on_press(State::history_page));
    }
    bar
}

fn footer(s: &State, p: Palette, action: El) -> El {
    let msg = s.ops.error.as_ref().unwrap_or(&s.ops.message);
    let primary = if s.ops.writing {
        button("stop-write", "Cancel", p).on_press(|s: &mut State| s.ops.cancel())
    } else {
        action
    };
    row()
        .w_full()
        .h(68.)
        .items_center()
        .gap(14.)
        .px(25.)
        .grain(Panel, p)
        .child(
            text(msg.clone())
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .font(TextStyle::new(13., 510.))
                .color(if s.ops.error.is_some() {
                    p.warning
                } else {
                    p.ink
                })
                .wrap()
                .help(msg),
        )
        .child(primary)
}
fn cell(v: &str, p: Palette) -> El {
    label(v, 12.5, 500., p.ink).help(v).w(0.).min_w(0.).grow(1.)
}
pub(super) fn review(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let ops = &s.ops;
    let unavailable;
    let sub = if ops.needs_conversion {
        "The original format cannot store all of these edits. Convert to a tagged format or choose a different selection."
    } else if let Some(reason) = s.update_restriction() {
        unavailable = format!("Export copies only · {reason} Originals and drafts stay in place.");
        &unavailable
    } else if ops.direct {
        "Each verified file replaces its original. History can undo the save."
    } else {
        "Write verified copies to a new folder. Existing names are never overwritten."
    };
    let mut surface = col()
        .key("review")
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(header(s, p, insets, "Review changes", sub))
        .child(line(p));
    if !ops.writing {
        let mut controls = row()
            .key("review-controls")
            .w_full()
            .items_center()
            .px(25.)
            .h(58.)
            .gap(5.);
        if let Some(reason) = s.update_restriction() {
            controls = controls.child(
                inactive("direct", "Update originals", p)
                    .h(27.)
                    .help(reason),
            );
        } else {
            controls = controls.child(pill("direct", "Update originals", ops.direct, p).on_press(
                |s: &mut State, tx: &mut Tx| {
                    s.ops.direct = true;
                    s.check_plan(tx);
                },
            ));
        }
        controls = controls.child(pill("copies", "Export copies", !ops.direct, p).on_press(
            |s: &mut State, tx: &mut Tx| {
                s.ops.direct = false;
                s.check_plan(tx);
            },
        ));
        if !ops.direct {
            controls = controls.child(el().w(15.));
            for (id, name, group) in [
                ("changed", "Edited", Group::Edits),
                ("selected", "Selected", Group::Selection),
                ("all", "All tracks", Group::Folder),
            ] {
                controls = controls.child(pill(id, name, ops.group == group, p).px(8.).on_press(
                    move |s: &mut State, tx: &mut Tx| {
                        s.ops.group = group;
                        s.check_plan(tx);
                    },
                ));
            }
            controls = controls.child(el().w(10.));
            if let Some(path) = &ops.output {
                controls = controls.child(cell(&path.display().to_string(), p));
            } else {
                controls = controls.child(spacer());
            }
            if !ops.needs_conversion {
                controls = controls.child(
                    button("copy-folder", "Choose folder…", p).on_press(State::choose_copies),
                );
            }
        }
        surface = surface.child(controls);
    }
    let columns = row()
        .w_full()
        .h(34.)
        .items_center()
        .gap(14.)
        .px(26.)
        .grain(Panel, p)
        .child(if ops.grouped.len() < ops.lines.len() {
            button(
                "show-changes",
                if ops.by_file {
                    "Group changes"
                } else {
                    "Show individual files"
                },
                p,
            )
            .w(188.)
            .h(26.)
            .on_press(|s: &mut State, tx: &mut Tx| {
                s.ops.by_file = !s.ops.by_file;
                tx.scroll_to_instant("review-scroll", 0., 0.);
                tx.instant();
            })
        } else {
            head("Source", p).w(188.)
        })
        .child(head("Field", p).w(154.))
        .child(head("Before", p).w(0.).grow(1.))
        .child(head("After", p).w(0.).grow(1.));
    let list = col()
        .w_full()
        .key("change-list")
        .growth(rune::GrowthSpec::default())
        .virtual_rows(
            if ops.by_file {
                ops.lines.len()
            } else {
                ops.grouped.len()
            },
            35.,
            |_: &State, i| Cow::Owned(format!("change-{i}")),
            move |s: &State, i| {
                let Some(v) = s.ops.visible_line(i) else {
                    return el();
                };
                row()
                    .w_full()
                    .h(35.)
                    .items_center()
                    .gap(14.)
                    .px(26.)
                    .fill(p.stripe(i))
                    .child(if v.count > 1 && !s.ops.by_file {
                        label(format!("{} tracks", v.count), 12.5, 600., p.ink)
                            .w(188.)
                            .help("Show individual files to see each track")
                    } else {
                        label(&v.file, 12.5, 600., p.ink).w(188.).help(&v.source)
                    })
                    .child(label(&v.field, 11., 600., p.muted).w(154.).help(&v.field))
                    .child(cell(&v.before, p).color(p.muted))
                    .child(cell(&v.after, p))
            },
        );
    let title = if ops.direct {
        "Save changes"
    } else {
        "Write copies"
    };
    let action = if ops.needs_conversion && !s.queue.running {
        primary("convert-edits", "Convert…", p).on_press(|s: &mut State, tx: &mut Tx| {
            let group = s.ops.group;
            s.exit_review(tx);
            s.show_queue(tx);
            s.queue.group = group;
        })
    } else if ops.plan.is_some() {
        primary("write", title, p).on_press(State::write_review)
    } else if ops.error.is_some() {
        button("recheck", "Check again", p).on_press(State::check_plan)
    } else {
        inactive("write", title, p)
    };
    surface
        .child(columns)
        .child(line(p))
        .child(
            col()
                .key("review-scroll")
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(list),
        )
        .child(line(p))
        .child(footer(s, p, action))
}

fn confirm(s: &mut State, action: Action, index: Option<usize>) {
    s.ops.confirmation = Some((action, index));
    s.ops.error = None;
    s.ops.message = match action {
        Action::Restore => "Undo this save? The original files return and its edits are removed.",
        Action::Clean => "Remove the data for undoing this save? The audio files stay as they are.",
    }
    .into();
}
pub(super) fn activity(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let ops = &s.ops;
    let active = !ops.writing && ops.confirmation.is_none();
    let mut surface = col()
        .key("history")
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(header(
            s,
            p,
            insets,
            "History & recovery",
            "Restore undoes a save. If a file was saved more than once, start with the newest.",
        ))
        .child(line(p));
    if let Some(log) = &ops.archive
        && !log.files.is_empty()
    {
        let mut bar = row().h(55.).w_full().items_center().px(25.).gap(7.);
        let which = log.which;
        bar = bar.child(label(
            format!(
                "Operation {} of {}  ·  {} tracks",
                log.files.len() - which,
                log.files.len(),
                log.entries.len()
            ),
            13.,
            600.,
            p.ink,
        ));
        if active {
            if which + 1 < log.files.len() {
                bar = bar.child(
                    button("older", "Earlier", p)
                        .on_press(move |s: &mut State, tx: &mut Tx| s.load_journal(which + 1, tx)),
                );
            }
            if which > 0 {
                bar = bar.child(
                    button("later", "Later", p)
                        .on_press(move |s: &mut State, tx: &mut Tx| s.load_journal(which - 1, tx)),
                );
            }
            bar = bar.child(
                button("reload-activity", "Refresh", p)
                    .on_press(move |s: &mut State, tx: &mut Tx| s.load_journal(which, tx)),
            );
            bar = bar.child(spacer());
            if log.entries.iter().any(|e| e.can_restore()) {
                bar = bar.child(
                    button("restore-all", "Restore all…", p)
                        .on_press(|s: &mut State| confirm(s, Action::Restore, None)),
                );
            }
            if log.entries.iter().any(|e| e.can_clean()) {
                bar = bar.child(
                    button("clean-all", "Clean up…", p)
                        .on_press(|s: &mut State| confirm(s, Action::Clean, None)),
                );
            }
        }
        let list = col()
            .key("archive-entries")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                log.entries.len(),
                58.,
                |_: &State, i| Cow::Owned(format!("archive-{i}")),
                move |s: &State, i| {
                    let Some(entry) = s.ops.archive.as_ref().and_then(|a| a.entries.get(i)) else {
                        return el();
                    };
                    let path = if entry.phase == Phase::Restored {
                        &entry.source
                    } else {
                        &entry.destination
                    };
                    let title = path.file_name().unwrap_or_default().to_string_lossy();
                    let text = if let Some((copy,_))=&entry.recovered{
                        format!("Recovered to {}",copy.display())
                    } else if entry.phase==Phase::Conflict && entry.can_extract(){
                        "Export the retained version separately before cleanup.".into()
                    } else if entry.phase==Phase::Conflict && entry.undo.is_some(){
                        "Changed after this save. Undo any later save first.".into()
                    } else {entry.message.clone().unwrap_or_else(||path.display().to_string())};
                    let muted = if matches!(
                        entry.phase,
                        Phase::Completed | Phase::Cleaned | Phase::Restored
                    ) {
                        p.muted
                    } else {
                        p.warning
                    };
                    let mut r = row()
                        .w_full()
                        .h(58.)
                        .px(25.)
                        .gap(9.)
                        .items_center()
                        .fill(p.stripe(i))
                        .child(label(entry.phase.label(), 12., 600., muted).w(137.))
                        .child(
                            col()
                                .w(0.)
                                .min_w(0.)
                                .grow(1.)
                                .gap(5.)
                                .child(label(title, 13., 600., p.ink).w_full())
                                .child(label(&text, 11.5, 450., p.muted).help(&text).w_full()),
                        );
                    if active {
                        if entry.can_extract(){
                            r=r.child(button(&format!("extract-backup-{i}"),"Export backup…",p)
                                .help("Save the retained version separately without replacing any file")
                                .on_press(move |s:&mut State,tx:&mut Tx|s.extract_retained(i,tx)));
                        }
                        if entry.can_restore() {
                            r = r.child(button(&format!("restore-{i}"), "Restore…", p).on_press(
                                move |s: &mut State| confirm(s, Action::Restore, Some(i)),
                            ));
                        }
                        if entry.can_clean() {
                            r =
                                r.child(button(&format!("clean-{i}"), "Clean up…", p).on_press(
                                    move |s: &mut State| confirm(s, Action::Clean, Some(i)),
                                ));
                        }
                        let file = path.clone();
                        r = r.child(
                            symbol(&format!("reveal-{i}"), REVEAL_IN, &REVEAL, p)
                                .on_press(move |s: &mut State, tx: &mut Tx| {
                                    if let Err(e) = tx.reveal_path(&file) {
                                        s.ops.error = Some(e.to_string());
                                    }
                                }),
                        );
                    }
                    r
                },
            );
        surface = surface.child(bar).child(
            col()
                .key("activity-scroll")
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    } else {
        surface = surface.child(col().w_full().grow(1.).center().child(label(
            if ops.busy() {
                "Loading…"
            } else {
                "No file operations yet"
            },
            15.,
            540.,
            p.muted,
        )));
    }
    let buttons = if let Some((action, _)) = ops.confirmation {
        row()
            .gap(7.)
            .child(button("decline", "Cancel", p).on_press(|s: &mut State| {
                s.ops.confirmation = None;
                s.ops.message.clear();
            }))
            .child(
                primary(
                    "confirm",
                    if action == Action::Restore {
                        "Restore originals"
                    } else {
                        "Remove undo data"
                    },
                    p,
                )
                .on_press(State::confirm_recovery),
            )
    } else {
        button("done", "Back to tracks", p).on_press(State::exit_review)
    };
    surface.child(line(p)).child(footer(s, p, buttons))
}
