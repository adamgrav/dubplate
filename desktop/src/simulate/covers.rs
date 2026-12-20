use super::*;
use crate::{
    editor::Tab,
    operations::{Group, Page},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct Covers {
    window: Window,
    inputs: BTreeMap<u8, BTreeSet<usize>>,
    expected: Vec<BTreeSet<u8>>,
}

#[derive(Copy, Clone, Serialize, Deserialize)]
pub(super) enum Action {
    DropFront,
    DropBack,
    SelectAll,
    Next,
    Sort,
    Review,
    Convert,
    Return,
    Deliver,
}

impl Model for Covers {
    const ID: &'static str = "covers";
    const DESCRIPTION: &'static str =
        "Deliver real image imports across selection, sorting and review changes";
    type Action = Action;

    fn start() -> Result<Self, Failure> {
        let window = Window::new(samples());
        Ok(Self {
            window,
            inputs: BTreeMap::new(),
            expected: vec![BTreeSet::new(); 5],
        })
    }

    fn choices(snapshot: &Value) -> Vec<Action> {
        use Action::*;
        let mut moves = if snapshot["library"] == true {
            vec![DropFront, DropBack, SelectAll, Next, Sort, Review, Convert]
        } else {
            vec![Return]
        };
        if snapshot["pending"] == true {
            moves.push(Deliver);
        }
        moves
    }

    fn act(&mut self, action: Action) -> Result<(), Failure> {
        use Action::*;
        let w = &mut self.window;
        match action {
            DropFront | DropBack => {
                if w.rt.state.editor.tab != Tab::Artwork {
                    w.click("art")?;
                }
                let (tab, kind) = if matches!(action, DropFront) {
                    ("front", 3)
                } else {
                    ("back", 4)
                };
                w.click(tab)?;
                // The third fixture is MPEG-4. A mixed selection supports
                // only the front role. Never redirect a rejected drop.
                let restricted = kind != 3 && w.rt.state.library.selected.contains(&2);
                check(
                    "cover-eligibility",
                    w.rt.find("choose-art").is_some(),
                    !restricted,
                )?;
                if !restricted {
                    self.inputs
                        .insert(kind, w.rt.state.library.selected.clone());
                }
                w.rt.drop_files(
                    vec![library::samples().join("cover.jpg")],
                    Some((400., 280.)),
                );
                w.tick();
            }
            SelectAll => w.key(Key::Command('a')),
            Next => w.key(Key::Down),
            Sort => w.click("sort-Title")?,
            Review => w.key(Key::Command('s')),
            Convert => w.key(Key::Command('e')),
            Return => w.key(Key::Escape),
            Deliver => {
                for (kind, targets) in std::mem::take(&mut self.inputs) {
                    if targets == w.rt.state.library.selected {
                        for i in targets {
                            self.expected[i].insert(kind);
                        }
                    }
                }
                while w.workers.deliver(crate::jobs::Lane::Artwork) {
                    w.tick();
                }
                w.tick();
            }
        }
        let s = &w.rt.state;
        let pending = !self.inputs.is_empty();
        check("pending-images", s.artwork.pending(), pending)?;
        check(
            "album-remains-open",
            s.library.rows.len(),
            self.expected.len(),
        )?;
        if pending {
            check(
                "no-incomplete-export",
                s.items(Group::Selection).is_err(),
                true,
            )?;
            check(
                "no-incomplete-review",
                s.ops.plan.is_none() && s.queue.plan.is_none(),
                true,
            )?;
            if s.ops.page == Page::Review {
                check("review-waits", s.ops.count, 0)?;
            }
        }
        for (i, row) in s.library.rows.iter().enumerate() {
            let actual: BTreeSet<_> = s
                .editor
                .history
                .pending()
                .get(&row.path)
                .into_iter()
                .flat_map(|e| e.patch.art.keys().copied())
                .collect();
            check("image-targets", &actual, &self.expected[i])?;
        }
        if matches!(action, Deliver) && self.expected[s.library.active.unwrap()].contains(&3) {
            check("sidebar-preview", s.front().is_some(), true)?;
        }
        Ok(())
    }

    fn observe(&self) -> Value {
        let s = &self.window.rt.state;
        json!({"selected": s.library.chosen(), "library": s.ops.page == Page::Library,
            "pending":s.artwork.pending(), "kinds":self.expected})
    }
}
