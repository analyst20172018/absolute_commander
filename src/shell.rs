//! Windows Shell integration. All clipboard objects and modal dialogs belong to their STA.
mod button_provider;
pub(crate) use button_provider::attach as name_button;
mod clipboard;
mod deletion;
pub(crate) mod dialogs;
mod directory;
mod permanent;
mod powershell;
mod preview;
mod selection;
#[cfg(test)]
mod tests;
mod viewer;
use selection::{BoundEntry, SHARE, capture_clipboard_tree};

pub use clipboard::{
    ClipboardFiles, drain_clipboard_cleanup, read_file_clipboard, set_file_clipboard,
};
pub use deletion::{DeleteOutcome, DeletePhase, DeleteProgress, delete};
pub use dialogs::{ConflictChoice, ask_name, compare, review_download_mark, transfer_details};
pub use permanent::delete_permanently;
pub use powershell::{powershell_literal, run_powershell};
pub(crate) use preview::preview_text;
pub use preview::view;

use crate::transfer::storage::{dispose, open_entry, pin_parent};
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::marker::PhantomData;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use windows::Win32::Foundation::{ERROR_CANCELLED, HANDLE, HWND};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HRESULT, PCWSTR, w};

pub struct Apartment(PhantomData<Rc<()>>);

pub fn initialize() -> io::Result<Apartment> {
    unsafe { OleInitialize(None)? };
    Ok(Apartment(PhantomData))
}

impl Drop for Apartment {
    fn drop(&mut self) {
        clipboard::on_shutdown();
        unsafe { OleUninitialize() };
    }
}

fn hwnd(owner: isize) -> Option<HWND> {
    (owner != 0).then_some(HWND(owner as *mut _))
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn mutation_slot() -> io::Result<std::sync::MutexGuard<'static, ()>> {
    crate::transfer::try_mutation_guard().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::WouldBlock,
            "Another file operation is changing files. Retry when it finishes.",
        )
    })
}

fn local(path: &Path) -> io::Result<()> {
    crate::catalog::validate_local(path).map_err(invalid)
}

fn shell_item(path: &Path) -> io::Result<IShellItem> {
    local(path)?;
    // Resolve the leaf in its filesystem parent, as when browsing into it.
    // The Shell's virtual profile view can omit AppData even with hidden items enabled.
    if let (Some(parent), Some(leaf)) = (path.parent(), path.file_name()) {
        let parent_name = wide(parent.as_os_str());
        let leaf = wide(leaf);
        if let Ok(item) = unsafe {
            SHCreateItemFromParsingName(PCWSTR(parent_name.as_ptr()), None).and_then(
                |parent: IShellItem| {
                    SHCreateItemFromRelativeName(&parent, PCWSTR(leaf.as_ptr()), None)
                },
            )
        } {
            return Ok(item);
        }
    }
    let name = wide(path.as_os_str());
    Ok(unsafe { SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)? })
}

fn shell_path(item: &IShellItem) -> windows::core::Result<PathBuf> {
    unsafe {
        let name = item.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(OsString::from_wide(name.as_wide()));
        CoTaskMemFree(Some(name.0.cast()));
        Ok(path)
    }
}

pub fn choose_folder(
    owner: isize,
    initial: &Path,
) -> io::Result<Option<(PathBuf, crate::catalog::BrowseAccess)>> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        dialog.SetOptions(
            dialog.GetOptions()?
                | FOS_PICKFOLDERS
                | FOS_FORCEFILESYSTEM
                | FOS_FORCESHOWHIDDEN
                | FOS_PATHMUSTEXIST
                | FOS_NOCHANGEDIR
                | FOS_DONTADDTORECENT,
        )?;
        dialog.SetTitle(w!("Choose a local folder"))?;
        // Windows retains its recent location. An unavailable pane (for example
        // a disconnected drive) must still allow choosing another folder.
        if let Ok(folder) = shell_item(initial) {
            let _ = dialog.SetDefaultFolder(&folder);
        }
        if let Err(error) = dialog.Show(hwnd(owner)) {
            if error.code() == HRESULT::from_win32(ERROR_CANCELLED.0) {
                return Ok(None);
            }
            return Err(error.into());
        }
        let result = shell_path(&dialog.GetResult()?)?;
        let access = crate::catalog::browse_access(&result).map_err(invalid)?;
        Ok(Some((result, access)))
    }
}

