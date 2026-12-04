use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use super::storage::{canceled, err};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::*;

struct Enumerator(HANDLE);
impl Drop for Enumerator {
    fn drop(&mut self) {
        unsafe {
            FindClose(self.0);
        }
    }
}

fn names(path: &Path, file: &File, ntfs: bool) -> io::Result<Vec<OsString>> {
    if file.metadata()?.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED != 0 {
        return Err(err(
            "Encrypted files require preservation of their encryption and are unsupported.",
        ));
    }
    if !ntfs {
        return Ok(vec![]);
    }
    let path: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut data = WIN32_FIND_STREAM_DATA::default();
    let raw = unsafe {
        FindFirstStreamW(
            path.as_ptr(),
            FindStreamInfoStandard,
            (&mut data as *mut WIN32_FIND_STREAM_DATA).cast(),
            0,
        )
    };
    if raw == INVALID_HANDLE_VALUE {
        let e = io::Error::last_os_error();
        if e.raw_os_error() == Some(38) {
            return Ok(vec![]);
        }
        return Err(e);
    }
    let _enumerator = Enumerator(raw);
    let mut names = vec![];
    loop {
        let len = data
            .cStreamName
            .iter()
            .position(|c| *c == 0)
            .unwrap_or(data.cStreamName.len());
        let name = OsString::from_wide(&data.cStreamName[..len]);
        if name != OsStr::new("::$DATA") {
            names.push(name);
        }
        if unsafe { FindNextStreamW(raw, (&mut data as *mut WIN32_FIND_STREAM_DATA).cast()) } == 0 {
            let e = io::Error::last_os_error();
            if e.raw_os_error() != Some(38) {
                return Err(e);
            }
            break;
        }
    }
    names.sort();
    Ok(names)
}

