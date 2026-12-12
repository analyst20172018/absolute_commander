//! Workspace preferences are local to the Windows profile. Only an ordinary
//! launch restores locations. CLI paths always take priority over saved paths.
use super::*;
use rusqlite::{Connection, params};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::sync::mpsc;

const LIGHT: u16 = 164;
const DARK: u16 = 165;
const BLUE: u16 = 166;
const COMPACT: u16 = 167;
const MONO: u16 = 168;
const COMMANDER: u16 = 169;
const DATE: u16 = 170;
const SIZE: u16 = 171;
const REMEMBER: u16 = 172;
const BALANCE: u16 = 173;
const TEXT_UP: u16 = 174;
const TEXT_DOWN: u16 = 175;
pub(super) const DRAG: u16 = 176;
pub(super) const HIDE_BAR: u16 = 177;
const RESTORE_DEFAULTS: u16 = 178;
const CYCLE: u16 = 179;
const MAX_PAIRS: usize = 10;

#[cfg(test)]
mod tests;

// Use the same mapping for a button's visible caption and its click action.
pub(super) fn key_action(modifiers: u8, index: usize) -> (u16, &'static str) {
    match (modifiers, index) {
        (1, 5) => (RENAME, "F6 Rename"),
        (2, 0) => (CHOOSE_LEFT_DRIVE, "F1 Left drive"),
        (2, 1) => (CHOOSE_RIGHT_DRIVE, "F2 Right drive"),
        (3, 5) => (CYCLE, "F6 Transfers"),
        _ => (KEY_IDS[index], KEY_LABELS[index]),
    }
}

pub(super) fn options() -> Vec<(u16, &'static str)> {
    vec![
        (LIGHT, "Light workspace"),
        (DARK, "Dark workspace"),
        (BLUE, "Blue accent instead of teal"),
        (COMPACT, "Compact rows"),
        (MONO, "Monospaced filenames"),
        (TEXT_UP, "Larger filenames"),
        (TEXT_DOWN, "Smaller filenames"),
        (COMMANDER, "Commander selection"),
        (SIZE, "Size in active pane"),
        (DATE, "Modified in active pane"),
        (BALANCE, "Equal pane widths\tCtrl+Num 5"),
        (HIDE_BAR, "Hide function keys\tCtrl+B"),
        (REMEMBER, "Restore workspace on launch"),
        (RESTORE_DEFAULTS, "Reset appearance"),
    ]
}

#[derive(Default, Clone)]
struct Location {
    path: PathBuf,
    cursor: Option<PathBuf>,
    sort: SortKey,
    descending: bool,
    columns: u8,
}

#[derive(Clone, Debug, PartialEq)]
struct Pair {
    paths: [PathBuf; 2],
    pinned: bool,
    uses: u32,
}

pub(super) struct Preferences {
    pub dark: bool,
    pub blue: bool,
    pub compact: bool,
    pub mono: bool,
    pub text: i32,
    pub hide_bar: bool,
    remember: bool,
    pairs: Vec<Pair>,
    last: [Location; 2],
    db: Option<PathBuf>,
    free_space: [FreeSpace; 2],
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            dark: false,
            blue: false,
            compact: true,
            mono: false,
            text: BODY_FONT_SIZE,
            hide_bar: false,
            remember: true,
            pairs: Vec::new(),
            last: std::array::from_fn(|_| Location {
                columns: 3,
                ..Default::default()
            }),
            db: None,
            free_space: Default::default(),
        }
    }
}

fn encode(p: &Path) -> Vec<u8> {
    p.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}
fn decode(bytes: Vec<u8>) -> PathBuf {
    let (units, remainder) = bytes.as_chunks::<2>();
    let wide: Vec<_> = units.iter().copied().map(u16::from_le_bytes).collect();
    if !remainder.is_empty() || wide.contains(&0) {
        return PathBuf::new();
    }
    PathBuf::from(OsString::from_wide(&wide))
}
fn open_store(path: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(Duration::from_millis(250))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS options (id INTEGER PRIMARY KEY, dark,blue,compact,mono,text_size,commander,split,active,remember,hide_bar);
        CREATE TABLE IF NOT EXISTS panes(side INTEGER PRIMARY KEY, path BLOB,cursor BLOB,sort,descending,columns);
        CREATE TABLE IF NOT EXISTS pairs(position INTEGER PRIMARY KEY, lhs BLOB,rhs BLOB,pinned,uses);")?;
    Ok(db)
}

