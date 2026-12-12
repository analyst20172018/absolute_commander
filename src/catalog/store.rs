use super::local::{FolderCursor, blocked, decode, encode};
use super::{Entry, PAGE, SortKey};
use rusqlite::{Connection, OptionalExtension, params};
use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_DIRECTORY;

pub(super) struct Snapshot {
    connection: Connection,
}

fn time_from_ticks(ticks: i64) -> Option<SystemTime> {
    const UNIX_EPOCH_TICKS: i64 = 116_444_736_000_000_000;
    let delta = ticks.checked_sub(UNIX_EPOCH_TICKS)?;
    let absolute = delta.unsigned_abs();
    let offset = Duration::new(
        absolute / 10_000_000,
        ((absolute % 10_000_000) * 100) as u32,
    );
    if delta >= 0 {
        SystemTime::UNIX_EPOCH.checked_add(offset)
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(offset)
    }
}

impl Snapshot {
    pub(super) fn new() -> rusqlite::Result<Self> {
        // An empty SQLite filename creates a private temporary database, removed on close.
        // Its disk-backed tables keep recursive search/frontier and ordering outside UI memory.
        let connection = Connection::open("")?;
        connection.execute_batch(
            "PRAGMA cache_size=-4096; PRAGMA temp_store=FILE;
            CREATE TABLE entries (id INTEGER PRIMARY KEY, path BLOB NOT NULL UNIQUE,
                name BLOB NOT NULL, folded TEXT NOT NULL, directory INTEGER NOT NULL,
                blocked INTEGER NOT NULL, size BLOB NOT NULL, modified INTEGER NOT NULL);
            CREATE TABLE ordering (rank INTEGER PRIMARY KEY, entry_id INTEGER NOT NULL UNIQUE);
            CREATE TABLE frontier (id INTEGER PRIMARY KEY, path BLOB NOT NULL);",
        )?;
        Ok(Self { connection })
    }

    pub(super) fn interrupt(&self) -> rusqlite::InterruptHandle {
        self.connection.get_interrupt_handle()
    }

