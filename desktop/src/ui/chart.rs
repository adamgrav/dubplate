use super::*;
use crate::{State, inspect::Inspect};
use dubplate_engine::{
    analysis::{Channel, FFT_SIZES},
    media::Track,
};

fn fft_menu(s: &mut State, tx: &mut Tx) {
    let mut m = PopupMenu::new();
    for &n in FFT_SIZES {
        m = m.item(PopupItem::new(n.to_string(), format!("FFT  {n}")).checked(s.prefs.fft == n));
    }
    m = m.separator();
    for ch in [
        Channel::Max,
        Channel::Left,
        Channel::Right,
        Channel::Mid,
        Channel::Side,
    ] {
        let name = if ch == Channel::Max {
            "All channels · maximum"
        } else {
            ch.name()
        };
        m = m.item(PopupItem::new(ch.name(), name).checked(s.prefs.channel == ch));
    }
    tx.popup_menu(m, "fft", |s: &mut State, pick, _| {
        let Some(id) = pick else { return };
        if let Ok(n) = id.parse() {
            s.prefs.fft = n;
        } else {
            s.prefs.channel = match id {
                "Left" => Channel::Left,
                "Right" => Channel::Right,
                "Side" => Channel::Side,
                "Mid" => Channel::Mid,
                _ => Channel::Max,
            };
        }
        s.analyze();
    });
}
fn scale_menu(s: &mut State, tx: &mut Tx) {
    let a = s.prefs.scale;
    let mut m = PopupMenu::new()
        .item(PopupItem::new("log", "Logarithmic frequency").checked(a.logarithmic))
        .separator();
    for n in [0, 24000, 20000, 16000, 8000, 4000, 1000] {
        let name = if n == 0 {
            "Full frequency range".into()
        } else {
            format!("Up to {} kHz", n / 1000)
        };
        m = m.item(PopupItem::new(n.to_string(), name).checked(a.ceiling == n));
    }
    m = m.separator();
    for n in [-60, -80, -96, -108, -120, -144] {
        m = m.item(PopupItem::new(n.to_string(), format!("{n} to 0 dBFS")).checked(n == a.floor));
    }
    tx.popup_menu(m, "scale", |s: &mut State, id, _| {
        let a = &mut s.prefs.scale;
        match id {
            Some("log") => a.logarithmic = !a.logarithmic,
            Some(i) if i.starts_with('-') => a.floor = i.parse().unwrap_or(-108),
            Some(i) => a.ceiling = i.parse().unwrap_or_default(),
            None => return,
        }
        s.align();
    })
}
fn metric(title: &str, v: String, p: Palette) -> El {
    col()
        .grow(1.)
        .gap(3.)
        .child(label(title, 11., 500., p.muted))
        .child(label(v, 13., 620., p.ink))
}