impl App {
    fn load_workspace(&mut self, db: &Connection) -> rusqlite::Result<()> {
        use rusqlite::OptionalExtension;
        let s = &mut self.preferences;
        db.query_row("SELECT dark,blue,compact,mono,text_size,commander,split,active,remember,hide_bar FROM options WHERE id=1",[],|r|{
            s.dark=r.get(0)?;s.blue=r.get(1)?;s.compact=r.get(2)?;s.mono=r.get(3)?;
            s.text=r.get::<_,i32>(4)?.clamp(13,21);self.commander=r.get(5)?;
            self.split=r.get::<_,i32>(6)?.clamp(15,85);
            self.active=r.get::<_,usize>(7)?.min(1);s.remember=r.get(8)?;s.hide_bar=r.get(9)?;
            Ok(())
        }).optional()?;
        for (i, p) in s.last.iter_mut().enumerate() {
            db.query_row(
                "SELECT path,cursor,sort,descending,columns FROM panes WHERE side=?1",
                [i],
                |r| {
                    p.path = decode(r.get(0)?);
                    p.cursor = r
                        .get::<_, Option<Vec<u8>>>(1)?
                        .map(decode)
                        .filter(|c| c.parent() == Some(&p.path));
                    p.sort = match r.get::<_, i32>(2)? {
                        1 => SortKey::Modified,
                        2 => SortKey::Size,
                        _ => SortKey::Name,
                    };
                    p.descending = r.get(3)?;
                    p.columns = r.get::<_, u8>(4)? & 3;
                    Ok(())
                },
            )
            .optional()?;
        }
        let mut pairs =
            db.prepare("SELECT lhs,rhs,pinned,uses FROM pairs ORDER BY position LIMIT 10")?;
        s.pairs = pairs
            .query_map([], |r| {
                Ok(Pair {
                    paths: [decode(r.get(0)?), decode(r.get(1)?)],
                    pinned: r.get(2)?,
                    uses: r.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    pub(super) fn start_workspace(&mut self, mut args: impl Iterator<Item = PathBuf>) {
        #[cfg(not(test))]
        if let Some(local) = std::env::var_os("LOCALAPPDATA").filter(|p| !p.is_empty()) {
            self.preferences.db = Some(
                PathBuf::from(local)
                    .join("Absolute Commander")
                    .join("workspace.sqlite3"),
            );
            if let Some(path) = &self.preferences.db
                && path.is_file()
                && let Ok(db) = open_store(path)
            {
                let _ = self.load_workspace(&db);
            }
        }
        let left = args.next();
        let right = args.next().or_else(|| left.clone());
        let restore = left.is_none() && self.preferences.remember;
        if !restore {
            self.active = 0;
        }
        let default = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .or_else(|| self.roots.first().cloned())
            .unwrap_or_default();
        for (i, explicit) in [left, right].into_iter().enumerate() {
            let saved = self.preferences.last[i].clone();
            let restoring =
                restore && saved.path.is_absolute() && catalog::validate_local(&saved.path).is_ok();
            self.panes[i].columns = saved.columns;
            if restoring {
                self.panes[i].sort = saved.sort;
                self.panes[i].descending = saved.descending;
            }
            let target = explicit.unwrap_or_else(|| {
                if restoring {
                    saved.path
                } else {
                    default.clone()
                }
            });
            self.open_folder(i, target, false, None);
            if restoring && let Some(path) = saved.cursor {
                self.restore_cursor(i, path);
            }
        }
    }

    fn pair(&self) -> [PathBuf; 2] {
        self.panes_left_to_right().map(|p| p.root.clone())
    }

    fn persist(&self, db: &mut Connection) -> rusqlite::Result<()> {
        let tx = db.transaction()?;
        let s = &self.preferences;
        tx.execute(
            "INSERT OR REPLACE INTO options VALUES(1,?,?,?,?,?,?,?,?,?,?)",
            params![
                s.dark,
                s.blue,
                s.compact,
                s.mono,
                s.text,
                self.commander,
                self.split,
                usize::from(self.active != self.left_pane),
                s.remember,
                s.hide_bar
            ],
        )?;
        for (i, p) in self.panes_left_to_right().into_iter().enumerate() {
            let path = if s.remember {
                encode(&p.root)
            } else {
                Vec::new()
            };
            let cursor = if s.remember && !p.listing && p.query.is_none() {
                ui::focused_row(p.list).and_then(|row| {
                    display(|d| {
                        let listing = &mut d.listings[if i == 0 {
                            self.left_pane
                        } else {
                            1 - self.left_pane
                        }];
                        let index = listing.catalog_index(row)?;
                        listing
                            .catalog
                            .entry_for_action(index)
                            .ok()
                            .flatten()
                            .map(|e| encode(&e.path))
                    })
                })
            } else {
                None
            };
            let sort = match p.sort {
                SortKey::Name => 0,
                SortKey::Modified => 1,
                SortKey::Size => 2,
            };
            tx.execute(
                "INSERT OR REPLACE INTO panes VALUES(?,?,?,?,?,?)",
                params![i, path, cursor, sort, p.descending, p.columns],
            )?;
        }
        tx.execute("DELETE FROM pairs", [])?;
        for (i, pair) in s.pairs.iter().enumerate() {
            tx.execute(
                "INSERT INTO pairs VALUES(?,?,?,?,?)",
                params![
                    i,
                    encode(&pair.paths[0]),
                    encode(&pair.paths[1]),
                    pair.pinned,
                    pair.uses
                ],
            )?;
        }
        tx.commit()
    }

    pub(super) fn save_workspace(&mut self) {
        if self.preferences.remember
            && self.panes.iter().all(|p| !p.listing)
            && display(|d| d.listings.iter().all(|l| l.catalog.error().is_none()))
        {
            let paths = self.pair();
            let pairs = &mut self.preferences.pairs;
            let mut item = pairs
                .iter()
                .position(|p| p.paths == paths)
                .map(|i| pairs.remove(i))
                .unwrap_or(Pair {
                    paths,
                    pinned: false,
                    uses: 0,
                });
            item.uses = item.uses.saturating_add(1);
            pairs.insert(0, item);
            pairs.sort_by_key(|p| std::cmp::Reverse((p.pinned, p.uses)));
            pairs.truncate(MAX_PAIRS);
        }
        if let Some(path) = &self.preferences.db
            && let Some(parent) = path.parent()
        {
            let result = std::fs::create_dir_all(parent)
                .map_err(|e| e.to_string())
                .and_then(|_| {
                    open_store(path)
                        .and_then(|mut db| self.persist(&mut db))
                        .map_err(|e| e.to_string())
                });
            if let Err(e) = result {
                ui::msg(self.hwnd, "Could not save workspace", &e, MB_ICONWARNING);
            }
        }
    }
    pub(super) fn favorites(&mut self) {
        let paths = self.pair();
        let index = self
            .preferences
            .pairs
            .iter()
            .position(|p| p.paths == paths && p.pinned);
        let mut pos = RECT::default();
        let id = unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let command = if index.is_some() {
                "&Unpin this pair"
            } else {
                "&Pin this pair"
            };
            AppendMenuW(menu, MF_STRING, 1, ui::wide(command).as_ptr());
            if !self.preferences.pairs.is_empty() {
                AppendMenuW(menu, MF_SEPARATOR, 0, null());
            }
            for (i, pair) in self.preferences.pairs.iter().enumerate() {
                let [left, right] = &pair.paths;
                let label = format!(
                    "&{}   {}{}   ↔   {}",
                    (i + 1) % 10,
                    if pair.pinned { "★  " } else { "" },
                    left.display().to_string().replace('&', "&&"),
                    right.display().to_string().replace('&', "&&")
                );
                AppendMenuW(menu, MF_STRING, 2 + i, ui::wide(label).as_ptr());
            }
            GetWindowRect(self.panes[self.active].header, &mut pos);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_NONOTIFY,
                pos.left,
                pos.bottom,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(menu);
            id as usize
        };
        let pairs = &mut self.preferences.pairs;
        if id == 1 {
            if let Some(i) = index {
                pairs.remove(i);
            } else {
                if pairs.iter().filter(|p| p.pinned).count() >= MAX_PAIRS {
                    self.say("Unpin a pair to add another.");
                    return;
                }
                pairs.retain(|p| p.paths != paths);
                pairs.insert(
                    0,
                    Pair {
                        paths,
                        pinned: true,
                        uses: 0,
                    },
                );
                pairs.truncate(MAX_PAIRS);
            }
        } else if id >= 2
            && let Some(pair) = pairs.get(id - 2).cloned()
        {
            for path in &pair.paths {
                if !path.is_absolute() || catalog::validate_local(path).is_err() || !path.is_dir() {
                    self.error("Folder pair unavailable", path.display());
                    return;
                }
            }
            for (p, path) in [self.left_pane, 1 - self.left_pane]
                .into_iter()
                .zip(pair.paths)
            {
                if self.panes[p].root != path || self.panes[p].query.is_some() {
                    self.open_folder(p, path, true, None);
                }
            }
        }
        self.panes[self.active].focus_list();
    }
    pub(super) fn set_split(&mut self, value: i32) {
        let percent = value.clamp(15, 85);
        if self.split != percent {
            self.split = percent;
            self.layout()
        }
    }

    pub(super) fn edit_path(&mut self, p: usize) {
        self.activate(p);
        self.panes[p].editing_path = true;
        self.layout();
        let edit = self.panes[p].path_edit;
        ui::focus(edit);
        ui::send(edit, EM_SETSEL, 0, -1);
    }
    pub(super) fn workspace_command(&mut self, id: u16, code: u16) -> bool {
        if let Some((p, c)) = pane_id(id) {
            if c == HEADER && code == BN_CLICKED as u16 {
                self.edit_path(p);
                return true;
            }
            if matches!(c, PATH | GO)
                && matches!(code, x if x==EN_KILLFOCUS as u16||x==BN_KILLFOCUS as u16)
            {
                let pane = &mut self.panes[p];
                let focus = unsafe { GetFocus() };
                if pane.editing_path
                    && focus != pane.path_edit
                    && focus != pane.go
                    && !focus.is_null()
                {
                    pane.editing_path = false;
                    ui::text(pane.path_edit, pane.root.as_os_str());
                    self.layout();
                }
            }
            return false;
        }
        let s = &mut self.preferences;
        let p = &mut self.panes[self.active];
        match id {
            DRAG => self.set_split(i32::from(code)),
            CYCLE => self.cycle_progress(self.hwnd, key_down(VK_SHIFT)),
            QUICK_VIEW => self.toggle_preview(),
            FAVORITES => self.favorites(),
            RESULT_DETAILS | RESULT_REVEAL | RESULT_DISMISS => self.outcome_action(id),
            BALANCE => self.set_split(50),
            LIGHT | DARK | BLUE | COMPACT | MONO | TEXT_UP | TEXT_DOWN | COMMANDER | DATE
            | SIZE | REMEMBER | HIDE_BAR | RESTORE_DEFAULTS => {
                match id {
                    LIGHT | DARK => s.dark = id == DARK,
                    BLUE => s.blue = !s.blue,
                    COMPACT => s.compact = !s.compact,
                    MONO => s.mono = !s.mono,
                    TEXT_UP => s.text = (s.text + 1).min(21),
                    TEXT_DOWN => s.text = (s.text - 1).max(13),
                    COMMANDER => self.commander = !self.commander,
                    DATE => p.columns ^= 1,
                    SIZE => p.columns ^= 2,
                    HIDE_BAR => s.hide_bar = !s.hide_bar,
                    REMEMBER => {
                        s.remember = !s.remember;
                        if !s.remember {
                            s.pairs.retain(|p| p.pinned)
                        }
                    }
                    _ => {
                        s.dark = false;
                        s.compact = true;
                        s.mono = false;
                        s.blue = false;
                        s.hide_bar = false;
                        s.text = BODY_FONT_SIZE;
                        for pane in &mut self.panes {
                            pane.columns = 3;
                        }
                        self.split = 50;
                    }
                }
                self.apply_fonts();
                self.panes[self.active].focus_list();
            }
            _ => return false,
        }
        true
    }
    pub(super) fn check_options(&self) {
        let menu = unsafe { GetMenu(self.hwnd) };
        if menu.is_null() {
            return;
        }
        let s = &self.preferences;
        let cols = self.panes[self.active].columns;
        for (id, on) in [
            (LIGHT, !s.dark),
            (DARK, s.dark),
            (BLUE, s.blue),
            (MONO, s.mono),
            (COMPACT, s.compact),
            (HIDE_BAR, s.hide_bar),
            (COMMANDER, self.commander),
            (DATE, cols & 1 != 0),
            (SIZE, cols & 2 != 0),
            (REMEMBER, s.remember),
            (QUICK_VIEW, self.preview.is_some()),
        ] {
            unsafe {
                CheckMenuItem(
                    menu,
                    id.into(),
                    MF_BYCOMMAND | if on { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
        }
    }

    pub(super) fn update_keybar(&mut self, m: &MSG) {
        if m.message == WM_TIMER {
            self.poll_free_space();
            // A modal dialog or another program may have consumed the key-up.
        } else if !matches!(
            m.message,
            WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
        ) {
            return;
        }
        let modifiers = if key_down(VK_MENU) {
            2
        } else if key_down(VK_CONTROL) {
            3
        } else {
            u8::from(key_down(VK_SHIFT))
        };
        if modifiers == self.modifiers {
            return;
        }
        self.modifiers = modifiers;
        self.update_labels();
    }
    pub(super) fn keybar_labels(&self) {
        for (i, &button) in self.keybar.iter().enumerate() {
            let (_, label) = key_action(self.modifiers, i);
            if ui::value(button) != OsStr::new(label) {
                ui::text(button, label);
            }
        }
    }
    fn poll_free_space(&mut self) {
        for (i, p) in self.panes.iter().enumerate() {
            let space = &mut self.preferences.free_space[i];
            if let Some(label) = space.poll(&p.root) {
                ui::text(p.free, label);
            }
        }
    }
}

#[derive(Default)]
struct FreeSpace {
    path: PathBuf,
    last: Option<Instant>,
    pending: Option<mpsc::Receiver<(PathBuf, String)>>,
}
impl FreeSpace {
    fn poll(&mut self, path: &Path) -> Option<String> {
        use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((root, text)) => {
                    self.pending = None;
                    if root == path {
                        return Some(text);
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return None,
                Err(_) => self.pending = None,
            }
        }
        if self.path == path
            && self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_secs(20))
        {
            return None;
        }
        self.path = path.to_owned();
        self.last = Some(Instant::now());
        let root = path.to_owned();
        let (tx, rx) = mpsc::channel();
        if std::thread::Builder::new()
            .name("pane-space".into())
            .spawn(move || {
                let mut bytes = 0;
                let available = catalog::validate_local(&root).is_ok()
                    && unsafe {
                        GetDiskFreeSpaceExW(
                            ui::wide(&root).as_ptr(),
                            &mut bytes,
                            null_mut(),
                            null_mut(),
                        )
                    } != 0;
                let label = if available {
                    format!("{} free", ui::byte_size(bytes))
                } else {
                    String::new()
                };
                let _ = tx.send((root, label));
            })
            .is_ok()
        {
            self.pending = Some(rx);
        }
        Some(String::new())
    }
}
