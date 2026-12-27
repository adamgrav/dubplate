//! Everything about updates fits in one line above the bottom right corner,
//! so it never interrupts the album underneath.
use super::*;
use crate::{operations::Page, update::Phase};
use rune::{Edge, LiveRegion, LoopSpec, Shape, Spring, Transition, shape::LineCap};

const INSET: f32 = 16.;

/// Kept in the status bar while the toast is closed.
pub(super) fn pending(s: &State) -> Option<String> {
    if s.updates.visible {
        return None;
    }
    match s.updates.phase {
        Phase::Available | Phase::Manual => Some("Update available".into()),
        Phase::Downloading(percent) => Some(format!("Downloading update · {percent}%")),
        Phase::Ready => Some("Update ready".into()),
        _ => None,
    }
}

fn message(s: &State) -> String {
    let u = &s.updates;
    match u.phase {
        Phase::Idle | Phase::Checking => "Checking for updates…".into(),
        Phase::Current => "Dubplate is up to date".into(),
        Phase::Updated => concat!("Updated to Dubplate ", env!("CARGO_PKG_VERSION")).into(),
        Phase::Available => format!("Dubplate {} is available", u.version),
        Phase::Downloading(_) => format!("Downloading Dubplate {}", u.version),
        Phase::Ready => match s.restart_waits() {
            Some(reason) => reason.into(),
            None if !u.detail.is_empty() => u.detail.clone(),
            None => format!("Dubplate {} is ready", u.version),
        },
        Phase::Manual => "New versions of this copy are installed by hand".into(),
        Phase::Failed => "Couldn’t update. Nothing has changed.".into(),
    }
}

/// An open ring from the top, clockwise.
fn ring(fraction: f32, ink: Color, track: Color) -> El {
    let arc = |fraction: f32| -> Vec<[f32; 2]> {
        (0..=48)
            .map(|i| {
                let (sin, cos) = (std::f32::consts::TAU * fraction * i as f32 / 48.).sin_cos();
                [8. + 6. * sin, 8. - 6. * cos]
            })
            .collect()
    };
    let mut shape = Shape::new().stroke_with(arc(1.), false, 2., LineCap::Round, track);
    if fraction > 0. {
        shape = shape.stroke_with(arc(fraction), false, 2., LineCap::Round, ink);
    }
    el().size(16., 16.).shape(shape)
}

fn sign(phase: &Phase, p: Palette) -> El {
    match phase {
        Phase::Idle | Phase::Checking => ring(0.25, p.ink, p.line).looping(LoopSpec::rotation(1.)),
        Phase::Downloading(percent) => ring(*percent as f32 / 100., p.accent, p.line)
            .role("progressbar")
            .label("Downloading update")
            .range_value(*percent as f64, 0., 100.),
        Phase::Available | Phase::Manual => icon(&DOWNLOAD, 16.).color(p.accent),
        Phase::Current | Phase::Updated | Phase::Ready => icon(&TICK, 16.).color(p.accent),
        Phase::Failed => icon(&ALERT, 16.).color(p.warning),
    }
}

/// The height of the controls along the bottom of the open page.
fn clearance(s: &State) -> f32 {
    match s.ops.page {
        Page::Library if welcome(s) => 33.,
        Page::Library => player::HEIGHT + 34.,
        Page::Review | Page::Convert | Page::Drafts => 69.,
        Page::History | Page::Help => 0.,
    }
}

pub(super) fn toast(s: &State, p: Palette, width: f32) -> Option<El> {
    let u = &s.updates;
    if !u.visible {
        return None;
    }
    let round = |button: El| button.h(28.).px(12.).radius(14.).shrink_by(0.);
    let action = match u.phase {
        Phase::Available => Some(
            operations::primary("download-update", "Download", p).on_press(State::download_update),
        ),
        Phase::Ready if s.restart_waits().is_none() => Some(
            operations::primary("restart-update", "Restart", p)
                .help("Quit, update and reopen Dubplate")
                .on_press(State::restart_update),
        ),
        Phase::Manual | Phase::Failed => {
            Some(button("open-releases", "Open Releases ↗", p).on_press(State::open_releases))
        }
        _ => None,
    };
    let notes = matches!(u.phase, Phase::Available | Phase::Ready | Phase::Updated)
        .then(|| button("update-notes", "What’s New ↗", p).on_press(State::open_releases));
    let message = message(s);
    let mut said = label(message.clone(), 13., 540., p.ink).shrink();
    if !u.detail.is_empty() {
        said = said.help(&u.detail);
    }
    let percent = match u.phase {
        // As wide with one digit as with three.
        Phase::Downloading(n) => Some(row().w(38.).justify_end().shrink_by(0.).child(label(
            format!("{n}%"),
            12.,
            500.,
            p.muted,
        ))),
        _ => None,
    };
    Some(
        row()
            .key("update-toast")
            .pin(None, None, Some(INSET), Some(clearance(s) + INSET))
            .h(42.)
            .max_w((width - 2. * INSET).max(0.))
            .pl(14.)
            .pr(7.)
            .gap(10.)
            .items_center()
            .radius(21.)
            .fill(p.control)
            .border(1., p.line)
            .shadow(6., 22., Color::srgb(0x001518).alpha(0.28))
            .role("status")
            .label(message)
            .live_region(LiveRegion::Polite)
            // Keep clicks between its controls from reaching the page.
            .on_press(|_: &mut State| {})
            .child(row().shrink_by(0.).child(sign(&u.phase, p)))
            .child(said)
            .children(percent)
            .children(notes.map(round))
            .children(action.map(round))
            .child(
                symbol("update-close", "Dismiss", &CLEAR, p)
                    .w(28.)
                    .h(28.)
                    .radius(14.)
                    .shrink_by(0.)
                    .on_press(State::hide_updates),
            )
            .transition(Transition::move_edge(Edge::Bottom))
            .enter_in_instant()
            .motion(Spring::new(0.28, 0.)),
    )
}
