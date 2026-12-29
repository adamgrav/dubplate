//! The artwork inspector stays mounted while comparing, so the exact same
//! controls and preview bytes drive both the small and expanded views.
use super::*;
use crate::artwork::{Adjustment, Control};
use crate::inspect::Cover;
use dubplate_engine::art::Format;
use rune::Key;

fn toggle_comparison(s: &mut State, tx: &mut Tx) {
    s.compare_artwork();
    tx.instant();
}

fn step(s: &mut State, control: Control, delta: i32) {
    if let Some(a) = &s.artwork.adjustment {
        let (_, value, _) = a.range(control);
        s.set_art_control(control, value.saturating_add_signed(delta));
    }
}

fn range(el: El, a: &Adjustment, control: Control, p: Palette) -> El {
    let (min, value, max) = a.range(control);
    el.role("slider")
        .cursor(Cursor::ResizeEw)
        .focusable(true)
        .focus_border(p.focus)
        .disabled(min == max)
        .range_value(value.into(), min.into(), max.into())
        .range_step(1.)
        .on_step(move |s: &mut State, delta, _| step(s, control, delta))
        .on_set_value(move |s: &mut State, v, _| s.set_art_control(control, v.round() as u32))
        .on_key(move |s: &mut State, ev, tx| {
            if ev.mods != rune::Mods::NONE {
                return false;
            }
            match ev.key {
                Key::Left | Key::Down => step(s, control, -1),
                Key::Right | Key::Up => step(s, control, 1),
                Key::Home => s.set_art_control(control, min),
                Key::End => s.set_art_control(control, max),
                Key::Escape => {
                    s.cancel_adjustment();
                    tx.blur();
                }
                _ => return false,
            }
            tx.instant();
            true
        })
}

fn number(a: &Adjustment, control: Control, p: Palette) -> El {
    let (key, title, input) = match control {
        Control::Edge => ("art-pixels", "Longest edge in pixels", &a.edge_text),
        Control::Quality => ("art-percent", "JPEG quality from 1 to 100", &a.quality_text),
        Control::Divider => unreachable!(),
    };
    field(key, "", input, p)
        .label(title)
        .help(title)
        .min_h(24.)
        .h(24.)
        .py(4.)
        .px(6.)
        .w(if control == Control::Edge { 54. } else { 42. })
        .on_edit_opt(move |s: &mut State| {
            let a = s.artwork.adjustment.as_mut()?;
            Some(if control == Control::Edge {
                &mut a.edge_text
            } else {
                &mut a.quality_text
            })
        })
        .on_submit(move |s: &mut State, tx: &mut Tx| {
            s.finish_art_value(control);
            tx.blur();
        })
        .on_focus_change(move |s: &mut State, focused, _| {
            if !focused {
                s.finish_art_value(control);
            }
        })
}

const KNOB: f32 = 8.;

fn position(n: u32, min: u32, max: u32, width: f32) -> f32 {
    KNOB + (width - 2. * KNOB) * (n - min) as f32 / (max - min).max(1) as f32
}

// Drop marks too close to read at narrow inspector widths. The end of
// the track always reaches the source limit, including nonstandard sizes.
fn stops(min: u32, max: u32, width: f32) -> Vec<u32> {
    let mut result = Vec::new();
    for n in [600, 1200, 320, 1600, 2400, 3000, 4096, max] {
        if n < min || n > max {
            continue;
        }
        let x = position(n, min, max, width);
        if result
            .iter()
            .all(|&other| (x - position(other, min, max, width)).abs() >= 33.)
        {
            result.push(n);
        }
    }
    result.sort_unstable();
    result
}

