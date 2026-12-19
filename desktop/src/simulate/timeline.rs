use super::*;

pub(super) struct Timeline(Window);

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    Compare,
    Swap,
    Next,
    First,
    Last,
    Zoom,
    Fit,
    Earlier,
    Later,
    PlayPause,
    Stop,
    Loop,
    Forward,
    Back,
    Drag,
    Jump,
}

impl Model for Timeline {
    const ID: &'static str = "timeline";
    const DESCRIPTION: &'static str =
        "Linked range, A/B sources of unequal duration and silent transport";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let mut tracks = samples();
        for (t, seconds) in tracks.iter_mut().zip([38., 22., 4., 13., 7.]) {
            t.duration = seconds;
        }
        Ok(Self(Window::new(tracks)))
    }

    fn choices(_: &Value) -> Vec<Action> {
        use Action::*;
        vec![
            Compare, Swap, Next, First, Last, Zoom, Fit, Earlier, Later, PlayPause, Stop, Loop,
            Forward, Back, Drag, Jump,
        ]
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.0;
        let before = &w.rt.state;
        let playing = before.transport.playing();
        let active = before.library.active;
        let last = before.library.order.len() - 1;
        let pinned = before.scope.reference.is_some();
        let at = before.transport.position;
        match action {
            Compare => w.key(Key::Command('b')),
            Swap => w.key(Key::Command('\\')),
            Next => w.key(Key::Down),
            First => w.key(Key::Home),
            Last => w.key(Key::End),
            Zoom => w.key(Key::Command('=')),
            Fit => w.key(Key::Command('0')),
            Earlier => w.key(Key::Left),
            Later => w.key(Key::Right),
            PlayPause => w.key(Key::Text(" ".into())),
            Stop => w.click("stop")?,
            Loop => w.key(Key::Command('l')),
            Forward | Back => {
                w.rt.key(KeyEvent {
                    key: if matches!(action, Forward) {
                        Key::Right
                    } else {
                        Key::Left
                    },
                    mods: rune::Mods::SHIFT,
                });
                w.tick();
            }
            Drag | Jump => {
                let [x, y, width, height] = w.rt.presented("waveform").unwrap().0;
                let b = x + width * 0.8;
                let a = if matches!(action, Drag) {
                    x + width * 0.3
                } else {
                    b
                };
                let y = y + height / 2.;
                w.rt.pointer_down(a, y);
                w.rt.pointer_move(b, y);
                w.rt.pointer_up(b, y);
                w.tick();
            }
        }
        let s = &w.rt.state;
        let t = &s.transport;
        let duration = s.listening().unwrap().0.duration;
        let max = s
            .library
            .track()
            .unwrap()
            .duration
            .max(s.scope.reference.as_ref().map_or(0., |r| r.track.duration));
        let expected = match action {
            Compare if !pinned => active.map(|i| if i == last { i - 1 } else { i + 1 }),
            Next => active.map(|i| (i + 1).min(last)),
            First => Some(0),
            Last => Some(last),
            _ => active,
        };
        check("track-navigation", s.library.active, expected)?;
        if let Some((start, len)) = s.scope.range {
            check(
                "visible-time",
                start >= 0. && start + len <= max + 1e-5 && len > 0.,
                true,
            )?;
        }
        check("position", (0.0..=duration).contains(&t.position), true)?;
        check("source", !t.reference || s.scope.reference.is_some(), true)?;
        if let Some((lo, hi)) = t.repeat {
            check(
                "loop-bounds",
                0. <= lo && hi <= duration && lo <= t.position && t.position < hi,
                true,
            )?;
        }
        match action {
            PlayPause => check("play-pause", t.playing(), !playing)?,
            Compare | Stop => check("stop", t.playing(), false)?,
            Swap => check("linked-position", t.position, at.min(duration))?,
            Drag => check("loop-drag", t.repeat.is_some(), true)?,
            _ if active != s.library.active => {
                check(
                    "new-track",
                    (t.position, t.playing(), t.reference, t.repeat),
                    (0., false, false, None),
                )?;
            }
            _ if !playing => check("silent", t.playing(), false)?,
            _ => {}
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let s = &self.0.rt.state;
        let t = &s.transport;
        json!({"track": s.library.active, "compared":s.scope.reference.is_some(),
            "a":t.reference, "range":s.scope.range, "position":t.position,
            "repeat": t.repeat, "playing":t.playing()})
    }
}
