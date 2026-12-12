//! A single mutation worker with pinned identities, per-item decisions and same-session retry.
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
    mpsc,
};
use std::thread;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE,
};

#[path = "transfer/drive.rs"]
mod drive;
#[path = "transfer/recovery.rs"]
mod recovery;
#[path = "transfer/storage.rs"]
pub(crate) mod storage;
#[path = "transfer/streams.rs"]
mod streams;
use recovery::{Publication, Receipt, Receipts};
use storage::*;

// Shell callbacks and transfer workers can run on different apartments. The guard
// is held by the executing thread and is dropped before posting any user decision.
static MUTATION: Mutex<()> = Mutex::new(());

pub(crate) fn try_mutation_guard() -> Option<std::sync::MutexGuard<'static, ()>> {
    MUTATION.try_lock().ok()
}

fn mutation_guard() -> io::Result<std::sync::MutexGuard<'static, ()>> {
    MUTATION.lock().map_err(|_|err("A file operation ended unexpectedly. Restart and inspect its outcome before making further changes."))
}

pub(crate) fn wait_for_mutation_slot(
    stop: &AtomicBool,
) -> io::Result<Option<std::sync::MutexGuard<'static, ()>>> {
    while !stop.load(Ordering::Relaxed) {
        match MUTATION.try_lock() {
            Ok(guard) => return Ok(Some(guard)),
            Err(std::sync::TryLockError::WouldBlock) => {
                thread::park_timeout(Duration::from_millis(20))
            }
            Err(std::sync::TryLockError::Poisoned(_)) => {
                return Err(err(
                    "A file operation ended unexpectedly. Restart and inspect its outcome before making further changes.",
                ));
            }
        }
    }
    Ok(None)
}
use streams::{Streams, fingerprint, plain_directory};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Copy,
    Move,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Choice {
    KeepBoth,
    Skip,
    Replace,
    OmitDownloadMark,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Queued,
    Working,
    NeedsDecision,
    Copied,
    Moved,
    Skipped,
    Unfinished,
    OriginalRemains,
    NeedsInspection,
}
#[derive(Clone, Debug)]
pub struct FileInfo {
    pub path: PathBuf,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub is_dir: bool,
}
#[derive(Clone, Debug)]
pub struct Conflict {
    pub incoming: FileInfo,
    pub existing: FileInfo,
    /// Advisory only. Another process can claim this name before publication.
    pub suggested: Option<PathBuf>,
    pub choices: Vec<Choice>,
}
#[derive(Clone, Debug)]
pub enum Decision {
    NameConflict(Conflict),
    DownloadMark(Vec<u8>),
}
#[derive(Clone, Debug)]
pub struct ItemRecord {
    pub job: u64,
    pub id: u64,
    pub revision: u64,
    pub source: PathBuf,
    pub destination: PathBuf,
    pub state: State,
    pub detail: String,
    pub decision: Option<Decision>,
}
#[derive(Clone, Debug)]
pub struct FileProgress {
    pub source: PathBuf,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub verifying: bool,
}
#[derive(Clone, Debug)]
pub struct Summary {
    pub job: u64,
    pub action: Action,
    pub destination: PathBuf,
    pub total: usize,
    pub queued: usize,
    pub working: usize,
    pub completed: usize,
    pub conflicts: usize,
    pub skipped: usize,
    pub unfinished: usize,
    pub original_remains: usize,
    pub inspection: usize,
    pub file_progress: Option<FileProgress>,
}
impl Summary {
    pub fn issue_count(&self) -> usize {
        self.conflicts + self.unfinished + self.original_remains + self.inspection
    }
}
#[derive(Clone, Debug)]
pub struct Recovery {
    pub id: String,
    pub original: PathBuf,
    pub saved: PathBuf,
    pub detail: String,
    pub pending: bool,
}
#[derive(Clone, Debug)]
pub enum Event {
    Item(ItemRecord),
    Summary(Summary),
    Recovery(Recovery),
}
#[derive(Clone, Default)]
struct Outbox(Arc<Mutex<Changes>>);
#[derive(Default)]
struct Changes {
    rows: BTreeMap<(u64, u64), ItemRecord>,
    totals: BTreeMap<u64, Summary>,
    recoveries: BTreeMap<String, Recovery>,
}
impl Outbox {
    fn post(&self, event: Event) {
        let mut changes = self.0.lock().unwrap();
        match event {
            Event::Item(i) => {
                changes.rows.insert((i.job, i.id), i);
            }
            Event::Summary(s) => {
                changes.totals.insert(s.job, s);
            }
            Event::Recovery(r) => {
                changes.recoveries.insert(r.id.clone(), r);
            }
        }
    }
    fn drain(&self) -> Vec<Event> {
        let mut changes = self.0.lock().unwrap();
        let mut out: Vec<_> = std::mem::take(&mut changes.recoveries)
            .into_values()
            .map(Event::Recovery)
            .collect();
        for _ in 0..512 {
            let Some((_, row)) = changes.rows.pop_first() else {
                break;
            };
            out.push(Event::Item(row));
        }
        // A terminal summary lets the UI release the job immediately. Don't
        // let it overtake actual names, skips or failures in a later row page.
        // Live byte counts and other jobs must still make progress.
        let Changes { rows, totals, .. } = &mut *changes;
        out.extend(
            totals
                .extract_if(.., |id, s| {
                    s.working + s.queued > 0
                        || rows.range((*id, 0)..=(*id, u64::MAX)).next().is_none()
                })
                .map(|(_, summary)| Event::Summary(summary)),
        );
        out
    }
}

