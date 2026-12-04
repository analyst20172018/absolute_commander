use std::fs::File;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::null_mut;
use windows::Win32::System::SystemServices::{FILE_READ_ONLY_VOLUME, FILE_SUPPORTS_REMOTE_STORAGE};
use windows_sys::Win32::Storage::FileSystem::{
    GetDriveTypeW, GetFinalPathNameByHandleW, GetVolumeInformationByHandleW, VOLUME_NAME_GUID,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BrowseAccess {
    BrowseOnly,
    FileOperations,
}

fn classify(filesystem: &str, flags: u32) -> io::Result<BrowseAccess> {
    let writable_format = if filesystem.eq_ignore_ascii_case("FAT32") {
        // Drive for desktop exposes a FAT32 interface backed by remote storage.
        // Ordinary FAT32 media remain browse-only.
        flags & FILE_SUPPORTS_REMOTE_STORAGE != 0
    } else if filesystem.eq_ignore_ascii_case("NTFS") || filesystem.eq_ignore_ascii_case("exFAT") {
        true
    } else {
        return Err(io::Error::other(format!(
            "Browsing the {filesystem} filesystem is unsupported."
        )));
    };
    Ok(if writable_format && flags & FILE_READ_ONLY_VOLUME == 0 {
        BrowseAccess::FileOperations
    } else {
        BrowseAccess::BrowseOnly
    })
}

pub(crate) fn check_drive_type(root: &Path) -> io::Result<()> {
    let wide: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
    if matches!(unsafe { GetDriveTypeW(wide.as_ptr()) }, 2 | 3) {
        Ok(())
    } else {
        Err(io::Error::other("Choose a fixed or removable drive."))
    }
}

pub(crate) struct Volume {
    pub guid: String,
    pub filesystem: String,
    pub access: BrowseAccess,
}

impl Volume {
    pub fn from_root(root: &File) -> io::Result<Self> {
        let handle = root.as_raw_handle();
        let mut final_name = [0u16; 128];
        let n = unsafe {
            GetFinalPathNameByHandleW(
                handle,
                final_name.as_mut_ptr(),
                final_name.len() as u32,
                VOLUME_NAME_GUID,
            )
        };
        if n == 0 {
            return Err(io::Error::last_os_error());
        }
        let final_name = final_name
            .get(..n as usize)
            .map(String::from_utf16_lossy)
            .ok_or_else(|| io::Error::other("Could not verify the mounted volume."))?;
        let (_, suffix) = final_name
            .strip_prefix(r"\\?\Volume{")
            .and_then(|path| path.split_once(r"}\"))
            .ok_or_else(|| io::Error::other("Could not verify the mounted volume."))?;
        let mut filesystem = [0u16; 64];
        let mut flags = 0;
        if unsafe {
            GetVolumeInformationByHandleW(
                handle,
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut flags,
                filesystem.as_mut_ptr(),
                filesystem.len() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let len = filesystem
            .iter()
            .position(|&n| n == 0)
            .unwrap_or(filesystem.len());
        let filesystem = String::from_utf16_lossy(&filesystem[..len]);
        let access = classify(&filesystem, flags)?;
        // A drive letter can be an alias for a subdirectory. Its unseen
        // ancestors were not pinned, so only a real volume root admits writes.
        let access = if suffix.is_empty() {
            access
        } else {
            BrowseAccess::BrowseOnly
        };
        Ok(Self {
            guid: final_name[..final_name.len() - suffix.len()].to_owned(),
            filesystem,
            access,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_READ_ATTRIBUTES,
    };

    #[test]
    fn mounted_drive_capabilities_apply_to_browsing_and_mutation() {
        use BrowseAccess::*;

        assert_eq!(classify("FAT32", 0).unwrap(), BrowseOnly);
        for (fs, flags) in [
            ("FaT32", FILE_SUPPORTS_REMOTE_STORAGE),
            ("NTFS", 0),
            ("exFAT", 0),
        ] {
            assert_eq!(classify(fs, flags).unwrap(), FileOperations);
            assert_eq!(
                classify(fs, flags | FILE_READ_ONLY_VOLUME).unwrap(),
                BrowseOnly
            );
        }
        for fs in ["FAT", "ReFS", ""] {
            assert!(classify(fs, FILE_SUPPORTS_REMOTE_STORAGE).is_err());
        }
    }

    #[test]
    fn a_drive_root_that_resolves_to_a_subdirectory_only_admits_browsing() {
        // A SUBST drive root opens the underlying directory itself.
        let directory = OpenOptions::new()
            .access_mode(FILE_READ_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(std::env::temp_dir())
            .unwrap();
        assert_eq!(
            Volume::from_root(&directory).unwrap().access,
            BrowseAccess::BrowseOnly
        );
    }
}
