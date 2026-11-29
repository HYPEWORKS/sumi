//! The session: the open images, kept in the state directory so quitting never has to
//! ask (hot exit) and a crash loses at most a few seconds of work.
//!
//! `session.toml` lists the tabs; each image with unsaved changes has a backup in sumi's
//! own format (`backups/<name>.sumi`): every layer, the selection and the metadata. Both
//! are written to a temporary file and renamed into place, so they're never half-written.
//! Unlike saving an image, they aren't flushed to disk with fsync: a killed process loses
//! nothing the OS already has.

use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    pub name: String,
    pub path: Option<PathBuf>,
    /// The format it was opened or saved in ("sumi", "png", "jpeg").
    pub format: Option<String>,
    /// The backup with its unsaved changes, if it had any.
    pub backup: Option<String>,
    pub zoom: f64,
    pub scroll: (f64, f64),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub active: usize,
    pub tabs: Vec<Tab>,
}

pub fn backup_dir(state: &Path) -> PathBuf {
    state.join("backups")
}

/// Writes a file by writing a temporary file next to it and renaming it into place.
pub fn write_replacing(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(".{}.tmp", std::process::id()));
    let tmp = PathBuf::from(tmp);
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

pub fn write_backup(state: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let dir = backup_dir(state);
    std::fs::create_dir_all(&dir)?;
    write_replacing(&dir.join(name), bytes)
}

/// A TOML basic string.
fn quote(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Session {
    pub fn write(&self, state: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(state)?;
        let mut out =
            String::from("# sumi's open images. Written by sumi; edits are overwritten.\n");
        out.push_str(&format!("active = {}\n", self.active));
        for tab in &self.tabs {
            out.push_str("\n[[tab]]\n");
            out.push_str(&format!("name = {}\n", quote(&tab.name)));
            if let Some(p) = &tab.path {
                out.push_str(&format!("path = {}\n", quote(&p.to_string_lossy())));
            }
            if let Some(f) = &tab.format {
                out.push_str(&format!("format = {}\n", quote(f)));
            }
            if let Some(b) = &tab.backup {
                out.push_str(&format!("backup = {}\n", quote(b)));
            }
            out.push_str(&format!("zoom = {}\n", tab.zoom));
            out.push_str(&format!("scroll = [{}, {}]\n", tab.scroll.0, tab.scroll.1));
        }
        write_replacing(&state.join("session.toml"), out.as_bytes())
    }

    /// The session the state directory holds. One that can't be read is set aside (its
    /// backups stay, and come back as untitled images).
    pub fn read(state: &Path) -> Option<Session> {
        let path = state.join("session.toml");
        let text = std::fs::read_to_string(&path).ok()?;
        match Session::parse(&text) {
            Some(s) => Some(s),
            None => {
                let _ = std::fs::rename(&path, state.join("session.unreadable.toml"));
                let backups: Vec<Tab> = std::fs::read_dir(backup_dir(state))
                    .into_iter()
                    .flatten()
                    .flatten()
                    .filter_map(|e| e.file_name().into_string().ok())
                    .filter(|n| n.ends_with(".sumi"))
                    .map(|n| Tab {
                        name: "Recovered".into(),
                        path: None,
                        format: None,
                        backup: Some(n),
                        zoom: 0.0,
                        scroll: (0.0, 0.0),
                    })
                    .collect();
                Some(Session {
                    active: 0,
                    tabs: backups,
                })
            }
        }
    }

    fn parse(text: &str) -> Option<Session> {
        let table: toml::Table = text.parse().ok()?;
        let active = table
            .get("active")
            .and_then(|v| v.as_integer())
            .unwrap_or(0)
            .max(0) as usize;
        let tabs = table
            .get("tab")
            .and_then(|v| v.as_array())
            .map(|tabs| {
                tabs.iter()
                    .filter_map(|t| {
                        let t = t.as_table()?;
                        let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_owned);
                        let f = |v: &toml::Value| {
                            v.as_float().or_else(|| v.as_integer().map(|i| i as f64))
                        };
                        let scroll = t.get("scroll").and_then(|v| v.as_array()).map(|a| {
                            (
                                a.first().and_then(f).unwrap_or(0.0),
                                a.get(1).and_then(f).unwrap_or(0.0),
                            )
                        });
                        Some(Tab {
                            name: s("name").unwrap_or_else(|| "Untitled".into()),
                            path: s("path").map(PathBuf::from),
                            format: s("format"),
                            backup: s("backup"),
                            zoom: t.get("zoom").and_then(f).unwrap_or(0.0),
                            scroll: scroll.unwrap_or((0.0, 0.0)),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Session { active, tabs })
    }

    /// Deletes backups no tab names (once a session without them is written).
    pub fn prune_backups(&self, state: &Path) {
        let keep: Vec<&str> = self
            .tabs
            .iter()
            .filter_map(|t| t.backup.as_deref())
            .collect();
        for entry in std::fs::read_dir(backup_dir(state))
            .into_iter()
            .flatten()
            .flatten()
        {
            if let Ok(name) = entry.file_name().into_string()
                && name.ends_with(".sumi")
                && !keep.contains(&name.as_str())
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_round_trip_and_survive_damage() {
        let dir = std::env::temp_dir().join(format!("sumi-session-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let s = Session {
            active: 1,
            tabs: vec![
                Tab {
                    name: "a \"b\" \\ é.png".into(),
                    path: Some("/x/a \"b\".png".into()),
                    format: Some("png".into()),
                    backup: None,
                    zoom: 0.5,
                    scroll: (10.5, -3.0),
                },
                Tab {
                    name: "Untitled".into(),
                    path: None,
                    format: None,
                    backup: Some("7.sumi".into()),
                    zoom: 1.0,
                    scroll: (0.0, 0.0),
                },
            ],
        };
        s.write(&dir).unwrap();
        assert_eq!(Session::read(&dir), Some(s.clone()));
        write_backup(&dir, "7.sumi", b"x").unwrap();
        write_backup(&dir, "8.sumi", b"y").unwrap();
        s.prune_backups(&dir);
        assert!(backup_dir(&dir).join("7.sumi").exists());
        assert!(!backup_dir(&dir).join("8.sumi").exists());
        // Damaged: set aside, the backups come back.
        std::fs::write(dir.join("session.toml"), "active = [[[").unwrap();
        let r = Session::read(&dir).unwrap();
        assert_eq!(r.tabs.len(), 1);
        assert_eq!(r.tabs[0].backup.as_deref(), Some("7.sumi"));
        assert!(dir.join("session.unreadable.toml").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