struct ParentRef {
    volume: String,
    id: Identity,
}
impl ParentRef {
    fn get(path: &Path) -> io::Result<Self> {
        let p = pin_dir(path)?;
        Ok(Self {
            volume: p.volume,
            id: p.id,
        })
    }
    fn matches(&self, p: &Parents) -> bool {
        self.volume == p.volume && self.id == p.id
    }
}
type Root = (PathBuf, Result<Snapshot, String>);
struct Submission {
    job: u64,
    action: Action,
    sources: Vec<PathBuf>,
    dest: PathBuf,
    bound: Result<ParentRef, String>,
    stop: Arc<AtomicBool>,
}
fn admit(rx: mpsc::Receiver<Submission>, worker: mpsc::Sender<Command>, closing: Arc<AtomicBool>) {
    while let Ok(Submission {
        job,
        action,
        mut sources,
        dest,
        bound,
        stop,
    }) = rx.recv()
    {
        // The paths move into this request. All source identities are captured before
        // any mutation and are checked again by the mutation worker.
        sources.sort_by_cached_key(|p| p.components().count());
        let mut roots = Vec::with_capacity(sources.len());
        let mut selected = HashSet::with_capacity(sources.len());
        let mut parent: Option<(PathBuf, Parents)> = None;
        for path in sources {
            if closing.load(Ordering::Acquire) {
                return;
            }
            if path.ancestors().any(|a| selected.contains(a)) {
                continue;
            }
            selected.insert(path.clone());
            let captured = (|| {
                if stop.load(Ordering::Acquire) {
                    return Err(err(
                        "Stopped before checking this source. Start a new transfer to include it.",
                    ));
                }
                let dir = path
                    .parent()
                    .ok_or_else(|| err("Select an item inside a local drive."))?;
                if parent.as_ref().is_none_or(|(p, _)| p != dir) {
                    parent = Some((dir.to_owned(), pin_dir(dir)?));
                }
                snapshot_in(&path, &parent.as_ref().unwrap().1)
            })()
            .map_err(|e: io::Error| e.to_string());
            roots.push((path, captured));
        }
        if worker
            .send(Command::Start(job, action, roots, dest, bound, stop))
            .is_err()
        {
            break;
        }
    }
}
enum Command {
    Start(
        u64,
        Action,
        Vec<Root>,
        PathBuf,
        Result<ParentRef, String>,
        Arc<AtomicBool>,
    ),
    Stop(u64),
    Forget(u64),
    Retry(u64, Arc<AtomicBool>),
    Resolve(u64, u64, u64, Choice),
    Finish(u64, u64, u64),
    Restore(String),
    Close,
}
pub struct Engine {
    commands: mpsc::Sender<Command>,
    events: Outbox,
    submissions: Option<mpsc::Sender<Submission>>,
    admission: Option<thread::JoinHandle<()>>,
    closing: Arc<AtomicBool>,
    next: AtomicU64,
    stops: Mutex<HashMap<u64, Arc<AtomicBool>>>,
    #[cfg(test)]
    seen: Mutex<HashMap<(u64, u64), u64>>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Engine {
    pub fn new() -> Self {
        let dir = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("Absolute Commander").join("Recovery"));
        Self::with_store(dir)
    }
    fn with_store(dir: Option<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let events = Outbox::default();
        let out = events.clone();
        let worker = thread::spawn(move || Worker::run(rx, out, dir));
        let (submissions, requests) = mpsc::channel();
        let closing = Arc::new(AtomicBool::new(false));
        let closed = closing.clone();
        let to_worker = tx.clone();
        let admission = thread::spawn(move || admit(requests, to_worker, closed));
        Self {
            commands: tx,
            events,
            submissions: Some(submissions),
            admission: Some(admission),
            closing,
            next: AtomicU64::new(1),
            stops: Mutex::new(HashMap::new()),
            #[cfg(test)]
            seen: Mutex::new(HashMap::new()),
            worker: Some(worker),
        }
    }
    pub fn start(&self, action: Action, sources: Vec<PathBuf>, dest: PathBuf) -> u64 {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let stop = Arc::new(AtomicBool::new(false));
        self.stops.lock().unwrap().insert(id, stop.clone());
        let bound = ParentRef::get(&dest).map_err(|e| e.to_string());
        self.events.post(Event::Summary(Summary {
            job: id,
            action,
            destination: dest.clone(),
            total: sources.len(),
            queued: sources.len(),
            working: 0,
            completed: 0,
            conflicts: 0,
            skipped: 0,
            unfinished: 0,
            original_remains: 0,
            inspection: 0,
            file_progress: None,
        }));
        let _ = self.submissions.as_ref().unwrap().send(Submission {
            job: id,
            action,
            sources,
            dest,
            bound,
            stop,
        });
        id
    }
    pub fn stop(&self, job: u64) {
        if let Some(s) = self.stops.lock().unwrap().get(&job) {
            s.store(true, Ordering::Release);
        }
        let _ = self.commands.send(Command::Stop(job));
    }
    pub fn retry(&self, job: u64) {
        if let Some(stop) = self.stops.lock().unwrap().get(&job) {
            let _ = self.commands.send(Command::Retry(job, stop.clone()));
        }
    }
    /// Release a settled transfer once its progress window closes.
    pub fn forget(&self, job: u64) {
        self.stops.lock().unwrap().remove(&job);
        let _ = self.commands.send(Command::Forget(job));
    }
    #[cfg(test)]
    pub fn resolve(&self, job: u64, item: u64, choice: Choice) {
        let r = self
            .seen
            .lock()
            .unwrap()
            .get(&(job, item))
            .copied()
            .unwrap_or(0);
        self.resolve_at(job, item, r, choice);
    }
    pub fn resolve_at(&self, job: u64, item: u64, revision: u64, choice: Choice) {
        let _ = self
            .commands
            .send(Command::Resolve(job, item, revision, choice));
    }
    pub fn finish_move(&self, job: u64, item: u64, revision: u64) {
        if let Some(stop) = self.stops.lock().unwrap().get(&job) {
            stop.store(false, Ordering::Release);
        }
        let _ = self.commands.send(Command::Finish(job, item, revision));
    }
    pub fn restore(&self, id: &str) {
        let _ = self.commands.send(Command::Restore(id.into()));
    }
    pub fn drain(&self) -> Vec<Event> {
        let events = self.events.drain();
        #[cfg(test)]
        let mut seen = self.seen.lock().unwrap();
        #[cfg(test)]
        for e in &events {
            if let Event::Item(i) = e {
                if matches!(i.state, State::NeedsDecision | State::OriginalRemains) {
                    seen.insert((i.job, i.id), i.revision);
                } else {
                    seen.remove(&(i.job, i.id));
                }
            }
        }
        events
    }
}
impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        for stop in self.stops.lock().unwrap().values() {
            stop.store(true, Ordering::Release);
        }
        self.closing.store(true, Ordering::Release);
        self.submissions.take();
        let _ = self.commands.send(Command::Close);
        if let Some(admission) = self.admission.take() {
            let _ = admission.join();
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[derive(Clone)]
struct Review {
    existing: Snapshot,
    source_hash: Option<Vec<u8>>,
    existing_hash: Option<Vec<u8>>,
}
struct ReviewedFile {
    file: fs::File,
    snapshot: Snapshot,
    digest: Vec<u8>,
    streams: Streams,
}
struct MoveCleanup {
    destination_id: Identity,
    source_digest: Vec<u8>,
    destination_digest: Vec<u8>,
}
struct Item {
    record: ItemRecord,
    bound: Result<Snapshot, String>,
    parent: Option<usize>,
    review: Option<Review>,
    approved_download_mark: Option<Vec<u8>>,
    choice: Option<Choice>,
    output_dir: Option<ParentRef>,
    expanded: bool,
    children: Vec<usize>,
    pending_children: usize,
    cleanup: Option<MoveCleanup>,
}
impl Item {
    fn accept_choice(&mut self, choice: Choice) -> bool {
        match (&self.record.decision, choice) {
            (Some(Decision::NameConflict(conflict)), _) if conflict.choices.contains(&choice) => {
                self.choice = Some(choice);
            }
            (Some(Decision::DownloadMark(evidence)), Choice::OmitDownloadMark) => {
                self.approved_download_mark = Some(evidence.clone());
            }
            (Some(Decision::DownloadMark(_)), Choice::Skip) => {}
            _ => return false,
        }
        true
    }
}
struct Job {
    id: u64,
    action: Action,
    dest: PathBuf,
    bound: Result<ParentRef, String>,
    items: Vec<Item>,
    stop: Arc<AtomicBool>,
    ready_queue: VecDeque<usize>,
    counts: [usize; 9],
}
impl Job {
    fn add(
        &mut self,
        source: PathBuf,
        bound: Result<Snapshot, String>,
        dest: PathBuf,
        parent: Option<usize>,
    ) {
        let id = self.items.len() as u64 + 1;
        let ix = self.items.len();
        if let Some(p) = parent {
            self.items[p].children.push(ix);
            self.items[p].pending_children += 1;
        }
        self.ready_queue.push_back(ix);
        self.counts[State::Queued as usize] += 1;
        self.items.push(Item {
            record: ItemRecord {
                job: self.id,
                id,
                revision: 1,
                source,
                destination: dest,
                state: State::Queued,
                detail: String::new(),
                decision: None,
            },
            bound,
            parent,
            review: None,
            approved_download_mark: None,
            choice: None,
            output_dir: None,
            expanded: false,
            children: vec![],
            pending_children: 0,
            cleanup: None,
        });
    }
    fn summary(&self) -> Summary {
        let count = |state: State| self.counts[state as usize];
        Summary {
            job: self.id,
            action: self.action,
            destination: self.dest.clone(),
            total: self.counts.iter().sum(),
            queued: count(State::Queued),
            working: count(State::Working),
            completed: count(State::Copied) + count(State::Moved),
            conflicts: count(State::NeedsDecision),
            skipped: count(State::Skipped),
            unfinished: count(State::Unfinished),
            original_remains: count(State::OriginalRemains),
            inspection: count(State::NeedsInspection),
            file_progress: None,
        }
    }
    fn report_file_progress<'a>(
        &'a self,
        ix: usize,
        events: &'a Outbox,
        verifying: bool,
    ) -> impl FnMut(u64, u64) + 'a {
        let mut last_update = Instant::now();
        move |bytes_done, bytes_total| {
            if bytes_done != 0
                && bytes_done != bytes_total
                && last_update.elapsed() < Duration::from_millis(100)
            {
                return;
            }
            last_update = Instant::now();
            let mut summary = self.summary();
            summary.file_progress = Some(FileProgress {
                source: self.items[ix].record.source.clone(),
                bytes_done,
                bytes_total,
                verifying,
            });
            events.post(Event::Summary(summary));
        }
    }
    fn ready(&mut self) -> Option<usize> {
        if self.stop.load(Ordering::Acquire) {
            return None;
        }
        while let Some(ix) = self.ready_queue.pop_front() {
            let i = &self.items[ix];
            if i.record.state == State::Queued
                || (i.record.state == State::Working && i.expanded && i.pending_children == 0)
            {
                return Some(ix);
            }
        }
        None
    }
    fn authorize_parent(&self, index: usize) -> io::Result<Parents> {
        let it = &self.items[index];
        let p = pin_parent(&it.record.destination)?;
        let bound = match it.parent {
            Some(ix) => self.items[ix]
                .output_dir
                .as_ref()
                .ok_or_else(|| err("Parent directory is unfinished."))?,
            None => self.bound.as_ref().map_err(|msg| err(msg.clone()))?,
        };
        if !bound.matches(&p) {
            return Err(err(
                "Destination changed. Reconnect the original volume and folder.",
            ));
        }
        Ok(p)
    }
    fn emit(&self, ix: usize, events: &Outbox) {
        events.post(Event::Item(self.items[ix].record.clone()));
        events.post(Event::Summary(self.summary()));
    }
    fn status(&mut self, ix: usize, state: State, detail: impl Into<String>) {
        let count = |s: State| {
            self.items[ix].children.is_empty() || !matches!(s, State::Copied | State::Moved)
        };
        let old = self.items[ix].record.state;
        if count(old) {
            self.counts[old as usize] -= 1;
        }
        if count(state) {
            self.counts[state as usize] += 1;
        }
        let open = |s| matches!(s, State::Working | State::Queued | State::NeedsDecision);
        if let Some(parent) = self.items[ix].parent
            && open(old) != open(state)
        {
            let p = &mut self.items[parent];
            if open(state) {
                p.pending_children += 1;
            } else {
                p.pending_children -= 1;
            }
            if p.pending_children == 0 && p.expanded && p.record.state == State::Working {
                self.ready_queue.push_back(parent);
            }
        }
        if state == State::Queued
            || (state == State::Working
                && self.items[ix].expanded
                && self.items[ix].pending_children == 0)
        {
            self.ready_queue.push_back(ix);
        }
        let r = &mut self.items[ix].record;
        r.state = state;
        r.detail = detail.into();
        r.revision += 1;
        if state != State::NeedsDecision {
            r.decision = None;
        }
    }
}
struct Worker {
    jobs: BTreeMap<u64, Job>,
    round: VecDeque<u64>,
    scheduled: HashSet<u64>,
    events: Outbox,
    receipts: Option<Receipts>,
}
impl Worker {
    fn run(rx: mpsc::Receiver<Command>, events: Outbox, dir: Option<PathBuf>) {
        let receipts = dir.and_then(|d| Receipts::open(&d).ok());
        if let Some(db) = &receipts
            && let Ok(rs) = db.all()
        {
            for r in rs {
                events.post(Event::Recovery(
                    r.event("Review an interrupted file replacement.", true),
                ));
            }
        }
        let mut w = Self {
            jobs: BTreeMap::new(),
            round: VecDeque::new(),
            scheduled: HashSet::new(),
            events,
            receipts,
        };
        loop {
            while let Ok(c) = rx.try_recv() {
                if !w.handle(c) {
                    return;
                }
            }
            let mut next = None;
            while let Some(id) = w.round.pop_front() {
                w.scheduled.remove(&id);
                if let Some(ix) = w.jobs.get_mut(&id).and_then(Job::ready) {
                    next = Some((id, ix));
                    break;
                }
            }
            if let Some((id, ix)) = next {
                let job = w.jobs.get_mut(&id).unwrap();
                if job.items[ix].record.state == State::Queued {
                    job.status(ix, State::Working, "Transferring");
                    job.emit(ix, &w.events);
                }
                let n = job.items.len();
                if let Err(e) = process(job, ix, w.receipts.as_ref(), &w.events) {
                    job.status(ix, State::Unfinished, e.to_string());
                }
                for added in &job.items[n..] {
                    w.events.post(Event::Item(added.record.clone()));
                }
                job.emit(ix, &w.events);
                if !job.ready_queue.is_empty() {
                    w.wake(id);
                }
            } else {
                match rx.recv() {
                    Ok(c) => {
                        if !w.handle(c) {
                            return;
                        }
                    }
                    Err(_) => return,
                }
            }
        }
    }
    fn wake(&mut self, id: u64) {
        if self.scheduled.insert(id) {
            self.round.push_back(id);
        }
    }
    fn handle(&mut self, c: Command) -> bool {
        match &c {
            Command::Start(id, ..)
            | Command::Retry(id, _)
            | Command::Resolve(id, ..)
            | Command::Finish(id, ..) => self.wake(*id),
            _ => {}
        }
        match c {
            Command::Close => return false,
            Command::Forget(id) => {
                if self.jobs.get(&id).is_some_and(|j| {
                    let s = j.summary();
                    s.working + s.queued + s.conflicts == 0
                }) {
                    self.jobs.remove(&id);
                    self.events
                        .0
                        .lock()
                        .unwrap()
                        .rows
                        .retain(|(job, _), _| *job != id);
                }
            }
            Command::Start(id, action, roots, dest, bound, stop) => {
                let mut j = Job {
                    id,
                    action,
                    dest: dest.clone(),
                    bound,
                    items: vec![],
                    stop,
                    ready_queue: VecDeque::new(),
                    counts: [0; 9],
                };
                for (p, s) in roots {
                    let name = p.file_name().unwrap_or_default();
                    let target = dest.join(name);
                    j.add(p, s, target, None);
                }
                if j.stop.load(Ordering::Acquire) {
                    for ix in 0..j.items.len() {
                        j.status(ix, State::Unfinished, "Stopped before transferring.");
                    }
                }
                for i in &j.items {
                    self.events.post(Event::Item(i.record.clone()));
                }
                self.events.post(Event::Summary(j.summary()));
                self.jobs.insert(id, j);
            }
            Command::Stop(id) => {
                if let Some(j) = self.jobs.get_mut(&id) {
                    for ix in 0..j.items.len() {
                        if matches!(
                            j.items[ix].record.state,
                            State::Queued | State::Working | State::NeedsDecision
                        ) {
                            j.items[ix].choice = None;
                            j.status(ix, State::Unfinished, "Stopped. Retry to finish this item.");
                            j.emit(ix, &self.events);
                        }
                    }
                    self.events.post(Event::Summary(j.summary()));
                }
            }
            Command::Retry(id, stop) => {
                stop.store(false, Ordering::Release);
                if let Some(j) = self.jobs.get_mut(&id) {
                    j.stop.store(false, Ordering::Release);
                    for ix in 0..j.items.len() {
                        if j.items[ix].record.state == State::Unfinished {
                            let state = if j.items[ix].expanded {
                                State::Working
                            } else {
                                State::Queued
                            };
                            j.items[ix].review = None;
                            j.items[ix].approved_download_mark = None;
                            j.items[ix].choice = None;
                            j.status(ix, state, "Retry requested");
                            j.emit(ix, &self.events);
                        }
                    }
                }
            }
            Command::Resolve(id, item, revision, choice) => {
                if let Some(j) = self.jobs.get_mut(&id)
                    && let Some(ix) = index(j, item)
                {
                    let r = &j.items[ix].record;
                    if r.revision == revision
                        && r.state == State::NeedsDecision
                        && j.items[ix].accept_choice(choice)
                    {
                        if choice == Choice::Skip {
                            j.status(ix, State::Skipped, "Skipped by user");
                        } else {
                            j.status(ix, State::Queued, "Decision received");
                        }
                    }
                    // A stale dialog still needs the authoritative revision and counts.
                    j.emit(ix, &self.events);
                }
            }
            Command::Finish(id, item, revision) => {
                if let Some(j) = self.jobs.get_mut(&id)
                    && let Some(ix) = index(j, item)
                {
                    if j.items[ix].record.state != State::OriginalRemains
                        || j.items[ix].record.revision != revision
                    {
                        j.emit(ix, &self.events);
                        return true;
                    }
                    match finish(j, ix) {
                        Ok(()) => {
                            j.status(ix, State::Moved, "Moved");
                            // An interrupted folder move can finish its empty parent
                            // only after the retained source was explicitly resolved.
                            let mut ancestor = j.items[ix].parent;
                            while let Some(p) = ancestor {
                                if j.items[p].expanded
                                    && j.items[p].record.state == State::Unfinished
                                {
                                    j.status(
                                        p,
                                        State::Working,
                                        "Checking remaining folder entries",
                                    );
                                    j.emit(p, &self.events);
                                }
                                ancestor = j.items[p].parent;
                            }
                        }
                        Err(e) => j.status(ix, State::OriginalRemains, e.to_string()),
                    }
                    j.emit(ix, &self.events);
                }
            }
            Command::Restore(id) => {
                if let Some(db) = &self.receipts
                    && let Ok(all) = db.all()
                    && let Some(r) = all.into_iter().find(|r| r.id == id)
                {
                    let event = match mutation_guard().and_then(|_guard| db.restore(&r)) {
                        Ok(detail) => r.event(detail, false),
                        Err(e) => r.event(e.to_string(), true),
                    };
                    self.events.post(Event::Recovery(event));
                }
            }
        }
        true
    }
}
fn index(j: &Job, id: u64) -> Option<usize> {
    id.checked_sub(1)
        .map(|n| n as usize)
        .filter(|n| *n < j.items.len())
}

