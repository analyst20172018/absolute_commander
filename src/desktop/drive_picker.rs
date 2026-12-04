use super::*;
use std::io;
use std::path::{Component, Prefix};

fn drive_letter(path: &Path) -> Option<u8> {
    let Component::Prefix(prefix) = path.components().next()? else {
        return None;
    };
    match prefix.kind() {
        Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(letter.to_ascii_uppercase()),
        _ => None,
    }
}

pub(super) fn choose(
    owner: HWND,
    anchor: HWND,
    current_folder: &Path,
) -> Result<Option<PathBuf>, String> {
    let roots = catalog::roots();
    if roots.is_empty() {
        return Err("No supported drives are available.".into());
    }
    let current_drive = drive_letter(current_folder);
    let mut rect = RECT::default();
    unsafe {
        if GetWindowRect(anchor, &mut rect) == 0 {
            return Err(io::Error::last_os_error().to_string());
        }
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return Err(io::Error::last_os_error().to_string());
        }
        for (index, root) in roots.iter().enumerate() {
            let flags = if drive_letter(root) == current_drive {
                MF_STRING | MF_CHECKED
            } else {
                MF_STRING
            };
            let label = ui::wide(format!("&{}", root.display()));
            if AppendMenuW(menu, flags, index + 1, label.as_ptr()) == 0 {
                let error = io::Error::last_os_error();
                DestroyMenu(menu);
                return Err(error.to_string());
            }
        }
        let id = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_NONOTIFY,
            rect.left,
            rect.bottom,
            0,
            owner,
            null(),
        );
        DestroyMenu(menu);
        if id == 0 {
            Ok(None)
        } else {
            Ok(roots.into_iter().nth((id - 1) as usize))
        }
    }
}
