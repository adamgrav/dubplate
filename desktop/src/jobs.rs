//! A bounded result pipe per job. Dropping a job closes the receiver and
//! cancels the worker, so stale results cannot reach a new selection.
#[cfg(test)]
pub mod controlled;

use dubplate_engine::tools::Cancel;
use rune::Waker;
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError};

pub struct Job<T> {
    pub cancel: Cancel,
    rx: Receiver<T>,
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub struct Output<T> {
    pub cancel: Cancel,
    tx: SyncSender<T>,
    wake: Waker,
}
impl<T> Output<T> {
    pub fn try_send(&self, event: T) {
        if self.tx.try_send(event).is_ok() {
            (self.wake)();
        }
    }
    pub fn finish(&self, event: T) {
        if self.tx.send(event).is_ok() {
            (self.wake)();
        }
    }
    pub fn send(&self, event: T) -> bool {
        if self.cancel.cancelled() || self.tx.send(event).is_err() {
            return false;
        }
        (self.wake)();
        true
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn launch(lane: Lane, wake: &Waker, run: impl FnOnce(Output<T>) + Send + 'static) -> Self {
        Self::bounded(lane, wake, 8, run)
    }
    pub fn bounded(
        lane: Lane,
        wake: &Waker,
        capacity: usize,
        run: impl FnOnce(Output<T>) + Send + 'static,
    ) -> Self {
        let (job, out) = Self::pipe(wake, capacity);
        let task = Task {
            cancel: job.cancel.clone(),
            work: Box::new(move || run(out)),
            wake: wake.clone(),
        };
        #[cfg(test)]
        let Some(task) = controlled::enqueue(lane, task) else {
            return job;
        };
        lane.workers().enqueue(task);
        job
    }
    pub fn pipe(wake: &Waker, capacity: usize) -> (Self, Output<T>) {
        let (tx, rx) = mpsc::sync_channel(capacity);
        let cancel = Cancel::default();
        let out = Output {
            tx,
            cancel: cancel.clone(),
            wake: wake.clone(),
        };
        (Self { rx, cancel }, out)
    }
    pub fn drain(slot: &mut Option<Self>, limit: usize) -> Vec<T> {
        let mut out = Vec::new();
        if let Some(job) = slot {
            for _ in 0..limit {
                match job.rx.try_recv() {
                    Ok(x) => out.push(x),
                    Err(TryRecvError::Disconnected) => {
                        *slot = None;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
        }
        out
    }
}

// Cancelled selections never queue behind an entire folder. Keeping scan and
// interaction capacity separate also prevents a full result pipe from
// starving the selected track. Each job owns a fresh receiver.
struct Task {
    cancel: Cancel,
    work: Box<dyn FnOnce() + Send>,
    wake: Waker,
}
impl Task {
    fn dispatch(self) {
        // The UI can be waiting to finish a deferred quit. Close the result
        // pipe before waking it, even when cancellation won the race to start.
        if self.cancel.cancelled() {
            drop(self.work);
        } else {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(self.work));
        }
        (self.wake)();
    }
}
pub fn debounce(millis: u64) {
    #[cfg(test)]
    if controlled::active() {
        return;
    }
    std::thread::sleep(std::time::Duration::from_millis(millis));
}

struct Pool {
    work: std::sync::Mutex<std::collections::VecDeque<Task>>,
    ready: std::sync::Condvar,
}
impl Pool {
    fn new(count: usize) -> std::sync::Arc<Self> {
        let pool = std::sync::Arc::new(Self {
            work: Default::default(),
            ready: Default::default(),
        });
        for _ in 0..count {
            let q = pool.clone();
            std::thread::spawn(move || {
                loop {
                    let task = {
                        let lock = q.work.lock().unwrap();
                        let mut queue = q.ready.wait_while(lock, |queue| queue.is_empty()).unwrap();
                        queue.pop_front().unwrap()
                    };
                    task.dispatch();
                }
            });
        }
        pool
    }
    fn enqueue(&self, task: Task) {
        let mut queue = self.work.lock().unwrap();
        let mut skipped = Vec::new();
        queue.retain(|task| {
            if task.cancel.cancelled() {
                skipped.push(task.wake.clone());
                false
            } else {
                true
            }
        });
        queue.push_back(task);
        drop(queue);
        self.ready.notify_one();
        for wake in skipped {
            wake();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    Inspect,
    Difference,
    Raster,
    Scan,
    Browser,
    Output,
    Storage,
    Artwork,
    Preview,
    Conversion,
    Playback,
}
impl Lane {
    fn workers(self) -> &'static Pool {
        use std::sync::{Arc, OnceLock};
        static RASTER: OnceLock<Arc<Pool>> = OnceLock::new();
        static DIFFERENCE: OnceLock<Arc<Pool>> = OnceLock::new();
        static INTERACTIVE: OnceLock<Arc<Pool>> = OnceLock::new();
        static PLAYBACK: OnceLock<Arc<Pool>> = OnceLock::new();
        static CONVERSION: OnceLock<Arc<Pool>> = OnceLock::new();
        static PREVIEW: OnceLock<Arc<Pool>> = OnceLock::new();
        static ARTWORK: OnceLock<Arc<Pool>> = OnceLock::new();
        static STORAGE: OnceLock<Arc<Pool>> = OnceLock::new();
        static OUTPUT: OnceLock<Arc<Pool>> = OnceLock::new();
        static BROWSER: OnceLock<Arc<Pool>> = OnceLock::new();
        static SCAN: OnceLock<Arc<Pool>> = OnceLock::new();
        match self {
            Self::Raster => RASTER.get_or_init(|| Pool::new(1)),
            Self::Difference => DIFFERENCE.get_or_init(|| Pool::new(1)),
            Self::Inspect => INTERACTIVE.get_or_init(|| Pool::new(2)),
            Self::Playback => PLAYBACK.get_or_init(|| Pool::new(1)),
            Self::Conversion => CONVERSION.get_or_init(|| Pool::new(1)),
            Self::Preview => PREVIEW.get_or_init(|| Pool::new(1)),
            Self::Artwork => ARTWORK.get_or_init(|| Pool::new(1)),
            Self::Storage => STORAGE.get_or_init(|| Pool::new(1)),
            Self::Output => OUTPUT.get_or_init(|| Pool::new(1)),
            Self::Browser => BROWSER.get_or_init(|| Pool::new(1)),
            Self::Scan => SCAN.get_or_init(|| Pool::new(1)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::Arc, time::Duration};

    #[test]
    fn cancelled_before_start_closes_the_pipe_then_wakes_the_ui() {
        for prune in [true, false] {
            let (started, ready) = mpsc::channel();
            let (release, blocker) = mpsc::channel();
            let pool = Pool::new(1);
            pool.enqueue(Task {
                cancel: Cancel::default(),
                work: Box::new(move || {
                    started.send(()).unwrap();
                    let _ = blocker.recv();
                }),
                wake: Arc::new(|| {}),
            });
            ready.recv_timeout(Duration::from_secs(3)).unwrap();
            let token = Cancel::default();
            let (result, rx) = mpsc::channel();
            let (wake, ui) = mpsc::channel();
            pool.enqueue(Task {
                cancel: token.clone(),
                work: Box::new(move || result.send(()).unwrap()),
                wake: Arc::new(move || wake.send(()).unwrap()),
            });
            token.cancel();
            if prune {
                pool.enqueue(Task {
                    cancel: Cancel::default(),
                    work: Box::new(|| {}),
                    wake: Arc::new(|| {}),
                });
            } else {
                release.send(()).unwrap();
            }
            ui.recv_timeout(Duration::from_secs(3)).unwrap();
            assert_eq!(rx.try_recv(), Err(TryRecvError::Disconnected));
            drop(release);
        }
    }
}
