//! A list cursor and an optional set of marks are independent. Native list
//! state remains authoritative for mouse, keyboard and accessibility clients.
use super::*;
use std::sync::mpsc::TryRecvError;

pub(super) const MARK_MASK: u16 = 180;
pub(super) const UNMARK_MASK: u16 = 181;
pub(super) const INVERT: u16 = 182;
pub(super) const CLEAR: u16 = 183;
pub(super) const FAST_FIND: u16 = 184;

#[derive(Default)]
pub(super) struct State {
    pending: Position,
    before_search: Option<Position>,
    totals: RefCell<Totals>,
    pub(super) fast_find: bool,
    pub(super) no_match: bool,
    fast_origin: usize,
    fast_reply: Option<catalog::Reply<Option<usize>>>,
    accept_match: bool,
}

#[derive(Default)]
struct Totals {
    ranges: Vec<(usize, usize)>,
    pending: Option<catalog::Reply<(u64, usize)>>,
    value: Option<(u64, usize)>,
}

#[derive(Default)]
struct Position {
    cursor: Option<PathBuf>,
    next: Option<PathBuf>,
    previous: Option<PathBuf>,
    rank: usize,
    marks: Vec<PathBuf>,
    top: Option<PathBuf>,
    top_rank: usize,
}

impl State {
    pub(super) fn focus_created(&mut self, path: PathBuf, commander: bool) {
        if !commander {
            self.pending.marks = vec![path.clone()];
        }
        self.pending.cursor = Some(path);
    }
}

fn cursor(list: HWND, row: usize) {
    ui::set_state(list, row as isize, LVIS_FOCUSED, LVIS_FOCUSED);
    ui::send(list, LVM_SETSELECTIONMARK, 0, row as isize);
    ui::send(list, LVM_ENSUREVISIBLE, row, 0);
}

fn toggle(list: HWND, index: usize) {
    let prev = ui::send(list, LVM_GETITEMSTATE, index, LVIS_SELECTED as isize);
    ui::set_state(
        list,
        index as isize,
        LVIS_SELECTED,
        prev as u32 ^ LVIS_SELECTED,
    );
}

fn extend(list: HWND, a: usize, b: usize, first: usize) {
    for i in a.min(b).max(first)..=a.max(b) {
        ui::set_state(list, i as isize, LVIS_SELECTED, LVIS_SELECTED);
    }
}

/// Register again to change mode. No app pointer lives in the subclass.
pub(super) fn install(list: HWND, commander: bool) {
    unsafe {
        SetWindowSubclass(list, Some(pointer_proc), 2, usize::from(commander));
    }
}

unsafe extern "system" fn pointer_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    commander: usize,
) -> LRESULT {
    if commander != 0
        && matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK)
        && let Some((p, LIST)) = pane_id(unsafe { GetDlgCtrlID(h) } as u16)
    {
        let mut hit = LVHITTESTINFO {
            pt: POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            },
            ..Default::default()
        };
        let index = ui::send(h, LVM_SUBITEMHITTEST, 0, &mut hit as *mut _ as isize);
        ui::focus(h);
        if let Ok(index) = usize::try_from(index) {
            // The navigation row can be focused and opened but never marked.
            let first = display(|d| usize::from(d.listings[p].has_parent));
            let gutter = hit.pt.x < unsafe { GetDpiForWindow(h) } as i32 * 24 / 96;
            if msg == WM_LBUTTONDBLCLK {
                if !gutter {
                    enqueue(Input::Open(p, index));
                }
            } else {
                let anchor = ui::send(h, LVM_GETSELECTIONMARK, 0, 0);
                let shift = key_down(VK_SHIFT) && anchor >= 0;
                if shift {
                    extend(h, anchor as usize, index, first);
                } else if index >= first && (gutter || key_down(VK_CONTROL)) {
                    toggle(h, index);
                }
                cursor(h, index);
                if shift {
                    ui::send(h, LVM_SETSELECTIONMARK, 0, anchor);
                }
            }
        }
        return 0;
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

