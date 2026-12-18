//! When to write the session, and what counts as backed up.
//!
//! Two seconds after anything changes, a worker backs up each image whose unsaved
//! changes aren't backed up yet (in sumi's format: tiles compressed before are reused, so
//! a stroke on a 24 MP image compresses a few tiles), then writes the session and
//! deletes backups it no longer names. Quitting writes it all at once and exits without
//! asking. Only the process holding the state directory's lock keeps a session.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fude_platform::Waker;
use sumi_codec::{EncodeOptions, Format, TileCache};
use sumi_image::{Document, TileGrid};

use crate::files::Image;
use crate::session::{self, Session, Tab};

/// How long after a change the session is written.
pub const DELAY: Duration = Duration::from_secs(2);

/// One image's backup to write.
struct Backup {
    name: String,
    doc: Document,
    composite: TileGrid,
    cache: Arc<Mutex<TileCache>>,
}

/// What a write did: the backups written (name and version), or what went wrong.
pub struct Written {
    pub backups: Vec<(String, u64)>,
    pub error: Option<String>,
}

pub struct HotExit {
    /// The state directory, if this process keeps the session.
    pub state: Option<PathBuf>,
    _lock: Option<std::fs::File>,
    /// When the session is next due to be written.
    pub due: Option<Instant>,
    /// What the session last written (or scheduled) was made from.
    last: Vec<(u64, String, Option<PathBuf>, bool)>,
    tx: Sender<Written>,
    rx: Receiver<Written>,
    pub waker: Option<Waker>,
    writing: bool,
    counter: u64,
}

impl HotExit {
    /// Takes the session if no other sumi has it.
    pub fn new(state: Option<PathBuf>) -> HotExit {
        let lock = state.as_deref().and_then(crate::config::lock);
        let (tx, rx) = channel();
        HotExit {
            state: lock.as_ref().and(state),
            _lock: lock,
            due: None,
            last: Vec::new(),
            tx,
            rx,
            waker: None,
            writing: false,
            counter: 0,
        }
    }

    /// No session (the modes without a window, a second sumi).
    pub fn none() -> HotExit {
        HotExit::new(None)
    }

    pub fn enabled(&self) -> bool {
        self.state.is_some()
    }

    /// The images may have changed: schedule a write if they did.
    pub fn changed(&mut self, images: &[&Image], now: Instant) {
        if !self.enabled() {
            return;
        }
        let state: Vec<_> = images
            .iter()
            .map(|i| {
                (
                    i.doc().version(),
                    i.name.clone(),
                    i.path.clone(),
                    i.modified(),
                )
            })
            .collect();
        if state != self.last {
            self.last = state;
            self.due.get_or_insert(now + DELAY);
        }
    }

    /// A name for a new backup, unique to this process and moment.
    fn name(&mut self) -> String {
        self.counter += 1;
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        format!("{t:x}-{}-{}.sumi", std::process::id(), self.counter)
    }

    /// The session for `images` (`active` in view), and the backups it needs written.
    fn prepare(&mut self, images: &mut [&mut Image], active: usize) -> (Session, Vec<Backup>) {
        let mut session = Session {
            active: 0,
            tabs: Vec::new(),
        };
        let mut backups = Vec::new();
        for (i, image) in images.iter_mut().enumerate() {
            let untouched = image.path.is_none() && !image.modified();
            if untouched {
                continue;
            }
            if i == active {
                session.active = session.tabs.len();
            }
            let backup = if image.modified() {
                let name = match &image.backup {
                    Some(n) => n.clone(),
                    None => {
                        let n = self.name();
                        image.backup = Some(n.clone());
                        n
                    }
                };
                if image.backed_up != Some(image.doc().version()) {
                    backups.push(Backup {
                        name: name.clone(),
                        doc: image.doc().clone(),
                        composite: image.composite.tiles().clone(),
                        cache: image.cache.clone(),
                    });
                }
                Some(name)
            } else {
                None
            };
            session.tabs.push(Tab {
                name: image.name.clone(),
                path: image.path.clone(),
                format: image.format.map(|f| f.name().to_ascii_lowercase()),
                backup,
                zoom: 0.0,
                scroll: (0.0, 0.0),
            });
        }
        (session, backups)
    }

