//! A pane's immutable, sorted listing. The UI requests pages without touching the filesystem.
mod local;
mod store;

pub(crate) use local::FolderCursor;
pub use local::{BrowseAccess, browse_access, folder_name_on_disk, roots, validate_local};
use std::collections::{HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::SystemTime;
use store::Snapshot;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Modified,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: OsString,
    pub is_dir: bool,
    /// Also set on offline/recall placeholders which the app must not open.
    pub is_reparse: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

const PAGE: usize = 128;
const CACHE_PAGES: usize = 16;
const STOPPED: &str = "The directory worker stopped.";
type Interrupt = Arc<Mutex<Option<rusqlite::InterruptHandle>>>;

/// One reply tied to the current immutable directory order. Dropping the
/// receiver makes a previous request irrelevant after a new search or scan.
pub(crate) type Reply<T> = mpsc::Receiver<Result<T, String>>;
type Read = Box<dyn FnOnce(&Snapshot) + Send>;

enum Request {
    Scan {
        root: PathBuf,
        query: Option<String>,
        sort: SortKey,
        descending: bool,
    },
    Page(usize),
    Entry(usize, mpsc::Sender<Result<Option<Entry>, String>>),
    Paths(
        Vec<(usize, usize)>,
        mpsc::Sender<Result<Vec<PathBuf>, String>>,
    ),
    Indices(Vec<PathBuf>, mpsc::Sender<Vec<usize>>),
    Read(Read),
}

enum Update {
    Access(BrowseAccess),
    Preview(Vec<Entry>),
    Ready { count: usize, omitted: usize },
    Page(usize, Vec<Entry>),
    Failed(String),
}

pub struct Catalog {
    access: Option<BrowseAccess>,
    requests: mpsc::Sender<(u64, Request)>,
    updates: mpsc::Receiver<(u64, Update)>,
    generation: Arc<AtomicU64>,
    interrupt: Interrupt,
    count: usize,
    omitted: usize,
    loading: bool,
    error: Option<String>,
    pages: VecDeque<(usize, Vec<Entry>)>,
    pending: HashSet<usize>,
}

impl Catalog {
    pub fn new() -> Result<Self, String> {
        let generation = Arc::new(AtomicU64::new(0));
        let interrupt: Interrupt = Arc::default();
        let (requests, rx) = mpsc::channel();
        let (tx, updates) = mpsc::channel();
        let version = Arc::clone(&generation);
        let abort = Arc::clone(&interrupt);
        thread::Builder::new()
            .name("directory-catalog".into())
            .spawn(move || run(rx, tx, version, abort))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            access: None,
            requests,
            updates,
            generation,
            interrupt,
            count: 0,
            omitted: 0,
            loading: false,
            error: None,
            pages: VecDeque::new(),
            pending: HashSet::new(),
        })
    }

    fn invalidate(&self) -> u64 {
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        if let Ok(guard) = self.interrupt.lock()
            && let Some(handle) = guard.as_ref()
        {
            handle.interrupt();
        }
        generation
    }

    pub fn start(&mut self, root: PathBuf, query: Option<String>, sort: SortKey, descending: bool) {
        let generation = self.invalidate();
        self.access = None;
        self.pages.clear();
        self.pending.clear();
        self.count = 0;
        self.omitted = 0;
        self.loading = true;
        self.error = None;
        if self
            .requests
            .send((
                generation,
                Request::Scan {
                    root,
                    query,
                    sort,
                    descending,
                },
            ))
            .is_err()
        {
            self.loading = false;
            self.error = Some(STOPPED.into());
        }
    }

    /// Call from the UI timer. A true result invalidates the pane's row/count display.
    pub fn poll(&mut self) -> bool {
        let generation = self.generation.load(Ordering::Acquire);
        let mut changed = false;
        while let Ok((version, update)) = self.updates.try_recv() {
            if version != generation {
                continue;
            }
            changed = true;
            match update {
                Update::Access(access) => self.access = Some(access),
                Update::Preview(rows) => {
                    // This sample has no permanent row ranks. Selection and commands
                    // remain disabled until Ready publishes the immutable ordering.
                    self.count = rows.len();
                    self.pages.clear();
                    self.pages.push_back((0, rows));
                }
                Update::Ready { count, omitted } => {
                    self.count = count;
                    self.omitted = omitted;
                    self.loading = false;
                }
                Update::Failed(reason) => {
                    self.access = None;
                    self.error = Some(reason);
                    self.loading = false;
                    self.count = 0;
                    self.pages.clear();
                    self.pending.clear();
                }
                Update::Page(page, entries) => {
                    self.pending.remove(&page);
                    self.pages.retain(|(n, _)| *n != page);
                    self.pages.push_back((page, entries));
                    if self.pages.len() > CACHE_PAGES {
                        self.pages.pop_front();
                    }
                }
            }
        }
        changed
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn access(&self) -> Option<BrowseAccess> {
        self.access
    }
    pub fn len(&self) -> usize {
        self.count
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn omitted(&self) -> usize {
        self.omitted
    }
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// An owner-data list may request any index. A cache miss enqueues one bounded page.
    pub fn row(&mut self, index: usize) -> Option<&Entry> {
        if index >= self.count {
            return None;
        }
        let page = index / PAGE;
        if let Some((_, entries)) = self.pages.iter().find(|(n, _)| *n == page) {
            return entries.get(index % PAGE);
        }
        if self.pending.len() < CACHE_PAGES && self.pending.insert(page) {
            let version = self.generation.load(Ordering::Acquire);
            if self.requests.send((version, Request::Page(page))).is_err() {
                self.pending.remove(&page);
                self.error = Some(STOPPED.into());
            }
        }
        None
    }

    /// Resolve a user action against the final ordering, even before its display page arrives.
    pub fn entry_for_action(&self, index: usize) -> Result<Option<Entry>, String> {
        if self.loading || index >= self.count {
            return Ok(None);
        }
        if let Some((_, entries)) = self.pages.iter().find(|(page, _)| *page == index / PAGE) {
            return Ok(entries.get(index % PAGE).cloned());
        }
        let (reply, result) = mpsc::channel();
        self.requests
            .send((
                self.generation.load(Ordering::Acquire),
                Request::Entry(index, reply),
            ))
            .map_err(|_| STOPPED)?;
        result.recv().map_err(|_| STOPPED)?
    }

    /// Resolve inclusive selection ranges against this frozen sort order, independent of the page cache.
    pub fn paths_for_ranges(&self, ranges: &[(usize, usize)]) -> Result<Vec<PathBuf>, String> {
        if self.loading {
            return Err("The folder is still loading.".into());
        }
        if let Some(error) = &self.error {
            return Err(error.clone());
        }
        let mut ranges: Vec<_> = ranges
            .iter()
            .copied()
            .filter(|(from, through)| from <= through && *from < self.count)
            .map(|(from, through)| (from, through.min(self.count - 1)))
            .collect();
        ranges.sort_unstable();
        let mut united: Vec<(usize, usize)> = Vec::new();
        for (start, end) in ranges {
            if let Some((_, last)) = united.last_mut()
                && start <= last.saturating_add(1)
            {
                *last = (*last).max(end);
                continue;
            }
            united.push((start, end));
        }
        if united.is_empty() {
            return Ok(Vec::new());
        }
        let (reply, result) = mpsc::channel();
        self.requests
            .send((
                self.generation.load(Ordering::Acquire),
                Request::Paths(united, reply),
            ))
            .map_err(|_| STOPPED)?;
        result.recv().map_err(|_| STOPPED)?
    }

    fn read<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&Snapshot) -> rusqlite::Result<T> + Send + 'static,
    ) -> Reply<T> {
        let (reply, result) = mpsc::channel();
        if !self.loading && self.error.is_none() {
            let _ = self.requests.send((
                self.generation.load(Ordering::Acquire),
                Request::Read(Box::new(move |db| {
                    let _ = reply.send(operation(db).map_err(|e| e.to_string()));
                })),
            ));
        }
        result
    }

    pub(crate) fn find_prefix(
        &self,
        prefix: &str,
        start: usize,
        backwards: bool,
    ) -> Reply<Option<usize>> {
        let prefix = prefix.to_lowercase();
        self.read(move |db| db.find_prefix(&prefix, start, backwards))
    }

    pub(crate) fn matching_files(&self, mask: &str) -> Result<Vec<usize>, String> {
        let mask = mask.to_lowercase();
        self.read(move |db| db.matching_files(&mask))
            .recv()
            .map_err(|_| STOPPED)?
    }

    pub(crate) fn selected_totals(&self, ranges: Vec<(usize, usize)>) -> Reply<(u64, usize)> {
        self.read(move |db| db.selected_totals(&ranges))
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.indices_for_paths(vec![path.to_owned()])
            .into_iter()
            .next()
    }

    /// Resolve a saved selection in one worker request after a refresh or sort.
    /// Missing entries are omitted; surviving ranks are returned once, in display order.
    pub fn indices_for_paths(&self, paths: Vec<PathBuf>) -> Vec<usize> {
        if self.loading || self.is_empty() || paths.is_empty() {
            return Vec::new();
        }
        let (reply, result) = mpsc::channel();
        if self
            .requests
            .send((
                self.generation.load(Ordering::Acquire),
                Request::Indices(paths, reply),
            ))
            .is_err()
        {
            return Vec::new();
        }
        result.recv().unwrap_or_default()
    }
}