impl App {
    pub(super) fn set_folder_position(&mut self, p: usize, reveal: Option<PathBuf>) {
        let pane = &mut self.panes[p];
        pane.nav = State::default();
        pane.search_open = false;
        if let Some(path) = reveal {
            if !self.commander {
                pane.nav.pending.marks.push(path.clone());
            }
            pane.nav.pending.cursor = Some(path);
        }
        search_cue(pane);
    }

    pub(super) fn action_count(&self, p: usize) -> usize {
        let pane = &self.panes[p];
        if pane.listing {
            return 0;
        }
        let has_parent = display(|d| d.listings[p].has_parent);
        let count = ui::selected_entry_count(pane.list, has_parent);
        if count == 0 && self.commander {
            return usize::from(
                ui::focused_row(pane.list).is_some_and(|row| row > 0 || !has_parent),
            );
        }
        count
    }

    pub(super) fn action_paths(&self, p: usize) -> Result<Vec<PathBuf>, String> {
        if self.panes[p].listing {
            return Ok(vec![]);
        }
        let marks = self.paths(p)?;
        if self.commander
            && marks.is_empty()
            && let Some(row) = ui::focused_row(self.panes[p].list)
            && let Some(index) = display(|d| d.listings[p].catalog_index(row))
        {
            return display(|d| d.listings[p].catalog.paths_for_ranges(&[(index, index)]));
        }
        Ok(marks)
    }

    /// Only actual marks count in summaries. The worker totals snapshot
    /// metadata, never opens selected files and never sizes directory trees.
    pub(super) fn mark_stats(&self, p: usize) -> Option<(u64, usize)> {
        let pane = &self.panes[p];
        let ranges = ui::selected_entry_ranges(pane.list, display(|d| d.listings[p].has_parent));
        let mut totals = pane.nav.totals.borrow_mut();
        if totals.ranges != ranges {
            totals.value = None;
            totals.pending = (!ranges.is_empty())
                .then(|| display(|d| d.listings[p].catalog.selected_totals(ranges.clone())));
            totals.ranges = ranges;
        }
        totals.value
    }

    pub(super) fn restore_cursor(&mut self, p: usize, path: PathBuf) {
        self.panes[p].nav.pending = Position {
            cursor: Some(path),
            ..Default::default()
        };
    }

    pub(super) fn reveal_after_scan(&mut self, p: usize, path: PathBuf) {
        self.panes[p].nav.pending.cursor = Some(path);
    }

    pub(super) fn remember_position(&mut self, p: usize) {
        let pane = &self.panes[p];
        if pane.listing {
            return;
        }
        let list = pane.list;
        let rank = ui::focused_row(list).unwrap_or(0);
        let top_rank = ui::send(list, LVM_GETTOPINDEX, 0, 0).max(0) as usize;
        let path = |row| {
            display(|d| {
                let listing = &d.listings[p];
                Some(
                    listing
                        .catalog
                        .entry_for_action(listing.catalog_index(row)?)
                        .ok()??
                        .path,
                )
            })
        };
        self.panes[p].nav.pending = Position {
            cursor: path(rank),
            next: path(rank + 1),
            previous: rank.checked_sub(1).and_then(path),
            rank,
            marks: self.paths(p).unwrap_or_default(),
            top: path(top_rank),
            top_rank,
        };
    }

    pub(super) fn start_scan(&mut self, p: usize) {
        let nav = &mut self.panes[p].nav;
        nav.totals = RefCell::default();
        nav.fast_reply = None;
        nav.accept_match = false;
        nav.no_match = false;
    }