fn panel(
    s: &State,
    t: &Track,
    inspect: &Inspect,
    reference: bool,
    width: f32,
    compact: bool,
) -> El {
    let key = if reference { "graph-a" } else { "graph" };
    let name = if s.scope.reference.is_some() {
        s.scope.caption(t, reference)
    } else {
        "Spectrogram".into()
    };
    let mut panel = col()
        .key(format!("panel-{key}"))
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .radius(10.)
        .padding(if compact { 9. } else { 13. })
        .gap(if compact { 5. } else { 7. })
        .fill(c(0x191922));
    let lighter = c(0xc9cad3);
    if let Some(msg) = &inspect.error {
        return panel
            .center()
            .child(label(msg, 12., 500., lighter).w_full())
            .child(
                button(
                    if reference { "retry-a" } else { "retry" },
                    "Retry",
                    Palette::new(true),
                )
                .on_press(State::analyze),
            );
    }
    let Some(plot) = inspect.plot.as_ref() else {
        return panel.center().child(label(
            format!("{name}    /    Reading audio…"),
            13.,
            480.,
            lighter,
        ));
    };
    let spectrum = &plot.spectrum;
    let axis = plot.axis;
    let mut yaxis = col().h_full().w(38.);
    let mut ticks = el().w(0.).grow(1.).h(13.);
    let count = if compact { 2 } else { 6 };
    for i in 0..=count {
        let hz = axis.freq(1. - i as f64 / count as f64);
        let y = if hz < 1000. {
            format!("{hz:.0}")
        } else {
            format!("{}k", (hz / 100.).round() / 10.)
        };
        yaxis = yaxis.child(
            label(y, 10.5, 500., lighter)
                .absolute_frac(0., i as f32 / count as f32)
                .mt(-6.5),
        );
    }
    let count = if width < 630. && spectrum.request.start >= 1000. {
        3
    } else if width < 580. {
        4
    } else {
        6
    };
    for i in 0..=count {
        let at = spectrum.request.start + axis.length * i as f64 / count as f64;
        let x = if axis.length < 15. {
            format!("{at:.2}s")
        } else {
            library::time(at)
        };
        let tick = label(x, 10.5, 500., lighter).key(format!("{key}-tick-{i}"));
        ticks = ticks.child(if i == 0 {
            tick.absolute(0., 0.)
        } else if i == count {
            tick.pin(None, Some(0.), Some(0.), None)
        } else {
            row()
                .absolute_frac(i as f32 / count as f32, 0.)
                .w(80.)
                .ml(-40.)
                .h(13.)
                .center()
                .child(tick)
        });
    }
    let mut graph = el()
        .key(key)
        .label("Spectrogram. Drag horizontally to zoom. Double click to reset.")
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .h_full()
        .pixels(&plot.image)
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(|s: &mut State, e, tx| {
            s.scope.pointer = Some(((e.x / e.w).clamp(0., 1.), (e.y / e.h).clamp(0., 1.)));
            tx.instant();
        })
        .on_hover_change(|s: &mut State, on, _| {
            if !on {
                s.scope.pointer = None
            }
        })
        .on_drag(State::chart_drag);
    let at = (s.transport.position - spectrum.request.start) / axis.length;
    if s.transport.position > 0. && (0.0..1.0).contains(&at) {
        graph = graph.child(
            el().absolute_frac(at as f32, 0.)
                .w(1.5)
                .h_full()
                .fill(c(0xffbb60)),
        );
    }
    if let Some((x, w)) = s.scope.drag {
        graph = graph.child(
            el().pin_frac(Some(x), Some(0.), Some(1. - x - w), Some(0.))
                .fill(Color::WHITE.alpha(0.18))
                .border(1., Color::WHITE.alpha(0.62)),
        );
    }
    let readout = if let Some((x, y)) = s.scope.pointer {
        let at = spectrum.request.start + axis.length * x as f64;
        let hz = axis.freq(1. - y as f64);
        let db = spectrum
            .level(at, hz)
            .map(|d| {
                if d <= -150. {
                    "≤ −150 dBFS".into()
                } else {
                    format!("{d:.1} dBFS")
                }
            })
            .unwrap_or_else(|| "Unmeasured".into());
        graph = graph.child(
            el().key(format!("{key}-time"))
                .absolute_frac(x, 0.)
                .w(1.)
                .h_full()
                .fill(Color::WHITE.alpha(0.62)),
        );
        graph = graph.child(
            el().key(format!("{key}-frequency"))
                .absolute_frac(0., y)
                .h(1.)
                .w_full()
                .fill(Color::WHITE.alpha(0.54)),
        );
        format!("{at:.2} s    ·    {hz:.0} Hz    ·    {db}")
    } else if !spectrum.complete {
        format!(
            "Scanning   {:.0}%",
            100. * spectrum.measured / spectrum.length
        )
    } else if spectrum.short {
        "Duration mismatch".into()
    } else {
        format!(
            "{}   /   {}",
            spectrum.request.channel.name(),
            if axis.scale.logarithmic {
                "Log Hz"
            } else {
                "Linear Hz"
            }
        )
    };
    let mut legend = row()
        .gap(6.)
        .items_center()
        .child(label(readout, 11., 480., lighter));
    if s.scope.pointer.is_none() || width >= 660. {
        let stops = std::array::from_fn::<_, 10, _>(|i| {
            let at = i as f32 / 9.;
            let [r, g, b, _] = dubplate_engine::raster::ramp(at);
            (at, c(u32::from_be_bytes([0, r, g, b])))
        });
        legend = legend
            .child(label(
                format!("    {}", axis.scale.floor),
                11.,
                500.,
                lighter,
            ))
            .child(
                el().key(format!("{key}-legend"))
                    .size(if width < 580. { 40. } else { 72. }, 7.)
                    .radius(2.)
                    .linear_gradient(std::f32::consts::FRAC_PI_2, stops),
            )
            .child(label("0 dBFS", 11., 500., lighter));
    }
    panel = panel
        .child(
            row()
                .w_full()
                .items_center()
                .child(
                    label(name, 12., 560., Color::WHITE)
                        .help(t.path.display().to_string())
                        .w(0.)
                        .min_w(0.)
                        .grow(1.),
                )
                .mb(3.)
                .child(legend),
        )
        .child(
            row()
                .w_full()
                .h(0.)
                .min_h(0.)
                .grow(1.)
                .gap(8.)
                .child(yaxis)
                .child(graph),
        );
    if !compact || !reference {
        panel = panel.child(row().h(13.).w_full().pl(46.).child(ticks));
    }
    panel
}
pub(super) fn view(s: &State, p: Palette, width: f32, height: f32) -> El {
    let compact = height < 390.;
    let mut surface = col()
        .key("spectrum")
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .px(16.)
        .py(if compact { 9. } else { 15. })
        .gap(if compact { 7. } else { 10. });
    let Some(t) = s.inspected_track() else {
        let msg = s
            .library
            .current()
            .and_then(|r| r.error.clone())
            .unwrap_or_else(|| "Select an audio file to inspect".into());
        return surface
            .center()
            .child(text(msg).w_full().wrap().color(p.muted));
    };
    let linked = s.scope.reference.is_some();
    let mut title = row().key("graph-tools").w_full().items_center().gap(4.);
    if width > 590. || s.scope.range.is_none() {
        title = title.child(
            col()
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .gap(3.)
                .child(
                    label(t.title(), if compact { 16. } else { 18. }, 650., p.ink)
                        .w_full()
                        .help(t.title()),
                )
                .child(label(t.format(), 11.5, 480., p.muted).w_full()),
        );
    }
    if s.scope.range.is_some() {
        title = title
            .child(symbol("pan-left", "Earlier  ⇧←", &LEFT, p).on_press(|s: &mut State| s.pan(-1.)))
            .child(
                button("reset", "Fit", p)
                    .help("Fit full track · ⌘0")
                    .on_press(State::reset_scope),
            )
            .child(symbol("pan-right", "Later  ⇧→", &RIGHT, p).on_press(|s: &mut State| s.pan(1.)));
    } else if width > 640. {
        title = title.child(
            symbol("zoom-in", "Zoom in · ⌘+  or drag over the plot", &ZOOM, p)
                .on_press(|s: &mut State| s.zoom(0.5)),
        );
    }
    title = title
        .child(
            button("compare", if linked { "Exit A/B" } else { "A/B" }, p)
                .help("Pin a reference and compare tracks · ⌘B")
                .on_press(State::compare),
        )
        .child(
            menu_button("fft", &format!("FFT {}", s.prefs.fft), p)
                .help("FFT size and channel")
                .on_press(fft_menu),
        )
        .child(
            menu_button("scale", "Scale", p)
                .help("Frequency scale and dynamic range")
                .on_press(scale_menu),
        )
        .child(symbol("png", "Export spectrogram · ⇧⌘E", &EXPORT, p).on_press(State::export_plot));
    surface = surface.child(title);
    let small = linked && height < 615. || height < 315.;
    if let Some(r) = &s.scope.reference {
        surface = surface.child(panel(s, &r.track, &r.view, true, width, small));
    }
    surface = surface.child(panel(s, t, &s.inspect, false, width, small));
    let Some(plot) = &s.inspect.plot else {
        return surface;
    };
    let spectrum = &plot.spectrum;
    let db = |v: Option<f64>, unit: &str| {
        v.map(|d| {
            if d.is_finite() {
                format!("{d:.1} {unit}")
            } else {
                format!("−∞ {unit}")
            }
        })
        .unwrap_or_else(|| "—".into())
    };
    if compact && linked {
        return surface;
    }
    let mut metrics = row()
        .key("meters")
        .w_full()
        .items_center()
        .child(metric(
            "Sample peak",
            db(Some(spectrum.peak_db() as f64), "dBFS"),
            p,
        ))
        .child(
            metric("Full scale", spectrum.hits.to_string(), p)
                .help("Orange waveform bars mark samples reaching 16-bit full scale. They can occur without audible distortion."),
        );
    if s.scope.range.is_none() {
        metrics = metrics
            .child(metric("Loudness", db(spectrum.lufs, "LUFS"), p))
            .child(metric("True peak", db(spectrum.true_peak_db, "dBTP"), p));
        if width > 710. {
            metrics = metrics.child(metric("Range", db(spectrum.lra, "LU"), p));
        }
    }
    if width > 830. || s.scope.range.is_some() {
        metrics = metrics.child(
            metric("Quiet", format!("{:.2} s", spectrum.silence), p)
                .help("Time with all samples below −90 dBFS"),
        );
    }
    if width > 560. || s.scope.range.is_some() {
        metrics = metrics.child(
            metric("Above 16 kHz", db(spectrum.high_db, "dB"), p)
                .help("Energy relative to the selected channel’s full spectrum"),
        );
    }
    surface.child(metrics)
}