impl Drop for Catalog {
    fn drop(&mut self) {
        self.invalidate();
    }
}

fn run(
    requests: mpsc::Receiver<(u64, Request)>,
    updates: mpsc::Sender<(u64, Update)>,
    generation: Arc<AtomicU64>,
    interrupt: Interrupt,
) {
    let mut snapshot = None;
    for (version, request) in requests {
        let canceled = || generation.load(Ordering::Acquire) != version;
        if canceled() {
            continue;
        }
        match request {
            Request::Scan {
                root,
                query,
                sort,
                descending,
            } => {
                snapshot.take();
                let result = (|| {
                    let mut db = Snapshot::new().map_err(|e| e.to_string())?;
                    *interrupt.lock().map_err(|_| STOPPED)? = Some(db.interrupt());
                    let cursor = FolderCursor::new(&root)?;
                    if canceled() {
                        return Err("Listing canceled.".into());
                    }
                    let _ = updates.send((version, Update::Access(cursor.access)));
                    let preview = |rows| {
                        if !canceled() {
                            let _ = updates.send((version, Update::Preview(rows)));
                        }
                    };
                    let (count, omitted) = db.scan(
                        cursor,
                        query.as_deref(),
                        sort,
                        descending,
                        canceled,
                        preview,
                    )?;
                    if count > 0 {
                        let first = db.page(0, PAGE).map_err(|e| e.to_string())?;
                        let _ = updates.send((version, Update::Page(0, first)));
                    }
                    snapshot = Some(db);
                    Ok(Update::Ready { count, omitted })
                })();
                if !canceled() {
                    let _ = updates.send((version, result.unwrap_or_else(Update::Failed)));
                }
            }
            Request::Page(n) => {
                if let Some(db) = &snapshot {
                    let result = db
                        .page(n * PAGE, PAGE)
                        .map(|p| Update::Page(n, p))
                        .unwrap_or_else(|e| Update::Failed(e.to_string()));
                    let _ = updates.send((version, result));
                }
            }
            Request::Entry(index, reply) => {
                let result = snapshot
                    .as_ref()
                    .ok_or_else(|| "The folder has not been loaded.".to_owned())
                    .and_then(|db| db.page(index, 1).map_err(|e| e.to_string()))
                    .map(|mut entries| entries.pop());
                let _ = reply.send(result);
            }
            Request::Paths(ranges, reply) => {
                let result = snapshot
                    .as_ref()
                    .ok_or("The folder has not been loaded.".to_owned())
                    .and_then(|db| db.paths(&ranges).map_err(|e| e.to_string()));
                let _ = reply.send(result);
            }
            Request::Indices(paths, reply) => {
                let result = snapshot
                    .as_ref()
                    .and_then(|db| db.indices_for_paths(&paths).ok())
                    .unwrap_or_default();
                let _ = reply.send(result);
            }
            Request::Read(operation) => {
                if let Some(db) = &snapshot {
                    operation(db);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