    pub(super) fn restore_position(&mut self, p: usize, len: usize, has_parent: bool) {
        let pane = &mut self.panes[p];
        let saved = std::mem::take(&mut pane.nav.pending);
        let list = pane.list;
        let count = len + usize::from(has_parent);
        if count == 0 {
            return;
        }
        let offset = usize::from(has_parent);
        let locate = |path: Option<PathBuf>, fallback: usize| {
            path.and_then(|path| display(|d| d.listings[p].catalog.index_of(&path)))
                .map_or_else(|| fallback.min(count - 1), |i| i + offset)
        };
        let indices = display(|d| d.listings[p].catalog.indices_for_paths(saved.marks));
        if !indices.is_empty() && indices.len() == len {
            ui::select_all_entries(list, has_parent);
        } else {
            for index in indices {
                ui::set_state(
                    list,
                    (index + offset) as isize,
                    LVIS_SELECTED,
                    LVIS_SELECTED,
                );
            }
        }
        // Restore the viewport independently, then ensure the cursor is still
        // visible if sorting or deletion moved it outside the old page.
        let top = locate(saved.top, saved.top_rank);
        let current_top = ui::send(list, LVM_GETTOPINDEX, 0, 0).max(0);
        if current_top as usize != top {
            let mut bounds = RECT::default();
            if ui::send(list, LVM_GETITEMRECT, 0, &mut bounds as *mut _ as isize) != 0 {
                let dy = (top as isize - current_top) * (bounds.bottom - bounds.top) as isize;
                ui::send(list, LVM_SCROLL, 0, dy);
            }
        }
        // Deletions on both sides of the cursor can also shift its rank.
        // Prefer the old neighbors over an unrelated row at that rank.
        let target = if let Some(current) = saved.cursor {
            [Some(current), saved.next, saved.previous]
                .into_iter()
                .flatten()
                .find_map(|path| display(|d| d.listings[p].catalog.index_of(&path)))
                .map_or_else(|| saved.rank.min(count - 1), |i| i + offset)
        } else {
            saved.rank.min(count - 1)
        };
        cursor(list, target);
    }

    pub(super) fn commander_key(&mut self, key: u16, shift: bool) -> bool {
        let p = self.active;
        let list = self.panes[p].list;
        let total = ui::send(list, LVM_GETITEMCOUNT, 0, 0) as usize;
        if total == 0 {
            return false;
        }
        let here = ui::focused_row(list).unwrap_or_default();
        let first = display(|d| usize::from(d.listings[p].has_parent));
        let page = ui::send(list, LVM_GETCOUNTPERPAGE, 0, 0).max(1) as usize;
        let next = match key {
            VK_UP => here.saturating_sub(1),
            VK_DOWN => here + 1,
            VK_HOME => 0,
            VK_END => total - 1,
            VK_PRIOR => here.saturating_sub(page),
            VK_NEXT => here + page,
            VK_INSERT | VK_SPACE if !shift => {
                if here >= first {
                    toggle(list, here);
                }
                here + usize::from(key == VK_INSERT)
            }
            _ => return false,
        }
        .min(total - 1);
        if shift {
            extend(list, here, next, first);
        }
        cursor(list, next);
        self.update_labels();
        true
    }

    pub(super) fn change_marks(&mut self, id: u16) {
        let p = self.active;
        let pane = &self.panes[p];
        if pane.listing {
            return;
        }
        let list = pane.list;
        let first = display(|d| usize::from(d.listings[p].has_parent));
        match id {
            CLEAR => ui::set_state(list, -1, LVIS_SELECTED, 0),
            INVERT => {
                let end = ui::send(list, LVM_GETITEMCOUNT, 0, 0) as usize;
                for i in first..end {
                    toggle(list, i);
                }
            }
            MARK_MASK | UNMARK_MASK => {
                let add = id == MARK_MASK;
                let title = if add { "Mark files" } else { "Unmark files" };
                let Some(mask) = shell::ask_name(
                    self.hwnd as isize,
                    title,
                    "Filename mask (* for any text, ? for one character)",
                    "*",
                ) else {
                    return;
                };
                match display(|d| {
                    d.listings[p]
                        .catalog
                        .matching_files(&mask.to_string_lossy())
                }) {
                    Ok(matches) => {
                        if matches.is_empty() {
                            self.say("No files match that mask.");
                        }
                        for i in matches {
                            ui::set_state(
                                list,
                                (i + first) as isize,
                                LVIS_SELECTED,
                                if add { LVIS_SELECTED } else { 0 },
                            );
                        }
                    }
                    Err(error) => self.error(title, error),
                }
            }
            _ => return,
        }
        ui::focus(list);
        self.update_labels();
    }
}

