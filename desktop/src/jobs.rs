//! A bounded result pipe per job. Dropping a job closes the receiver and
//! cancels the worker, so stale results cannot reach a new selection.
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
        let (tx, rx) = mpsc::sync_channel(capacity);
        let cancel = Cancel::default();
        let out = Output {
            tx,
            cancel: cancel.clone(),
            wake: wake.clone(),
        };
        let wake = wake.clone();
        lane.workers().enqueue(
            cancel.clone(),
            Box::new(move || {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(out)));
                wake();
            }),
        );
        Self { rx, cancel }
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
type Task = Box<dyn FnOnce() + Send>;
struct Pool {
    work: std::sync::Mutex<std::collections::VecDeque<(Cancel, Task)>>,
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
                    let (cancel, task) = {
                        let lock = q.work.lock().unwrap();
                        let mut queue = q.ready.wait_while(lock, |queue| queue.is_empty()).unwrap();
                        queue.pop_front().unwrap()
                    };
                    if !cancel.cancelled() {
                        task();
                    }
                }
            });
        }
        pool
    }
    fn enqueue(&self, cancel: Cancel, task: Task) {
        let mut queue = self.work.lock().unwrap();
        queue.retain(|(cancel, _)| !cancel.cancelled());
        queue.push_back((cancel, task));
        self.ready.notify_one();
    }
}

#[derive(Clone, Copy)]
pub enum Lane {
    Inspect,
    Raster,
    Scan,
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
        static INTERACTIVE: OnceLock<Arc<Pool>> = OnceLock::new();
        static PLAYBACK: OnceLock<Arc<Pool>> = OnceLock::new();
        static CONVERSION: OnceLock<Arc<Pool>> = OnceLock::new();
        static PREVIEW: OnceLock<Arc<Pool>> = OnceLock::new();
        static ARTWORK: OnceLock<Arc<Pool>> = OnceLock::new();
        static STORAGE: OnceLock<Arc<Pool>> = OnceLock::new();
        static OUTPUT: OnceLock<Arc<Pool>> = OnceLock::new();
        static SCAN: OnceLock<Arc<Pool>> = OnceLock::new();
        match self {
            Self::Raster => RASTER.get_or_init(|| Pool::new(1)),
            Self::Inspect => INTERACTIVE.get_or_init(|| Pool::new(2)),
            Self::Playback => PLAYBACK.get_or_init(|| Pool::new(1)),
            Self::Conversion => CONVERSION.get_or_init(|| Pool::new(1)),
            Self::Preview => PREVIEW.get_or_init(|| Pool::new(1)),
            Self::Artwork => ARTWORK.get_or_init(|| Pool::new(1)),
            Self::Storage => STORAGE.get_or_init(|| Pool::new(1)),
            Self::Output => OUTPUT.get_or_init(|| Pool::new(1)),
            Self::Scan => SCAN.get_or_init(|| Pool::new(1)),
        }
    }
}
