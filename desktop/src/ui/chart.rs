use super::*;
use dubplate_engine::analysis::FFT_SIZES;

fn fft_menu(s: &mut State, tx: &mut Tx) {
    let choices = FFT_SIZES
        .iter()
        .map(|n| (n.to_string(), format!("{n} samples")));
    tx.popup_menu(
        PopupMenu::picker(choices, &s.prefs.fft.to_string()),
        "fft",
        |s: &mut State, id, _| {
            if let Some(n) = id.and_then(|v| v.parse().ok()) {
                s.prefs.fft = n;
                s.analyze();
            }
        },
    );
}

fn metric(title: &str, v: String, p: Palette) -> El {
    col()
        .grow(1.)
        .gap(3.)
        .child(label(title, 11., 500., p.muted))
        .child(label(v, 13., 620., p.ink))
}

pub(super) fn view(s: &State, p: Palette, width: f32) -> El {
    let mut surface = col()
        .key("spectrum")
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .padding(17.)
        .gap(11.);
    let Some(t) = s.library.track() else {
        return surface.center().child(label(
            "Select an audio file to inspect",
            14.,
            500.,
            p.muted,
        ));
    };
    let title = col()
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .gap(4.)
        .child(label(t.title(), 19., 650., p.ink).w_full())
        .child(label(t.format(), 12., 480., p.muted).w_full());
    surface = surface.child(
        row()
            .w_full()
            .gap(6.)
            .items_center()
            .child(title)
            .child(button("fft", &format!("FFT  {}  ▾", s.prefs.fft), p).on_press(fft_menu)),
    );
    if let Some(msg) = &s.inspect.error {
        return surface
            .child(text(msg.clone()).w_full().wrap().color(p.muted))
            .child(button("retry", "Retry", p).on_press(State::analyze));
    }
    let Some(plot) = s.inspect.plot.as_ref() else {
        return surface.child(
            el().w_full()
                .grow(1.)
                .center()
                .radius(9.)
                .fill(c(0x191922))
                .child(label("Reading audio…", 13., 480., c(0xc9cad3))),
        );
    };
    let spectrum = &plot.spectrum;
    let axis = plot.axis;
    let mut yaxis = col().h_full().w(38.);
    let mut ticks = row().w_full().pl(46.);
    for i in 0..=6 {
        if i > 0 {
            yaxis = yaxis.child(spacer());
            ticks = ticks.child(spacer());
        }
        let hz = axis.freq(1. - i as f64 / 6.);
        let name = if hz < 1000. {
            format!("{hz:.0}")
        } else {
            format!("{}k", (hz / 100.).round() / 10.)
        };
        yaxis = yaxis.child(label(name, 10.5, 500., c(0xc3c3cf)));
        ticks = ticks.child(label(
            library::time(spectrum.request.start + axis.length * i as f64 / 6.),
            10.5,
            500.,
            c(0xc3c3cf),
        ));
    }
    let graph = el()
        .key("graph")
        .w(0.)
        .grow(1.)
        .min_w(0.)
        .h_full()
        .pixels(&plot.image)
        .cursor(Cursor::Crosshair)
        .on_pointer_move_local(|s: &mut State, e, _| s.inspect.hover = Some((e.x / e.w, e.y / e.h)))
        .on_hover_change(|s: &mut State, on, _| {
            if !on {
                s.inspect.hover = None
            }
        });
    let readout = if let Some((x, y)) = s.inspect.hover {
        let at = spectrum.request.start + axis.length * x as f64;
        let hz = axis.freq(1. - y as f64);
        let db = spectrum
            .level(at, hz)
            .map(|d| format!("{d:.1} dBFS"))
            .unwrap_or_else(|| "Unmeasured".into());
        format!("{at:.2} s    ·    {hz:.0} Hz    ·    {db}")
    } else if !spectrum.complete {
        format!(
            "Scanning   {:.0}%",
            100. * spectrum.measured / spectrum.length
        )
    } else if spectrum.short {
        "Duration mismatch".into()
    } else {
        format!("Hann    /    {} to 0 dBFS", axis.scale.floor)
    };
    let panel = col()
        .w_full()
        .h(0.)
        .min_h(0.)
        .grow(1.)
        .radius(10.)
        .padding(14.)
        .gap(8.)
        .fill(c(0x191922))
        .child(
            row()
                .w_full()
                .items_center()
                .child(label("Spectrogram", 12., 560., c(0xffffff)))
                .child(spacer())
                .child(label(readout, 11., 480., c(0xcccdd5))),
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
        )
        .child(ticks);
    surface = surface
        .child(panel)
        .child(el().w_full().h(36.).pixels(&plot.wave));
    let db = |v: Option<f64>, unit: &str| {
        v.map(|d| format!("{d:.1} {unit}"))
            .unwrap_or_else(|| "—".into())
    };
    let mut metrics = row()
        .w_full()
        .items_center()
        .child(metric(
            "Sample peak",
            db(Some(spectrum.peak_db() as f64), "dBFS"),
            p,
        ))
        .child(metric("Full scale", spectrum.hits.to_string(), p))
        .child(metric("Loudness", db(spectrum.lufs, "LUFS"), p))
        .child(metric("True peak", db(spectrum.true_peak_db, "dBTP"), p));
    if width > 570. {
        metrics = metrics.child(metric("Above 16 kHz", db(spectrum.high_db, "dB"), p));
    }
    surface.child(metrics)
}
