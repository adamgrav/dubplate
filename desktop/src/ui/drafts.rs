use super::operations::{header, primary};
use super::*;

pub(super) fn view(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let count = s.ops.draft_paths.len();
    let mut bar = header(
        s,
        p,
        insets,
        "Unsaved drafts",
        if cfg!(target_os = "macos") {
            "Drafts stay on this Mac. Opening one rechecks the original file."
        } else {
            "Drafts stay on this PC. Opening one rechecks the original file."
        },
    )
    .child(
        symbol("draft-undo", "Undo · ⌘Z", &UNDO, p)
            .on_press(|s: &mut State, tx: &mut Tx| s.draft_history(false, tx)),
    )
    .child(
        symbol("draft-redo", "Redo · ⇧⌘Z", &REDO, p)
            .on_press(|s: &mut State, tx: &mut Tx| s.draft_history(true, tx)),
    );
    if count > 0 {
        bar =
            bar.child(primary("all-drafts", "Open all", p).on_press(
                |s: &mut State, tx: &mut Tx| s.open(s.ops.draft_paths.clone(), false, tx),
            ));
    }
    let body = if count == 0 {
        col()
            .w_full()
            .grow(1.)
            .center()
            .child(label("No unsaved drafts", 16., 580., p.muted))
    } else {
        let rows = col()
            .key("draft-rows")
            .w_full()
            .growth(rune::GrowthSpec::default())
            .virtual_rows(
                count,
                68.,
                |s: &State, n| Cow::Owned(format!("draft-{}", s.ops.draft_paths[n].display())),
                move |s: &State, n| {
                    let path = s.ops.draft_paths[n].clone();
                    let file = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string();
                    let mut summary = vec![];
                    if let Some(record) = s.editor.history.pending().get(&path) {
                        let patch = &record.patch;
                        summary.extend(patch.fields.keys().cloned());
                        if !patch.art.is_empty() {
                            summary.push("Artwork".into());
                        }
                        if let Some(name) = &patch.name {
                            summary.push(format!("Rename to {}", name.display()));
                        }
                    }
                    let folder = path.parent().unwrap_or(&path).display().to_string();
                    let fields = summary.join(" · ");
                    let open = path.clone();
                    row()
                        .w_full()
                        .h(68.)
                        .items_center()
                        .px(24.)
                        .gap(14.)
                        .fill(p.stripe(n))
                        .child(
                            col()
                                .w(0.)
                                .min_w(0.)
                                .grow(1.)
                                .gap(5.)
                                .child(label(file, 13.5, 600., p.ink).w_full())
                                .child(label(&folder, 12., 450., p.muted).help(folder).w_full()),
                        )
                        .child(
                            label(&fields, 12., 500., p.muted)
                                .help(fields)
                                .w(0.)
                                .grow(1.)
                                .min_w(0.),
                        )
                        .child(button(&format!("open-draft-{n}"), "Open", p).on_press(
                            move |s: &mut State, tx: &mut Tx| s.open(vec![open.clone()], false, tx),
                        ))
                        .child(
                            button(&format!("discard-draft-{n}"), "Discard", p)
                                .help(keys("Remove the local draft · Undo with ⌘Z"))
                                .on_press(move |s: &mut State, tx: &mut Tx| {
                                    let paths = s.editor.history.discard([path.clone()]);
                                    s.sync_paths(paths, true);
                                    s.refresh_drafts();
                                    tx.instant();
                                }),
                        )
                },
            );
        col()
            .key("draft-scroll")
            .w_full()
            .grow(1.)
            .min_h(0.)
            .scroll(ScrollSpec::default())
            .child(rows)
    };
    let mut page = col()
        .key("drafts")
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(bar)
        .child(line(p));
    if let Some(message) = &s.editor.storage_error {
        let mut warning = col()
            .key("draft-warning")
            .w_full()
            .gap(10.)
            .padding(20.)
            .child(
                text(message.clone())
                    .color(p.accent_text)
                    .w_full()
                    .wrap()
                    .font(TextStyle::new(13., 550.)),
            );
        if s.editor.confirm_exit {
            warning = warning.child(
                row()
                    .w_full()
                    .items_center()
                    .gap(10.)
                    .child(
                        label(
                            "Quitting may lose changes in this window.",
                            13.,
                            500.,
                            p.ink,
                        )
                        .w(0.)
                        .grow(1.)
                        .min_w(0.),
                    )
                    .child(
                        button("draft-abandon", "Quit without saving drafts", p).on_press(
                            |s: &mut State, tx: &mut Tx| {
                                if s.editor.confirm_exit && !s.ops.writing && !s.queue.running {
                                    s.editor.abandon();
                                    tx.quit();
                                }
                            },
                        ),
                    )
                    .child(button("draft-stay", "Keep editing", p).on_press(State::exit_review))
                    .child(
                        primary("draft-retry", "Retry and quit", p)
                            .on_press(|_: &mut State, tx: &mut Tx| tx.request_quit()),
                    ),
            );
        }
        page = page.child(warning).child(line(p));
    }
    page.child(body)
}
