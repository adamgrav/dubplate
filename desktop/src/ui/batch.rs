use super::*;
use crate::batch::Mode;
use dubplate_engine::edit::Case;

pub(super) fn view(s: &State, p: Palette) -> El {
    let b = &s.batch;
    let mut bar = row().w_full().items_center().gap(4.);
    for (mode, key, title) in [
        (Mode::Number, "number", "Number"),
        (Mode::Rename, "rename", "Rename"),
        (Mode::Parse, "parse", "From name"),
        (Mode::Replace, "replace", "Replace"),
        (Mode::Case, "case", "Case"),
        (Mode::Paste, "tsv", "Paste"),
    ] {
        bar = bar.child(
            pill(key, title, b.mode == mode, p)
                .px(8.)
                .on_press(move |s: &mut State| s.batch.choose(mode)),
        );
    }
    bar = bar
        .child(spacer())
        .child(symbol("batch-close", "Close batch tools", &CLEAR, p).on_press(State::batch_open));
    let input = |hint: &str| {
        field("batch-input", hint, &b.input, p).on_edit(|s: &mut State| &mut s.batch.input)
    };
    let second = |hint: &str| {
        field("batch-second", hint, &b.replacement, p)
            .on_edit(|s: &mut State| &mut s.batch.replacement)
    };
    let key = field("batch-key", "Field", &b.field, p)
        .w(116.)
        .on_edit(|s: &mut State| &mut s.batch.field);
    let mut controls = row().w_full().gap(7.).items_center();
    let help = match b.mode {
        Mode::Number => {
            controls = controls
                .child(label("Start", 12., 500., p.muted))
                .child(input("1").w(53.))
                .child(label("Digits", 12., 500., p.muted))
                .child(second("2").w(44.))
                .child(
                    pill("set-total", "Set total", b.set_total, p)
                        .help("Also write the track count for each disc")
                        .on_press(|s: &mut State| s.batch.set_total = !s.batch.set_total),
                );
            if b.set_total {
                controls = controls.child(
                    field("batch-total", "Auto", &b.total, p)
                        .label("Track total")
                        .w(66.)
                        .on_edit(|s: &mut State| &mut s.batch.total),
                );
                "Auto uses the last selected track number on each disc. Enter a total when numbering part of an album."
            } else {
                "Number in table order, restarting for each album and disc. Existing totals stay unchanged."
            }
        }
        Mode::Parse | Mode::Rename => {
            controls = controls.child(input("{track:02} - {title}").w(0.).grow(1.));
            if b.mode == Mode::Rename {
                "Use {albumartist}/{album}/Disc {disc}/{track:02} - {title} or {filename}. The extension stays intact."
            } else {
                "Read from the filename and parent folders, for example Disc {disc}/{track} - {title}."
            }
        }
        Mode::Replace => {
            controls = controls
                .child(key)
                .child(input("Find").w(0.).min_w(0.).grow(1.))
                .child(second("Replace with").w(0.).min_w(0.).grow(1.))
                .child(
                    pill("regex", ".*", b.regex, p)
                        .help("Regular expression")
                        .on_press(|s: &mut State| s.batch.regex = !s.batch.regex),
                )
                .child(
                    pill("match-case", "Aa", b.case, p)
                        .help("Match case")
                        .on_press(|s: &mut State| s.batch.case = !s.batch.case),
                );
            "Enter a field name. Enable .* for regular expressions and $1 replacements."
        }
        Mode::Case => {
            controls = controls.child(key);
            for (mode, k, t) in [
                (Case::Clean, "trim", "Trim"),
                (Case::Title, "title", "Title"),
                (Case::Lower, "lower", "lower"),
                (Case::Upper, "upper", "UPPER"),
            ] {
                controls = controls.child(
                    pill(k, t, b.transform == mode, p)
                        .px(7.)
                        .on_press(move |s: &mut State| s.batch.transform = mode),
                );
            }
            "Trim removes repeated spaces and normalizes Unicode. Preview the changes before applying."
        }
        Mode::Paste => {
            controls = col().w_full().gap(5.).child(key.w_full()).child(
                col()
                    .key("paste-rows")
                    .w_full()
                    .max_h(120.)
                    .scroll(ScrollSpec::default())
                    .child(
                        growing_field("batch-input", "Paste rows separated by tabs", &b.input, p)
                            .min_h(58.)
                            .w_full()
                            .on_edit(|s: &mut State| &mut s.batch.input),
                    ),
            );
            "List the field names in column order. Empty cells keep the old value. A single dash clears it."
        }
    };
    let mut panel = col()
        .key("batch-panel")
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .padding(14.)
        .gap(9.)
        .child(bar)
        .child(controls)
        .child(
            text(help)
                .font(TextStyle::new(11.5, 450.))
                .color(p.muted)
                .w_full()
                .wrap(),
        )
        .child(line(p));
    if let Some(msg) = &b.error {
        panel = panel.child(
            col().w_full().grow(1.).center().child(
                text(msg.clone())
                    .font(TextStyle::new(13., 500.))
                    .color(p.accent_text)
                    .w_full()
                    .wrap(),
            ),
        );
    } else if b.changes.is_empty() {
        panel = panel.child(col().w_full().grow(1.).center().child(label(
            "Preparing preview…",
            13.,
            480.,
            p.muted,
        )));
    } else {
        let list = col()
            .key("preview-rows")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                b.changes.len(),
                34.,
                |_: &State, i| Cow::Owned(format!("batch-change-{i}")),
                move |s: &State, i| {
                    let Some(change) = s.batch.changes.get(i) else {
                        return el();
                    };
                    row()
                        .w_full()
                        .h(34.)
                        .items_center()
                        .px(9.)
                        .gap(8.)
                        .fill(p.stripe(i))
                        .child(
                            label(&change.before, 12., 470., p.muted)
                                .help(&change.before)
                                .w(0.)
                                .grow(1.)
                                .min_w(0.),
                        )
                        .child(label("→", 12., 500., p.accent_text))
                        .child(
                            label(&change.after, 12., 550., p.ink)
                                .help(&change.after)
                                .w(0.)
                                .grow(1.)
                                .min_w(0.),
                        )
                },
            );
        panel = panel.child(
            col()
                .key("batch-scroll")
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(list),
        );
    }
    panel.child(line(p)).child(
        row()
            .w_full()
            .items_center()
            .child(label(
                format!(
                    "{} selected   ·   No files written",
                    s.library.selected.len()
                ),
                12.,
                500.,
                p.muted,
            ))
            .child(spacer())
            .child(if b.changes.is_empty() {
                inactive("stage-batch", "Apply to drafts", p)
            } else {
                button("stage-batch", "Apply to drafts", p).on_press(State::stage_batch)
            }),
    )
}
