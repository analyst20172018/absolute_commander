pub use crate::volume::BrowseAccess;
use crate::volume::{Volume, check_drive_type};
use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Component, Path, PathBuf, Prefix};
use windows_sys::Win32::Storage::FileSystem::*;

pub(super) fn blocked(attributes: u32) -> bool {
    attributes
        & (FILE_ATTRIBUTE_REPARSE_POINT
            | FILE_ATTRIBUTE_OFFLINE
            | FILE_ATTRIBUTE_RECALL_ON_OPEN
            | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS)
        != 0
}

pub(super) fn encode(value: &OsStr) -> Vec<u8> {
    value.encode_wide().flat_map(u16::to_le_bytes).collect()
}

pub(super) fn decode(value: &[u8]) -> OsString {
    let units: Vec<u16> = value
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(u16::from_le_bytes)
        .collect();
    OsString::from_wide(&units)
}

fn check_name(name: &OsStr) -> Result<(), String> {
    let text = name.to_string_lossy();
    let stem = text
        .split('.')
        .next()
        .unwrap_or("")
        .trim_end_matches(' ')
        .to_uppercase();
    let reserved = matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) || ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|number| {
            matches!(
                number,
                "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        })
    });
    if reserved
        || text.ends_with([' ', '.'])
        || text
            .chars()
            .any(|ch| ch < ' ' || ":<>|\"*?/\\".contains(ch))
    {
        return Err(format!("Unsupported Windows filename: {}", name.display()));
    }
    Ok(())
}

fn drive_path(path: &Path) -> Result<(PathBuf, Vec<&OsStr>), String> {
    let mut parts = path.components();
    let letter = match parts.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) if letter.is_ascii_alphabetic() => {
                letter
            }
            _ => {
                return Err(
                    "Choose a local drive-letter path. Network and device paths are unsupported."
                        .into(),
                );
            }
        },
        _ => return Err("Enter an absolute path on a local drive.".into()),
    };
    if parts.next() != Some(Component::RootDir) {
        return Err("Enter a full path beginning at the drive root.".into());
    }
    let mut names = Vec::new();
    for part in parts {
        match part {
            Component::Normal(name) => {
                check_name(name)?;
                names.push(name);
            }
            _ => return Err("Use a full path without parent-directory traversal.".into()),
        }
    }
    Ok((PathBuf::from(format!("{}:\\", char::from(letter))), names))
}

fn guarded_open(path: &Path, directory: bool) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(if directory {
            FILE_READ_ATTRIBUTES | FILE_TRAVERSE
        } else {
            FILE_READ_ATTRIBUTES
        })
        .share_mode(if directory {
            FILE_SHARE_READ
        } else {
            FILE_SHARE_READ | FILE_SHARE_WRITE
        })
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)
}

// Keep existing ancestors open without delete sharing while the caller starts enumeration.
// Mutation callers must bind and revalidate their own handles through commit.
fn open_chain(path: &Path, allow_missing: bool) -> Result<(BrowseAccess, Vec<File>), String> {
    let (mut current, names) = drive_path(path)?;
    check_drive_type(&current).map_err(|e| e.to_string())?;
    let root = guarded_open(&current, true)
        .map_err(|e| format!("Cannot open {}: {e}", current.display()))?;
    let access = Volume::from_root(&root)
        .map_err(|e| format!("Cannot identify {}: {e}", current.display()))?
        .access;
    if blocked(
        root.metadata()
            .map_err(|e| e.to_string())?
            .file_attributes(),
    ) {
        return Err("The drive root is a link or an offline placeholder.".into());
    }
    let mut handles = vec![root];
    let count = names.len();
    for (index, name) in names.into_iter().enumerate() {
        current.push(name);
        let directory = !allow_missing || index + 1 < count;
        let file = match guarded_open(&current, directory) {
            Ok(file) => file,
            Err(error) if allow_missing && error.kind() == io::ErrorKind::NotFound => break,
            Err(error) => return Err(format!("Cannot open {}: {error}", current.display())),
        };
        let meta = file
            .metadata()
            .map_err(|e| format!("Cannot inspect {}: {e}", current.display()))?;
        if blocked(meta.file_attributes()) {
            return Err(format!(
                "Links, mount points, and offline placeholders are unsupported: {}",
                current.display()
            ));
        }
        if directory && !meta.is_dir() {
            return Err(format!("Not a folder: {}", current.display()));
        }
        handles.push(file);
    }
    Ok((access, handles))
}

pub fn validate_local(path: &Path) -> Result<(), String> {
    browse_access(path).map(drop)
}

pub fn browse_access(path: &Path) -> Result<BrowseAccess, String> {
    open_chain(path, true).map(|(access, _)| access)
}

/// Match a manually entered folder name to the spelling in its parent's listing.
pub fn folder_name_on_disk(path: &Path) -> Option<OsString> {
    let _guards = open_chain(path, false).ok()?;
    std::fs::canonicalize(path)
        .ok()?
        .file_name()
        .map(OsStr::to_owned)
}

/// Reuse verified directory handles shared by successive search paths. Directory handles
/// deny renames while pinned, and deny writers when a directory could become a junction.
pub(super) struct FolderCursor {
    pub(super) root: PathBuf,
    pub(super) access: BrowseAccess,
    current: PathBuf,
    _root_handles: Vec<File>,
    descendants: Vec<File>,
}

impl FolderCursor {
    pub(super) fn new(root: &Path) -> Result<Self, String> {
        let (access, handles) = open_chain(root, false)?;
        Ok(Self {
            access,
            root: root.into(),
            current: root.into(),
            _root_handles: handles,
            descendants: Vec::new(),
        })
    }

    pub(super) fn enter(&mut self, folder: &Path) -> Result<(), String> {
        if !folder.starts_with(&self.root) {
            return Err("Directory outside search root.".into());
        }
        while !folder.starts_with(&self.current) {
            self.descendants.pop();
            self.current.pop();
        }
        let suffix = folder
            .strip_prefix(&self.current)
            .map_err(|e| e.to_string())?;
        for component in suffix.components() {
            let Component::Normal(name) = component else {
                return Err("Invalid directory entry.".into());
            };
            check_name(name)?;
            let next = self.current.join(name);
            let handle = guarded_open(&next, true).map_err(|e| e.to_string())?;
            let meta = handle.metadata().map_err(|e| e.to_string())?;
            if !meta.is_dir() || blocked(meta.file_attributes()) {
                return Err("Directory changed or became inaccessible.".into());
            }
            self.descendants.push(handle);
            self.current = next;
        }
        Ok(())
    }
}

pub fn roots() -> Vec<PathBuf> {
    let drives = unsafe { GetLogicalDrives() };
    (0u8..26)
        .filter(|n| drives & (1u32 << n) != 0)
        .map(|n| PathBuf::from(format!("{}:\\", char::from(b'A' + n))))
        .filter(|root| validate_local(root).is_ok())
        .collect()
}
