//! Tear drives the same Rune runtime as the interaction tests. A trial owns
//! its window and holds background jobs until the model delivers work.
mod batch;
mod browser;
mod conversion;
mod covers;
mod drafts;
mod editor;
mod inline;
#[cfg(unix)]
mod recovery;
mod scan;
mod selection;
mod timeline;

use crate::{Key, KeyEvent, State, app, jobs::controlled::Workers, library};
use dubplate_engine::{
    media::{self, Track},
    tools::Cancel,
};
use rune::{Env, Runtime};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{marker::PhantomData, sync::OnceLock};
use tear_host::{Choice, ErasedTest, Failure, Host, HostCtx, Hosts, Test, TestInfo, World};

const DT: f64 = 1. / 60.;

trait Model: Sized + 'static {
    const ID: &'static str;
    const DESCRIPTION: &'static str;
    type Action: Serialize + DeserializeOwned + Send;

    fn start() -> Result<Self, Failure>;
    fn choices(snapshot: &Value) -> Vec<Self::Action>;
    fn act(&mut self, action: Self::Action) -> Result<(), Failure>;
    fn observe(&self) -> Value;
}

struct Driver<M>(PhantomData<fn() -> M>);

impl<M: Model> Host for Driver<M> {
    type App = M;
    type Action = M::Action;
    type Reply = ();
    type Snap = Value;

    fn open(&self, _: &HostCtx) -> Result<M, Failure> {
        M::start()
    }

    fn act(&self, model: &mut M, action: M::Action, _: &HostCtx) -> Result<(), Failure> {
        model.act(action)
    }

    fn observe(&self, model: &M, _: &HostCtx) -> Option<Value> {
        Some(model.observe())
    }
}

impl<M: Model> Test for Driver<M> {
    type Action = M::Action;
    type State = ();

    fn info(&self) -> TestInfo {
        TestInfo {
            id: M::ID.into(),
            description: Some(M::DESCRIPTION.into()),
            max_steps: Some(24),
            ..Default::default()
        }
    }

    fn hosts(&self) -> Hosts {
        Hosts::new().host("app", Driver::<M>(PhantomData))
    }

    fn state(&self) {}

    fn choices(&self, w: &World<'_, ()>) -> Vec<Choice<M::Action>> {
        M::choices(w.snapshot("app").expect("observed app"))
            .into_iter()
            .map(Choice::exact)
            .collect()
    }

    fn act(&self, w: &mut World<'_, ()>, action: M::Action) -> Result<(), Failure> {
        w.send("app", action);
        Ok(())
    }
}

fn test<M: Model>() -> Box<dyn ErasedTest> {
    Box::new(Driver::<M>(PhantomData))
}

#[test]
#[ignore = "start through just simulate"]
fn serve() -> std::io::Result<()> {
    assert!(
        std::env::var_os("TEAR_CHANNEL_FDS").is_some(),
        "run just simulate"
    );
    tear_host::serve_tests(vec![
        test::<selection::Selection>(),
        test::<batch::Batch>(),
        test::<scan::Scan>(),
        test::<browser::Browser>(),
        test::<conversion::Conversion>(),
        #[cfg(unix)]
        test::<recovery::Recovery>(),
        test::<covers::Covers>(),
        test::<drafts::Drafts>(),
        test::<editor::Editor>(),
        test::<inline::Inline>(),
        test::<timeline::Timeline>(),
    ])
}

fn samples() -> Vec<Track> {
    static ALBUM: OnceLock<Vec<Track>> = OnceLock::new();
    ALBUM
        .get_or_init(|| {
            ["01.flac", "02.flac", "03.m4a", "04.mp3", "05.flac"]
                .map(|name| {
                    media::read(&library::samples().join(name), &Cancel::default()).unwrap()
                })
                .into()
        })
        .clone()
}

struct Window {
    rt: Runtime<State>,
    workers: Workers,
}

impl Window {
    fn new(tracks: Vec<Track>) -> Self {
        let workers = Workers::hold();
        let mut rt = app()
            .with_state(State::default())
            .headless_runtime((1280., 820.), Env::new(false, 1.));
        rt.state.library.demo = true;
        for (i, t) in tracks.into_iter().enumerate() {
            rt.state.library.push(t.path.clone());
            rt.state.library.loaded(i, Ok((t, None)));
        }
        rt.state.refresh();
        rt.frame(DT);
        Self { rt, workers }
    }

    fn tick(&mut self) {
        self.rt.frame(DT);
    }

    fn key(&mut self, key: Key) {
        self.rt.key(KeyEvent::from(key));
        self.tick();
    }

    fn click(&mut self, key: &str) -> Result<(), Failure> {
        self.rt
            .try_click(key)
            .map_err(|e| Failure::assert("control", format!("{key}: {e}")))?;
        self.tick();
        Ok(())
    }

    fn replace(&mut self, key: &str, value: &str) -> Result<(), Failure> {
        self.click(key)?;
        self.rt.key(KeyEvent::from(Key::Command('a')));
        self.key(if value.is_empty() {
            Key::Backspace
        } else {
            Key::Text(value.into())
        });
        // Both the workbench and page footers have a plain left margin.
        self.rt.pointer_down(4., 810.);
        self.rt.pointer_up(4., 810.);
        self.tick();
        Ok(())
    }
}

fn check<T: PartialEq + std::fmt::Debug>(id: &str, actual: T, expected: T) -> Result<(), Failure> {
    if actual != expected {
        return Err(Failure::assert(
            id,
            format!("expected {expected:?}, got {actual:?}"),
        ));
    }
    Ok(())
}
