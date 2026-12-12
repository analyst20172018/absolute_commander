use rusqlite::Connection;
use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

const HISTORY_LIMIT: usize = 100;

struct Entry {
    command: OsString,
    folded: String,
}

impl Entry {
    fn new(command: OsString) -> Self {
        let folded = command.to_string_lossy().to_lowercase();
        Self { command, folded }
    }
}

pub(super) struct CommandHistory {
    path: Option<PathBuf>,
    // Keep filtering independent of filesystem latency on each keystroke.
    recent: Vec<Entry>,
}

impl CommandHistory {
    pub(super) fn load() -> Self {
        #[cfg(not(test))]
        let path = std::env::var_os("LOCALAPPDATA")
            .filter(|dir| !dir.is_empty())
            .map(|dir| {
                PathBuf::from(dir)
                    .join("Absolute Commander")
                    .join("command-history.sqlite3")
            });
        #[cfg(test)]
        let path = None;
        Self::from_path(path)
    }

    fn from_path(path: Option<PathBuf>) -> Self {
        let recent = path
            .as_deref()
            .and_then(|path| read_history(path).ok())
            .unwrap_or_default();
        Self { path, recent }
    }

    pub(super) fn suggestions(&self, prefix: &OsStr) -> Vec<OsString> {
        let prefix = prefix.to_string_lossy().to_lowercase();
        if prefix.is_empty() {
            return Vec::new();
        }
        self.recent
            .iter()
            .filter(|entry| entry.folded.starts_with(&prefix))
            .map(|entry| entry.command.clone())
            .collect()
    }

    pub(super) fn record(&mut self, command: &OsStr) -> Result<(), String> {
        if command.to_string_lossy().trim().is_empty() {
            return Ok(());
        }
        self.recent.retain(|entry| entry.command != command);
        self.recent.insert(0, Entry::new(command.to_owned()));
        self.recent.truncate(HISTORY_LIMIT);

        let Some(path) = self.path.as_deref() else {
            if cfg!(test) {
                return Ok(());
            }
            return Err("The local application-data folder is unavailable.".to_owned());
        };
        if let Some(directory) = path.parent() {
            std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
        }
        write_command(path, command).map_err(|error| error.to_string())
    }
}

fn read_history(path: &Path) -> rusqlite::Result<Vec<Entry>> {
    let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let mut statement = db.prepare("SELECT command FROM history ORDER BY id DESC LIMIT ?1")?;
    statement
        .query_map([HISTORY_LIMIT as i64], |row| {
            let bytes = row.get_ref(0)?.as_blob()?;
            let units: Vec<_> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect();
            Ok(Entry::new(OsString::from_wide(&units)))
        })?
        .collect()
}

fn write_command(path: &Path, command: &OsStr) -> rusqlite::Result<()> {
    let mut db = Connection::open(path)?;
    // Commit one command at a time so another workspace cannot overwrite our history.
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS history (id INTEGER PRIMARY KEY, command BLOB NOT NULL UNIQUE);"
    )?;
    let bytes: Vec<_> = command.encode_wide().flat_map(u16::to_le_bytes).collect();
    tx.execute(
        "INSERT OR REPLACE INTO history(command) VALUES (?1)",
        [bytes],
    )?;
    tx.execute(
        "DELETE FROM history WHERE id NOT IN (SELECT id FROM history ORDER BY id DESC LIMIT ?1)",
        [HISTORY_LIMIT as i64],
    )?;
    tx.commit()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::keyboard_tests::temp_root;

    #[test]
    fn reopens_with_recency_exact_arguments_and_literal_prefixes() {
        let directory = temp_root("command-history");
        let path = directory.join("history.sqlite3");
        let open = || CommandHistory::from_path(Some(path.clone()));
        let mut first = open();
        let mut second = open();
        let filename = OsString::from_wide(&[b'G' as u16, b':' as u16, 0xd800]);
        for text in ["Get-Item 'Å'", "Get-Item 'å'", "Get_%", "  "] {
            first.record(OsStr::new(text)).unwrap();
        }
        second.record(&filename).unwrap();
        second.record(OsStr::new("Get-Item 'Å'")).unwrap();
        let restored = open();
        assert_eq!(
            restored.suggestions(OsStr::new("get-item 'å")),
            ["Get-Item 'Å'", "Get-Item 'å'"]
        );
        assert_eq!(restored.suggestions(OsStr::new("GET_%")), ["Get_%"]);
        assert_eq!(restored.suggestions(OsStr::new("g:")), [filename]);
        assert!(restored.suggestions(OsStr::new("")).is_empty());
        assert!(restored.suggestions(OsStr::new(" ")).is_empty());
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn retains_only_the_most_recent_distinct_commands() {
        let directory = temp_root("command-history-capacity");
        let path = directory.join("history.sqlite3");
        let mut history = CommandHistory::from_path(Some(path.clone()));
        for i in 0..=HISTORY_LIMIT {
            history.record(OsStr::new(&format!("echo {i}"))).unwrap();
        }
        for current in [history, CommandHistory::from_path(Some(path))] {
            let matches = current.suggestions(OsStr::new("ec"));
            assert_eq!(matches.len(), HISTORY_LIMIT);
            assert_eq!(
                matches.first().unwrap(),
                &OsString::from(format!("echo {HISTORY_LIMIT}"))
            );
            assert_eq!(matches.last().unwrap(), "echo 1");
        }
        std::fs::remove_dir_all(directory).unwrap();
    }
}
