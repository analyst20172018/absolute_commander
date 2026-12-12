use super::*;

// Far's bracket shortcuts use the two keys immediately to the right of P.
fn bracket_is_right(message: &MSG) -> Option<bool> {
    let key = message.wParam as u16;
    match (message.lParam >> 16) & 0xff {
        0x1a => Some(false),
        0x1b => Some(true),
        0 if key == VK_OEM_4 => Some(false),
        0 if key == VK_OEM_6 => Some(true),
        _ => None,
    }
}

impl App {
    pub(super) fn command_text_changed(&mut self) {
        let draft = ui::value(self.command_edit);
        ui::enable(self.run_command, !draft.to_string_lossy().trim().is_empty());
        // The edit also reports EN_CHANGE when we fill it with a chosen command.
        if draft == self.history_prefix {
            return;
        }
        self.history_prefix = draft;
        if unsafe { GetFocus() } != self.command_edit {
            self.dismiss_command_history();
            return;
        }
        let matches = self.command_history.suggestions(&self.history_prefix);
        if matches.is_empty() {
            self.dismiss_command_history();
            return;
        }
        ui::send(self.history_list, LB_RESETCONTENT, 0, 0);
        self.history_matches.clear();
        for command in matches {
            let added = ui::send(
                self.history_list,
                LB_ADDSTRING,
                0,
                ui::wide(&command).as_ptr() as isize,
            );
            if added >= 0 {
                self.history_matches.push(command);
            }
        }
        self.arrange_workspace(false);
        ui::visible(self.history_list, !self.history_matches.is_empty());
    }

    pub(super) fn dismiss_command_history(&mut self) {
        if !self.history_matches.is_empty() {
            ui::visible(self.history_list, false);
            ui::send(self.history_list, LB_RESETCONTENT, 0, 0);
            self.history_matches.clear();
            self.arrange_workspace(false);
        }
    }

    pub(super) fn accept_command_history(&mut self) -> bool {
        let selected = ui::send(self.history_list, LB_GETCURSEL, 0, 0);
        let Some(command) = self.history_matches.get(selected as usize) else {
            return false;
        };
        self.history_prefix.clone_from(command);
        ui::text(self.command_edit, command);
        ui::focus(self.command_edit);
        let end = unsafe { GetWindowTextLengthW(self.command_edit) };
        ui::send(self.command_edit, EM_SETSEL, end as usize, end as isize);
        self.dismiss_command_history();
        true
    }

    pub(super) fn command_history_key(&mut self, message: &MSG) -> bool {
        if self.history_matches.is_empty() {
            return false;
        }
        match message.wParam as u16 {
            key @ (VK_DOWN | VK_UP) => {
                let current = ui::send(self.history_list, LB_GETCURSEL, 0, 0);
                let last = self.history_matches.len() as isize - 1;
                let next = if key == VK_DOWN {
                    (current + 1).min(last)
                } else if current < 0 {
                    last
                } else {
                    (current - 1).max(0)
                };
                ui::send(self.history_list, LB_SETCURSEL, next as usize, 0);
                unsafe {
                    NotifyWinEvent(
                        EVENT_OBJECT_SELECTION,
                        self.history_list,
                        OBJID_CLIENT,
                        next as i32 + 1,
                    )
                };
                true
            }
            VK_RETURN => !key_repeated(message) && self.accept_command_history(),
            VK_ESCAPE => {
                ui::focus(self.command_edit);
                self.dismiss_command_history();
                true
            }
            _ => false,
        }
    }

    pub(super) fn insert_command_argument(&mut self, message: &MSG, shift: bool) -> bool {
        let key = message.wParam as u16;
        let folder = bracket_is_right(message).map(|right| {
            let first = if shift { self.active } else { self.left_pane };
            if right { 1 - first } else { first }
        });
        if folder.is_none() && (shift || (key != VK_RETURN && key != u16::from(b'J'))) {
            return false;
        }
        if key_repeated(message) {
            return true;
        }
        let argument = match folder {
            Some(p) => self.panes[p].root.as_os_str().to_owned(),
            None => match self.focused_command_name() {
                Ok(Some(name)) => name,
                Ok(None) => {
                    self.say("Focus a file or folder to insert its name.");
                    return true;
                }
                Err(error) => {
                    self.error("Cannot insert the item name", error);
                    return true;
                }
            },
        };
        let literal = ui::wide(shell::powershell_literal(&argument));
        ui::send(
            self.command_edit,
            EM_REPLACESEL,
            1,
            literal.as_ptr() as isize,
        );
        ui::focus(self.command_edit);
        true
    }

    fn focused_command_name(&self) -> Result<Option<OsString>, String> {
        let pane = &self.panes[self.active];
        let Some(row) = ui::focused_row(pane.list).filter(|_| !pane.listing) else {
            return Ok(None);
        };
        display(|d| {
            let listing = &mut d.listings[self.active];
            let Some(index) = listing.catalog_index(row) else {
                return Ok(Some(OsString::from("..")));
            };
            Ok(listing.catalog.entry_for_action(index)?.map(|entry| {
                if pane.query.is_some() {
                    // A recursive search can contain several files with the same leaf name.
                    entry
                        .path
                        .strip_prefix(&pane.root)
                        .unwrap_or(&entry.path)
                        .as_os_str()
                        .to_owned()
                } else {
                    entry.name
                }
            }))
        })
    }

    pub(super) fn run_command_line(&mut self) {
        let command = ui::value(self.command_edit);
        ui::focus(self.command_edit);
        if command.to_string_lossy().trim().is_empty() {
            return;
        }
        let folder = &self.panes[self.active].root;
        match shell::run_powershell(folder, &command) {
            Ok(()) => {
                self.dismiss_command_history();
                ui::text(self.command_edit, "");
                if let Err(error) = self.command_history.record(&command) {
                    self.say(format!(
                        "PowerShell started. Could not save command history · {error}"
                    ));
                }
            }
            Err(error) => self.error(
                "Cannot start Windows PowerShell",
                format!("Folder: {}\n{error}", folder.display()),
            ),
        }
    }
}
