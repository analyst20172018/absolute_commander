use super::*;

// Derive both header and footer bounds from one divider position.
fn pane_columns(width: i32, split: i32) -> [(i32, i32); 2] {
    let usable = (width - 5).max(0);
    let floor = (usable / 2).min(186);
    let left = (usable * split / 100).clamp(floor, usable - floor);
    [(0, left), (left + 5, width)]
}

impl App {
    pub(super) fn layout(&mut self) {
        self.arrange_workspace(true);
    }

    pub(super) fn arrange_workspace(&mut self, full_layout: bool) {
        let (width, height) = ui::client(self.hwnd);
        if width < 12 || height < 12 {
            return;
        }
        let (w, h) = (
            (width as f32 / self.scale).round() as i32,
            (height as f32 / self.scale).round() as i32,
        );
        let columns = pane_columns(w, self.split);
        let bottom = self.place_footer(w, h, columns);
        if !full_layout && bottom == self.list_bottom {
            return;
        }
        self.list_bottom = bottom;
        let mut preview = None;
        let px = |n| self.px(n);
        let place = |win, x, y, ww, hh| {
            ui::place(win, px(x), px(y), px(x + ww) - px(x), px(y + hh) - px(y))
        };
        let line = 36;
        let find_open = self.panes.iter().any(|p| p.search_open);
        let list_y = line + 1 + if find_open { 33 } else { 0 };
        // Native date formats can include punctuation, spaces and an AM/PM
        // marker. Reserve enough for the local format at the current DPI.
        let sample = ui::date(Some(std::time::SystemTime::now()));
        let date_only = sample
            .split_once("  ")
            .map_or(sample.as_str(), |(date, _)| date);
        let date_width = px(106).max(ui::text_width(self.panes[0].list, date_only) + px(25));
        let date_time_width = px(166).max(ui::text_width(self.panes[0].list, &sample) + px(28));
        theme::update_decor(|d| {
            d.divider_x = px(columns[0].1 + 2);
            d.divider_top = 0;
            d.divider_bottom = px(bottom + 54);
            d.left = self.left_pane;
        });
        for (i, (x, end)) in columns.into_iter().enumerate() {
            let id = if i == 0 {
                self.left_pane
            } else {
                1 - self.left_pane
            };
            let p = &self.panes[id];
            let pw = end - x;
            let nav = if pw >= 360 { 29 } else { 0 };
            let find = if pw < 275 { 42 } else { 54 };
            let editing = p.editing_path;
            for (j, button) in [p.pane_back, p.up].into_iter().enumerate() {
                ui::visible(button, nav > 0 && !editing);
                place(button, x + nav * j as i32, 0, nav, line);
            }
            ui::visible(p.header, !editing);
            ui::visible(p.path_edit, editing);
            ui::visible(p.go, editing);
            let find_w = if p.search_open { 0 } else { find };
            place(p.header, x + 2 * nav, 0, pw - 2 * nav - find_w, line);
            place(p.path_edit, x, 0, pw - find_w - 46, line);
            place(p.go, end - find_w - 46, 0, 46, line);
            place(
                p.find,
                end - find,
                if p.search_open { line + 1 } else { 0 },
                find,
                if p.search_open { 32 } else { line },
            );
            ui::visible(p.query_edit, p.search_open);
            place(p.query_edit, x, line + 1, pw - find, 32);
            // The other pane keeps its rows aligned when one search is open.
            if find_open && !p.search_open {
                place(p.header, x + 2 * nav, 0, pw - 2 * nav - find_w, list_y - 1);
                for (j, button) in [p.pane_back, p.up].into_iter().enumerate() {
                    place(button, x + nav * j as i32, 0, nav, list_y - 1);
                }
                place(p.find, end - find, 0, find, list_y - 1);
            }
            place(p.list, x, list_y, pw, bottom - list_y);
            if self.preview_target() == Some(id) {
                preview = Some((px(x), px(list_y), px(pw), px(bottom) - px(list_y)));
            }
            let (lw, _) = ui::client(p.list);
            let scroll = unsafe { GetWindowLongW(p.list, GWL_STYLE) as u32 & WS_VSCROLL != 0 };
            let reserve = if scroll {
                0
            } else {
                unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(self.hwnd)) }
            };
            let avail = (lw - reserve).max(0);
            let name_floor = px(215 + (self.preferences.text - BODY_FONT_SIZE).max(0) * 8);
            let parent = if p.query.is_some() {
                avail * 35 / 100
            } else {
                0
            };
            let size = if p.columns & 2 != 0 && avail - parent >= name_floor + px(92) {
                px(92)
            } else {
                0
            };
            let rest = avail - parent - size - name_floor;
            let modified = if parent != 0 || p.columns & 1 == 0 || rest < date_width {
                0
            } else if rest >= date_time_width + px(110) {
                date_time_width
            } else {
                date_width
            };
            for (col, width) in [
                (0, (avail - parent - modified - size).max(48)),
                (1, modified),
                (2, size),
                (3, parent),
            ] {
                ui::column(p.list, col, width);
            }
        }
        if let Some((x, y, w, h)) = preview {
            self.layout_preview(x, y, w, h);
        }
        self.raise_history();
        unsafe {
            RedrawWindow(
                self.hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    fn raise_history(&self) {
        if !self.history_matches.is_empty() {
            unsafe {
                SetWindowPos(
                    self.history_list,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
            }
        }
    }

    fn place_footer(&self, w: i32, h: i32, columns: [(i32, i32); 2]) -> i32 {
        let px = |n| self.px(n);
        let place = |win, x, y, ww, hh| {
            ui::place(win, px(x), px(y), px(x + ww) - px(x), px(y + hh) - px(y))
        };
        let n = if w < 880 { 5 } else { 10 };
        let key_h = if w / n < 99 { 43 } else { 36 };
        let bar_top = h - if self.preferences.hide_bar {
            0
        } else {
            (key_h + 1) * (10 / n)
        };
        for (i, button) in self.keybar.iter().enumerate() {
            let col = i as i32 % n;
            let start = w * col / n;
            ui::visible(*button, !self.preferences.hide_bar);
            place(
                *button,
                start,
                bar_top + 1 + (i as i32 / n) * (key_h + 1),
                w * (col + 1) / n - start - 1,
                key_h,
            );
        }
        let input = bar_top - 34;
        let path = self.panes[self.active].root.to_string_lossy();
        let full = format!("PS {path}> ");
        let prompt_w = ((ui::text_width(self.prompt, &full) as f32 / self.scale).ceil() as i32
            + 18)
            .min((w * 45 / 100).max(36));
        let shortened = theme::shortened(
            &path,
            px(prompt_w - 16) - ui::text_width(self.prompt, "PS > "),
            true,
            |s| ui::text_width(self.prompt, s),
        );
        set_text_if_different(self.prompt, &format!(" PS {shortened}>"));
        self.names.set(self.prompt, full);
        let run_w = 56;
        place(self.prompt, 0, input, prompt_w, 34);
        place(
            self.command_edit,
            prompt_w,
            input + 1,
            w - prompt_w - run_w - 1,
            32,
        );
        place(self.run_command, w - run_w, input, run_w, 34);
        if !self.history_matches.is_empty() {
            let row = ui::send(self.history_list, LB_GETITEMHEIGHT, 0, 0).max(1) as i32;
            let count = (self.history_matches.len() as i32)
                .min(6)
                .min((px(input) / 2 / row).max(1));
            let height = row * count + 4;
            ui::place(
                self.history_list,
                px(prompt_w),
                px(input) - height,
                px(w - prompt_w - run_w),
                height,
            );
            self.raise_history();
        }
        let outcome = self.outcome_label();
        let text = if self.last_status.is_empty() {
            outcome.as_deref().unwrap_or("")
        } else {
            &self.last_status
        };
        set_text_if_different(self.status, text);
        let notice = !text.is_empty();
        let receipt = outcome.as_deref() == Some(text);
        let buttons = [
            (self.result_dismiss, 73, notice),
            (self.result_reveal, 63, receipt && self.outcome_can_reveal()),
            (self.result_details, 76, receipt),
            (self.recover, 144, !self.recovery.is_empty()),
        ];
        let mut edge = w;
        for (button, width, show) in buttons {
            ui::visible(button, show);
            if show {
                edge -= width;
                place(button, edge, input - 32, width - 1, 31);
            }
        }
        let status_h = if !notice && edge == w {
            0
        } else if notice && edge < 260 && edge != w {
            60
        } else {
            32
        };
        ui::visible(self.status, notice);
        place(
            self.status,
            0,
            input - status_h,
            if status_h == 60 { w } else { edge },
            if status_h == 60 { 27 } else { 31 },
        );
        let bottom = input - status_h;
        let mut summary_h = 26;
        for (p, (x, end)) in self.panes_left_to_right().into_iter().zip(columns) {
            let label = ui::value(p.summary);
            if ui::text_width(p.summary, &label.to_string_lossy()) > px(end - x - 10) {
                summary_h = 44;
            }
        }
        for (p, (x, end)) in self.panes_left_to_right().into_iter().zip(columns) {
            let pw = end - x;
            let used = ui::text_width(p.summary, &ui::value(p.summary).to_string_lossy());
            let free = if used + px(133) < px(pw) { 116 } else { 0 };
            let index = if x == 0 {
                self.left_pane
            } else {
                1 - self.left_pane
            };
            let current = ui::focused_row(p.list)
                .and_then(|row| row_cell(index, row, 0).map(|(_, name)| name))
                .unwrap_or_default();
            let fitted = theme::shortened(&current, px(pw - 16), false, |s| {
                ui::text_width(p.detail, s)
            });
            set_text_if_different(p.detail, &format!("  {fitted}"));
            ui::visible(p.free, free > 0);
            place(p.detail, x, bottom - summary_h - 29, pw, 28);
            place(p.summary, x, bottom - summary_h, pw - free, summary_h);
            place(p.free, end - free, bottom - summary_h, free, summary_h);
        }
        bottom - summary_h - 30
    }

    pub(super) fn update_labels(&mut self) {
        let pane = &self.panes[self.active];
        let folder = pane.root.display();
        self.names
            .set(self.command_edit, format!("PowerShell command in {folder}"));
        self.names.set_button(
            self.run_command,
            format!("Run PowerShell command in {folder}"),
        );
        let selection = [0, 1].map(|i| {
            let list = self.panes[i].list;
            let has_parent = display(|d| d.listings[i].has_parent);
            (
                ui::selected_entry_count(list, has_parent),
                ui::parent_selected(list, has_parent),
            )
        });
        let selected = self.action_count(self.active);
        self.keybar_labels();
        self.check_options();
        let transfer_enabled = self.command_enabled(TRANSFER_COPY, selected);
        let dest = transfer_enabled.then_some(1 - self.active);
        theme::update_decor(|d| {
            d.dest = dest;
            d.left = self.left_pane;
            d.active = self.active;
        });
        for (i, p) in self.panes.iter().enumerate() {
            let (selected, parent_selected) = selection[i];
            let (mut count, mode) = display(|d| {
                let catalog = &d.listings[i].catalog;
                let count = pane_summary(catalog, p.query.is_some(), selected, parent_selected);
                let mode = if catalog.error().is_some() {
                    "Unavailable"
                } else if catalog.access() == Some(BrowseAccess::BrowseOnly) {
                    "Browse only"
                } else {
                    ""
                };
                (count, mode)
            });
            let side = if i == self.left_pane { "Left" } else { "Right" };
            let path = p.root.display().to_string();
            let header = if theme::themed() {
                path.clone()
            } else if Some(i) == dest {
                format!("Destination · {path}")
            } else if i == self.active {
                format!("Active · {path}")
            } else {
                path.clone()
            };
            set_text_if_different(p.header, &header);
            ui::invalidate(p.header);
            self.names.set_button(
                p.header,
                format!(
                    "{side} {}folder · {path} · Edit path",
                    if Some(i) == dest {
                        "destination "
                    } else if i == self.active {
                        "active "
                    } else {
                        ""
                    }
                ),
            );
            self.names
                .set_button(p.pane_back, format!("Back in {side} pane"));
            self.names
                .set_button(p.up, format!("Parent folder in {side} pane"));
            ui::enable(p.pane_back, !p.history.is_empty() || p.query.is_some());
            ui::enable(p.up, p.root.parent().is_some());
            if selected > 0 && self.commander {
                count = count.replace(" selected", " marked");
            }
            if self.commander && i == self.active && selected == 0 && self.action_count(i) == 1 {
                count.push_str("  ·  1 under cursor");
            }
            if i != self.active && p.query.is_some() && !p.listing {
                count.push_str("  ·  Open a folder to receive files");
            }
            if selected > 0
                && let Some((bytes, folders)) = self.mark_stats(i)
            {
                if folders == 0 {
                    count.push_str(&format!("  ·  {}", ui::byte_size(bytes)));
                } else if folders == selected {
                    let noun = if folders == 1 { "folder" } else { "folders" };
                    count.push_str(&format!("  ·  {folders} {noun}"));
                } else {
                    count.push_str(&format!(
                        "  ·  {} in files + {folders} folders",
                        ui::byte_size(bytes)
                    ));
                }
            }
            if dest == Some(i) && ui::client(p.list).0 < self.px(405) {
                count = format!("Destination  ·  {count}");
            }
            let arrived = self.pane_arrivals(i);
            if arrived > 0 && mode != "Unavailable" {
                count.push_str(&format!("  ·  {arrived} received"));
            }
            if p.nav.no_match {
                count = format!("No match  ·  {count}");
            }
            let current = ui::focused_row(p.list)
                .and_then(|row| row_cell(i, row, 0).map(|(_, name)| name))
                .unwrap_or_default();
            self.names
                .set(p.detail, format!("{side} cursor · {current}"));
            set_text_if_different(p.summary, &format!("  {count}"));
            self.names.set(p.summary, format!("{side} pane: {count}"));
            let prefix = if i == self.active { "Active  ·  " } else { "" };
            self.names.set(
                p.path_edit,
                format!("{side} folder path, {}", p.root.display()),
            );
            self.names.set(
                p.query_edit,
                format!(
                    "{side} {}, {}",
                    if p.nav.fast_find {
                        "fast find"
                    } else {
                        "folder search"
                    },
                    p.root.display()
                ),
            );
            let mode_prefix = if mode.is_empty() {
                String::new()
            } else {
                format!("{mode}  ·  ")
            };
            let selection_name = match selection[i] {
                (0, true) => "Parent folder selected".to_owned(),
                (count, _) => format!("{count} selected"),
            };
            self.names.set(
                p.list,
                format!(
                    "{side} folder · {prefix}{mode_prefix}{}, {selection_name}",
                    p.root.display()
                ),
            );
        }
        let dest = self.panes[1 - self.active].root.display().to_string();
        let items = match selected {
            0 => "selection".into(),
            1 => "1 item".into(),
            n => format!("{n} items"),
        };
        for index in [0, 1, 4, 5] {
            let (id, caption) = workspace::key_action(self.modifiers, index);
            let name = if matches!(id, TRANSFER_COPY | TRANSFER_MOVE) {
                format!("{caption} {items} to {dest}")
            } else {
                caption.to_owned()
            };
            self.names.set_button(self.keybar[index], name);
        }
        ui::enable(self.copy, transfer_enabled);
        ui::enable(
            self.mv,
            if self.modifiers == 1 {
                self.command_enabled(RENAME, selected)
            } else {
                self.modifiers == 3 || transfer_enabled
            },
        );
        for (index, id) in [(2, VIEW_FILE), (3, EDIT_FILE)] {
            ui::enable(self.keybar[index], self.command_enabled(id, selected));
        }
        ui::enable(self.new_btn, self.command_enabled(NEW, selected));
        ui::enable(
            self.rename_btn,
            self.modifiers == 2 || self.command_enabled(RENAME, selected),
        );
        ui::enable(self.delete_btn, self.command_enabled(DELETE, selected));
        let menu = unsafe { GetMenu(self.hwnd) };
        for id in [
            NEW,
            VIEW_FILE,
            EDIT_FILE,
            RENAME,
            DELETE,
            PERMANENT_DELETE,
            CUT,
            CLIP_COPY,
            PASTE,
            TRANSFER_COPY,
            TRANSFER_MOVE,
            REVEAL,
            ITEM_INFO,
            UP,
        ] {
            let state = if self.command_enabled(id, selected) {
                MF_ENABLED
            } else {
                MF_GRAYED
            };
            unsafe {
                EnableMenuItem(menu, u32::from(id), MF_BYCOMMAND | state);
            }
        }

        self.arrange_workspace(false);
    }
}

fn pane_summary(catalog: &Catalog, search: bool, selected: usize, parent_selected: bool) -> String {
    let n = catalog.len();
    let noun = match (search, n) {
        (true, 1) => "match",
        (true, _) => "matches",
        (false, 1) => "item",
        (false, _) => "items",
    };
    let mut count = if catalog.loading() {
        let activity = if search {
            "Searching…"
        } else {
            "Reading folder…"
        };
        format!("{activity}  ·  {n} {noun}")
    } else if catalog.error().is_some() {
        "Folder unavailable".into()
    } else if n == 0 && search {
        "No matching names".into()
    } else if n == 0 {
        "Empty folder".into()
    } else {
        format!("{n} {noun}")
    };
    if catalog.access() == Some(BrowseAccess::BrowseOnly) {
        count = format!("Browse only · {count}");
    }
    if selected > 0 {
        count.push_str(&format!("  ·  {selected} selected"));
    } else if parent_selected {
        count.push_str("  ·  Parent folder");
    }
    if catalog.omitted() > 0 {
        count.push_str(&format!("  ·  {} inaccessible", catalog.omitted()));
    }
    count
}

fn set_text_if_different(h: HWND, s: &str) {
    if ui::value(h) != OsStr::new(s) {
        ui::text(h, s);
    }
}