fn process(j: &mut Job, ix: usize, receipts: Option<&Receipts>, events: &Outbox) -> io::Result<()> {
    let _guard = mutation_guard()?;
    canceled(&j.stop)?;
    let dest_parent = j.authorize_parent(ix)?;
    let expected = j.items[ix]
        .bound
        .as_ref()
        .map_err(|s| err(s.clone()))?
        .clone();
    let source = j.items[ix].record.source.clone();
    let target = j.items[ix].record.destination.clone();
    let source_parent = pin_parent(&source)?;
    let from = if expected.info.is_dir {
        open_entry(
            &source,
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
        )?
    } else if j.action == Action::Move {
        guarded_target(&source).or_else(|_| guarded_read(&source))?
    } else {
        guarded_read(&source)?
    };
    let bound = observe(&source, &from, &source_parent)?;
    if !expected.matches(&bound) {
        return Err(err(
            "Source changed since selection. Start a fresh transfer for the new item.",
        ));
    }
    if expected.info.is_dir {
        plain_directory(&source, &from, source_parent.ntfs)?;
        let output_root = fs::canonicalize(target.parent().unwrap())?;
        if output_root
            .ancestors()
            .any(|a| pin_dir(a).is_ok_and(|p| p.volume == bound.volume && p.id == bound.id))
        {
            return Err(err(
                "A folder cannot be transferred into itself or a descendant.",
            ));
        }
        if j.items[ix].expanded {
            let result = j.items[ix]
                .children
                .iter()
                .all(|&c| matches!(j.items[c].record.state, State::Copied | State::Moved));
            if !result {
                j.status(
                    ix,
                    State::Unfinished,
                    "The folder contains skipped or unfinished items.",
                );
                return Ok(());
            }
            let p = pin_dir(&target)?;
            if !j.items[ix]
                .output_dir
                .as_ref()
                .is_some_and(|b| b.matches(&p))
            {
                return Err(err("The created destination folder changed."));
            }
            if j.action == Action::Move {
                drop(from);
                let f = open_entry(&source, DELETE | FILE_READ_ATTRIBUTES, FILE_SHARE_READ)?;
                if identity(&f)? != expected.id {
                    return Err(err("Source folder changed."));
                }
                plain_directory(&source, &f, source_parent.ntfs)?;
                dispose(&f)?;
            }
            done(j, ix, false);
            return Ok(());
        }
    }
    let occupant = match snapshot(&target) {
        Ok(v) => Some(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let choice = j.items[ix].choice.take();
    if occupant
        .as_ref()
        .is_some_and(|o| o.volume == bound.volume && o.id == bound.id)
        && j.action == Action::Move
    {
        j.status(
            ix,
            State::Skipped,
            "Source and destination identify the same file. Both names were preserved.",
        );
        return Ok(());
    }
    let reusing = j.items[ix].output_dir.is_some();
    let mut replace_guard = None;
    let review_target = |path: &Path| {
        if dest_parent.drive_for_desktop {
            guarded_update(path)
        } else {
            guarded_read(path)
        }
    };
    if let Some(other) = &occupant
        && !reusing
    {
        let alias = other.id == bound.id && other.volume == bound.volume;
        if choice == Some(Choice::Replace) && !alias && !bound.info.is_dir && !other.info.is_dir {
            let guard = if dest_parent.drive_for_desktop {
                guarded_update(&target)?
            } else {
                guarded_target(&target)?
            };
            let now = observe(&target, &guard, &dest_parent)?;
            let streams = Streams::read(&target, &guard, dest_parent.ntfs)?;
            let digest = streams.content(&guard, None, &j.stop)?;
            let source_hash = fingerprint(&source, &from, source_parent.ntfs, &j.stop)?;
            if j.items[ix].review.as_ref().is_some_and(|r| {
                r.existing.matches(&now)
                    && r.existing_hash.as_ref() == Some(&digest)
                    && r.source_hash.as_ref() == Some(&source_hash)
            }) {
                replace_guard = Some(ReviewedFile {
                    file: guard,
                    snapshot: now,
                    digest,
                    streams,
                });
            }
        }
        if choice != Some(Choice::KeepBoth) && replace_guard.is_none() {
            let can_replace = receipts.is_some()
                && !alias
                && !bound.info.is_dir
                && !other.info.is_dir
                && (dest_parent.ntfs || dest_parent.drive_for_desktop);
            let mut review = Review {
                existing: other.clone(),
                source_hash: None,
                existing_hash: None,
            };
            let mut choices = vec![Choice::KeepBoth, Choice::Skip];
            if can_replace
                && let Ok(f) = review_target(&target)
                && observe(&target, &f, &dest_parent).is_ok_and(|held| other.matches(&held))
                && let Ok(d) = fingerprint(&target, &f, dest_parent.ntfs, &j.stop)
                && let Ok(s) = fingerprint(&source, &from, source_parent.ntfs, &j.stop)
            {
                review.source_hash = Some(s);
                review.existing_hash = Some(d);
                choices.push(Choice::Replace);
            }
            j.items[ix].record.decision = Some(Decision::NameConflict(Conflict {
                incoming: bound.info.clone(),
                existing: other.info.clone(),
                suggested: suggested_name(&target, bound.info.is_dir, &j.stop),
                choices,
            }));
            j.items[ix].review = Some(review);
            j.status(
                ix,
                State::NeedsDecision,
                "A file or folder already has this name.",
            );
            return Ok(());
        }
    } else if choice == Some(Choice::Replace) {
        return Err(err(
            "The reviewed destination disappeared. Retry to copy to the available name.",
        ));
    }
    if bound.info.is_dir {
        let out = if reusing {
            let current = pin_dir(&target)?;
            if !j.items[ix]
                .output_dir
                .as_ref()
                .is_some_and(|b| b.matches(&current))
            {
                return Err(err("The previously created folder was replaced."));
            }
            target
        } else {
            let path = claim(&target, choice == Some(Choice::KeepBoth), true, |p| {
                fs::create_dir(p)
            })?;
            j.items[ix].output_dir = Some(ParentRef::get(&path)?);
            j.items[ix].record.destination = path.clone();
            path
        };
        let mut children = vec![];
        let source_folder = pin_dir(&source)?;
        for entry in fs::read_dir(&source)? {
            canceled(&j.stop)?;
            let child = entry?;
            let p = child.path();
            let s = snapshot_in(&p, &source_folder).map_err(|e| e.to_string());
            children.push((p, s, out.join(child.file_name())));
        }
        j.items[ix].expanded = true;
        if children.is_empty() {
            j.ready_queue.push_back(ix);
        }
        for (p, s, t) in children {
            j.add(p, s, t, Some(ix));
        }
        return Ok(());
    }
    let same_volume = source_parent.volume == dest_parent.volume;
    if same_volume && j.action == Action::Move && replace_guard.is_none() {
        let out = claim(&target, choice == Some(Choice::KeepBoth), false, |p| {
            rename(&from, p)
        })?;
        j.items[ix].record.destination = out;
        done(j, ix, false);
        return Ok(());
    }
    let inputs = Streams::read(&source, &from, source_parent.ntfs)?;
    let mut omit_download_mark = None;
    if !dest_parent.ntfs
        && let Some(digest) = inputs.download_mark(&j.stop)?
    {
        if j.items[ix].approved_download_mark.as_ref() != Some(&digest) {
            // A name collision and a download mark each require their own decision.
            j.items[ix].choice = choice;
            j.items[ix].approved_download_mark = None;
            j.items[ix].record.decision = Some(Decision::DownloadMark(digest));
            j.status(
                ix,
                State::NeedsDecision,
                "The destination cannot store this file’s Windows download mark (Zone.Identifier).",
            );
            return Ok(());
        }
        omit_download_mark = Some(digest);
    }
    if dest_parent.drive_for_desktop
        && let Some(reviewed) = &replace_guard
    {
        let db = receipts
            .ok_or_else(|| err("The private replacement recovery store is unavailable."))?;
        return drive::replace(
            j,
            ix,
            events,
            db,
            drive::Incoming {
                file: &from,
                streams: &inputs,
                parent: &source_parent,
                omitted_mark: omit_download_mark.as_deref(),
            },
            reviewed,
        );
    }
    let mut stage = Stage::create(
        &source,
        &from,
        &target,
        StageStreams {
            inputs,
            source_ntfs: source_parent.ntfs,
            dest_ntfs: dest_parent.ntfs,
            omit_download_mark: omit_download_mark.as_deref(),
        },
        replace_guard.as_ref().map(|r| &r.file),
        &j.stop,
        j.report_file_progress(ix, events, false),
    )?;
    if j.action == Action::Move {
        stage.verify(
            dest_parent.ntfs,
            &j.stop,
            j.report_file_progress(ix, events, true),
        )?;
    }
    canceled(&j.stop)?;
    let new_id = identity(&stage.file)?;
    let replaced = replace_guard.is_some();
    let out = if let Some(ReviewedFile {
        file: original,
        snapshot: original_ref,
        digest,
        streams: original_streams,
    }) = replace_guard
    {
        original_streams.check(&target, &original, dest_parent.ntfs)?;
        if !j.items[ix]
            .review
            .as_ref()
            .is_some_and(|r| r.source_hash.as_ref() == Some(&stage.digest))
        {
            j.status(
                ix,
                State::Queued,
                "The incoming revision changed. Review it again.",
            );
            return Ok(());
        }
        let db = receipts
            .ok_or_else(|| err("The private replacement recovery store is unavailable."))?;
        let id = unique();
        let r = Receipt {
            saved: target.with_file_name(format!(".absolute-original-{id}")),
            original: target.clone(),
            id,
            parent: dest_parent.id.key(),
            volume: dest_parent.volume.clone(),
            expected: original_ref.id.key(),
            digest,
            publication: Some(Publication {
                stage: stage.path.clone(),
                identity: new_id.object_key(),
                digest: stage.digest.clone(),
            }),
        };
        db.write(&r)?;
        if let Err(e) = rename(&original, &r.saved) {
            // Some devices lose acknowledgement of a successful rename. Keep the durable evidence.
            events.post(Event::Recovery(r.event(e.to_string(), true)));
            j.status(
                ix,
                State::NeedsInspection,
                format!("The original's location needs verification: {e}"),
            );
            return Ok(());
        }
        if let Err(e) = stage.publish(&target) {
            if rename(&original, &target).is_ok() {
                db.clear(&r.id)?;
            } else {
                events.post(Event::Recovery(r.event("The reviewed original is preserved. Restore it after checking the destination.",true)));
            }
            j.status(
                ix,
                State::NeedsInspection,
                format!("Publication needs inspection: {e}"),
            );
            return Ok(());
        }
        if let Err(e) = original_streams
            .check(&r.saved, &original, dest_parent.ntfs)
            .and_then(|_| dispose(&original))
        {
            events.post(Event::Recovery(r.event(
                format!("The new file was published. Preserved original: {e}"),
                true,
            )));
        } else {
            drop(original);
            if let Err(e) = db.clear(&r.id) {
                events.post(Event::Recovery(r.event(e.to_string(), true)));
            }
        }
        target
    } else {
        match claim(&target, choice == Some(Choice::KeepBoth), false, |p| {
            stage.publish(p)
        }) {
            Ok(path) => path,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                j.status(
                    ix,
                    State::Queued,
                    "A destination appeared. Checking the conflict.",
                );
                return Ok(());
            }
            Err(e) => {
                j.status(
                    ix,
                    State::NeedsInspection,
                    format!("Could not confirm publication: {e}"),
                );
                return Ok(());
            }
        }
    };
    j.items[ix].record.destination = out.clone();
    complete_file(
        j,
        ix,
        &stage.file,
        &stage.source_digest,
        &stage.digest,
        replaced,
        || {
            stage.inputs.check(&source, &from, source_parent.ntfs)?;
            stage.outputs.check(&out, &stage.file, dest_parent.ntfs)?;
            dispose(&from)
        },
    );
    Ok(())
}

fn complete_file(
    j: &mut Job,
    ix: usize,
    published: &fs::File,
    source_digest: &[u8],
    destination_digest: &[u8],
    replaced: bool,
    remove_source: impl FnOnce() -> io::Result<()>,
) {
    if j.action == Action::Move
        && let Err(e) = remove_source()
    {
        // NTFS name tunneling may change the creation time when the stage is renamed.
        let destination_id = match identity(published) {
            Ok(id) => id,
            Err(error) => {
                let detail = format!(
                    "Copied, original remains. The destination identity could not be recorded ({error})."
                );
                j.status(ix, State::NeedsInspection, detail);
                return;
            }
        };
        j.items[ix].cleanup = Some(MoveCleanup {
            destination_id,
            source_digest: source_digest.to_vec(),
            destination_digest: destination_digest.to_vec(),
        });
        j.status(
            ix,
            State::OriginalRemains,
            format!("Copied, original remains: {e}"),
        );
        return;
    }
    done(j, ix, replaced);
}
// Keep the preview on the worker, bounded even on a directory full of
// duplicates. The actual operation still uses exclusive creation/rename.
fn suggested_name(path: &Path, is_dir: bool, stop: &AtomicBool) -> Option<PathBuf> {
    for index in 2..=32 {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let candidate = numbered(path, index, is_dir);
        match fs::symlink_metadata(&candidate) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Some(candidate),
            Err(_) => return None,
            Ok(_) => {}
        }
    }
    None
}

