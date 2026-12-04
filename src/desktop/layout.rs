use super::*;

// Shared column edges keep each footer aligned with the file list it describes.
fn pane_columns(width: i32) -> [(i32, i32); 2] {
    let (margin, gutter) = if width < 620 { (8, 8) } else { (16, 12) };
    let middle = margin + (width - 2 * margin - gutter) / 2;
    [(margin, middle), (middle + gutter, width - margin)]
}

impl App {
    pub(super) fn layout(&mut self) {
        self.arrange_workspace(true);
    }

    fn arrange_workspace(&mut self, full_layout: bool) {
        let (width, height) = ui::client(self.hwnd);
        if width < 12 || height < 12 {
            return;
        }
        let (w, h) = (
            (width as f32 / self.scale) as i32,
            (height as f32 / self.scale) as i32,
        );
        let list_bottom = self.place_footer(w, h);
        if !full_layout && self.list_bottom == list_bottom {
            return;
        }
        self.list_bottom = list_bottom;
        let columns = pane_columns(w);
        let margin = columns[0].0;
        let gap = 8;
        let row = 32;
        let right = w - margin;
        let scale = self.scale;
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let place = |handle, x, y, ww, hh| ui::place(handle, px(x), px(y), px(ww), px(hh));
        let compact = w < 620;
        let themed = theme::themed();
        let row = if themed { 36 } else { row };
        // Themed commands fit their name and shortcut; standard buttons keep fixed widths.
        let fit = |button: HWND, width: i32| {
            theme::button_width(button).map_or(width, |w| (w as f32 / scale).ceil() as i32)
        };
        let mut x = margin;
        for (button, width) in [(self.back, 64), (self.refresh_btn, 82), (self.new_btn, 122)] {
            let width = fit(button, width);
            place(button, x, 8, width, row);
            x += width + gap;
        }
        let actions = [
            (self.copy, 76),
            (self.mv, 76),
            (self.rename_btn, 92),
            (self.delete_btn, 88),
        ]
        .map(|(button, width)| {
            (
                button,
                fit(button, if compact { width } else { width + 20 }),
            )
        });
        let action_count = actions.len() as i32;
        let actions_width =
            actions.iter().map(|(_, width)| width).sum::<i32>() + (action_count - 1) * gap;
        // Share any shortage across the buttons' padding. Each button measures
        // its label and shortcut again when painting at the resulting width.
        let overflow = (actions_width - (right - margin)).max(0);
        let trim = (overflow + action_count - 1) / action_count;
        x += gap;
        let actions_y = if x + actions_width > right {
            x = margin;
            8 + row + 4
        } else {
            8
        };
        for (button, width) in actions {
            let width = width - trim;
            place(button, x, actions_y, width, row);
            x += width + gap;
        }
        let rule_y = actions_y + row + 8;
        let path_y = rule_y + if themed { 14 } else { 8 };
        theme::update_decor(|d| {
            d.rule_y = px(rule_y);
            d.divider_x = px((columns[0].1 + columns[1].0) / 2);
            d.divider_top = px(path_y);
        });
        let fields_inline = columns[0].1 - margin >= 760;
        let search_y = if fields_inline { path_y } else { path_y + 33 };
        let list_y = search_y + 33;
        let scrollbar_width =
            unsafe { GetSystemMetricsForDpi(SM_CXVSCROLL, GetDpiForWindow(self.hwnd)) };
        for (p, (x, end)) in self.panes_left_to_right().into_iter().zip(columns) {
            let pw = end - x;
            let path_width = if fields_inline {
                pw * 59 / 100
            } else {
                pw - 50
            };
            place(p.path_edit, x, path_y, path_width, 29);
            place(p.go, x + path_width + 4, path_y, 46, 29);
            let search_x = if fields_inline {
                x + path_width + 60
            } else {
                x
            };
            let find_width = if pw < 300 { 46 } else { 62 };
            let search_width = x + pw - search_x - find_width - 4;
            place(p.query_edit, search_x, search_y, search_width, 29);
            place(p.find, x + pw - find_width, search_y, find_width, 29);
            place(p.list, x, list_y, pw, list_bottom - list_y);
            let (lw, _) = ui::client(p.list);
            // While a scan is in flight, leave room for the vertical scrollbar.
            // On a scrolling list, Windows already excludes it from the client width.
            let scrolling = unsafe { GetWindowLongW(p.list, GWL_STYLE) as u32 & WS_VSCROLL != 0 };
            let avail = if scrolling { lw } else { lw - scrollbar_width };
            let parent = if p.query.is_some() {
                avail * 35 / 100
            } else {
                0
            };
            // Reserve room for the localized date and time when the pane is wide enough.
            let modified = if pw >= 420 && p.query.is_none() {
                self.px(match (themed, pw > 600) {
                    (true, true) => 200,
                    (true, false) => 172,
                    (false, true) => 190,
                    (false, false) => 138,
                })
            } else {
                0
            };
            let size = if pw >= 300 {
                self.px(if themed { 100 } else { 78 })
            } else {
                0
            };
            ui::column(p.list, 0, (avail - parent - modified - size).max(52));
            ui::column(p.list, 1, modified);
            ui::column(p.list, 2, size);
            ui::column(p.list, 3, parent);
        }
        // After reflow, repaint the children too. Windows may have copied pixels
        // from an edit field into the new position of a neighboring button.
        unsafe {
            RedrawWindow(
                self.hwnd,
                null(),
                null_mut(),
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN,
            );
        }
    }

