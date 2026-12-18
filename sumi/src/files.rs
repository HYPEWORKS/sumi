//! The open image and its file: opening and saving on worker threads, atomic writes, and
//! knowing whether there are unsaved changes.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

use fude_platform::Waker;
use sumi_codec::{Decoded, EncodeOptions, Format, Limits, TileCache};
use sumi_image::{Document, History, Layer, Px, TileGrid};
use sumi_ops::Composite;

/// An open image: its history (whose current state is the document), the composite the
/// canvas draws, and where it lives on disk.
pub struct Image {
    pub name: String,
    pub path: Option<PathBuf>,
    /// The format it was opened or last saved in.
    pub format: Option<Format>,
    pub history: History,
    pub composite: Composite,
    /// The version last saved or opened, zero for unsaved content, or `None` for a blank.
    saved: Option<u64>,
    /// Its unsaved changes were let go ("Don't Save" while quitting).
    pub discarded: bool,
    /// Compressed tiles kept between saves and backups in sumi's format.
    pub cache: Arc<Mutex<TileCache>>,
    /// The name of its backup in the session, once it has one, and the version backed up.
    pub backup: Option<String>,
    pub backed_up: Option<u64>,
}

impl Image {
    /// A blank canvas of one color: no pixel memory at all.
    pub fn blank(width: u32, height: u32, color: Px) -> Image {
        Image::new("Untitled", Document::new(width, height, color))
    }

    /// The clipboard's pixels need saving even before the first edit.
    pub fn from_clipboard(pixels: TileGrid) -> Image {
        let doc = Document::from_layers(
            pixels.width(),
            pixels.height(),
            vec![Layer::with_tiles("Background", pixels)],
        );
        let mut image = Image::new("Untitled", doc);
        image.saved = Some(0);
        image
    }

    pub fn new(name: &str, doc: Document) -> Image {
        Image {
            name: name.to_owned(),
            path: None,
            format: None,
            composite: Composite::new(&doc),
            history: History::new("New Image", doc),
            saved: None,
            discarded: false,
            cache: Arc::default(),
            backup: None,
            backed_up: None,
        }
    }

    /// An image read from `path`.
    pub fn opened(path: &Path, decoded: Decoded) -> Image {
        let mut image = Image::new(&file_name(path), decoded.document);
        image.history = History::new("Open Image", image.history.current().clone());
        image.path = Some(path.to_owned());
        image.format = Some(decoded.format);
        image.saved = Some(image.doc().version());
        image
    }

    /// An image brought back from a session backup: as it was, unsaved changes and all.
    pub fn restored(
        name: &str,
        doc: Document,
        path: Option<PathBuf>,
        format: Option<Format>,
        backup: String,
    ) -> Image {
        let mut image = Image::new(name, doc);
        image.history = History::new("Restored", image.history.current().clone());
        image.path = path;
        image.format = format;
        // Different from any version: it has unsaved changes until it's saved.
        image.saved = Some(0);
        image.backed_up = Some(image.doc().version());
        image.backup = Some(backup);
        image
    }

    /// The document as it is now.
    pub fn doc(&self) -> &Document {
        self.history.current()
    }

    /// Brings the composite up to the current state (after an edit, undo or redo).
    pub fn sync(&mut self) -> usize {
        self.composite.update(self.history.current())
    }

    /// Whether there are changes saving would keep: a blank image counts once it's been
    /// edited, an opened or saved one once it differs from what's on disk.
    pub fn modified(&self) -> bool {
        match self.saved {
            Some(v) => v != self.doc().version(),
            None => self.history.current_index() > 0,
        }
    }

    pub fn mark_saved(&mut self, version: u64, path: &Path, format: Format) {
        self.saved = Some(version);
        self.path = Some(path.to_owned());
        self.format = Some(format);
        self.name = file_name(path);
    }
}

pub fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// What a worker finished.
pub enum Done {
    Opened {
        path: PathBuf,
        result: Result<Decoded, String>,
    },
    Saved {
        path: PathBuf,
        format: Format,
        version: u64,
        result: Result<(), String>,
    },
}

/// Opening and saving on worker threads, so the window never waits for a disk or a codec.
pub struct Files {
    tx: Sender<Done>,
    rx: Receiver<Done>,
    pub waker: Option<Waker>,
    /// Jobs started and not yet collected.
    pub busy: usize,
}

impl Default for Files {
    fn default() -> Files {
        let (tx, rx) = channel();
        Files {
            tx,
            rx,
            waker: None,
            busy: 0,
        }
    }
}

/// Reads and decodes a file (on whatever thread calls it).
pub fn read(path: &Path) -> Result<Decoded, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    sumi_codec::decode(&bytes, Limits::default()).map_err(|e| e.to_string())
}

impl Files {
    fn spawn(&mut self, job: impl FnOnce() -> Done + Send + 'static) {
        let tx = self.tx.clone();
        let waker = self.waker.clone();
        self.busy += 1;
        std::thread::spawn(move || {
            let _ = tx.send(job());
            if let Some(w) = waker {
                w.wake();
            }
        });
    }

    pub fn open(&mut self, path: PathBuf) {
        self.spawn(move || {
            let result = read(&path);
            Done::Opened { path, result }
        });
    }

    /// Encodes the document (a snapshot: the image can change meanwhile) and writes it.
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &mut self,
        path: PathBuf,
        format: Format,
        doc: Document,
        composite: TileGrid,
        cache: Arc<Mutex<TileCache>>,
        options: EncodeOptions,
    ) {
        let version = doc.version();
        self.spawn(move || {
            let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
            let result =
                sumi_codec::encode_document(&doc, &composite, format, &options, &mut cache)
                    .map_err(|e| e.to_string())
                    .and_then(|bytes| write_atomic(&path, &bytes).map_err(|e| e.to_string()));
            Done::Saved {
                path,
                format,
                version,
                result,
            }
        });
    }

    /// What's finished since the last call.
    pub fn poll(&mut self) -> Vec<Done> {
        let done: Vec<Done> = self.rx.try_iter().collect();
        self.busy = self.busy.saturating_sub(done.len());
        done
    }
}

/// Writes `bytes` to `path` without ever truncating what's there first: into a temporary
/// file beside it, flushed to disk, then renamed over it. A crash leaves the old file or
/// the new one, never half of one. The old file's permissions are kept.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.sumi-{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        if let Ok(meta) = std::fs::metadata(path) {
            f.set_permissions(meta.permissions())?;
        }
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_writes_replace_and_leave_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("sumi-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert!(write_atomic(&dir.join("missing/b.png"), b"x").is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn modified_follows_edits_and_saves() {
        let mut image = Image::blank(100, 100, Px::WHITE);
        assert!(!image.modified(), "a new, untouched image");
        let mut d = image.doc().clone();
        d.layer_mut(0).tiles.set_pixel(1, 1, Px::BLACK);
        image.history.push("Pencil", d);
        assert!(image.modified());
        let v = image.doc().version();
        image.mark_saved(v, Path::new("/tmp/x.png"), Format::Png);
        assert!(!image.modified());
        assert_eq!(image.name, "x.png");
        image.history.undo();
        assert!(image.modified());
    }
}
