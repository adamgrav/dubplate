use super::*;
use crate::{
    State,
    inspect::{Inspect, Reveal},
};
use dubplate_engine::{
    analysis::{
        Channel, FFT_SIZES, Spectrum,
        difference::{Alignment, Measures},
    },
    media::Track,
    raster::ColorMap,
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
fn legend_pixels(map: ColorMap) -> &'static rune::Pixels {
    use std::sync::OnceLock;
    static CLASSIC: OnceLock<rune::Pixels> = OnceLock::new();
    static BREAKWATER: OnceLock<rune::Pixels> = OnceLock::new();
    let cache = match map {
        ColorMap::Classic => &CLASSIC,
        ColorMap::Breakwater => &BREAKWATER,
    };
    cache.get_or_init(|| {
        rune::Pixels::from_rgba(
            256,
            1,
            (0..256).flat_map(|i| map.ramp(i as f32 / 255.)).collect(),
        )
    })
}

fn scale_menu(s: &mut State, tx: &mut Tx) {
    let a = s.prefs.scale;
    let mut m = PopupMenu::new()
        .item(PopupItem::new("breakwater", "Breakwater").checked(a.palette == ColorMap::Breakwater))
        .item(PopupItem::new("classic", "Classic").checked(a.palette == ColorMap::Classic))
        .separator()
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
            Some("breakwater") => a.palette = ColorMap::Breakwater,
            Some("classic") => a.palette = ColorMap::Classic,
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

fn number(n: f64) -> String {
    if n.abs() < 0.05 {
        "0.0".into()
    } else if n.is_finite() {
        format!("{n:.1}")
    } else {
        "−∞".into()
    }
}
fn paired_metrics(a: &Spectrum, b: &Spectrum, width: f32, p: Palette) -> El {
    let pair = |x: Option<f64>, y: Option<f64>| {
        let v = |n: Option<f64>| n.map(number).unwrap_or_else(|| "—".into());
        format!("{}  →  {}", v(x), v(y))
    };
    let mut bar = row().key("paired-metrics").gap(10.).w_full().items_center();
    if a.request.length.is_none() {
        bar = bar
            .child(
                metric("Loudness · LUFS", pair(a.lufs, b.lufs), p)
                    .help("Integrated loudness, A → B, before playback adjustments"),
            )
            .child(
                metric("True peak · dBTP", pair(a.true_peak_db, b.true_peak_db), p)
                    .help("Estimated true peak, A → B"),
            );
    }
    if width > 750. || a.request.length.is_some() {
        bar = bar.child(
            metric(
                "Peak · dBFS",
                pair(Some(a.peak_db() as f64), Some(b.peak_db() as f64)),
                p,
            )
            .help("Sample peak, A → B"),
        );
    }
    if width > 625. || a.request.length.is_some() {
        bar = bar.child(
            metric("Full scale", format!("{}  →  {}", a.hits, b.hits), p)
                .help("Samples reaching 16-bit full scale, A → B"),
        );
    }
    bar.child(
        metric("Above 16 kHz · dB", pair(a.high_db, b.high_db), p)
            .help("Share of the selected signal’s energy above 16 kHz, A → B"),
    )
}

fn difference_metrics(m: Measures, width: f32, p: Palette) -> El {
    let db = |v: Option<f64>| {
        v.map(|d| format!("{} dB", number(d)))
            .unwrap_or_else(|| "—".into())
    };
    let timing = match m.alignment {
        Alignment::Matched(0) => "0 ms".into(),
        Alignment::Matched(_) => format!("{:+.2} ms", m.delay_ms()),
        Alignment::Uncertain => "Uncertain".into(),
    };
    let mut bar = row().key("difference-metrics").w_full().gap(10.)
        .child(metric("Difference vs A", db(m.relative_db),p)
            .help("RMS of B − A relative to A. More negative values mean a smaller difference. Undefined if A is silent."))
        .child(metric("Level change", db(m.level_db),p)
            .help("RMS of B relative to A over the overlap, with original gain."))
        .child(metric("Delay in B", timing,p).help(match m.alignment {
            Alignment::Uncertain => "No reliable delay found within 250 ms. Using the original timestamps.".to_owned(),
            Alignment::Matched(d) => format!("{d:+} samples at {} Hz. Positive means B arrived later.", m.rate),
        }));
    if width > 655. {
        bar = bar.child(
            metric("Residual · dBFS", number(m.residual_dbfs), p)
                .help("RMS level after subtracting the decoded samples of A from B."),
        );
    }
    if width > 805. {
        bar = bar.child(metric("Correlation", m.correlation.map(|d| format!("{d:.4}")).unwrap_or_else(|| "—".into()),p)
            .help("Similarity after timing correction. +1 includes pure gain changes and −1 means opposite polarity."));
    }
    bar = bar.child(
        metric("Overlap", format!("{:.2} s", m.duration()), p).help(format!(
            "{} sample frames compared at {} Hz on A’s timeline",
            m.frames, m.rate
        )),
    );
    let uncertain = m.alignment == Alignment::Uncertain;
    let message = if m.identical {
        "Decoded samples match exactly over the measured overlap."
    } else if uncertain {
        "Uncertain alignment. Comparing at the original timestamps."
    } else if m.correlation.is_some_and(|r| r.abs() < 0.7) {
        "Weak similarity across this range. Check that the tracks line up."
    } else if width < 670. {
        "Brighter colors mean larger differences at the original levels."
    } else {
        "Brighter colors mean larger differences at the original levels. Audibility depends on the sound."
    };
    col().key("difference-summary").w_full().gap(7.)
        .child(bar)
        .child(label(message,11.5,500., if uncertain && !m.identical {p.accent_text} else {p.muted})
            .w_full().help("Only the overlapping decoded audio is compared, at 32-bit float precision. Resampling and small time or level changes can affect the result."))
}

/// An image that a moving soft edge uncovers. At rest it draws without a clip.
pub fn uncover(
    key: &str,
    image: &rune::Pixels,
    motion: Option<(&Reveal, &rune::Live<f32>)>,
    width: f32,
) -> El {
    let glide = rune::Spring::new(0.4, 0.);
    let mut cover = el()
        .key(key)
        .role("presentation")
        .absolute(0., 0.)
        .w_full()
        .h_full();
    if let Some((reveal, share)) = motion {
        cover = cover
            .origin(0., 0.5)
            .live_w_frac(share.smooth(glide))
            .live_opacity(reveal.opacity.smooth(rune::Spring::new(0.12, 0.)))
            .clip_fade_x_edges(0., width * Reveal::EDGE);
    }
    cover.child(
        el().key("pixels")
            .role("presentation")
            .w_full()
            .h_full()
            .pixels(image),
    )
}

fn panel(
    s: &State,
    t: &Track,
    inspect: &Inspect,
    reference: bool,
    width: f32,
    compact: bool,
) -> El {
    let difference = s.scope.visible_difference();
    let key = if difference.is_some() {
        "graph-difference"
    } else if reference {
        "graph-a"
    } else {
        "graph"
    };
    let name = if difference.is_some() {
        if width > 620.
            && let Some(m) = difference.and_then(|d| d.measures)
        {
            format!(
                "Difference    ·    B − A    ·    {} kHz",
                f64::from(m.rate) / 1000.
            )
        } else {
            "Difference    ·    B − A".to_owned()
        }
    } else if s.scope.reference.is_some() {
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
        .fill(c(0x071e27));
    let lighter = c(0xc1d5ca);
    if let Some(msg) = &inspect.error {
        return panel
            .center()
            .child(label(msg, 12., 500., lighter).w_full().wrap())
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
        let action = match difference {
            Some(d) if d.measures.is_some() => "Drawing spectrum…".into(),
            Some(d) if d.progress > 0. => format!("Comparing {:.0}%", d.progress * 100.),
            Some(_) => "Checking alignment…".into(),
            None => "Reading audio…".into(),
        };
        return panel.center().child(label(
            format!("{name}    /    {action}"),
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
        .child(uncover(
            &format!("{key}-image"),
            &plot.image,
            inspect
                .reveal
                .moving()
                .then_some((&inspect.reveal, &inspect.reveal.plot)),
            width,
        ))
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
    let at = (s.transport.position - s.chart_offset() - spectrum.request.start) / axis.length;
    if s.transport.position > 0. && (0.0..1.0).contains(&at) {
        graph = graph.child(
            el().absolute_frac(at as f32, 0.)
                .w(1.5)
                .h_full()
                .fill(c(0xffedbe)),
        );
    }
    if let Some((x, w)) = s.scope.drag {
        graph = graph.child(
            el().pin_frac(Some(x), Some(0.), Some(1. - x - w), Some(0.))
                .fill(Color::WHITE.alpha(0.18))
                .border(1., Color::WHITE.alpha(0.62)),
        );
    }
    let limit = spectrum.max_freq() / 1000.;
    let rate = spectrum.rate as f64 / 1000.;
    let hatched = axis.max_hz > spectrum.max_freq();
    let opus = t.codec == "Opus" && difference.is_none() && axis.max_hz > 20_000.;
    let hint = if difference.is_some() {
        "Brighter colors mean a larger difference between decoded samples. Hatching marks time outside the overlap.".into()
    } else if hatched {
        format!(
            "At {rate} kHz, the highest representable frequency is {limit} kHz. Hatching marks the area beyond that limit on the shared scale."
        )
    } else if opus {
        "Fullband Opus encodes up to 20 kHz. A dark band above it is normal, even at high bitrates."
            .into()
    } else {
        "Hatching marks unmeasured areas. Dark colors indicate little energy on this scale.".into()
    };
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
            .unwrap_or_else(|| {
                if hz >= spectrum.max_freq() {
                    format!("{limit} kHz limit")
                } else if difference.is_some() {
                    "Outside overlap".into()
                } else if spectrum.complete {
                    "Outside track".into()
                } else {
                    "Unmeasured".into()
                }
            });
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
    } else if hatched {
        format!("Hatched above {limit} kHz")
    } else if opus {
        "Opus limit · 20 kHz".into()
    } else if spectrum.short {
        "Duration mismatch".into()
    } else if spectrum.measured + 0.01 < axis.length && difference.is_none() {
        format!(
            "Ends at {}",
            library::time(spectrum.request.start + spectrum.measured)
        )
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
    let mut legend = row().gap(6.).items_center().child(
        label(readout, 11., 480., lighter)
            .key(format!("{key}-readout"))
            .help(hint),
    );
    if s.scope.pointer.is_none() || width >= 660. {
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
                    .role("presentation")
                    .pixels(legend_pixels(axis.scale.palette)),
            )
            .child(label("0 dBFS", 11., 500., lighter));
    }
    panel = panel
        .child(
            row()
                .w_full()
                .items_center()
                .gap(9.)
                .child(
                    label(name, 12., 600., c(0xfff4d8))
                        .help(
                            if let (Some(_), Some(a)) = (difference, &s.scope.reference) {
                                format!("{} minus {}", t.path.display(), a.track.path.display())
                            } else {
                                t.path.display().to_string()
                            },
                        )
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
    let difference = s.scope.visible_difference();
    let palette_name = match s.prefs.scale.palette {
        ColorMap::Breakwater => "Breakwater",
        ColorMap::Classic => "Classic",
    };
    let (scale_title, scale_label) = if width >= 720. && s.scope.range.is_none() {
        (palette_name, format!("{palette_name} · Scale"))
    } else {
        ("Scale", format!("Scale · {palette_name}"))
    };
    let mut title = row().key("graph-tools").w_full().items_center().gap(4.);
    let show_title = if linked {
        width > 655. || (width > 540. && s.scope.range.is_none())
    } else {
        width > 590. || s.scope.range.is_none()
    };
    if show_title {
        let details = if let Some(r) = &s.scope.reference {
            if s.scope.conversion.is_some() {
                format!("{}  →  {}", r.track.format(), t.format())
            } else {
                format!("A  {}    /    B  {}", r.track.title(), t.title())
            }
        } else {
            t.format()
        };
        title = title.child(
            col()
                .key("scope-name")
                .w(0.)
                .min_w(0.)
                .grow(1.)
                .gap(3.)
                .child(
                    label(t.title(), if compact { 17. } else { 20. }, 650., p.ink)
                        .w_full()
                        .help(t.title()),
                )
                .child(label(&details, 11.5, 480., p.muted).w_full().help(details)),
        );
    }
    if s.scope.range.is_some() {
        let pan = !linked || width > 550.;
        if pan {
            title = title.child(
                symbol("pan-left", "Earlier  ⇧←", &LEFT, p).on_press(|s: &mut State| s.pan(-1.)),
            );
        }
        title = title.child(
            button("reset", "Fit", p)
                .help(keys("Fit full track · ⌘0"))
                .on_press(State::reset_scope),
        );
        if pan {
            title = title.child(
                symbol("pan-right", "Later  ⇧→", &RIGHT, p).on_press(|s: &mut State| s.pan(1.)),
            );
        }
    } else if width > 640. {
        title = title.child(
            symbol("zoom-in", "Zoom in · ⌘+  or drag over the plot", &ZOOM, p)
                .on_press(|s: &mut State| s.zoom(0.5)),
        );
    }
    if linked {
        title = title.child(
            button(
                "difference",
                if difference.is_some() {
                    "Show A/B"
                } else {
                    "Difference"
                },
                p,
            )
            .help(if difference.is_some() {
                "Return to the two original spectrograms"
            } else {
                "Align the tracks and show the difference between decoded samples"
            })
            .on_press(State::toggle_difference),
        );
    }
    title = title
        .child(
            button("compare", if linked { "Exit A/B" } else { "A/B" }, p)
                .help(if linked {
                    keys("End comparison · ⌘B")
                } else {
                    keys("Pin a reference and compare tracks · ⌘B")
                })
                .on_press(State::compare),
        )
        .child(
            menu_button("fft", &format!("FFT {}", s.prefs.fft), p)
                .help("FFT size and channel")
                .on_press(fft_menu),
        )
        .child(
            menu_button("scale", scale_title, p)
                .label(scale_label)
                .help("Colour palette, frequency scale and dynamic range")
                .on_press(scale_menu),
        )
        .child(symbol("png", "Export spectrogram · ⇧⌘E", &EXPORT, p).on_press(State::export_plot));
    surface = surface.child(title);
    if let Some(d) = difference {
        surface = surface.child(panel(s, t, &d.view, false, width, height < 345.));
        if let Some(m) = d.measures
            && d.view.error.is_none()
        {
            surface = surface.child(difference_metrics(m, width, p));
        }
        return surface;
    }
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
    if let Some(r) = &s.scope.reference {
        if !compact
            && let Some(a) = &r.view.plot
            && a.spectrum.complete
            && spectrum.complete
        {
            surface = surface.child(paired_metrics(&a.spectrum, spectrum, width, p));
        }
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
