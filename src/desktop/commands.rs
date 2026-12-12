use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowAction {
    Open,
    Reveal,
    View,
    Edit,
}

impl App {
    pub(super) fn handle(&mut self, event: Input) {
        match event {
            Input::Size => self.layout(),
            Input::Fonts => self.apply_fonts(),
            Input::Tick => self.tick(),
            Input::Close => self.close(),
            Input::Focus(p) => self.activate(p),
            Input::Selection(p) => {
                ui::invalidate(self.panes[p].list);
                self.update_labels();
                self.sync_preview();
            }
            Input::Open(p, index) => {
                self.activate(p);
                self.open_row(p, index, RowAction::Open);
            }
            Input::Sort(p, c) => {
                self.activate(p);
                if let Some(s) = [SortKey::Name, SortKey::Modified, SortKey::Size].get(c) {
                    self.sort(*s);
                }
            }
            Input::Context(p) => {
                self.activate(p);
                self.context();
            }
            Input::Progress(hwnd, cmd) => self.progress_command(hwnd, cmd),
            Input::Command(id, code) => self.command(id, code),
            Input::KeyButton(index) => self.command(
                workspace::key_action(self.modifiers, index).0,
                BN_CLICKED as u16,
            ),
        }
    }
    pub(super) fn activate(&mut self, p: usize) {
        if self.active != p {
            self.active = p;
            self.sync_preview();
            self.update_path_fonts();
            self.update_labels();
        }
    }
    pub(super) fn navigate(
        &mut self,
        p: usize,
        mut target: PathBuf,
        history: bool,
        reveal: Option<PathBuf>,
    ) -> bool {
        if target.is_relative() {
            target = self.panes[p].root.join(target);
        }
        let valid = catalog::validate_local(&target)
            .and_then(|_| std::fs::metadata(&target).map_err(|e| e.to_string()))
            .and_then(|m| {
                if m.is_dir() {
                    Ok(())
                } else {
                    Err("Choose a folder for this location.".into())
                }
            });
        if let Err(e) = valid {
            self.error("Cannot open folder", e);
            return false;
        }
        self.open_folder(p, target, history, reveal);
        if p == self.active {
            self.panes[p].focus_list();
        }
        true
    }

    fn show_folder(&mut self, p: usize, target: PathBuf) -> bool {
        (self.panes[p].root == target && self.panes[p].query.is_none())
            || self.navigate(p, target, true, None)
    }