fn search_cue(pane: &Pane) {
    let (label, hint) = if pane.nav.fast_find {
        ("Next", "Fast find · Starts with")
    } else {
        ("Find", "Search this folder and subfolders")
    };
    ui::text(pane.find, label);
    ui::send(
        pane.query_edit,
        EM_SETCUEBANNER,
        1,
        ui::wide(hint).as_ptr() as isize,
    );
}

impl App {
    pub(super) fn show_search(&mut self, p: usize, fast: bool) {
        self.activate(p);
        let pane = &mut self.panes[p];
        let edit = pane.query_edit;
        if pane.nav.fast_find != fast {
            pane.nav.fast_find = fast;
            pane.nav.fast_reply = None;
            pane.nav.accept_match = false;
            pane.nav.no_match = false;
            pane.nav.fast_origin = ui::focused_row(pane.list).unwrap_or(0);
            ui::text(
                edit,
                if fast {
                    ""
                } else {
                    pane.query.as_deref().unwrap_or("")
                },
            );
        }
        pane.search_open = true;
        search_cue(pane);
        self.layout();
        self.update_labels();
        ui::focus(edit);
        ui::send(edit, EM_SETSEL, 0, -1);
    }

    pub(super) fn finish_fast_find(&mut self, p: usize, cancel: bool) {
        let pane = &mut self.panes[p];
        if cancel {
            cursor(pane.list, pane.nav.fast_origin);
        }
        pane.nav.fast_find = false;
        pane.nav.no_match = false;
        pane.nav.fast_reply = None;
        pane.nav.accept_match = false;
        pane.search_open = pane.query.is_some();
        ui::text(pane.query_edit, pane.query.as_deref().unwrap_or(""));
        search_cue(pane);
        if unsafe { GetFocus() } == pane.query_edit {
            pane.focus_list();
        }
        self.layout();
        self.update_labels();
    }

    /// Escape before a search is a no-op on the list. Leaving actual results
    /// restores the original folder context, including marks and viewport.
    pub(super) fn cancel_search(&mut self, p: usize) {
        if self.panes[p].nav.fast_find {
            return self.finish_fast_find(p, true);
        }
        let pane = &mut self.panes[p];
        pane.search_open = false;
        ui::text(pane.query_edit, "");
        if pane.query.take().is_some() {
            pane.nav.pending = pane.nav.before_search.take().unwrap_or_default();
            self.scan(p, false);
        }
        self.panes[p].focus_list();
        self.layout();
        self.update_labels();
    }

    pub(super) fn search(&mut self, p: usize) {
        self.activate(p);
        if self.panes[p].nav.fast_find {
            self.fast_lookup(p, 1);
            ui::focus(self.panes[p].query_edit);
            return;
        }
        let query = ui::value(self.panes[p].query_edit)
            .to_string_lossy()
            .trim()
            .to_owned();
        if query.is_empty() {
            if !self.panes[p].search_open {
                self.show_search(p, false);
            } else {
                self.cancel_search(p);
            }
            return;
        }
        if self.panes[p].query.is_none() {
            self.remember_position(p);
            let nav = &mut self.panes[p].nav;
            nav.before_search = Some(std::mem::take(&mut nav.pending));
        }
        let pane = &mut self.panes[p];
        pane.query = Some(query);
        pane.search_open = true;
        pane.nav.pending = Position::default();
        self.scan(p, false);
        self.panes[p].focus_list();
        self.layout();
    }