fn claim(
    path: &Path,
    keep_both: bool,
    is_dir: bool,
    mut attempt: impl FnMut(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    let mut next = path.to_owned();
    let mut number = 2;
    loop {
        match attempt(&next) {
            Ok(()) => return Ok(next),
            Err(e) if keep_both && e.kind() == io::ErrorKind::AlreadyExists => {
                next = numbered(path, number, is_dir);
                number += 1;
            }
            Err(e) => return Err(e),
        }
    }
}
fn done(j: &mut Job, ix: usize, replaced: bool) {
    let (state, word) = match j.action {
        Action::Copy => (State::Copied, "Copied"),
        Action::Move => (State::Moved, "Moved"),
    };
    j.status(
        ix,
        state,
        if replaced {
            format!("{word}, replaced reviewed file")
        } else {
            word.into()
        },
    );
}
fn finish(j: &Job, ix: usize) -> io::Result<()> {
    let _guard = mutation_guard()?;
    let it = &j.items[ix];
    let s = &it.record.source;
    let t = &it.record.destination;
    let cleanup = it
        .cleanup
        .as_ref()
        .ok_or_else(|| err("The earlier publication cannot be verified."))?;
    let p = j.authorize_parent(ix)?;
    let sp = pin_parent(s)?;
    let source = guarded_target(s)?;
    let target = guarded_read(t)?;
    let src_streams = Streams::read(s, &source, sp.ntfs)?;
    let dst_streams = Streams::read(t, &target, p.ntfs)?;
    let expected = it.bound.as_ref().map_err(|s| err(s.clone()))?;
    if identity(&target)? != cleanup.destination_id {
        return Err(err(
            "Published file identity changed. The original remains in place.",
        ));
    }
    if !expected.matches(&observe(s, &source, &sp)?) {
        return Err(err(
            "Source identity or version changed. The original remains in place.",
        ));
    }
    if src_streams.content(&source, None, &j.stop)? != cleanup.source_digest
        || dst_streams.content(&target, None, &j.stop)? != cleanup.destination_digest
    {
        return Err(err(
            "One of the copies changed. The original remains in place.",
        ));
    }
    src_streams.check(s, &source, sp.ntfs)?;
    dst_streams.check(t, &target, p.ntfs)?;
    dispose(&source)
}

#[cfg(test)]
#[path = "transfer/tests.rs"]
mod tests;
