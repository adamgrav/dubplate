use super::*;
use crate::update::{Phase, RELEASES};

fn toggle(key: &str, title: &str, on: bool, p: Palette) -> El {
    let state = if on { "On" } else { "Off" };
    click(key, &format!("{title} · {state}"), p)
        .w_full()
        .h(42.)
        .a11y_selected(on)
        .child(label(title, 13., 520., p.ink))
        .child(spacer())
        .child(label(
            state,
            13.,
            620.,
            if on { p.accent_text } else { p.muted },
        ))
}

pub(super) fn view(s: &State, p: Palette, insets: rune::ChromeInsets) -> El {
    let u = &s.updates;
    let (title, hint) = match u.phase {
        Phase::Idle => (
            "Keep Dubplate up to date".into(),
            "Check GitHub for a new release whenever you like.",
        ),
        Phase::Current => (
            "You’re up to date".into(),
            "You have the latest version of Dubplate.",
        ),
        Phase::Checking => (
            "Checking for updates…".into(),
            "Looking for a signed release on GitHub.",
        ),
        Phase::Available => (
            format!("Dubplate {} is available", u.version),
            "Download and verify the new app. You choose when to restart.",
        ),
        Phase::Manual => (
            "Update available".into(),
            "This copy can’t update in place. Download the release from GitHub.",
        ),
        Phase::Downloading => (
            format!("Preparing Dubplate {}", u.version),
            "You can return to your music while the update downloads.",
        ),
        Phase::Ready => (
            format!("Dubplate {} is ready", u.version),
            if s.restart_blocked() {
                "Finish playback, conversions and edits before restarting."
            } else {
                "Restart to replace this copy of Dubplate and reopen the app."
            },
        ),
        Phase::Failed => (
            "Update unavailable".into(),
            "Your app is unchanged. Check your connection or try again later.",
        ),
    };
    let action = match u.phase {
        Phase::Available => {
            pill("download-update", "Download Update", true, p).on_press(State::download_update)
        }
        Phase::Ready if s.restart_blocked() => inactive("restart-update", "Restart and Update", p),
        Phase::Ready => {
            pill("restart-update", "Restart and Update", true, p).on_press(State::restart_update)
        }
        Phase::Checking | Phase::Downloading => inactive("update-progress", "Working…", p),
        _ => pill("check-now", "Check Now", true, p).on_press(State::check_updates),
    };
    let mut body = col()
        .w(540.)
        .gap(14.)
        .child(head(
            concat!("Dubplate   /   ", env!("CARGO_PKG_VERSION")),
            p,
        ))
        .child(label(title, 25., 650., p.ink))
        .child(label(hint, 14., 450., p.muted));
    if !u.detail.is_empty() {
        body = body.child(
            label(&u.detail, 12., 500., p.accent_text)
                .key("update-detail")
                .help(&u.detail),
        );
    }
    body = body
        .child(
            row()
                .key("update-actions")
                .w_full()
                .gap(10.)
                .items_center()
                .child(button("update-notes", "Release Notes ↗", p).on_press(
                    |s: &mut State, tx: &mut Tx| {
                        if let Err(e) = tx.open_url(RELEASES) {
                            s.updates.detail = e.to_string();
                        }
                    },
                ))
                .child(spacer())
                .child(
                    button("update-close", "Done", p).on_press(|s: &mut State, tx: &mut Tx| {
                        s.updates.visible = false;
                        tx.instant();
                    }),
                )
                .child(action),
        )
        .child(line(p).key("update-divider"))
        .child(
            toggle("daily-updates", "Check GitHub daily", s.prefs.auto_check, p).on_press(
                |s: &mut State, tx: &mut Tx| {
                    s.prefs.auto_check = !s.prefs.auto_check;
                    if !s.prefs.auto_check {
                        s.prefs.auto_download = false
                    }
                    s.schedule_check(tx);
                    s.persist();
                },
            ),
        );
    if s.prefs.auto_check {
        body = body.child(
            toggle(
                "auto-download",
                "Download updates automatically",
                s.prefs.auto_download,
                p,
            )
            .on_press(|s: &mut State, _: &mut Tx| {
                s.prefs.auto_download = !s.prefs.auto_download;
                s.persist();
            }),
        );
    }
    body = body.child(
        label(
            if s.prefs.auto_check {
                "Only update requests go to GitHub. Your music stays on this Mac."
            } else {
                "Automatic checks are off. Dubplate only checks when you ask."
            },
            12.,
            480.,
            p.muted,
        )
        .key("update-privacy"),
    );
    col()
        .key("software-updates")
        .w_full()
        .h_full()
        .grain(Paper, p)
        .child(
            row()
                .key("page-header")
                .w_full()
                .h(TOOLBAR_HEIGHT)
                .window_drag()
                .grain(Panel, p)
                .pl(chrome_padding(insets.leading))
                .items_center()
                .gap(14.)
                .child(
                    symbol("back", "Back · Esc", &LEFT, p)
                        .on_press(|s: &mut State| s.updates.visible = false),
                )
                .child(label("Software Updates", 16., 650., p.ink)),
        )
        .child(line(p))
        .child(col().grow(1.).w_full().center().child(body))
}
