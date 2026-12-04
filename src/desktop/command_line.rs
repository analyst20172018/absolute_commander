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
            Ok(()) => ui::text(self.command_edit, ""),
            Err(error) => self.error(
                "Cannot start Windows PowerShell",
                format!("Folder: {}\n{error}", folder.display()),
            ),
        }
    }
}