    /// Writes the session on a worker, unless a write is already going.
    pub fn start(&mut self, images: &mut [&mut Image], active: usize) {
        let Some(state) = self.state.clone() else {
            return;
        };
        if self.writing {
            // Try again once this one's done.
            self.due = Some(Instant::now() + DELAY);
            return;
        }
        self.due = None;
        let (session, backups) = self.prepare(images, active);
        self.writing = true;
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        std::thread::spawn(move || {
            let _ = tx.send(write(&state, &session, backups));
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    /// Writes the session now (quitting). Returns whether it worked.
    pub fn write_now(&mut self, images: &mut [&mut Image], active: usize) -> bool {
        let Some(state) = self.state.clone() else {
            return false;
        };
        // A write in flight finishes first: an older write mustn't have the last word.
        if self.writing
            && let Ok(w) = self.rx.recv()
        {
            self.writing = false;
            mark(images, &w);
        }
        let (session, backups) = self.prepare(images, active);
        let w = write(&state, &session, backups);
        mark(images, &w);
        w.error.is_none()
    }

    /// Collects a finished write, marking what it backed up.
    pub fn collect(&mut self, images: &mut [&mut Image]) -> Option<String> {
        let w = self.rx.try_recv().ok()?;
        self.writing = false;
        mark(images, &w);
        w.error
    }
}

/// Records the backups a write made on the images they belong to.
fn mark(images: &mut [&mut Image], w: &Written) {
    for (name, version) in &w.backups {
        for image in images.iter_mut() {
            if image.backup.as_deref() == Some(name.as_str()) {
                image.backed_up = Some(*version);
            }
        }
    }
}

fn write(state: &std::path::Path, session: &Session, backups: Vec<Backup>) -> Written {
    let mut written = Vec::new();
    for b in backups {
        let mut cache = b.cache.lock().unwrap_or_else(|e| e.into_inner());
        let bytes = match sumi_codec::encode_document(
            &b.doc,
            &b.composite,
            Format::Sumi,
            &EncodeOptions::default(),
            &mut cache,
        ) {
            Ok(bytes) => bytes,
            Err(e) => {
                return Written {
                    backups: written,
                    error: Some(e.to_string()),
                };
            }
        };
        if let Err(e) = session::write_backup(state, &b.name, &bytes) {
            return Written {
                backups: written,
                error: Some(format!("couldn't back up unsaved changes: {e}")),
            };
        }
        written.push((b.name, b.doc.version()));
    }
    if let Err(e) = session.write(state) {
        return Written {
            backups: written,
            error: Some(format!("couldn't write the session: {e}")),
        };
    }
    session.prune_backups(state);
    Written {
        backups: written,
        error: None,
    }
}

/// The images a session names, read back: backups as they were, files from disk.
/// Problems (a file gone, a backup unreadable) come back as messages.
pub fn restore(state: &std::path::Path) -> (Vec<Image>, usize, Vec<String>) {
    let Some(session) = Session::read(state) else {
        return (Vec::new(), 0, Vec::new());
    };
    let mut images = Vec::new();
    let mut problems = Vec::new();
    for tab in &session.tabs {
        let format = tab.format.as_deref().and_then(|f| {
            Format::ALL
                .into_iter()
                .find(|x| x.name().eq_ignore_ascii_case(f))
        });
        if let Some(backup) = &tab.backup {
            let path = session::backup_dir(state).join(backup);
            match crate::files::read(&path) {
                Ok(d) => images.push(Image::restored(
                    &tab.name,
                    d.document,
                    tab.path.clone(),
                    format,
                    backup.clone(),
                )),
                Err(e) => problems.push(format!("Couldn't restore {}: {e}", tab.name)),
            }
        } else if let Some(path) = &tab.path {
            match crate::files::read(path) {
                Ok(d) => images.push(Image::opened(path, d)),
                Err(e) => problems.push(format!("Couldn't reopen {}: {e}", tab.name)),
            }
        }
    }
    let active = session.active.min(images.len().saturating_sub(1));
    (images, active, problems)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sumi_image::Px;

    #[test]
    fn unsaved_changes_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("sumi-hot-exit-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut hot = HotExit::new(Some(dir.clone()));
        assert!(hot.enabled());
        let mut a = Image::blank(200, 100, Px::WHITE);
        let mut d = a.doc().clone();
        d.layer_mut(0).tiles.set_pixel(5, 5, Px::BLACK);
        a.history.push("Pencil", d);
        a.sync();
        let mut untouched = Image::blank(10, 10, Px::WHITE);
        let mut clipboard = Image::from_clipboard(TileGrid::filled(3, 2, Px::BLACK));
        assert!(hot.write_now(&mut [&mut a, &mut untouched, &mut clipboard], 2));
        assert_eq!(a.backed_up, Some(a.doc().version()));
        drop(hot);
        let (images, active, problems) = restore(&dir);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(
            (images.len(), active),
            (2, 1),
            "the untouched blank image isn't kept"
        );
        assert_eq!(images[0].doc().pixel(5, 5), Px::BLACK);
        assert!(images[0].modified(), "still unsaved");
        assert_eq!(images[1].doc().pixel(2, 1), Px::BLACK);
        assert!(
            images[1].modified(),
            "an unedited clipboard image is still unsaved"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