    pub(super) fn open_folder(
        &mut self,
        p: usize,
        target: PathBuf,
        history: bool,
        reveal: Option<PathBuf>,
    ) {
        let pane = &mut self.panes[p];
        if history && !pane.root.as_os_str().is_empty() && pane.root != target {
            pane.history.push(pane.root.clone());
        }
        pane.root = target;
        pane.query = None;
        ui::text(pane.path_edit, pane.root.as_os_str());
        ui::text(pane.query_edit, "");
        self.set_folder_position(p, reveal);
        self.scan(p, false);
        self.layout();
    }
    pub(super) fn paths(&self, p: usize) -> Result<Vec<PathBuf>, String> {
        let has_parent = display(|d| d.listings[p].has_parent);
        let ranges = ui::selected_entry_ranges(self.panes[p].list, has_parent);
        if ranges.is_empty() {
            return Ok(vec![]);
        }
        display(|d| d.listings[p].catalog.paths_for_ranges(&ranges))
    }
    pub(super) fn scan(&mut self, p: usize, keep: bool) {
        if keep {
            self.remember_position(p);
        }
        self.start_scan(p);
        let pane = &mut self.panes[p];
        pane.listing = true;
        if unsafe { GetFocus() } == pane.list {
            pane.focus_list();
        }
        ui::sort_indicator(
            pane.list,
            match pane.sort {
                SortKey::Name => 0,
                SortKey::Modified => 1,
                SortKey::Size => 2,
            },
            pane.descending,
        );
        ui::enable(pane.list, false);
        // Clear all native state before a new ordering reuses the same row numbers.
        ui::set_state(pane.list, -1, LVIS_SELECTED | LVIS_FOCUSED, 0);
        ui::count(pane.list, 0);
        display(|d| d.listings[p].start(pane));
        self.update_labels();
    }
    pub(super) fn refresh_all(&mut self) {
        for p in 0..self.panes.len() {
            self.scan(p, true);
        }
    }
    fn sort(&mut self, key: SortKey) {
        let pane = &mut self.panes[self.active];
        pane.descending = if pane.sort == key {
            !pane.descending
        } else {
            false
        };
        pane.sort = key;
        let s = match key {
            SortKey::Name => "name",
            SortKey::Size => "size",
            SortKey::Modified => "modification date",
        };
        let direction = if pane.descending {
            "descending"
        } else {
            "ascending"
        };
        self.say(format!("Sorted by {s}, {direction}"));
        self.scan(self.active, true);
    }
    fn choose(&mut self, p: usize) {
        match shell::choose_folder(self.hwnd as isize, &self.panes[p].root) {
            Ok(Some((path, _))) => {
                self.navigate(p, path, true, None);
            }
            Ok(None) => {}
            Err(e) => self.error("Choose folder", e),
        }
    }
    fn choose_drive(&mut self, p: usize) {
        let pane = &self.panes[p];
        match drive_picker::choose(self.hwnd, pane.path_edit, &pane.root) {
            Ok(Some(root)) => {
                if self.show_folder(p, root) {
                    self.activate(p);
                    self.panes[p].focus_list();
                }
            }
            Ok(None) => {}
            Err(error) => self.error("Choose drive", error),
        }
    }
    fn active_row(&self) -> Option<usize> {
        let pane = &self.panes[self.active];
        if pane.listing {
            return None;
        }
        let list = pane.list;
        ui::focused_row(list).or_else(|| ui::chosen(list))
    }
    fn open_selected(&mut self, action: RowAction) {
        let p = self.active;
        if let Some(i) = self.active_row() {
            self.open_row(p, i, action);
        }
    }
    fn go_up(&mut self, p: usize) {
        let current = &self.panes[p].root;
        if let Some(parent) = current.parent() {
            let name = catalog::folder_name_on_disk(current);
            let reveal = name
                .as_deref()
                .or_else(|| current.file_name())
                .map(|n| parent.join(n));
            self.navigate(p, parent.to_owned(), true, reveal);
        }
    }
    fn open_row(&mut self, p: usize, i: usize, action: RowAction) {
        let Some(index) = display(|d| d.listings[p].catalog_index(i)) else {
            if action == RowAction::Open {
                self.go_up(p);
            }
            return;
        };
        let row = match display(|d| d.listings[p].catalog.entry_for_action(index)) {
            Ok(Some(row)) => row,
            Ok(None) => return,
            Err(error) => {
                self.error("Open item", error);
                return;
            }
        };
        if action != RowAction::Reveal && row.is_reparse {
            self.error(
                "Open item",
                "This link or online-only item is outside the local workspace.",
            );
            return;
        }
        let owner = self.hwnd as isize;
        let (title, result) = match action {
            RowAction::Reveal => {
                if let Some(parent) = row.path.parent() {
                    self.navigate(p, parent.into(), true, Some(row.path.clone()));
                }
                return;
            }
            RowAction::Open if row.is_dir => {
                self.navigate(p, row.path, true, None);
                return;
            }
            _ if row.is_dir => {
                self.say("Choose a file to view or edit.");
                return;
            }
            RowAction::View => ("View file", shell::view(owner, &row.path)),
            RowAction::Edit => ("Edit file", shell::edit(owner, &row.path)),
            RowAction::Open => ("Open file", shell::open(owner, &row.path)),
        };
        if let Err(e) = result {
            self.error(title, e);
        }
    }
    fn selected_or_notice(&mut self) -> Option<Vec<PathBuf>> {
        match self.action_paths(self.active) {
            Ok(v) if !v.is_empty() => Some(v),
            Ok(_) => {
                self.say("Select at least one file or folder.");
                None
            }
            Err(e) => {
                self.error("Selection unavailable", e);
                None
            }
        }
    }
    fn clipboard(&mut self, cut: bool) {
        if let Some(paths) = self.selected_or_notice() {
            match shell::set_file_clipboard(&paths, cut) {
                Ok(()) => self.say(format!(
                    "{} items on the clipboard · {}",
                    paths.len(),
                    if cut { "Cut" } else { "Copy" }
                )),
                Err(e) => self.error("File clipboard", e),
            }
        }
    }
    fn transfer(&mut self, action: Action, paste: bool) {
        if self.deletion.is_some() {
            self.say(
                "Deletion is in progress. Wait for it to finish or stop it in the progress window.",
            );
            return;
        }
        let mut clip = None;
        let (sources, target, kind) = if paste {
            let data = match shell::read_file_clipboard() {
                Ok(c) => c,
                Err(e) => {
                    self.error("Paste files", e);
                    return;
                }
            };
            let target = if self.panes[self.active].query.is_some() {
                match shell::choose_folder(self.hwnd as isize, &self.panes[self.active].root) {
                    Ok(Some((path, BrowseAccess::FileOperations))) => path,
                    Ok(Some((_, BrowseAccess::BrowseOnly))) => {
                        self.say(
                            "That folder is browse only. Choose a writable folder to paste into.",
                        );
                        return;
                    }
                    Ok(None) => return,
                    Err(e) => {
                        self.error("Choose paste destination", e);
                        return;
                    }
                }
            } else {
                self.panes[self.active].root.clone()
            };
            let kind = if data.cut { Action::Move } else { Action::Copy };
            let paths = data.paths.clone();
            clip = Some(data);
            (paths, target, kind)
        } else {
            let Some(paths) = self.selected_or_notice() else {
                return;
            };
            let other = &self.panes[1 - self.active];
            (paths, other.root.clone(), action)
        };
        if sources.is_empty() {
            return;
        }
        self.start_transfer(kind, sources, target, clip);
    }
    fn can_mutate(&mut self) -> bool {
        if self.deletion.is_some() || self.transfers.values().any(transfers::Transfer::busy) {
            self.say("A file operation is running. Wait for it to finish or stop it in the progress window.");
            false
        } else {
            true
        }
    }
    fn name_action(&mut self, rename: bool) {
        if !self.can_mutate() {
            return;
        }
        let p = self.active;
        let target = if rename {
            let Some(v) = self.selected_or_notice() else {
                return;
            };
            if v.len() != 1 {
                self.say("Select one item to rename.");
                return;
            }
            v[0].clone()
        } else {
            self.panes[p].root.clone()
        };
        let title = if rename { "Rename item" } else { "New folder" };
        let label = if rename {
            format!("Name in {}", target.parent().unwrap_or(&target).display())
        } else {
            format!("Folder name in {}", target.display())
        };
        let mut initial = if rename {
            target.file_name().unwrap_or_default().to_owned()
        } else {
            OsString::from("New folder")
        };
        while let Some(name) = shell::ask_name(
            self.hwnd as isize,
            title,
            &label,
            &initial.to_string_lossy(),
        ) {
            let result = {
                let Some(_guard) = crate::transfer::try_mutation_guard() else {
                    self.say("Another file operation is finishing. Try the name change again.");
                    return;
                };
                if rename {
                    shell::rename(&target, &name)
                } else {
                    shell::create_folder(&target, &name)
                }
            };
            match result {
                Ok(path) => {
                    self.say(format!(
                        "{} {}",
                        if rename { "Renamed to" } else { "Created" },
                        path.display()
                    ));
                    self.refresh_all();
                    self.panes[p].nav.focus_created(path, self.commander);
                    break;
                }
                Err(e) => {
                    self.error(title, e);
                    initial = name;
                }
            }
        }
        self.panes[p].focus_list();
    }
    fn delete_selected(&mut self, mode: deletion::Mode) {
        if !self.can_mutate() {
            return;
        }
        let Some(paths) = self.selected_or_notice() else {
            return;
        };
        match deletion::Deletion::start(self.hwnd, paths, mode) {
            Ok(job) => {
                self.deletion = Some(job);
                self.say("Deletion in progress…");
            }
            Err(error) => self.error("Could not start deletion", error),
        }
    }
    fn close(&mut self) {
        if let Some(job) = &self.deletion {
            job.activate();
            self.say("Wait for deletion to finish or choose Stop before closing the workspace.");
            return;
        }
        let active = self.transfers.values().any(transfers::Transfer::can_stop);
        if active {
            let answer = ui::msg(
                self.hwnd,
                "Close Absolute Commander?",
                "Stop outstanding transfers and close? Completed files will remain in place.",
                MB_YESNO | MB_DEFBUTTON2 | MB_ICONQUESTION,
            );
            if answer != IDYES {
                return;
            }
            for &job in self.transfers.keys() {
                self.engine.stop(job);
            }
        }
        self.save_workspace();
        self.closing = true;
        self.names.clear();
        self.transfers.clear();
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
    fn location_allows_command(&self, id: u16) -> bool {
        let can_change = |pane: usize| {
            display(|d| d.listings[pane].catalog.access() == Some(BrowseAccess::FileOperations))
        };
        match id {
            NEW | RENAME | DELETE | PERMANENT_DELETE | CUT | EDIT_FILE => can_change(self.active),
            PASTE => self.panes[self.active].query.is_some() || can_change(self.active),
            TRANSFER_COPY | TRANSFER_MOVE => {
                self.panes[1 - self.active].query.is_none() && can_change(0) && can_change(1)
            }
            _ => true,
        }
    }
    pub(super) fn command_enabled(&self, id: u16, selected_entries: usize) -> bool {
        let selection_ok = match id {
            RENAME => selected_entries == 1,
            VIEW_FILE | EDIT_FILE => self.active_row().is_some_and(|i| {
                display(|d| {
                    let listing = &mut d.listings[self.active];
                    listing.catalog_index(i).is_some()
                        && listing.entry(i).is_none_or(|r| !r.is_dir && !r.is_reparse)
                })
            }),
            CLIP_COPY | CUT | DELETE | PERMANENT_DELETE | TRANSFER_COPY | TRANSFER_MOVE => {
                selected_entries > 0
            }
            ITEM_INFO | REVEAL => self
                .active_row()
                .is_some_and(|i| i != 0 || !display(|d| d.listings[self.active].has_parent)),
            UP => self.panes[self.active].root.parent().is_some(),
            _ => true,
        };
        selection_ok && self.location_allows_command(id)
    }
    fn context(&mut self) {
        let selected = self.action_count(self.active);
        unsafe {
            let m = CreatePopupMenu();
            for (id, name) in [
                (OPEN, "Open"),
                (REVEAL, "Show in folder"),
                (CLIP_COPY, "Copy"),
                (CUT, "Cut"),
                (PASTE, "Paste"),
                (RENAME, "Rename…"),
                (DELETE, "Delete…"),
                (ITEM_INFO, "Item details"),
            ] {
                let flags = if self.command_enabled(id, selected) {
                    MF_ENABLED
                } else {
                    MF_GRAYED
                };
                AppendMenuW(m, MF_STRING | flags, id as usize, ui::wide(name).as_ptr());
            }
            let mut pt = POINT::default();
            GetCursorPos(&mut pt);
            let id = TrackPopupMenu(
                m,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                self.hwnd,
                null(),
            );
            DestroyMenu(m);
            if id != 0 {
                self.command(id as u16, 0);
            }
        }
    }
    fn command(&mut self, id: u16, code: u16) {
        if self.workspace_command(id, code) {
            return;
        }
        if matches!(id, COMMAND_EDIT | COMMAND_HISTORY_LIST) {
            if id == COMMAND_EDIT && code == EN_CHANGE as u16 {
                self.command_text_changed();
            } else if id == COMMAND_HISTORY_LIST && code == LBN_SELCHANGE as u16 {
                self.accept_command_history();
            } else if (id == COMMAND_EDIT && code == EN_KILLFOCUS as u16)
                || (id == COMMAND_HISTORY_LIST && code == LBN_KILLFOCUS as u16)
            {
                let focus = unsafe { GetFocus() };
                if focus != self.command_edit && focus != self.history_list {
                    self.dismiss_command_history();
                }
            }
            return;
        }
        if let Some((p, control)) = pane_id(id) {
            if control == QUERY && self.panes[p].nav.fast_find {
                if code == EN_CHANGE as u16 {
                    self.fast_lookup(p, 0);
                    return;
                }
                if code == EN_KILLFOCUS as u16 {
                    // A late worker result must never move the cursor after
                    // the user has left fast find and chosen a different row.
                    let focus = unsafe { GetFocus() };
                    let pane = &self.panes[p];
                    if !focus.is_null() && focus != pane.query_edit && focus != pane.find {
                        self.finish_fast_find(p, false);
                    }
                    return;
                }
            }
            if matches!(control, PATH | QUERY) && code == EN_SETFOCUS as u16 {
                self.activate(p);
                return;
            }
            if code != BN_CLICKED as u16 {
                return;
            }
            match control {
                GO => {
                    self.activate(p);
                    let path = PathBuf::from(ui::value(self.panes[p].path_edit));
                    if !self.navigate(p, path, true, None) {
                        ui::focus(self.panes[p].path_edit);
                    }
                }
                FIND => self.search(p),
                PANE_UP | PANE_BACK => {
                    self.activate(p);
                    self.command(if control == PANE_UP { UP } else { BACK }, 0);
                }
                _ => {}
            }
            return;
        }
        let p = self.active;
        if !self.location_allows_command(id) {
            self.say(
                if matches!(id, TRANSFER_COPY | TRANSFER_MOVE) && self.panes[1 - p].query.is_some()
                {
                    "Open a destination folder in the opposite pane before starting a transfer."
                } else if matches!(id, TRANSFER_COPY | TRANSFER_MOVE) {
                    "Both folders must be available for file operations before starting a transfer."
                } else {
                    "Choose an available folder that supports file operations."
                },
            );
            return;
        }
        match id {
            FOCUS_COMMAND_LINE => ui::focus(self.command_edit),
            RUN_COMMAND if code == BN_CLICKED as u16 => self.run_command_line(),
            PICK => self.choose(p),
            CHOOSE_LEFT_DRIVE => self.choose_drive(self.left_pane),
            CHOOSE_RIGHT_DRIVE => self.choose_drive(1 - self.left_pane),
            REFRESH => self.scan(p, true),
            NEW => self.name_action(false),
            RENAME => self.name_action(true),
            DELETE => self.delete_selected(deletion::Mode::Recycle),
            PERMANENT_DELETE => self.delete_selected(deletion::Mode::Permanent),
            UP => self.go_up(p),
            DRIVE_ROOT => {
                if let Some(root) = self.panes[p].root.ancestors().last() {
                    self.show_folder(p, root.to_owned());
                }
            }
            OPEN_IN_OTHER_PANE => {
                self.show_folder(1 - p, self.panes[p].root.clone());
            }
            SWAP_PANES => {
                self.left_pane = 1 - self.left_pane;
                self.activate(1 - p);
                self.layout();
                self.panes[self.active].focus_list();
            }
            BACK => {
                if self.panes[p].search_open || self.panes[p].query.is_some() {
                    self.cancel_search(p);
                } else if let Some(old) = self.panes[p].history.pop() {
                    self.navigate(p, old, false, None);
                }
            }
            REVEAL => self.open_selected(RowAction::Reveal),
            OPEN => self.open_selected(RowAction::Open),
            VIEW_FILE => self.open_selected(RowAction::View),
            EDIT_FILE => self.open_selected(RowAction::Edit),
            MENU_BAR => unsafe {
                PostMessageW(self.hwnd, WM_SYSCOMMAND, SC_KEYMENU as usize, 0);
            },
            SHORTCUTS => shell::dialogs::operation_details(
                self.hwnd as isize,
                "Keyboard shortcuts",
                "File panels\r\n\
                 Tab   Switch panels · Ctrl+U   Swap folders\r\n\
                 Ctrl+Left / Right   Resize panels · Ctrl+Num 5   Equal widths\r\n\
                 Ctrl+D   Folder pairs · Alt+F1 / F2   Left / right drive\r\n\
                 Ctrl+L   Edit path · Ctrl+O   Open folder · Ctrl+R   Refresh\r\n\
                 Backspace   Parent folder · Alt+Left   Back\r\n\
                 Ctrl+\\ or Alt+Home   Drive root · Ctrl+Shift+\\   Same folder opposite\r\n\
                 Ctrl+F   Search names in this folder and subfolders\r\n\
                 Alt+typing or Ctrl+Shift+F   Fast find by prefix in the current list\r\n\
                 Up / Down or Ctrl+Enter   Cycle matches · Enter   Keep cursor · Esc   Cancel\r\n\r\n\
                 Commander selection\r\n\
                 Arrows   Move cursor independently of marks · Shift+arrows   Mark a range\r\n\
                 Insert   Toggle mark and advance · Space   Toggle mark in place\r\n\
                 Ctrl+A   Mark all · Esc   Clear marks · Num *   Invert marks\r\n\
                 Num + / −   Mark or unmark files by mask (* and ?)\r\n\
                 File operations use marks or the cursor if nothing is marked.\r\n\
                 Turn off Commander selection for Windows selection behavior.\r\n\r\n\
                 File commands\r\n\
                 F2 or Shift+F6   Rename · Alt+Enter   Item details\r\n\
                 F3   View text · F4   Open Windows editor\r\n\
                 Ctrl+Q   Quick view · Ctrl+Page Up / Down   Preview pages\r\n\
                 F5   Copy · F6   Move · F7   New folder\r\n\
                 F8 or Delete   Recycle where available · Shift+Delete   Delete permanently…\r\n\
                 Ctrl+F6 / Ctrl+Shift+F6   Next / previous progress window\r\n\r\n\
                 PowerShell\r\n\
                 Type in a file list or press Alt+P to enter a command.\r\n\
                 Up / Down   Choose a previous command · Enter   Accept it\r\n\
                 Ctrl+Enter or Ctrl+J   Insert focused name\r\n\
                 Ctrl+Shift+[ / ]   Active / opposite folder · Ctrl+[ / ]   Left / right folder\r\n\
                 Enter   Run · Esc   Dismiss matches or return to the list\r\n\r\n\
                 F1   Help · F9   Menu bar · F10   Exit · Ctrl+B   Toggle function keys",
            ),
            ADDRESS => self.edit_path(p),
            SEARCH => self.show_search(p, false),
            navigation::FAST_FIND => self.show_search(p, true),
            navigation::MARK_MASK
            | navigation::UNMARK_MASK
            | navigation::INVERT
            | navigation::CLEAR => self.change_marks(id),
            SELECT_ALL => {
                let has_parent = display(|d| d.listings[p].has_parent);
                ui::select_all_entries(self.panes[p].list, has_parent);
                self.update_labels();
            }
            SORT_NAME => self.sort(SortKey::Name),
            SORT_SIZE => self.sort(SortKey::Size),
            SORT_DATE => self.sort(SortKey::Modified),
            REVERSE => self.sort(self.panes[p].sort),
            CLIP_COPY => self.clipboard(false),
            CUT => self.clipboard(true),
            PASTE => self.transfer(Action::Copy, true),
            TRANSFER_COPY => self.transfer(Action::Copy, false),
            TRANSFER_MOVE => self.transfer(Action::Move, false),
            RECOVER => self.recover(),
            EXIT => self.close(),
            ITEM_INFO => {
                if let Some(i) = self.active_row()
                    && let Some(index) = display(|d| d.listings[p].catalog_index(i))
                    && let Ok(Some(r)) = display(|d| d.listings[p].catalog.entry_for_action(index))
                {
                    let typ = if r.is_reparse {
                        "Link or offline item"
                    } else if r.is_dir {
                        "Folder"
                    } else {
                        "File"
                    };
                    ui::msg(
                        self.hwnd,
                        "Item details",
                        &format!(
                            "{}\n\n{}\nModified: {}\n{}",
                            r.path.display(),
                            typ,
                            ui::date(r.modified),
                            if r.is_dir {
                                String::new()
                            } else {
                                format!("Size: {} bytes", r.size)
                            }
                        ),
                        MB_ICONINFORMATION,
                    );
                }
            }
            i if i >= ROOT_BASE => {
                if let Some(path) = self.roots.get((i - ROOT_BASE) as usize).cloned() {
                    self.navigate(p, path, true, None);
                }
            }
            _ => {}
        }
    }

    fn tick(&mut self) {
        for p in 0..self.panes.len() {
            self.poll_navigation(p);
            let (changed, len, has_parent, loading, error) = display(|d| {
                let listing = &mut d.listings[p];
                let c = &mut listing.catalog;
                (
                    c.poll(),
                    c.len(),
                    listing.has_parent,
                    c.loading(),
                    c.error().map(str::to_owned),
                )
            });
            if !changed {
                continue;
            }
            let pane = &mut self.panes[p];
            let h = pane.list;
            ui::count(h, len + usize::from(has_parent));
            ui::invalidate(h);
            if pane.listing && !loading {
                pane.listing = false;
                ui::enable(h, true);
                ui::set_state(h, -1, LVIS_SELECTED | LVIS_FOCUSED, 0);
                if error.is_none() {
                    self.restore_position(p, len, has_parent);
                    if self.panes[p].nav.fast_find {
                        self.fast_lookup(p, 0);
                    }
                }
                let pane = &self.panes[p];
                if unsafe { GetFocus() } == pane.summary {
                    pane.focus_list();
                }
                if let Some(e) = error {
                    self.say(e);
                }
            }
            self.update_labels();
        }
        self.sync_preview();
        self.poll_deletion();
        self.poll_transfers();
        if self.refresh_at.is_some_and(|at| Instant::now() >= at) {
            self.refresh_at = None;
            self.refresh_all();
        }
        if self.deletion.is_none() && !self.transfers.values().any(transfers::Transfer::busy) {
            let clean = shell::drain_clipboard_cleanup();
            if !clean.is_empty() {
                self.refresh_all();
                for (p, r) in clean {
                    if let Err(e) = r {
                        self.say(format!("{} · {e}", p.display()));
                    }
                }
            }
        }
    }

    pub(super) fn type_in_command_line(&mut self, message: &MSG) -> bool {
        // Let Windows translate the keyboard layout, dead keys, and AltGr before
        // moving focus. Space by itself keeps its native selection/button action.
        if !matches!(message.wParam, 0x20..=0x7e | 0xa0..=0xffff)
            || (key_down(VK_CONTROL) && !key_down(VK_MENU))
            || key_down(VK_LWIN)
            || key_down(VK_RWIN)
        {
            return false;
        }
        let source = message.hwnd;
        let focus = unsafe { GetFocus() };
        if source == self.command_edit
            || (focus != source && focus != self.command_edit)
            || (message.wParam == usize::from(VK_SPACE) && focus == source)
        {
            return false;
        }
        let pane = pane_id(unsafe { GetDlgCtrlID(source) } as u16);
        let browsing = matches!(pane, Some((_, LIST | SUMMARY)));
        if !browsing
            && source != self.hwnd
            && ui::send(source, WM_GETDLGCODE, 0, 0) & DLGC_BUTTON as isize == 0
        {
            return false;
        }
        if focus == source {
            if let Some((p, _)) = pane {
                self.activate(p);
            }
            ui::focus(self.command_edit);
        }
        ui::send(self.command_edit, WM_CHAR, message.wParam, message.lParam);
        true
    }

    pub(super) fn key(&mut self, m: &MSG) -> bool {
        let key = m.wParam as u16;
        if key_down(VK_LWIN) || key_down(VK_RWIN) {
            return false;
        }
        let (ctrl, shift, alt) = (key_down(VK_CONTROL), key_down(VK_SHIFT), key_down(VK_MENU));
        let h = unsafe { GetFocus() };
        let id = unsafe { GetDlgCtrlID(h) } as u16;
        let pane = pane_id(id);
        let in_command = h == self.command_edit;
        let editing = matches!(pane, Some((_, PATH | QUERY))) || in_command;
        let in_file_list = matches!(pane, Some((_, LIST)));
        let in_list_or_summary = matches!(pane, Some((_, LIST | SUMMARY)));
        if let Some((p, _)) = pane {
            self.activate(p);
        }
        if self.preview_key(m) {
            return true;
        }
        // A held Enter must not apply to a new target after accepting a
        // match, leaving a path edit, or opening a directory.
        if key == VK_RETURN && !ctrl && key_repeated(m) {
            return true;
        }
        if matches!(key, VK_TAB | VK_RETURN | VK_UP | VK_DOWN) {
            ui::send(
                self.hwnd,
                WM_CHANGEUISTATE,
                (UIS_CLEAR | (UISF_HIDEFOCUS << 16)) as usize,
                0,
            );
        }
        if key == VK_TAB && !ctrl && !alt {
            if let Some((p, LIST | SUMMARY)) = pane {
                if !shift {
                    if self.panes[1 - p].listing {
                        self.edit_path(1 - p);
                    } else {
                        self.activate(1 - p);
                        self.panes[1 - p].focus_list();
                    }
                    return true;
                }
                if !self.preferences.hide_bar && unsafe { IsWindowEnabled(self.mv) } != 0 {
                    ui::focus(self.mv);
                    return true;
                }
            }
            self.tab(h, shift);
            return true;
        }
        if let Some((p, QUERY)) = pane
            && self.panes[p].nav.fast_find
            && !alt
            && self.fast_key(p, key, ctrl, shift)
        {
            return true;
        }
        if in_file_list
            && !alt
            && self.commander
            && (!ctrl || (key == VK_SPACE && !shift))
            && self.commander_key(key, shift)
        {
            return true;
        }
        if in_file_list
            && ctrl
            && !shift
            && !alt
            && matches!(key, VK_LEFT | VK_RIGHT | VK_NUMPAD5 | VK_CLEAR)
        {
            self.set_split(match key {
                VK_LEFT => self.split - 5,
                VK_RIGHT => self.split + 5,
                _ => 50,
            });
            return true;
        }
        if ctrl
            && !alt
            && (in_command || in_list_or_summary)
            && self.insert_command_argument(m, shift)
        {
            return true;
        }
        if (in_command || h == self.history_list) && !ctrl && !shift && !alt {
            if self.command_history_key(m) {
                return true;
            }
            match key {
                VK_RETURN => {
                    if !key_repeated(m) {
                        self.run_command_line();
                    }
                    return true;
                }
                VK_ESCAPE => {
                    self.panes[self.active].focus_list();
                    return true;
                }
                _ => {}
            }
        }
        if editing {
            if key == VK_RETURN
                && let Some((p, c)) = pane
            {
                self.command(pid(p, if c == PATH { GO } else { FIND }), 0);
                return true;
            }
            if key == VK_ESCAPE
                && let Some((p, c)) = pane
            {
                if c == PATH {
                    ui::text(h, self.panes[p].root.as_os_str());
                } else {
                    self.cancel_search(p);
                    return true;
                }
                self.panes[p].focus_list();
                return true;
            }
            if ctrl && !alt && !shift && key == b'A' as u16 {
                ui::send(h, EM_SETSEL, 0, -1);
                return true;
            }
        }
        let cmd = if ctrl && !alt && in_list_or_summary && backslash_key(m) {
            if shift {
                OPEN_IN_OTHER_PANE
            } else {
                DRIVE_ROOT
            }
        } else if ctrl && !alt {
            match key as u8 {
                b'L' => ADDRESS,
                b'F' if shift => navigation::FAST_FIND,
                b'F' => SEARCH,
                b'D' if !shift && in_list_or_summary => FAVORITES,
                b'B' if !shift && in_list_or_summary => workspace::HIDE_BAR,
                b'O' => PICK,
                b'R' if !shift => REFRESH,
                b'U' if !shift && in_list_or_summary => SWAP_PANES,
                b'N' if shift => NEW,
                b'A' if matches!(pane, Some((_, LIST))) => SELECT_ALL,
                b'C' if matches!(pane, Some((_, LIST))) => CLIP_COPY,
                b'X' if matches!(pane, Some((_, LIST))) => CUT,
                b'V' if matches!(pane, Some((_, LIST))) => PASTE,
                _ => 0,
            }
        } else if alt {
            match key {
                k if k == u16::from(b'P')
                    && !ctrl
                    && !shift
                    && !matches!(pane, Some((p, QUERY)) if self.panes[p].nav.fast_find) =>
                {
                    FOCUS_COMMAND_LINE
                }
                VK_F1 if !ctrl && !shift => CHOOSE_LEFT_DRIVE,
                VK_F2 if !ctrl && !shift => CHOOSE_RIGHT_DRIVE,
                VK_HOME if !ctrl && !shift && in_list_or_summary => DRIVE_ROOT,
                VK_UP => UP,
                VK_LEFT => BACK,
                VK_RETURN if !editing => ITEM_INFO,
                _ => 0,
            }
        } else if (VK_F1..=VK_F10).contains(&key) {
            match (key, shift) {
                (VK_F1, false) => SHORTCUTS,
                (VK_F2, false) | (VK_F6, true) if in_file_list => RENAME,
                (VK_F3, false) if in_file_list => VIEW_FILE,
                (VK_F4, false) if in_file_list => EDIT_FILE,
                (VK_F5, false) if in_file_list => TRANSFER_COPY,
                (VK_F6, false) if in_file_list => TRANSFER_MOVE,
                (VK_F7, false) if in_file_list => NEW,
                (VK_F8, false) if in_file_list => DELETE,
                (VK_F9, false) => MENU_BAR,
                (VK_F10, false) => EXIT,
                _ => 0,
            }
        } else {
            match key {
                VK_ADD if in_file_list && !shift => navigation::MARK_MASK,
                VK_SUBTRACT if in_file_list && !shift => navigation::UNMARK_MASK,
                VK_MULTIPLY if in_file_list && !shift => navigation::INVERT,
                VK_BACK if !shift && in_list_or_summary => UP,
                VK_DELETE if shift && in_file_list => PERMANENT_DELETE,
                VK_DELETE if in_file_list => DELETE,
                VK_RETURN if matches!(pane, Some((_, LIST))) => OPEN,
                VK_RETURN
                    if matches!(pane, Some((_, GO | FIND | HEADER | PANE_BACK | PANE_UP))) =>
                {
                    id
                }
                VK_RETURN
                    if !shift
                        && (self.keybar.contains(&h)
                            || matches!(
                                id,
                                RUN_COMMAND
                                    | RESULT_DETAILS
                                    | RESULT_REVEAL
                                    | RESULT_DISMISS
                                    | RECOVER
                            )) =>
                {
                    id
                }
                VK_APPS if !editing => {
                    self.context();
                    return true;
                }
                VK_ESCAPE
                    if self.panes[self.active].search_open
                        || self.panes[self.active].query.is_some() =>
                {
                    BACK
                }
                VK_ESCAPE if in_file_list && !key_repeated(m) => navigation::CLEAR,
                _ => 0,
            }
        };
        if cmd != 0 {
            let ignore_repeat = (VK_F1..=VK_F10).contains(&key)
                || matches!(
                    cmd,
                    DELETE
                        | PERMANENT_DELETE
                        | REFRESH
                        | DRIVE_ROOT
                        | OPEN_IN_OTHER_PANE
                        | SWAP_PANES
                        | FAVORITES
                        | workspace::HIDE_BAR
                        | navigation::MARK_MASK
                        | navigation::UNMARK_MASK
                        | navigation::INVERT
                        | TRANSFER_COPY
                        | TRANSFER_MOVE
                        | RUN_COMMAND
                );
            if !ignore_repeat || !key_repeated(m) {
                self.command(cmd, 0);
            }
            true
        } else {
            false
        }
    }
    fn tab(&self, h: HWND, backward: bool) {
        let mut order = Vec::new();
        for pane in self.panes_left_to_right() {
            order.extend([
                pane.pane_back,
                pane.up,
                pane.header,
                pane.path_edit,
                pane.go,
                pane.query_edit,
                pane.find,
            ]);
            order.push(if h == pane.summary { h } else { pane.list });
        }
        order.extend([
            self.result_details,
            self.result_reveal,
            self.result_dismiss,
            self.recover,
            self.command_edit,
            self.run_command,
        ]);
        order.extend(self.keybar);
        order.retain(|hw| unsafe { IsWindowVisible(*hw) != 0 && IsWindowEnabled(*hw) != 0 });
        if order.is_empty() {
            return;
        }
        let ix = order
            .iter()
            .position(|v| *v == h)
            .unwrap_or(order.len() - 1);
        let next = if backward {
            (ix + order.len() - 1) % order.len()
        } else {
            (ix + 1) % order.len()
        };
        ui::focus(order[next]);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        unsafe {
            if !self.font.is_null() {
                DeleteObject(self.font);
            }
            if !self.strong.is_null() {
                DeleteObject(self.strong);
            }
            for font in [self.mono, self.small] {
                if !font.is_null() {
                    DeleteObject(font);
                }
            }
        }
    }
}
