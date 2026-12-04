use super::*;
use std::mem::offset_of;
use windows_sys::Win32::Foundation::ERROR_NO_MORE_FILES;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FULL_DIR_INFO, FileFullDirectoryInfo, GetFileInformationByHandleEx,
};

/// A bounded batch of directory entries, read from the handle we already verified.
pub(super) struct Children {
    buffer: Vec<u64>,
    offset: Option<usize>,
}

impl Children {
    pub(super) fn new() -> Self {
        Self {
            buffer: vec![0; 1024],
            offset: None,
        }
    }

    pub(super) fn next(&mut self, folder: &File) -> io::Result<Option<(OsString, u32)>> {
        let capacity = self.buffer.len() * size_of::<u64>();
        loop {
            let offset = match self.offset {
                Some(offset) => offset,
                None => {
                    if unsafe {
                        GetFileInformationByHandleEx(
                            folder.as_raw_handle(),
                            FileFullDirectoryInfo,
                            self.buffer.as_mut_ptr().cast(),
                            capacity as u32,
                        )
                    } == 0
                    {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                            return Ok(None);
                        }
                        return Err(error);
                    }
                    0
                }
            };
            let bad_record =
                || io::Error::new(io::ErrorKind::InvalidData, "Invalid directory listing.");
            if !offset.is_multiple_of(align_of::<FILE_FULL_DIR_INFO>())
                || offset + size_of::<FILE_FULL_DIR_INFO>() > capacity
            {
                return Err(bad_record());
            }
            // Windows packs aligned records with variable-length UTF-16 names.
            let entry = unsafe {
                &*self
                    .buffer
                    .as_ptr()
                    .byte_add(offset)
                    .cast::<FILE_FULL_DIR_INFO>()
            };
            let name_start = offset + offset_of!(FILE_FULL_DIR_INFO, FileName);
            let name_end = name_start + entry.FileNameLength as usize;
            if !entry.FileNameLength.is_multiple_of(2) || name_end > capacity {
                return Err(bad_record());
            }
            self.offset = match entry.NextEntryOffset {
                0 => None,
                advance => {
                    let next = offset + advance as usize;
                    if next < name_end || next >= capacity {
                        return Err(bad_record());
                    }
                    Some(next)
                }
            };
            let name = unsafe {
                std::slice::from_raw_parts(
                    self.buffer.as_ptr().byte_add(name_start).cast::<u16>(),
                    entry.FileNameLength as usize / 2,
                )
            };
            if name != [46] && name != [46, 46] {
                let name = OsString::from_wide(name);
                if Path::new(&name).file_name() != Some(name.as_os_str()) {
                    return Err(bad_record());
                }
                return Ok(Some((name, entry.FileAttributes)));
            }
        }
    }
}
