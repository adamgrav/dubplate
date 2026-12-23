use super::*;

pub(super) const HEIGHT: f32 = 57.;

// Both sliders move in steps of five (seconds or percent). Read the current
// value for each event so several adjustments within one frame accumulate.
fn slider(
    control: El,
    s: &State,
    max: f64,
    value: fn(&State) -> f64,
    set: fn(&mut State, f64),
    p: Palette,
) -> El {
    const STEP: f64 = 5.;
    control
        .role("slider")
        .focusable(true)
        .focus_border(p.focus)
        .disabled(max <= 0.)
        .range_value(value(s), 0., max)
        .range_step(STEP)
        .on_step(move |s: &mut State, steps, _| set(s, value(s) + f64::from(steps) * STEP))
        .on_set_value(move |s: &mut State, v, _| set(s, v))
        .on_key(move |s: &mut State, ev, tx| {
            use rune::Key;
            if ev.mods != rune::Mods::NONE {
                return false;
            }
            match ev.key {
                Key::Left | Key::Down => set(s, value(s) - STEP),
                Key::Right | Key::Up => set(s, value(s) + STEP),
                Key::Home => set(s, 0.),
                Key::End => set(s, max),
                Key::Escape => tx.blur(),
                _ => return false,
            }
            true
        })
}

pub(super) fn view(s: &State, p: Palette, w: f32) -> El {
    let p = p.ocean();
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
        .h(HEIGHT)
        .w_full()
        .gap(8.)
        .px(16.)
        .grain(Player, p)
        .child(
            click("play", label_play, p)
                .w(38.)
                .h(38.)
                .px(0.)
                .radius(19.)
                .border(0., p.paper)
                .fill(c(0xff6035))
                .hover(c(0xff8259))
                .press(c(0xe94e24))
                .help(label_play)
                .child(icon(glyph, 20.).color(c(0x092b32)))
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
                .help(keys("Switch at this position · ⌘\\"))
                .on_press(move |s: &mut State| {
                    if s.transport.reference != reference {
                        s.switch_source();
                    }
                }),
            );
        }
        let adjustment = s.loudness_adjustment();
        let mut title = "Match loudness".to_string();
        let help = if let Some((side, db)) = adjustment {
            if t.matched {
                title = if db.abs() < 0.05 {
                    "Matched · 0.0 dB".into()
                } else {
                    format!("Matched · {side} {db:.1} dB")
                };
            }
            format!(
                "Lower {side} by {:.1} dB for equal loudness during playback. Files and plots stay unchanged.",
                db.abs()
            )
        } else {
            "Needs full-track loudness readings for A and B. Zoom out to measure both.".into()
        };
        bar = bar.child(sides).child(
            pill("match", &title, t.matched, p)
                .w(153.)
                .disabled(adjustment.is_none() && !t.matched)
                .help(help)
                .on_press(|s: &mut State| s.match_levels()),
        );
    }
    let duration = track.map_or(0., |t| t.duration);
    let (start, length) = s.wave_range();
    let length = length.max(0.0001);
    let position = t.position;
    let elapsed = library::time(position.floor());
    let total = library::time(duration);
    let clock_w = if duration >= 3600. { 65. } else { 46. };
    let width = (w
        - 32.
        - 38.
        - 30.
        - 30.
        - clock_w * 2.
        - 102.
        - 8. * 6.
        - if linked { 253. } else { 0. })
    .max(40.);
    let at = |time: f64| (((time - start) / length).clamp(0., 1.) as f32) * width;
    let mut timeline = el()
        .key("waveform")
        .label("Playback position")
        .a11y_value(format!("{elapsed} of {total}"))
        .w(width)
        .h(40.)
        .cursor(Cursor::Crosshair)
        .help("Click to seek · Drag to loop · Orange bars mark full-scale peaks, which can occur without audible distortion.")
        .on_drag(State::wave_drag);
    let motion = listen.and_then(|(_, v)| v.wave_reveal());
    if wave.is_none() || motion.is_some() {
        timeline = timeline.child(el().absolute(0., 19.).w_full().h(2.).fill(p.line));
    }
    if let Some(plot) = wave {
        timeline = timeline.child(super::chart::uncover(
            "waveform-image",
            &plot.wave,
            motion.map(|r| (r, &r.wave)),
            width,
        ));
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
    timeline = timeline.child(el().absolute(x, 0.).w(2.).h_full().fill(c(0xff773f)));
    let timeline = slider(
        timeline,
        s,
        duration,
        |s| s.transport.position,
        State::seek,
        p,
    );
    let volume = s.prefs.volume;
    let control = row()
        .key("volume")
        .w(102.)
        .h(30.)
        .items_center()
        .gap(10.)
        .cursor(Cursor::Pointer)
        .label("Playback volume")
        .a11y_value(format!("{:.0}%", 100. * volume))
        .help(format!(
            "Dubplate volume · {:.0}% · Arrow keys adjust by 5%",
            100. * volume
        ))
        .child(icon(&VOLUME, 16.).color(p.muted))
        .child(
            el().w(76.)
                .h(4.)
                .radius(2.)
                .fill(p.line)
                .child(el().w(volume * 76.).h(4.).radius(2.).fill(c(0xffe8b6)))
                .child(
                    el().absolute((volume * 76. - 6.).max(0.), -4.)
                        .w(12.)
                        .h(12.)
                        .radius(6.)
                        .fill(c(0xffe8b6)),
                ),
        )
        .on_drag(|s: &mut State, d: &mut Drag, _| s.adjust_gain((d.x - 26.) / 76.));
    let control = slider(
        control,
        s,
        100.,
        |s| f64::from(s.prefs.volume) * 100.,
        |s, v| s.adjust_gain((v / 100.) as f32),
        p,
    );
    bar.child(label(elapsed, 12., 620., p.ink).key("elapsed").w(clock_w))
        .child(timeline)
        .child(label(total, 12., 520., p.muted).key("duration").w(clock_w))
        .child(control)
}