fn slider(a: &Adjustment, control: Control, p: Palette, width: f32) -> El {
    let edge = control == Control::Edge;
    let (key, title) = if edge {
        ("art-edge", "Longest edge")
    } else {
        ("art-quality", "JPEG quality")
    };
    let (min, value, max) = a.range(control);
    let mut header = row()
        .w_full()
        .h(24.)
        .items_center()
        .gap(4.)
        .child(label(title, 12.5, 550., p.ink).grow(1.));
    if edge && a.longest() > 4096 {
        header = header.child(
            pill("art-full", "Full", a.edge == a.longest(), p)
                .h(24.)
                .px(5.)
                .help("Keep original dimensions")
                .on_press(move |s: &mut State| {
                    if let Some(a) = &s.artwork.adjustment {
                        s.set_art_control(Control::Edge, a.longest());
                    }
                }),
        );
    }
    header = header.child(number(a, control, p));
    if edge {
        header = header.child(label("px", 11.5, 500., p.muted));
    }
    let mut body = col().w_full().child(header);
    if max == min {
        return body;
    }
    let x = position(value, min, max, width);
    let marks = if edge {
        stops(min, max, width)
    } else {
        Vec::new()
    };
    let mut ticks = el().w(width).h(24.);
    for &n in &marks {
        let at = position(n, min, max, width);
        let ink = if n == value { p.ink } else { p.muted };
        ticks = ticks
            .child(el().absolute(at - 0.5, 0.).size(1., 4.).fill(ink))
            .child(
                click(&format!("art-stop-{n}"), &format!("{n} pixels"), p)
                    .absolute((at - 16.).clamp(0., width - 32.), 0.)
                    .size(32., 24.)
                    .px(0.)
                    .border(0., p.paper)
                    .fill(Color::TRANSPARENT)
                    .child(label(
                        n.to_string(),
                        11.,
                        if n == value { 680. } else { 500. },
                        ink,
                    ))
                    .on_press(move |s: &mut State| s.set_art_control(Control::Edge, n)),
            );
    }
    let track = el()
        .key(key)
        .label(title)
        .size(width, 24.)
        .child(
            el().absolute(0., 10.)
                .size(width, 4.)
                .radius(2.)
                .fill(p.line),
        )
        .child(
            el().absolute(0., 10.)
                .size(x, 4.)
                .radius(2.)
                .fill(p.selected),
        )
        .child(
            el().absolute(x - KNOB, 4.)
                .size(16., 16.)
                .radius(KNOB)
                .border(1., p.muted)
                .fill(c(0xfffcf4)),
        )
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            let ratio = ((d.x - KNOB) / (width - 2. * KNOB)).clamp(0., 1.);
            let n = (min as f32 + ratio * (max - min) as f32).round() as u32;
            let snap = marks
                .iter()
                .copied()
                .find(|&m| (position(m, min, max, width) - d.x).abs() <= 5.);
            s.set_art_control(
                control,
                if n == min || n == max {
                    n
                } else {
                    snap.unwrap_or(n)
                },
            );
            tx.instant();
        });
    body = body.child(range(track, a, control, p));
    if edge { body.child(ticks) } else { body }
}

fn format_menu(a: &Adjustment, p: Palette) -> El {
    let name = if a.format == Format::Jpeg {
        "JPEG"
    } else {
        "PNG"
    };
    row()
        .w_full()
        .items_center()
        .child(label("Format", 12.5, 550., p.ink).grow(1.))
        .child(
            menu_button("art-format", name, p)
                .w(84.)
                .h(26.)
                .label(format!("Artwork format · {name}"))
                .help("JPEG places transparency on white. PNG keeps it.")
                .on_press(move |_: &mut State, tx: &mut Tx| {
                    let items = ["JPEG", "PNG"]
                        .into_iter()
                        .map(|n| (n.to_owned(), n.to_owned()));
                    tx.popup_menu(
                        PopupMenu::picker(items, name),
                        "art-format",
                        |s: &mut State, id, _| {
                            let format = match id {
                                Some("JPEG") => Format::Jpeg,
                                Some("PNG") => Format::Png,
                                _ => return,
                            };
                            s.adjust_picture(|a| a.format = format);
                        },
                    );
                }),
        )
}

fn size(n: usize) -> String {
    if n < 1000 {
        format!("{n} B")
    } else {
        library::bytes(n as u64)
    }
}