    // Lay out the footers independently so a selection change usually only moves
    // labels. The file lists need resizing only when the footer height changes.
    fn place_footer(&self, w: i32, h: i32) -> i32 {
        let columns = pane_columns(w).map(|(start, end)| (self.px(start), self.px(end)));
        let (left, right) = (columns[0].0, columns[1].1);
        let input_y = self.px(h - 38);
        let gap = self.px(8);
        let run_width = self.px(60);
        let run_x = right - run_width;
        ui::place(
            self.command_edit,
            left,
            input_y,
            run_x - gap - left,
            self.px(30),
        );
        ui::place(self.run_command, run_x, input_y, run_width, self.px(30));

        let mut bottom = input_y - gap;
        let recovery = !self.recovery.is_empty();
        let notice = !self.last_status.is_empty();
        ui::visible(self.recover, recovery);
        ui::visible(self.status, notice);
        if recovery || notice {
            let height = self.px(if recovery { 32 } else { 24 });
            let recover_width = if recovery { self.px(170) } else { 0 };
            if recovery {
                ui::place(
                    self.recover,
                    right - recover_width,
                    bottom - height,
                    recover_width,
                    height,
                );
            }
            if notice {
                ui::place(
                    self.status,
                    left,
                    bottom - height,
                    right - left - recover_width,
                    height,
                );
            }
            bottom -= height + self.px(4);
        }

        let panes = self.panes_left_to_right();
        let line = self.px(20);
        let mut summary_height = line;
        for (p, (x, end)) in panes.into_iter().zip(columns) {
            let summary = ui::value(p.summary);
            let text = summary.to_string_lossy();
            // An unsubmitted path draft can add the real destination below the count.
            // Limit that path to one line so a deep folder cannot displace the file list.
            let (count, path_height) = text
                .split_once("\r\n")
                .map_or((&*text, 0), |(count, _)| (count, line));
            let count_height = if ui::text_width(p.summary, count) > end - x {
                ui::wrapped_text_height(p.summary, count, end - x).max(line)
            } else {
                line
            };
            summary_height = summary_height.max(count_height + path_height);
        }
        theme::update_decor(|d| d.divider_bottom = bottom);
        let summary_y = bottom - summary_height;
        for (p, (x, end)) in panes.into_iter().zip(columns) {
            ui::place(p.summary, x, summary_y, end - x, summary_height);
        }
        ((summary_y - self.px(6)) as f32 / self.scale).floor() as i32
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
        let selected = selection[self.active].0;
        let transfer_enabled = self.command_enabled(TRANSFER_COPY, selected);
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
            if i != self.active && transfer_enabled {
                count = format!("Destination · {count}");
                // A path draft does not change the folder that will receive the files.
                if ui::value(p.path_edit) != p.root.as_os_str() {
                    count.push_str(&format!("\r\n{}", p.root.display()));
                }
            }
            set_text_if_different(p.summary, &count);
            self.names.set(p.summary, format!("{side} pane: {count}"));
            let prefix = if i == self.active { "Active  ·  " } else { "" };
            self.names.set(
                p.path_edit,
                format!("{side} folder path, {}", p.root.display()),
            );
            self.names.set(
                p.query_edit,
                format!("{side} folder search, {}", p.root.display()),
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
        for button in [self.copy, self.mv] {
            let caption = ui::value(button);
            self.names.set_button(
                button,
                format!("{} {items} to {dest}", caption.to_string_lossy()),
            );
        }
        ui::enable(self.copy, transfer_enabled);
        ui::enable(self.mv, transfer_enabled);
        ui::enable(self.new_btn, self.command_enabled(NEW, selected));
        ui::enable(self.rename_btn, self.command_enabled(RENAME, selected));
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
        ui::enable(self.back, !pane.history.is_empty() || pane.query.is_some());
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
