use super::*;

pub(super) fn view(s: &State, p: Palette, w: f32) -> El {
    let t = &s.transport;
    let playing = t.playing();
    let linked = s.scope.reference.is_some();
    let (label_play, glyph) = if playing {
        ("Pause · Space", &PAUSE)
    } else {
        ("Play · Space", &PLAY)
    };
    let listen = s.listening();
    let track = listen.map(|(t, _)| t);
    let wave = listen.and_then(|(_, v)| v.wave_plot());
    let mut bar = row()
        .key("player")
        .items_center()
        .h(51.)
        .w_full()
        .gap(8.)
        .px(16.)
        .fill(p.paper)
        .child(
            click("play", label_play, p)
                .w(33.)
                .h(33.)
                .px(0.)
                .radius(17.)
                .border(0., p.paper)
                .fill(p.selected)
                .hover(p.accent)
                .help(label_play)
                .child(icon(glyph, 18.).color(p.inverse))
                .on_press(State::play_pause),
        )
        .child(symbol("stop", "Stop", &STOP, p).on_press(|s: &mut State| s.transport.stop()))
        .child(
            symbol(
                "loop",
                "Repeat the visible range · ⌘L. Drag on the waveform to loop a selection.",
                &LOOP,
                p,
            )
            .fill(if t.repeat.is_some() {
                p.accent.alpha(0.25)
            } else {
                Color::TRANSPARENT
            })
            .on_press(|s: &mut State| s.toggle_loop()),
        );
    if linked {
        let mut sides = row()
            .key("sides")
            .w(84.)
            .h(31.)
            .items_center()
            .px(2.)
            .radius(7.)
            .fill(p.panel)
            .border(1., p.line);
        for (reference, title) in [(true, "A"), (false, "B")] {
            sides = sides.child(
                pill(
                    &format!("listen-{title}"),
                    title,
                    t.reference == reference,
                    p,
                )
                .w(40.)
                .help("Switch at this position · ⌘\\")
                .on_press(move |s: &mut State| {
                    if s.transport.reference != reference {
                        s.switch_source();
                    }
                }),
            );
        }
        let help = if let Some(g) = s.match_gain() {
            format!(
                "Match loudness by attenuation only · {:+.1} dB on this side",
                20. * g.log10()
            )
        } else {
            "Requires both full-track loudness readings".into()
        };
        bar = bar.child(sides).child(
            pill("match", "Match", t.matched, p)
                .w(69.)
                .help(help)
                .on_press(|s: &mut State| s.match_levels()),
        );
    }
    let duration = track.map_or(0., |t| t.duration);
    let (start, length) = s.wave_range();
    let length = length.max(0.0001);
    let position = t.position;
    let clock_w = if duration >= 3600. { 65. } else { 46. };
    let width = (w
        - 32.
        - 33.
        - 30.
        - 30.
        - clock_w * 2.
        - 102.
        - 8. * 6.
        - if linked { 169. } else { 0. })
    .max(40.);
    let at = |time: f64| (((time - start) / length).clamp(0., 1.) as f32) * width;
    let mut timeline = el()
        .key("waveform")
        .label("Waveform, click to seek or drag to loop")
        .w(width)
        .h(34.)
        .cursor(Cursor::Crosshair)
        .help("Click to seek · Drag to loop")
        .on_drag(State::wave_drag);
    if let Some(plot) = wave {
        timeline = timeline.pixels(&plot.wave);
    } else {
        timeline = timeline.child(el().absolute(0., 16.).w_full().h(2.).fill(p.line));
    }
    if let Some((lo, hi)) = t.drag.or(t.repeat) {
        timeline = timeline.child(
            el().absolute(at(lo), 0.)
                .w((at(hi) - at(lo)).max(1.))
                .h_full()
                .fill(p.accent.alpha(0.2))
                .border(1., p.accent)
                .radius(3.),
        );
    }
    let x = at(position).min(width - 2.);
    timeline = timeline.child(el().absolute(x, 0.).w(2.).h_full().fill(p.accent));
    let volume = s.prefs.volume;
    let control = row()
        .key("volume")
        .w(102.)
        .h(30.)
        .items_center()
        .gap(10.)
        .cursor(Cursor::Pointer)
        .label(format!("Playback volume {:.0}%", 100. * volume))
        .help("Dubplate volume · Does not affect files")
        .child(icon(&VOLUME, 16.).color(p.muted))
        .child(
            el().w(76.)
                .h(4.)
                .radius(2.)
                .fill(p.line)
                .child(el().w(volume * 76.).h(4.).radius(2.).fill(p.muted))
                .child(
                    el().absolute((volume * 76. - 5.).max(0.), -3.)
                        .w(10.)
                        .h(10.)
                        .radius(5.)
                        .fill(p.ink),
                ),
        )
        .on_drag(|s: &mut State, d: &mut Drag, _| s.adjust_gain((d.x - 26.) / 76.));
    bar.child(
        label(library::time(position.floor()), 12., 620., p.ink)
            .key("elapsed")
            .w(clock_w),
    )
    .child(timeline)
    .child(
        label(library::time(duration), 12., 520., p.muted)
            .key("duration")
            .w(clock_w),
    )
    .child(control)
}
