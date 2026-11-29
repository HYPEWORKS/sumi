//! Settings (`sumi.toml` in the config directory) and where sumi keeps its state.

use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    /// Quitting never asks: open images and their unsaved changes come back next time.
    pub hot_exit: bool,
    /// The history budget, MB (ARCHITECTURE.md, "History").
    pub history_mb: usize,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            hot_exit: true,
            history_mb: 1024,
        }
    }
}

impl Config {
    /// The settings, with defaults for what's missing, and messages about what couldn't
    /// be read.
    pub fn load() -> (Config, Vec<String>) {
        let Some(path) = config_dir().map(|d| d.join("sumi.toml")) else {
            return (Config::default(), Vec::new());
        };
        match std::fs::read_to_string(&path) {
            Ok(text) => Config::parse(&text),
            Err(_) => (Config::default(), Vec::new()),
        }
    }

    pub fn parse(text: &str) -> (Config, Vec<String>) {
        let mut config = Config::default();
        let mut problems = Vec::new();
        let table: toml::Table = match text.parse() {
            Ok(t) => t,
            Err(e) => return (config, vec![format!("sumi.toml: {}", e.message())]),
        };
        for (key, value) in &table {
            match (key.as_str(), value) {
                ("hot_exit", toml::Value::Boolean(b)) => config.hot_exit = *b,
                ("history_mb", toml::Value::Integer(n)) if *n >= 16 => {
                    config.history_mb = *n as usize
                }
                (key, _) => problems.push(format!(
                    "sumi.toml: {key} isn't a setting sumi knows, or its value isn't right"
                )),
            }
        }
        (config, problems)
    }
}

pub fn config_dir() -> Option<PathBuf> {
    platform_dir(false)
}

/// Where the session and backups of unsaved changes live: `$XDG_STATE_HOME/sumi`
/// (usually `~/.local/state/sumi`), `~/Library/Application Support/sumi`, or
/// `%LOCALAPPDATA%\sumi`.
pub fn state_dir() -> Option<PathBuf> {
    platform_dir(true)
}

fn platform_dir(state: bool) -> Option<PathBuf> {
    let env = |name: &str| {
        std::env::var_os(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
    };
    let base = if cfg!(windows) {
        if state {
            env("LOCALAPPDATA")?
        } else {
            env("APPDATA")?
        }
    } else if cfg!(target_os = "macos") {
        env("HOME")?.join("Library/Application Support")
    } else if state {
        env("XDG_STATE_HOME").or_else(|| Some(env("HOME")?.join(".local/state")))?
    } else {
        env("XDG_CONFIG_HOME").or_else(|| Some(env("HOME")?.join(".config")))?
    };
    Some(base.join("sumi"))
}

/// Takes the lock that says this process keeps the session, without waiting. Only one
/// sumi does: two writing one session would delete each other's backups. The OS releases
/// it however the process ends.
pub fn lock(state: &std::path::Path) -> Option<std::fs::File> {
    std::fs::create_dir_all(state).ok()?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(false);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let file = options.open(state.join("instance.lock")).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_parse_with_problems_reported() {
        let (c, p) = Config::parse("hot_exit = false\nhistory_mb = 256\n");
        assert_eq!((c.hot_exit, c.history_mb, p.len()), (false, 256, 0));
        let (c, p) = Config::parse("hot_exit = 3\nnonsense = true\n");
        assert!(c.hot_exit);
        assert_eq!(p.len(), 2);
        let (_, p) = Config::parse("this isn't toml");
        assert_eq!(p.len(), 1);
    }
}