fn delta(a: &Adjustment) -> String {
    if a.editing() {
        return "Press Return to preview".into();
    }
    if let Some(error) = &a.error {
        return error.clone();
    }
    let Some((pic, _)) = &a.output else {
        return format!("{} · encoding preview…", size(a.source.data.len()));
    };
    if !a.changed() {
        return if a.format == Format::Jpeg {
            "Original JPEG · no changes"
        } else {
            "Already at original size and format"
        }
        .into();
    }
    let from = a.source.data.len();
    let to = pic.data.len();
    let diff = 100. * from.abs_diff(to) as f64 / from.max(1) as f64;
    let direction = if from > to { "smaller" } else { "larger" };
    if from == to {
        return "Same file size".into();
    }
    format!("{} → {}  ·  {diff:.0}% {direction}", size(from), size(to))
}

pub(super) fn inspector(s: &State, p: Palette, width: f32, height: f32, a: &Adjustment) -> El {
    let w = width - 30.;
    let side = (height - 373.).clamp(112., 196.).min(w);
    let src = if a.source.format().ok() == Some(Format::Png) {
        "PNG"
    } else {
        "JPEG"
    };
    let role = match a.source.kind {
        3 => "Front cover",
        4 => "Back cover",
        5 => "Booklet",
        _ => a.source.name(),
    };
    let title = row()
        .w_full()
        .items_center()
        .child(label(role, 13., 620., p.ink).grow(1.))
        .child(label(
            format!("{src} · {} × {}", a.original.width, a.original.height),
            11.5,
            500.,
            p.muted,
        ));
    let preview = a.output.as_ref().filter(|_| a.convert);
    let cover = if a.convert {
        preview
            .map(|(_, c)| c)
            .or(a.previous.as_ref())
            .unwrap_or(&a.original)
    } else {
        &a.original
    };
    let (format, bytes) = match preview {
        Some((pic, _)) => (
            if a.format == Format::Jpeg {
                "JPEG"
            } else {
                "PNG"
            },
            pic.data.len(),
        ),
        None => (src, a.source.data.len()),
    };
    let summary = if a.convert && preview.is_none() {
        if a.error.is_some() {
            "Preview unavailable"
        } else {
            "Updating artwork…"
        }
        .to_owned()
    } else {
        format!(
            "{format}  ·  {} × {} px  ·  {}",
            cover.width,
            cover.height,
            size(bytes)
        )
    };
    let mut image = el()
        .size(side, side)
        .radius(8.)
        .clip_rounded(8.)
        .pixels_fit(&cover.pixels, rune::SurfaceFit::Fit)
        .key("art-preview")
        .label(format!("{} artwork preview · {summary}", a.source.name()));
    if a.convert {
        let title = if a.compare {
            "Close split preview"
        } else {
            "Compare original and converted artwork"
        };
        image = image.child(
            symbol(
                "art-compare",
                title,
                if a.compare { &CLEAR } else { &ZOOM },
                p.ocean(),
            )
            .absolute(side - 36., side - 36.)
            .radius(15.)
            .fill(c(0x07272e).alpha(0.9))
            .on_press(toggle_comparison),
        );
    }
    let mut modes = row().w_full().padding(2.).radius(8.).fill(p.sub);
    for (key, name, convert) in [
        ("art-original", "Original", false),
        ("art-convert", "Convert", true),
    ] {
        modes = modes.child(
            pill(key, name, a.convert == convert, p)
                .w(0.)
                .grow(1.)
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    if let Some(a) = &mut s.artwork.adjustment {
                        a.convert = convert;
                    }
                    tx.instant();
                }),
        );
    }
    let mut body = col()
        .w_full()
        .px(15.)
        .py(10.)
        .gap(6.)
        .child(title)
        .child(row().w_full().center().child(image))
        .child(
            row().w_full().center().child(
                label(summary, 12., 570., p.ink)
                    .key("art-result")
                    .help(format!("{bytes} bytes per track")),
            ),
        )
        .child(modes);
    if a.convert {
        body = body
            .child(format_menu(a, p))
            .child(slider(a, Control::Edge, p, w));
        if a.format == Format::Jpeg {
            body = body.child(slider(a, Control::Quality, p, w));
        }
        body = body.child(
            row().w_full().center().child(
                text(delta(a))
                    .key("art-savings")
                    .wrap()
                    .font(TextStyle::new(11.5, 500.))
                    .color(if a.error.is_some() {
                        p.warning
                    } else {
                        p.muted
                    }),
            ),
        );
    }
    let count = s.library.selected.len();
    let caption = if count == 1 {
        "Apply".into()
    } else {
        format!("Apply to {count}")
    };
    let mut actions = row().w_full().gap(6.).child(
        button(
            "cancel-resize",
            if a.convert { "Cancel" } else { "Done" },
            p,
        )
        .on_press(|s: &mut State| s.artwork.adjustment = None),
    );
    if a.convert {
        let apply = if a.changed() {
            operations::primary("apply-resize", &caption, p).on_press(State::apply_picture)
        } else {
            inactive("apply-resize", &caption, p)
        };
        actions = actions.child(apply.grow(1.));
    }
    body.child(actions)
}

