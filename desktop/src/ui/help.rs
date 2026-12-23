use super::operations::header;
use super::*;

/// PC keyboards label the Return key Enter.
fn name(keys: &str) -> String {
    let keys = super::keys(keys);
    if cfg!(target_os = "macos") {
        keys.into()
    } else {
        keys.replace("Return", "Enter")
    }
}

fn group(title: &str, actions: &[(&str, &str)], p: Palette) -> El {
    let mut body = col()
        .w_full()
        .gap(6.)
        .child(label(title, 15., 650., p.ink))
        .child(line(p));
    for &(task, keys) in actions {
        body = body.child(
            row()
                .w_full()
                .h(23.)
                .items_center()
                .gap(8.)
                .child(label(task, 13., 460., p.ink).w(0.).min_w(0.).grow(1.))
                .child(
                    row()
                        .h(22.)
                        .center()
                        .px(7.)
                        .radius(4.)
                        .fill(p.panel)
                        .child(label(name(keys), 12., 570., p.ink)),
                ),
        );
    }
    body
}

fn column() -> El {
    col().w(0.).min_w(0.).grow(1.).gap(26.)
}

pub(super) fn view(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let bar = header(
        s,
        p,
        insets,
        "Dubplate Help",
        &super::keys(
            "Try the demo album first. Select Breakwater, press ⌘B and look above 12 kHz in both plots.",
        ),
    );
    let left = column()
        .child(group(
            "Open and browse",
            &[
                (
                    if cfg!(windows) {
                        "Open folders"
                    } else {
                        "Open files or folders"
                    },
                    "⌘O",
                ),
                ("Reopen the most recent folder", "⇧⌘O"),
                ("Open the demo album", "⇧⌘D"),
                ("Light, dark or system appearance", "View options"),
                ("Reload files and check for changes", "⌘R"),
                ("Browse parent folder", "⌘↑"),
                ("Expand or collapse in Files", "→  ←"),
                ("Open highlighted item in Files", "Return"),
                ("Filter tracks", "⌘F"),
                ("Extend the selection", "⇧↑  ⇧↓"),
                ("Select all visible tracks", "⌘A"),
            ],
            p,
        ))
        .child(group(
            "Inspect",
            &[
                ("Split view, spectrum or table", "⌘1  ⌘2  ⌘3"),
                ("Pin a reference or end comparison", "⌘B"),
                ("Inspect changed audio", "A/B → Difference"),
                ("Zoom to a time range", "Drag on the plot"),
                ("Zoom in, out or fit", "⌘+  ⌘−  ⌘0"),
                ("Pan when zoomed", "⇧←  ⇧→"),
                ("Palette and dB range", "Menu beside FFT"),
                ("Export a labeled PNG", "⇧⌘E"),
            ],
            p,
        ))
        .child(group(
            "Listen",
            &[
                ("Play or pause", "Space"),
                ("Seek", "Click plot or waveform"),
                ("Skip five seconds", "←  →"),
                ("Restart, then previous track", "⌘←"),
                ("Next visible track", "⌘→"),
                ("Orange waveform bars", "Full-scale peaks"),
                ("Turn down the louder side", "Match loudness"),
                ("Adjust volume or position", "Focus slider · ←  →"),
                ("Switch between A and B", "⌘\\"),
                ("Set loop bounds", "Drag on the waveform"),
                ("Toggle a loop of the visible range", "⌘L"),
            ],
            p,
        ));
    let right = column()
        .child(group(
            "Edit tags",
            &[
                ("Edit the title or first editable column", "F2  /  Return"),
                ("Edit a specific cell", "Double-click"),
                ("Continue in the next row", "Return"),
                ("Number, rename or transform a selection", "⌘J"),
                ("Copy or paste visible tag columns", "⌘C  /  ⌘V"),
                ("Undo or redo a draft change", "⌘Z  /  ⇧⌘Z"),
            ],
            p,
        ))
        .child(group(
            "Save and convert",
            &[
                ("Review edits or export tagged copies", "⌘S"),
                ("Find unsaved drafts across folders", "⇧⌘S"),
                ("Restore or export a retained original", "⇧⌘H"),
                ("Convert audio into new files", "⌘E"),
                ("Return to tracks or cancel a write", "Esc"),
                ("Open this guide", "⌘/"),
            ],
            p,
        ))
        .child(group(
            "Reading a comparison",
            &[
                ("Gray hatching", "Outside measured range"),
                ("Dark colors", "Little energy at this scale"),
                ("Opus bandwidth", "Up to 20 kHz"),
                ("Paired readings", "A → B"),
                ("Difference", "B minus A at original levels"),
                ("Uncertain timing", "Original timestamps"),
            ],
            p,
        ))
        .child(group(
            "Album editing tips",
            &[
                ("Keep different track credits", "Leave mixed fields alone"),
                ("Separate artists or genres", "Semicolon and space"),
                ("Number tracks within each disc", "Batch → Number"),
                ("Preview new names", "Batch → Rename"),
                ("Review changed fields and covers", "Review changes"),
                ("Keep source files untouched", "Export copies"),
            ],
            p,
        ));
    let mut credits = col().gap(6.).child(label(
        concat!(
            "Dubplate ",
            env!("CARGO_PKG_VERSION"),
            "    ·    Rust, Rune and FFmpeg"
        ),
        13.,
        600.,
        p.ink,
    ));
    if !cfg!(windows) {
        // The Windows media tools are built without mpg123.
        credits = credits.child(label("mpg123  ·  Copyright (c) 1995-2020 by Michael Hipp and others, free software under the terms of the LGPL v2.1", 11., 450., p.muted));
    }
    let mut about = row().w_full().items_center().gap(8.).child(credits);
    if let Some(notices) = crate::notices().map(|dir| dir.join("Rust.txt")) {
        about = about
            .child(spacer())
            .child(button("notices", SHOW_NOTICES, p).on_press(
                move |s: &mut State, tx: &mut Tx| {
                    if let Err(e) = tx.reveal_path(&notices) {
                        s.status = e.to_string();
                    }
                },
            ));
    }
    let body = col()
        .w_full()
        .px(30.)
        .py(24.)
        .gap(24.)
        .child(row().w_full().gap(52.).child(left).child(right))
        .child(line(p))
        .child(about);
    col()
        .key("guide")
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(bar)
        .child(line(p))
        .child(
            col()
                .key("help-scroll")
                .w_full()
                .min_h(0.)
                .grow(1.)
                .scroll(ScrollSpec::default())
                .child(body),
        )
}
