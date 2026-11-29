//! Work on worker threads over a snapshot of the document: fills and the magic wand.
//! Their cost depends on the region, which can't be known in advance, so they always run
//! on a worker (ARCHITECTURE.md, "Threads and snapshots"); a small one is back before the
//! next frame. Each result carries the version it was computed from, and a newer request
//! cancels an older one.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use fude_platform::Waker;
use sumi_image::{Combine, MaskGrid, TileGrid};

/// What a job produced.
pub enum Output {
    /// The magic wand's region, to combine with the selection.
    Wand { mask: MaskGrid, mode: Combine },
    /// A layer with a fill painted in.
    Fill { layer: usize, tiles: TileGrid },
}

pub struct Done {
    /// The document version the job worked from.
    pub version: u64,
    /// `None` if it was cancelled or found nothing.
    pub output: Option<Output>,
}

pub struct Jobs {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pub waker: Option<Waker>,
    /// The latest job's cancel flag: starting another sets it.
    cancel: Arc<AtomicBool>,
    pub busy: usize,
}

impl Default for Jobs {
    fn default() -> Jobs {
        let (tx, rx) = channel();
        Jobs {
            tx,
            rx,
            waker: None,
            cancel: Arc::new(AtomicBool::new(false)),
            busy: 0,
        }
    }
}

impl Jobs {
    /// Runs `job` on a worker, cancelling the one before.
    pub fn spawn(
        &mut self,
        version: u64,
        job: impl FnOnce(&AtomicBool) -> Option<Output> + Send + 'static,
    ) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.cancel.clone();
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.busy += 1;
        std::thread::spawn(move || {
            let output = job(&cancel);
            let _ = tx.send(Done { version, output });
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.rx.try_iter().collect();
        self.busy = self.busy.saturating_sub(done.len());
        done
    }

    /// Waits for the jobs running (for the modes without a window).
    pub fn wait(&mut self) -> Vec<Done> {
        let mut out = Vec::new();
        while self.busy > 0 {
            if let Ok(d) = self.rx.recv() {
                self.busy -= 1;
                out.push(d);
            } else {
                break;
            }
        }
        out
    }
}