// Clip two equally scaled pictures independently. A transparent pixel on
// either side must reveal the same backdrop, never the other picture.
fn half(cover: &Cover, rect: [f32; 4], offset: f32, width: f32) -> El {
    let [x, y, w, h] = rect;
    el().absolute(offset, 0.)
        .size(width, h + 2. * y)
        .clip_rounded(0.)
        .child(
            el().absolute(x - offset, y)
                .size(w, h)
                .pixels(&cover.pixels),
        )
}

pub(super) fn comparison(a: &Adjustment, p: Palette, width: f32, height: f32) -> El {
    let available = (width - 32.).max(1.);
    let height = (height - 94.).max(1.);
    let aspect = a.original.width as f32 / a.original.height as f32;
    let w = available.min(height * aspect);
    let h = w / aspect;
    let ratio = if a.zoom { 2. } else { 1. };
    let rect = [
        (1. - ratio) * w / 2.,
        (1. - ratio) * h / 2.,
        w * ratio,
        h * ratio,
    ];
    let x = w * a.divider as f32 / 100.;
    let output = a
        .output
        .as_ref()
        .map(|(_, c)| c)
        .or(a.previous.as_ref())
        .unwrap_or(&a.original);
    let mut picture = el()
        .key("art-split")
        .label("Original on left, preview on right")
        .size(w, h)
        .fill(p.sub)
        .clip_rounded(8.);
    if x > 0. {
        picture = picture.child(half(&a.original, rect, 0., x));
    }
    if x < w {
        picture = picture.child(half(output, rect, x, w - x));
    }
    picture = picture
        .child(el().absolute(x - 1., 0.).size(2., h).fill(c(0xffffff)))
        .child(
            row()
                .absolute(x - 14., h / 2. - 14.)
                .size(28., 28.)
                .radius(14.)
                .center()
                .fill(c(0xffffff))
                .child(icon(&LEFT, 12.).color(c(0x143638)))
                .child(icon(&RIGHT, 12.).color(c(0x143638))),
        )
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            s.set_art_control(Control::Divider, (d.x * 100. / w).round() as u32);
            tx.instant();
        });
    let head = row()
        .w_full()
        .items_center()
        .gap(8.)
        .child(label("Split preview", 15., 620., p.ink).grow(1.))
        .child(
            button("art-zoom", if a.zoom { "Fit" } else { "2×" }, p).on_press(|s: &mut State| {
                if let Some(a) = &mut s.artwork.adjustment {
                    a.zoom = !a.zoom;
                }
            }),
        )
        .child(symbol("art-close", "Close split preview", &CLEAR, p).on_press(toggle_comparison));
    let right = if a.error.is_some() {
        "Unavailable"
    } else if a.output.is_none() {
        "Preparing…"
    } else {
        "Preview"
    };
    col()
        .key("art-comparison")
        .w_full()
        .h_full()
        .padding(16.)
        .gap(10.)
        .child(head)
        .child(
            row()
                .w_full()
                .grow(1.)
                .center()
                .child(range(picture, a, Control::Divider, p)),
        )
        .child(
            row()
                .w_full()
                .items_center()
                .child(label("Original", 12., 600., p.ink).grow(1.))
                .child(label(right, 12., 600., p.ink)),
        )
}