    /// Let TranslateMessage supply characters in the user's layout. Preserve
    /// AltGr, Alt+Space, the menu mnemonics and the Alt+P shell shortcut.
    pub(super) fn fast_find_char(&mut self, m: &MSG) -> bool {
        if key_down(VK_CONTROL) || !(0x21..=0xffff).contains(&m.wParam) {
            return false;
        }
        let focus = unsafe { GetFocus() };
        let Some((p, kind)) = pane_id(unsafe { GetDlgCtrlID(focus) } as u16) else {
            return false;
        };
        if kind == LIST && m.hwnd == focus {
            if m.wParam <= 0x7f && b"fevghpo".contains(&(m.wParam as u8).to_ascii_lowercase()) {
                return false;
            }
            self.show_search(p, true);
        } else if kind != QUERY || !self.panes[p].nav.fast_find {
            return false;
        }
        ui::send(self.panes[p].query_edit, WM_CHAR, m.wParam, m.lParam);
        true
    }

    pub(super) fn fast_lookup(&mut self, p: usize, step: i32) {
        let pane = &mut self.panes[p];
        let prefix = ui::value(pane.query_edit);
        pane.nav.no_match = false;
        pane.nav.accept_match = false;
        pane.nav.fast_reply = None;
        if pane.listing {
            return;
        }
        if prefix.is_empty() {
            cursor(pane.list, pane.nav.fast_origin);
            self.update_labels();
            return;
        }
        let row = ui::focused_row(pane.list).unwrap_or(0);
        pane.nav.fast_reply = Some(display(|d| {
            let listing = &d.listings[p];
            let count = listing.catalog.len();
            let index = listing.catalog_index(row);
            let start = match (index, step) {
                (Some(i), 1) if i + 1 < count => i + 1,
                (Some(i), -1) if i > 0 => i - 1,
                (_, -1) => count.saturating_sub(1),
                _ => 0,
            };
            listing
                .catalog
                .find_prefix(&prefix.to_string_lossy(), start, step < 0)
        }));
    }

    pub(super) fn fast_key(&mut self, p: usize, key: u16, ctrl: bool, shift: bool) -> bool {
        match key {
            VK_UP | VK_DOWN | VK_RETURN if key != VK_RETURN || ctrl => {
                self.fast_lookup(p, if key == VK_UP || shift { -1 } else { 1 });
            }
            VK_RETURN => {
                if self.panes[p].nav.fast_reply.is_some() {
                    self.panes[p].nav.accept_match = true;
                } else if !self.panes[p].nav.no_match {
                    self.finish_fast_find(p, false);
                }
            }
            VK_ESCAPE => self.finish_fast_find(p, true),
            _ => return false,
        }
        true
    }

    pub(super) fn poll_navigation(&mut self, p: usize) {
        let pane = &mut self.panes[p];
        let mut changed = false;
        let totals = pane.nav.totals.get_mut();
        if let Some(reply) = &totals.pending
            && let result @ (Ok(_) | Err(TryRecvError::Disconnected)) = reply.try_recv()
        {
            totals.value = result.ok().and_then(Result::ok);
            totals.pending = None;
            changed = true;
        }
        if let Some(reply) = &pane.nav.fast_reply
            && let result @ (Ok(_) | Err(TryRecvError::Disconnected)) = reply.try_recv()
        {
            pane.nav.fast_reply = None;
            if let Ok(Ok(Some(index))) = result {
                cursor(pane.list, display(|d| d.listings[p].list_index(index)));
                if pane.nav.accept_match && unsafe { GetFocus() } == pane.query_edit {
                    return self.finish_fast_find(p, false);
                }
            } else {
                pane.nav.no_match = true;
            }
            changed = true;
        }
        if changed {
            self.update_labels();
        }
    }
}