    pub(super) fn scan(
        &mut self,
        mut cursor: FolderCursor,
        query: Option<&str>,
        sort: SortKey,
        descending: bool,
        canceled: impl Fn() -> bool,
        preview: impl Fn(Vec<Entry>),
    ) -> Result<(usize, usize), String> {
        let root = cursor.root.clone();
        let query = query.filter(|s| !s.is_empty()).map(str::to_lowercase);
        let tx = self.connection.transaction().map_err(|e| e.to_string())?;
        let mut count = 0;
        let mut omitted = 0;
        let mut sample = Vec::new();
        {
            let mut queue = tx
                .prepare("INSERT INTO frontier(path) VALUES(?1)")
                .map_err(|e| e.to_string())?;
            let mut front = tx
                .prepare("SELECT id,path FROM frontier ORDER BY id LIMIT 1")
                .map_err(|e| e.to_string())?;
            let mut pop = tx
                .prepare("DELETE FROM frontier WHERE id=?1")
                .map_err(|e| e.to_string())?;
            let mut insert = tx
                .prepare(
                    "INSERT INTO entries(path,name,folded,directory,blocked,size,modified)
                VALUES (?1,?2,?3,?4,?5,?6,?7) ON CONFLICT(path) DO NOTHING",
                )
                .map_err(|e| e.to_string())?;
            queue
                .execute([encode(root.as_os_str())])
                .map_err(|e| e.to_string())?;
            loop {
                if canceled() {
                    return Err("Listing canceled.".into());
                }
                let next: Option<(i64, Vec<u8>)> = front
                    .query_row([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .optional()
                    .map_err(|e| e.to_string())?;
                let Some((id, path)) = next else {
                    break;
                };
                pop.execute([id]).map_err(|e| e.to_string())?;
                let folder = PathBuf::from(decode(&path));
                if cursor.enter(&folder).is_err() {
                    omitted += 1;
                    continue;
                }
                let iterator = match fs::read_dir(&folder) {
                    Ok(entries) => entries,
                    Err(e) if folder == root => {
                        return Err(format!("Cannot list {}: {e}", folder.display()));
                    }
                    Err(_) => {
                        omitted += 1;
                        continue;
                    }
                };
                for entry in iterator {
                    if canceled() {
                        return Err("Listing canceled.".into());
                    }
                    let Ok(entry) = entry else {
                        omitted += 1;
                        continue;
                    };
                    let Ok(meta) = entry.metadata() else {
                        omitted += 1;
                        continue;
                    };
                    let name = entry.file_name();
                    let folded = name.to_string_lossy().to_lowercase();
                    let is_dir = meta.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0;
                    let is_blocked = blocked(meta.file_attributes());
                    let path = entry.path();
                    if query.is_some() && is_dir {
                        if is_blocked {
                            omitted += 1;
                        } else {
                            queue
                                .execute([encode(path.as_os_str())])
                                .map_err(|e| e.to_string())?;
                        }
                    }
                    if query.as_ref().is_some_and(|query| !folded.contains(query)) {
                        continue;
                    }
                    let inserted = insert
                        .execute(params![
                            encode(path.as_os_str()),
                            encode(&name),
                            folded,
                            is_dir,
                            is_blocked,
                            meta.len().to_be_bytes().as_slice(),
                            meta.last_write_time() as i64
                        ])
                        .map_err(|e| e.to_string())?;
                    if inserted == 0 {
                        continue;
                    }
                    count += 1;
                    if count <= PAGE {
                        sample.push(Entry {
                            path,
                            name,
                            is_dir,
                            is_reparse: is_blocked,
                            size: meta.len(),
                            modified: time_from_ticks(meta.last_write_time() as i64),
                        });
                        if count == 1 {
                            preview(sample.clone());
                        }
                        if count == PAGE {
                            preview(std::mem::take(&mut sample));
                        }
                    }
                }
            }
        }
        let order = match sort {
            SortKey::Name => "folded",
            SortKey::Size => "size",
            SortKey::Modified => "modified",
        };
        let direction = if descending { "DESC" } else { "ASC" };
        let sql = format!(
            "INSERT INTO ordering(entry_id) SELECT id FROM entries
            ORDER BY directory DESC, {order} {direction}, folded ASC, path ASC"
        );
        if canceled() {
            return Err("Listing canceled.".into());
        }
        tx.execute(&sql, []).map_err(|e| e.to_string())?;
        tx.commit().map_err(|e| e.to_string())?;
        Ok((count, omitted))
    }

    pub(super) fn page(&self, first: usize, length: usize) -> rusqlite::Result<Vec<Entry>> {
        let mut stmt = self.connection.prepare_cached(
            "SELECT e.path,e.name,e.directory,e.blocked,e.size,e.modified
            FROM ordering o JOIN entries e ON e.id=o.entry_id
            WHERE o.rank BETWEEN ?1 AND ?2 ORDER BY o.rank",
        )?;
        stmt.query_map([first as i64 + 1, (first + length) as i64], |r| {
            Ok(Entry {
                path: PathBuf::from(decode(&r.get::<_, Vec<u8>>(0)?)),
                name: decode(&r.get::<_, Vec<u8>>(1)?),
                is_dir: r.get(2)?,
                is_reparse: r.get(3)?,
                size: u64::from_be_bytes(r.get::<_, [u8; 8]>(4)?),
                modified: time_from_ticks(r.get(5)?),
            })
        })?
        .collect()
    }

    pub(super) fn paths(&self, ranges: &[(usize, usize)]) -> rusqlite::Result<Vec<PathBuf>> {
        let mut stmt = self.connection.prepare_cached(
            "SELECT e.path FROM ordering o JOIN entries e ON e.id=o.entry_id
            WHERE o.rank BETWEEN ?1 AND ?2 ORDER BY o.rank",
        )?;
        let mut paths = Vec::new();
        for &(from, through) in ranges {
            let rows = stmt.query_map([from as i64 + 1, through as i64 + 1], |r| {
                Ok(PathBuf::from(decode(&r.get::<_, Vec<u8>>(0)?)))
            })?;
            for path in rows {
                paths.push(path?);
            }
        }
        Ok(paths)
    }

    /// Search the frozen display order from the requested row and wrap once.
    /// Prefixes treat brackets and SQL metacharacters as literal filename text.
    pub(super) fn find_prefix(
        &self,
        prefix: &str,
        start: usize,
        backwards: bool,
    ) -> rusqlite::Result<Option<usize>> {
        let mut query = self.connection.prepare_cached(if backwards {
            "SELECT o.rank-1 FROM ordering o JOIN entries e ON e.id=o.entry_id
             WHERE o.rank BETWEEN ?1 AND ?2 AND instr(e.folded,?3)=1 ORDER BY o.rank DESC LIMIT 1"
        } else {
            "SELECT o.rank-1 FROM ordering o JOIN entries e ON e.id=o.entry_id
             WHERE o.rank BETWEEN ?1 AND ?2 AND instr(e.folded,?3)=1 ORDER BY o.rank LIMIT 1"
        })?;
        let start = start as i64 + 1;
        let ranges = if backwards {
            [(1, start), (start + 1, i64::MAX)]
        } else {
            [(start, i64::MAX), (1, start - 1)]
        };
        for (lo, hi) in ranges {
            let hit = query
                .query_row(params![lo, hi, prefix], |row| row.get(0))
                .optional()?;
            if hit.is_some() {
                return Ok(hit);
            }
        }
        Ok(None)
    }

    pub(super) fn matching_files(&self, mask: &str) -> rusqlite::Result<Vec<usize>> {
        // SQLite GLOB already provides * and ? on Unicode characters. Windows
        // bracketed names are common, so do not interpret character classes.
        let pattern = mask.replace('[', "[[]");
        let mut query = self.connection.prepare_cached(
            "SELECT o.rank-1 FROM ordering o JOIN entries e ON e.id=o.entry_id
             WHERE e.directory=0 AND e.folded GLOB ?1 ORDER BY o.rank",
        )?;
        query.query_map([pattern], |row| row.get(0))?.collect()
    }

    pub(super) fn selected_totals(
        &self,
        ranges: &[(usize, usize)],
    ) -> rusqlite::Result<(u64, usize)> {
        let mut query = self.connection.prepare_cached(
            "SELECT e.directory,e.size FROM ordering o JOIN entries e ON e.id=o.entry_id
             WHERE o.rank BETWEEN ?1 AND ?2",
        )?;
        let (mut bytes, mut folders) = (0u64, 0);
        for &(from, through) in ranges {
            let mut rows = query.query([from as i64 + 1, through as i64 + 1])?;
            while let Some(row) = rows.next()? {
                if row.get::<_, bool>(0)? {
                    folders += 1;
                } else {
                    bytes = bytes.saturating_add(u64::from_be_bytes(row.get(1)?));
                }
            }
        }
        Ok((bytes, folders))
    }

    pub(super) fn indices_for_paths(&self, paths: &[PathBuf]) -> rusqlite::Result<Vec<usize>> {
        let mut lookup = self.connection.prepare_cached(
            "SELECT o.rank-1 FROM entries e JOIN ordering o ON o.entry_id=e.id WHERE e.path=?1",
        )?;
        let mut ranks = Vec::with_capacity(paths.len());
        for path in paths {
            if let Some(rank) = lookup
                .query_row([encode(path.as_os_str())], |r| r.get(0))
                .optional()?
            {
                ranks.push(rank);
            }
        }
        ranks.sort_unstable();
        ranks.dedup();
        Ok(ranks)
    }
}
