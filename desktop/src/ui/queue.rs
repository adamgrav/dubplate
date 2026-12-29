use super::operations::{header, primary};
use super::*;
use crate::{operations::Group, queue::Status};
use dubplate_engine::convert::{FORMATS, Format, Metadata, Progress};

fn format_menu(s: &mut State, tx: &mut Tx) {
    let choices = FORMATS.iter().map(|f| (f.label(), f.label()));
    tx.popup_menu(
        PopupMenu::picker(choices, s.prefs.encoding.format.label()),
        "format",
        |s: &mut State, id, _| {
            if let Some(fmt) = FORMATS.iter().find(|f| Some(f.label()) == id) {
                s.set_format(*fmt);
            }
        },
    );
}
fn rate_menu(s: &mut State, tx: &mut Tx) {
    let choices = s
        .prefs
        .encoding
        .format
        .rates()
        .iter()
        .map(|&n| (n.to_string(), rate_name(n)));
    tx.popup_menu(
        PopupMenu::picker(choices, &s.prefs.encoding.rate.to_string()),
        "rate",
        |s: &mut State, id, _| {
            if let Some(n) = id.and_then(|v| v.parse().ok()) {
                s.prefs.encoding.rate = n;
            }
        },
    );
}
fn quality_menu(s: &mut State, tx: &mut Tx) {
    let choices = s
        .prefs
        .encoding
        .format
        .choices()
        .iter()
        .map(|&(n, name)| (n.to_string(), name));
    tx.popup_menu(
        PopupMenu::picker(choices, &s.prefs.encoding.quality.to_string()),
        "quality",
        |s: &mut State, id, _| {
            if let Some(n) = id.and_then(|v| v.parse().ok()) {
                s.prefs.encoding.quality = n;
            }
        },
    );
}
const POLICY: &[Metadata] = &[Metadata::WithArt, Metadata::TagsOnly, Metadata::AudioOnly];
fn metadata_menu(s: &mut State, tx: &mut Tx) {
    let choices = POLICY.iter().map(|p| (p.name(), p.name()));
    tx.popup_menu(
        PopupMenu::picker(choices, s.prefs.encoding.metadata.name()),
        "policy",
        |s: &mut State, id, _| {
            if let Some(p) = POLICY.iter().find(|p| Some(p.name()) == id) {
                s.prefs.encoding.metadata = *p;
            }
        },
    );
}
fn rate_name(n: u32) -> String {
    if n == 0 {
        "Source if supported".into()
    } else {
        format!("{} kHz", n as f64 / 1000.)
    }
}
fn picker(
    key: &str,
    caption: &str,
    value: &str,
    active: bool,
    action: fn(&mut State, &mut Tx),
    p: Palette,
) -> El {
    let name = format!("{value} · {caption}");
    col()
        .gap(6.)
        .w(0.)
        .min_w(0.)
        .grow(1.)
        .child(head(caption, p))
        .child(if active {
            menu_button(key, value, p)
                .label(&name)
                .help(match key {
                    "rate"=>"Use the source rate when possible. A higher rate cannot recover missing detail.",
                    "quality" if caption=="Bit depth"=>"Auto follows the source up to the format limit. Choose a lower depth only for compatibility.",
                    "quality"=>"Higher bitrates generally improve fidelity and increase size. VBR varies with the music.",
                    "policy"=>"Review omitted tags in each row. Audio only leaves out all source metadata.",
                    _=>"Choose the output codec and container.",
                })
                .w_full()
                .on_press(action)
        } else {
            inactive(key, value, p).label(name).w_full()
        })
}
fn small(v: &str, p: Palette) -> El {
    label(v, 12., 500., p.muted)
        .help(v)
        .w(0.)
        .grow(1.)
        .min_w(0.)
}
pub(super) fn view(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let q = &s.queue;
    let preset = q
        .plan
        .as_ref()
        .filter(|_| q.running || q.finished)
        .map_or(&s.prefs.encoding, |plan| &plan.settings);
    let fmt = preset.format;
    let fixed = q.running || q.finished;
    let mut surface = col()
        .key("convert")
        .on_window_focus(|s: &mut State, focused, _| {
            if focused {
                s.refresh_results()
            }
        })
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(header(
            s,
            p,
            insets,
            if q.finished {
                "Conversion results"
            } else {
                "Convert audio"
            },
            if fixed {
                "Compare a verified copy with its source. The album stays open."
            } else {
                "New files are checked before they appear at the destination."
            },
        ))
        .child(line(p));
    let mut controls = col()
        .key("queue-controls")
        .w_full()
        .px(21.)
        .py(16.)
        .gap(11.);
    if !fixed {
        controls = controls.child(if let Some(mode) = &q.preset_edit {
            super::presets::edit(s, mode, p)
        } else {
            super::guidance::presets(preset, q.sizes.as_ref(), p)
        });
        let mut group = row().key("queue-source").w_full().gap(5.).items_center();
        if let Some(item) = &q.original {
            group = group
                .child(label("Original", 12., 550., p.muted))
                .child(
                    label(item.track.title(), 13., 620., p.ink)
                        .help(item.track.path.display().to_string())
                        .w(158.),
                )
                .child(button("use-selection", "Use selection", p).on_press(State::new_conversion));
        } else {
            for (k, name, mode) in [
                ("sel", "Selected", Group::Selection),
                ("folder", "All tracks", Group::Folder),
                ("edits", "Edited", Group::Edits),
            ] {
                group = group.child(
                    pill(k, name, q.group == mode, p)
                        .on_press(move |s: &mut State| s.queue.group = mode),
                );
            }
        }
        if q.previous() {
            group = group
                .child(button("last-results", "Last results", p).on_press(State::last_results));
        }
        let folder = q
            .folder
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "No destination chosen".into());
        controls = controls.child(
            group
                .child(el().w(14.))
                .child(small(&folder, p))
                .child(button("destination", "Choose folder…", p).on_press(State::choose_target)),
        );
    }
    if q.finished {
        controls = controls.child(
            row()
                .w_full()
                .gap(12.)
                .items_center()
                .child(primary("again", "New conversion", p).on_press(State::new_conversion))
                .child(button("refresh-results", "Refresh", p).on_press(State::refresh_results))
                .child(small(
                    &q.plan
                        .as_ref()
                        .map(|plan| plan.root.display().to_string())
                        .unwrap_or_default(),
                    p,
                )),
        );
    }
    controls = controls.child(
        row()
            .key("queue-format")
            .w_full()
            .gap(12.)
            .child(picker(
                "format",
                "Format",
                fmt.label(),
                !fixed,
                format_menu,
                p,
            ))
            .child(picker(
                "quality",
                if fmt.lossless() {
                    "Bit depth"
                } else {
                    "Quality"
                },
                preset.quality_name(),
                !fixed,
                quality_menu,
                p,
            ))
            .child(picker(
                "rate",
                "Sample rate",
                &rate_name(preset.rate),
                !fixed && fmt != Format::Opus,
                rate_menu,
                p,
            ))
            .child(picker(
                "policy",
                "Metadata",
                preset.metadata.name(),
                !fixed && fmt.tags(),
                metadata_menu,
                p,
            )),
    );
    if !fixed {
        controls = controls.child(
            row()
                .key("queue-name")
                .w_full()
                .items_center()
                .gap(10.)
                .child(label("Filename", 12., 540., p.muted))
                .child(
                    field("pattern", "{filename}", &q.pattern, p)
                        .w(0.)
                        .grow(1.)
                        .on_edit(|s: &mut State| &mut s.queue.pattern),
                )
                .child(label(format!(".{}", fmt.extension()), 13., 600., p.ink))
                .child(
                    button("original", "Keep name", p)
                        .on_press(|s: &mut State| s.queue.pattern = TextEdit::new("{filename}")),
                )
                .child(
                    button("album-tree", "Album folders", p).on_press(|s: &mut State| {
                        s.queue.pattern =
                            TextEdit::new("{albumartist}/{album}/{track:02} - {title}")
                    }),
                ),
        );
    }
    if !fixed {
        controls = controls.child(super::guidance::advice(
            preset,
            &q.estimate,
            !q.tasks().is_empty(),
            p,
        ));
    }
    surface = surface.child(controls).child(line(p));
    if !q.tasks().is_empty() {
        let list = col()
            .key("queue-list")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                q.tasks().len(),
                60.,
                |_: &State, i| Cow::Owned(format!("job-{i}")),
                move |s: &State, i| {
                    let q = &s.queue;
                    let Some(t) = q.tasks().get(i) else {
                        return el();
                    };
                    let Some(status) = q.statuses.get(i) else {
                        return el();
                    };
                    let name = q
                        .plan
                        .as_ref()
                        .and_then(|plan| t.target.strip_prefix(&plan.root).ok())
                        .unwrap_or(&t.target)
                        .display()
                        .to_string();
                    let mut info = format!("{}   →   {}", t.item.track.format(), rate_name(t.rate));
                    if t.bits > 0 {
                        info.push_str(&format!(" · {} bit", t.bits));
                    }
                    if let Status::Complete(stamp) = status {
                        info.push_str(&format!(
                            "    ·    {} → {}",
                            library::bytes(t.item.track.stamp.size),
                            library::bytes(stamp.size)
                        ));
                    } else if let Some(size) = t.audio_bytes
                        && !matches!(fmt, Format::Flac | Format::Alac)
                    {
                        info.push_str(&format!("    ·    ≈ {} audio", library::bytes(size)));
                    }
                    if !t.skipped.is_empty() && (t.skipped.len() <= 2 || q.running) {
                        info.push_str(&format!("    ·    Omits {}", t.skipped.join(", ")));
                    }
                    let state = status.label();
                    let mut r = row()
                        .h(60.)
                        .w_full()
                        .px(22.)
                        .items_center()
                        .gap(15.)
                        .fill(p.stripe(i))
                        .child(label(format!("{:02}", i + 1), 12., 590., p.muted).w(31.))
                        .child(
                            col()
                                .w(0.)
                                .min_w(0.)
                                .grow(1.)
                                .gap(4.)
                                .child(
                                    label(&name, 13.5, 600., p.ink)
                                        .truncate_middle()
                                        .help(t.target.display().to_string())
                                        .w_full(),
                                )
                                .child(label(&info, 11.5, 450., p.muted).help(&info).w_full()),
                        );
                    if t.skipped.len() > 2 && !q.running {
                        let n = t.skipped.len();
                        let fields = t.skipped.clone();
                        r = r.child(
                            button(&format!("omitted-{i}"), &format!("{n} omitted"), p)
                                .help(fields.join(", "))
                                .on_press(move |_: &mut State, tx: &mut Tx| {
                                    let mut menu = PopupMenu::new()
                                        .item(
                                            PopupItem::new(
                                                "omitted",
                                                "Fields left out of this copy",
                                            )
                                            .enabled(false),
                                        )
                                        .separator();
                                    for (index, k) in fields.iter().enumerate() {
                                        menu = menu.item(
                                            PopupItem::new(index.to_string(), k.as_str())
                                                .enabled(false),
                                        );
                                    }
                                    tx.popup_menu(
                                        menu,
                                        format!("omitted-{i}"),
                                        |_: &mut State, _, _| {},
                                    );
                                }),
                        );
                    }
                    if let Status::Progress(Progress::Encoding(f)) = status {
                        r = r.child(
                            el().w(138.)
                                .h(5.)
                                .radius(3.)
                                .fill(p.line)
                                .child(el().h(5.).radius(3.).w(f * 138.).fill(p.accent)),
                        );
                    }
                    r = r.child(
                        label(
                            &state,
                            12.,
                            550.,
                            if matches!(status, Status::Error(_)) {
                                p.accent_text
                            } else {
                                p.muted
                            },
                        )
                        .help(&state)
                        .w(if matches!(status, Status::Error(_)) {
                            294.
                        } else {
                            125.
                        }),
                    );
                    if matches!(status, Status::Stale(..)) && q.finished {
                        r = r.child(button(&format!("reconvert-{i}"),"Reconvert…",p)
                            .help("Review settings for another conversion from the original source")
                            .on_press(move |s:&mut State,tx:&mut Tx|s.reconvert(i,tx)));
                    } else if matches!(status, Status::Complete(_)) {
                        if q.finished {
                            r = r.child(
                                button(&format!("reconvert-{i}"), "Reconvert…", p)
                                    .help("Prepare another conversion of the original")
                                    .on_press(move |s: &mut State, tx: &mut Tx| s.reconvert(i, tx)),
                            );
                        }
                        r = r
                            .child(
                                button(&format!("ab-{i}"), "A/B", p)
                                    .help("Inspect original and verified copy")
                                    .on_press(move |s: &mut State, tx: &mut Tx| {
                                        s.compare_output(i, tx)
                                    }),
                            )
                            .child(
                                symbol(&format!("locate-{i}"), REVEAL_IN, &REVEAL, p)
                                    .on_press(move |s: &mut State| s.reveal_output(i)),
                            );
                    }
                    r
                },
            );
        surface = surface.child(
            col()
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    } else if let Some(reason) = &q.error {
        surface = surface.child(
            col().w_full().grow(1.).center().child(
                col()
                    .key("queue-problem")
                    .w(560.)
                    .gap(10.)
                    .child(label("Check conversion settings", 16., 600., p.ink))
                    .child(
                        text(reason.clone())
                            .w_full()
                            .wrap()
                            .color(p.muted)
                            .font(TextStyle::new(14., 450.)),
                    ),
            ),
        );
    } else {
        surface = surface.child(col().w_full().grow(1.).center().child(label(
            if q.busy() {
                "Planning…"
            } else {
                "Check the settings to preview filenames"
            },
            15.,
            540.,
            p.muted,
        )));
    }
    let blocked = q.plan.as_ref().is_some_and(|p| p.needs_lossless_override());
    let next = if q.running {
        button("stop-convert", "Stop queue", p).on_press(|s: &mut State| s.queue.stop())
    } else if q.finished {
        let mut actions = row()
            .gap(10.)
            .items_center()
            .child(button("return-album", "Back to tracks", p).on_press(State::exit_review));
        if q.retryable() {
            actions = actions.child(
                primary("retry-queue", "Retry unfinished", p)
                    .help("Reuse the original settings and skip verified files")
                    .on_press(State::retry_queue),
            );
        }
        actions
    } else if q.preset_edit.is_some() {
        inactive("start-queue", "Convert", p)
    } else if blocked {
        button("allow-lossless-once", "Allow for this queue", p)
            .help("Allow lossless output from lossy or unverified audio for this queue only. You still need to click Convert.")
            .on_press(State::allow_lossless_once)
    } else if q.plan.is_some() {
        primary("start-queue", "Convert", p).on_press(State::start_queue)
    } else if q.folder.is_some() {
        button("retry-plan", "Check again", p).on_press(|s: &mut State| s.queue.reset())
    } else {
        inactive("start-queue", "Convert", p)
    };
    let msg = if q.checking() {
        "Checking files…".to_owned()
    } else if blocked {
        "Lossy or unknown source. Lossless output cannot restore detail.".to_owned()
    } else if q.tasks().is_empty() && q.error.is_some() {
        "No files queued".to_owned()
    } else {
        q.error.clone().unwrap_or_else(|| q.summary())
    };
    surface.child(line(p)).child(
        row()
            .w_full()
            .h(62.)
            .px(23.)
            .gap(12.)
            .items_center()
            .grain(Panel, p)
            .child(small(&msg, p).color(if blocked || q.error.is_some() {
                p.accent_text
            } else {
                p.ink
            }))
            .child(next),
    )
}
