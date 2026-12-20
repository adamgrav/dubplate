//! A thread-local gate keeps simulation scheduling independent of the test
//! runner and CPU load. Ordinary tests continue to use the real pools.
use super::{Lane, Task};
use std::{cell::RefCell, collections::VecDeque, marker::PhantomData, rc::Rc};

thread_local! {
    static QUEUE: RefCell<Option<VecDeque<(Lane, Task)>>> = const { RefCell::new(None) };
}

pub struct Workers(PhantomData<Rc<()>>);

pub(super) fn active() -> bool {
    QUEUE.with_borrow(Option::is_some)
}

impl Workers {
    // Only bounded, non-streaming jobs can run synchronously. A cancelled
    // conversion can close its pipe without invoking the encoder.
    pub fn deliver(&self, wanted: Lane) -> bool {
        let task = QUEUE.with_borrow_mut(|q| {
            let queue = q.as_mut()?;
            let i = queue.iter().position(|(lane, _)| *lane == wanted)?;
            queue.remove(i)
        });
        if let Some((_, task)) = task {
            assert!(
                matches!(
                    wanted,
                    Lane::Artwork | Lane::Preview | Lane::Storage | Lane::Browser
                ) || task.cancel.cancelled()
            );
            task.dispatch();
            true
        } else {
            false
        }
    }

    pub fn hold() -> Self {
        QUEUE.with_borrow_mut(|q| assert!(q.replace(VecDeque::new()).is_none()));
        Self(PhantomData)
    }
}

impl Drop for Workers {
    fn drop(&mut self) {
        QUEUE.with_borrow_mut(|q| drop(q.take()));
    }
}

pub(super) fn enqueue(lane: Lane, task: Task) -> Option<Task> {
    QUEUE.with_borrow_mut(|q| {
        let Some(queue) = q else { return Some(task) };
        queue.retain(|(_, t)| !t.cancel.cancelled());
        queue.push_back((lane, task));
        None
    })
}