pub(super) fn plain_directory(path: &Path, file: &File, ntfs: bool) -> io::Result<()> {
    if !names(path, file, ntfs)?.is_empty() {
        return Err(err(
            "A directory with named data streams cannot be split into individual transfers.",
        ));
    }
    Ok(())
}
#[derive(Default)]
pub(super) struct Streams(Vec<(OsString, File)>);
impl Streams {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn read(path: &Path, file: &File, ntfs: bool) -> io::Result<Self> {
        let mut handles = vec![];
        for name in names(path, file, ntfs)? {
            let mut entry = path.as_os_str().to_os_string();
            entry.push(&name);
            let stream = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_NO_RECALL | FILE_FLAG_OPEN_REPARSE_POINT)
                .open(PathBuf::from(entry))?;
            handles.push((name, stream));
        }
        let object = Self(handles);
        object.check(path, file, ntfs)?;
        Ok(object)
    }
    pub fn check(&self, path: &Path, file: &File, ntfs: bool) -> io::Result<()> {
        if !names(path, file, ntfs)?
            .iter()
            .eq(self.0.iter().map(|(n, _)| n))
        {
            return Err(err(
                "The list of data streams changed. Both originals were retained.",
            ));
        }
        Ok(())
    }
    // Use the same name, length and digest encoding as a full-file fingerprint so
    // an approved omission can still be checked if the original needs removal later.
    pub fn download_mark(&self, stop: &AtomicBool) -> io::Result<Option<Vec<u8>>> {
        let [(name, stream)] = self.0.as_slice() else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case(OsStr::new(":Zone.Identifier:$DATA")) {
            return Ok(None);
        }
        let mut evidence = stream_header(name, stream.metadata()?.len());
        let digest = read_write_digest(stream, None, stop, &mut vec![0; 64 * 1024], &mut |_| {})?;
        evidence.extend_from_slice(&digest);
        Ok(Some(evidence))
    }
    pub fn create(&self, path: &Path, ntfs: bool) -> io::Result<Self> {
        if !ntfs && !self.0.is_empty() {
            return Err(err(
                "The destination filesystem cannot store this file's named data streams.",
            ));
        }
        let mut targets = vec![];
        for (name, _) in &self.0 {
            let mut entry = path.as_os_str().to_owned();
            entry.push(name);
            let f = OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .open(PathBuf::from(entry))?;
            targets.push((name.clone(), f));
        }
        Ok(Self(targets))
    }
    pub fn sync(&self) -> io::Result<()> {
        for (_, f) in &self.0 {
            f.sync_all()?;
        }
        Ok(())
    }
    pub fn content(
        &self,
        base: &File,
        to: Option<(&File, &Self)>,
        stop: &AtomicBool,
    ) -> io::Result<Vec<u8>> {
        self.digest_streams(base, to, stop, |_| {})
    }
    pub fn content_with_progress(
        &self,
        base: &File,
        to: Option<(&File, &Self)>,
        stop: &AtomicBool,
        mut progress: impl FnMut(u64, u64),
    ) -> io::Result<Vec<u8>> {
        let mut total = base.metadata()?.len();
        for (_, stream) in &self.0 {
            total = total.saturating_add(stream.metadata()?.len());
        }
        let mut done = 0u64;
        progress(done, total);
        self.digest_streams(base, to, stop, |chunk| {
            done = done.saturating_add(chunk);
            progress(done, total);
        })
    }
    fn digest_streams(
        &self,
        base: &File,
        to: Option<(&File, &Self)>,
        stop: &AtomicBool,
        mut advance: impl FnMut(u64),
    ) -> io::Result<Vec<u8>> {
        let mut buffer = vec![0u8; 256 * 1024];
        let main = read_write_digest(
            base,
            to.map(|(base, _)| base),
            stop,
            &mut buffer,
            &mut advance,
        )?;
        // Keep plain-file receipts compatible with the original SHA-256 representation.
        if self.0.is_empty() {
            return Ok(main.to_vec());
        }
        let mut hash = named_streams_hash(&main);
        for (i, (name, file)) in self.0.iter().enumerate() {
            hash.update(stream_header(name, file.metadata()?.len()));
            let target = to.map(|(_, set)| &set.0[i].1);
            hash.update(read_write_digest(
                file,
                target,
                stop,
                &mut buffer,
                &mut advance,
            )?);
        }
        Ok(hash.finalize().to_vec())
    }
}
fn stream_header(name: &OsStr, len: u64) -> Vec<u8> {
    let wide: Vec<_> = name.encode_wide().flat_map(u16::to_le_bytes).collect();
    let mut header = Vec::with_capacity(16 + wide.len());
    header.extend_from_slice(&(wide.len() as u64).to_le_bytes());
    header.extend_from_slice(&wide);
    header.extend_from_slice(&len.to_le_bytes());
    header
}
fn named_streams_hash(main: &[u8]) -> Sha256 {
    let mut hash = Sha256::new();
    hash.update(b"Absolute Commander named streams v1\0");
    hash.update(main);
    hash
}
pub(super) fn digest_with_download_mark(main: &[u8], mark: &[u8]) -> Vec<u8> {
    let mut hash = named_streams_hash(main);
    hash.update(mark);
    hash.finalize().to_vec()
}
fn read_write_digest(
    mut file: &File,
    mut to: Option<&File>,
    stop: &AtomicBool,
    buffer: &mut [u8],
    advance: &mut impl FnMut(u64),
) -> io::Result<[u8; 32]> {
    file.rewind()?;
    let mut hash = Sha256::new();
    let mut size = 0;
    loop {
        canceled(stop)?;
        let n = file.read(buffer)?;
        if n == 0 {
            break;
        }
        if let Some(target) = to.as_mut() {
            target.write_all(&buffer[..n])?;
        }
        hash.update(&buffer[..n]);
        size += n as u64;
        advance(n as u64);
    }
    if size != file.metadata()?.len() {
        return Err(err("The stream's length changed during the transfer."));
    }
    Ok(hash.finalize().into())
}
pub(super) fn fingerprint(
    path: &Path,
    file: &File,
    ntfs: bool,
    stop: &AtomicBool,
) -> io::Result<Vec<u8>> {
    let streams = Streams::read(path, file, ntfs)?;
    let hash = streams.content(file, None, stop)?;
    streams.check(path, file, ntfs)?;
    Ok(hash)
}