pub fn open(owner: isize, path: &Path) -> io::Result<()> {
    local(path)?;
    associated_action(owner, path, "open")
}

pub fn edit(owner: isize, path: &Path) -> io::Result<()> {
    if crate::catalog::browse_access(path).map_err(invalid)?
        == crate::catalog::BrowseAccess::BrowseOnly
    {
        return Err(invalid("This folder supports browsing only."));
    }
    associated_action(owner, path, "edit")
}

fn associated_action(owner: isize, path: &Path, action: &str) -> io::Result<()> {
    let path = wide(path.as_os_str());
    let verb = wide(OsStr::new(action));
    let result = unsafe {
        ShellExecuteW(
            hwnd(owner),
            PCWSTR(verb.as_ptr()),
            PCWSTR(path.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
    let code = result.0 as isize;
    if action == "edit" && code == SE_ERR_NOASSOC as isize {
        Err(io::Error::other(
            "Windows has no registered editor for this file type.",
        ))
    } else if code <= 32 {
        Err(io::Error::other(format!(
            "Windows could not {action} this item using its associated application (Shell error {code})."
        )))
    } else {
        Ok(())
    }
}

fn validate_leaf(name: &OsStr) -> io::Result<()> {
    let units: Vec<_> = name.encode_wide().collect();
    let bad = units.is_empty()
        || units
            .iter()
            .any(|&u| u < 32 || (u < 128 && b"<>:\"/\\|?*".contains(&(u as u8))))
        || matches!(units.last(), Some(32 | 46));
    let string = name.to_string_lossy();
    let base = string
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_uppercase();
    let reserved = matches!(
        base.as_str(),
        "CON" | "NUL" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|p| {
        base.strip_prefix(p).is_some_and(|s| {
            matches!(
                s,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if bad || reserved {
        return Err(invalid(
            "Enter a single valid Windows name without a trailing period or space.",
        ));
    }
    Ok(())
}

fn raw(file: &File) -> HANDLE {
    HANDLE(file.as_raw_handle())
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    volume: u32,
    index: u64,
    size: u64,
    modified: u64,
    attributes: u32,
}

fn identity(file: &File) -> io::Result<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(raw(file), &mut info)? };
    Ok(Identity {
        volume: info.dwVolumeSerialNumber,
        index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
        size: ((info.nFileSizeHigh as u64) << 32) | info.nFileSizeLow as u64,
        modified: ((info.ftLastWriteTime.dwHighDateTime as u64) << 32)
            | info.ftLastWriteTime.dwLowDateTime as u64,
        attributes: info.dwFileAttributes,
    })
}

fn parent_of(path: &Path) -> io::Result<&Path> {
    path.parent()
        .ok_or_else(|| invalid("A drive root cannot be changed."))
}

pub fn create_folder(parent: &Path, name: &OsStr) -> io::Result<PathBuf> {
    validate_leaf(name)?;
    let path = parent.join(name);
    local(&path)?;
    let _pins = pin_parent(&path)?;
    std::fs::create_dir(&path)?;
    Ok(path)
}

pub fn rename(path: &Path, name: &OsStr) -> io::Result<PathBuf> {
    validate_leaf(name)?;
    let parent = parent_of(path)?;
    local(path)?;
    local(&parent.join(name))?;
    let _pins = pin_parent(&parent.join(name))?;
    let source = open_entry(path, DELETE.0 | FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ.0)?;
    let target = parent.join(name);
    if path.file_name() == Some(name) {
        return Ok(target);
    }
    crate::transfer::storage::rename(&source, &target)?;
    Ok(target)
}
