use std::ffi::{OsStr, OsString};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{offset_of, size_of};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use super::streams::{Streams, digest_with_download_mark};
use crate::volume::{BrowseAccess, Volume, check_drive_type};
use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Security::{
    DACL_SECURITY_INFORMATION, GROUP_SECURITY_INFORMATION, GetKernelObjectSecurity, GetLengthSid,
    GetSecurityDescriptorControl, GetSecurityDescriptorDacl, GetSecurityDescriptorGroup,
    GetSecurityDescriptorOwner, GetSecurityDescriptorSacl, LABEL_SECURITY_INFORMATION,
    OWNER_SECURITY_INFORMATION, PROTECTED_DACL_SECURITY_INFORMATION, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, SetKernelObjectSecurity, UNPROTECTED_DACL_SECURITY_INFORMATION,
};
use windows_sys::Win32::Storage::FileSystem::*;

use super::FileInfo;

pub(super) fn err(message: impl Into<String>) -> io::Error {
    io::Error::other(message.into())
}
fn wide(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(Some(0)).collect()
}
const ALL_SHARE: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
const BLOCKED: u32 = FILE_ATTRIBUTE_REPARSE_POINT
    | FILE_ATTRIBUTE_OFFLINE
    | FILE_ATTRIBUTE_RECALL_ON_OPEN
    | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS;

pub(crate) fn is_walkable_directory(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_DIRECTORY | BLOCKED) == FILE_ATTRIBUTE_DIRECTORY
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Identity {
    serial: u32,
    number: u64,
    created: u64,
}
impl Identity {
    // NTFS name tunneling can adopt an earlier creation time when a stage takes
    // an existing name. The volume and file index survive that rename.
    pub(super) fn object_key(&self) -> String {
        format!("{:08x}.{:016x}", self.serial, self.number)
    }
    pub(super) fn key(&self) -> String {
        format!(
            "{:08x}.{:016x}.{:016x}",
            self.serial, self.number, self.created
        )
    }
}
pub(crate) fn identity(file: &File) -> io::Result<Identity> {
    read_identity(file, false)
}

fn read_identity(file: &File, verified_exfat_root: bool) -> io::Result<Identity> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let number = ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64;
    if number == 0 && !verified_exfat_root {
        return Err(err("This filesystem cannot identify the item reliably."));
    }
    Ok(Identity {
        serial: info.dwVolumeSerialNumber,
        number,
        created: ((info.ftCreationTime.dwHighDateTime as u64) << 32)
            | info.ftCreationTime.dwLowDateTime as u64,
    })
}
pub(crate) fn open_entry(path: &Path, access: u32, share: u32) -> io::Result<File> {
    let f = OpenOptions::new()
        .access_mode(access)
        .share_mode(share)
        .custom_flags(
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_OPEN_NO_RECALL,
        )
        .open(path)?;
    if f.metadata()?.file_attributes() & BLOCKED != 0 {
        return Err(err(
            "Links, junctions and offline files are outside the local transfer scope.",
        ));
    }
    Ok(f)
}

/// Open the entry itself, including a dangling link, without recalling file data.
/// Callers may only enumerate an ordinary directory.
pub(crate) fn open_delete_child(
    parent: &File,
    name: &OsStr,
    access: u32,
    share: u32,
) -> io::Result<File> {
    use windows_sys::Wdk::Foundation::OBJECT_ATTRIBUTES;
    use windows_sys::Wdk::Storage::FileSystem::{
        FILE_OPEN_FOR_BACKUP_INTENT, FILE_OPEN_NO_RECALL, FILE_OPEN_REPARSE_POINT,
        FILE_SYNCHRONOUS_IO_NONALERT, NtOpenFile,
    };
    use windows_sys::Win32::Foundation::{OBJ_DONT_REPARSE, RtlNtStatusToDosError, UNICODE_STRING};
    use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
    if Path::new(name).file_name() != Some(name) {
        return Err(err("Expected a single directory entry."));
    }
    check_leaf(name)?;
    let mut units: Vec<_> = name.encode_wide().collect();
    let length = u16::try_from(units.len() * 2).map_err(|_| err("The filename is too long."))?;
    let name = UNICODE_STRING {
        Length: length,
        MaximumLength: length,
        Buffer: units.as_mut_ptr(),
    };
    let object = OBJECT_ATTRIBUTES {
        Length: size_of::<OBJECT_ATTRIBUTES>() as u32,
        RootDirectory: parent.as_raw_handle(),
        ObjectName: &name,
        Attributes: OBJ_DONT_REPARSE,
        ..Default::default()
    };
    let mut handle = null_mut();
    let status = unsafe {
        NtOpenFile(
            &mut handle,
            access | SYNCHRONIZE,
            &object,
            &mut IO_STATUS_BLOCK::default(),
            share,
            FILE_SYNCHRONOUS_IO_NONALERT
                | FILE_OPEN_REPARSE_POINT
                | FILE_OPEN_NO_RECALL
                | FILE_OPEN_FOR_BACKUP_INTENT,
        )
    };
    if status < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(status) } as i32,
        ));
    }
    Ok(unsafe { File::from_raw_handle(handle) })
}

pub(crate) struct Parents {
    handles: Vec<File>,
    pub(crate) volume: String,
    pub(super) ntfs: bool,
    pub(super) drive_for_desktop: bool,
    pub(crate) id: Identity,
}
impl Parents {
    pub(crate) fn directory(&self) -> &File {
        self.handles.last().unwrap()
    }
}
pub(crate) fn pin_parent(path: &Path) -> io::Result<Parents> {
    let parent = path
        .parent()
        .ok_or_else(|| err("Select an item inside a local drive."))?;
    pin_dir(parent)
}
pub(super) fn pin_dir(dir: &Path) -> io::Result<Parents> {
    pin_directories(dir, false)
}
pub(crate) fn pin_delete_parent(path: &Path) -> io::Result<Parents> {
    pin_directories(
        path.parent()
            .ok_or_else(|| err("A drive root cannot be deleted."))?,
        true,
    )
}
fn pin_directories(dir: &Path, for_deletion: bool) -> io::Result<Parents> {
    let mut comps = dir.components();
    let drive = match comps.next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
            _ => return Err(err("Only local drive paths are supported.")),
        },
        _ => return Err(err("A fully qualified local drive path is required.")),
    };
    if comps.next() != Some(Component::RootDir) {
        return Err(err("A fully qualified local drive path is required."));
    }
    let root = PathBuf::from(format!("{}:\\", drive as char));
    check_drive_type(&root)?;
    let (access, share) = if for_deletion {
        (FILE_READ_ATTRIBUTES | FILE_TRAVERSE, FILE_SHARE_READ)
    } else {
        (FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE)
    };
    let handle = open_entry(&root, access, share)?;
    let volume = Volume::from_root(&handle)?;
    if volume.access == BrowseAccess::BrowseOnly {
        return Err(err(format!(
            "This {} volume supports browsing only.",
            volume.filesystem
        )));
    }
    let mut path = root;
    let mut handles = vec![handle];
    for c in comps {
        let Component::Normal(name) = c else {
            return Err(err("Parent traversal in a transfer path is unsupported."));
        };
        check_leaf(name)?;
        path.push(name);
        let next = if for_deletion {
            let child = open_delete_child(handles.last().unwrap(), name, access, share)?;
            if !is_walkable_directory(child.metadata()?.file_attributes()) {
                return Err(err(
                    "Deletion requires an ordinary local folder for each ancestor.",
                ));
            }
            child
        } else {
            open_entry(&path, access, share)?
        };
        handles.push(next);
    }
    let last = handles.last().unwrap();
    if !last.metadata()?.is_dir() {
        return Err(err("The target is not a directory."));
    }
    // An exFAT root can have index zero. Volume::from_root verified its GUID
    // and excluded subdirectory aliases before admitting file operations.
    let verified_exfat_root = handles.len() == 1 && volume.filesystem.eq_ignore_ascii_case("exFAT");
    Ok(Parents {
        id: read_identity(last, verified_exfat_root)?,
        handles,
        volume: volume.guid,
        ntfs: volume.filesystem.eq_ignore_ascii_case("NTFS"),
        // Only a writable FAT32 provider advertising remote storage passed admission.
        drive_for_desktop: volume.filesystem.eq_ignore_ascii_case("FAT32"),
    })
}
fn check_leaf(name: &OsStr) -> io::Result<()> {
    if name.encode_wide().any(|c| c == b':' as u16 || c == 0) {
        return Err(err("A file entry cannot name a stream or device."));
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub(crate) struct Snapshot {
    pub(super) id: Identity,
    pub(super) volume: String,
    pub(super) parent: Identity,
    pub(super) info: FileInfo,
}
impl Snapshot {
    pub(super) fn matches(&self, new: &Self) -> bool {
        self.volume == new.volume
            && self.parent == new.parent
            && self.id == new.id
            && self.info.is_dir == new.info.is_dir
            && (self.info.is_dir
                || (self.info.size == new.info.size && self.info.modified == new.info.modified))
    }
}
pub(crate) fn snapshot(path: &Path) -> io::Result<Snapshot> {
    let parent = pin_parent(path)?;
    snapshot_in(path, &parent)
}
pub(super) fn snapshot_in(path: &Path, parent: &Parents) -> io::Result<Snapshot> {
    check_leaf(
        path.file_name()
            .ok_or_else(|| err("A drive is not a transferable item."))?,
    )?;
    let f = open_entry(path, FILE_READ_ATTRIBUTES, ALL_SHARE)?;
    observe(path, &f, parent)
}
pub(super) fn observe(path: &Path, file: &File, parent: &Parents) -> io::Result<Snapshot> {
    let metadata = file.metadata()?;
    Ok(Snapshot {
        id: identity(file)?,
        volume: parent.volume.clone(),
        parent: parent.id.clone(),
        info: FileInfo {
            path: path.to_owned(),
            is_dir: metadata.is_dir(),
            size: metadata.len(),
            modified: metadata.modified().ok(),
        },
    })
}
pub(super) fn guarded_target(path: &Path) -> io::Result<File> {
    open_entry(path, GENERIC_READ | DELETE, FILE_SHARE_READ)
}
pub(super) fn guarded_read(path: &Path) -> io::Result<File> {
    open_entry(path, GENERIC_READ, FILE_SHARE_READ)
}
pub(super) fn guarded_update(path: &Path) -> io::Result<File> {
    open_entry(path, GENERIC_READ | GENERIC_WRITE, 0)
}

// Keep every ancestor pinned while resolving the absolute name passed to the Win32 rename adapter.
pub(crate) fn rename(file: &File, target: &Path) -> io::Result<()> {
    let _parents = pin_parent(target)?;
    let leaf = target
        .file_name()
        .ok_or_else(|| err("Missing destination filename."))?;
    check_leaf(leaf)?;
    let final_path = std::fs::canonicalize(target.parent().unwrap())?.join(leaf);
    let wide: Vec<_> = final_path.as_os_str().encode_wide().collect();
    // The Win32 adapter consumes a terminated string even though FileNameLength excludes the NUL.
    let n = offset_of!(FILE_RENAME_INFO, FileName) + (wide.len() + 1) * 2;
    let mut aligned = vec![
        0usize;
        n.max(size_of::<FILE_RENAME_INFO>())
            .div_ceil(size_of::<usize>())
    ];
    let info = aligned.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    unsafe {
        (*info).FileNameLength = (wide.len() * 2) as u32;
        std::ptr::copy_nonoverlapping(
            wide.as_ptr(),
            std::ptr::addr_of_mut!((*info).FileName).cast(),
            wide.len(),
        );
        if SetFileInformationByHandle(
            file.as_raw_handle(),
            FileRenameInfo,
            info.cast(),
            (aligned.len() * size_of::<usize>()) as u32,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}
pub(crate) fn dispose(file: &File) -> io::Result<()> {
    let info = FILE_DISPOSITION_INFO { DeleteFile: true };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfo,
            (&info as *const FILE_DISPOSITION_INFO).cast(),
            size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Unlink the selected name even if another process holds a delete-sharing reader.
/// IGNORE_READONLY preserves the attributes of any surviving hard links.
pub(crate) fn unlink(file: &File, readonly: bool) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{
        ERROR_INVALID_FUNCTION, ERROR_INVALID_PARAMETER, ERROR_NOT_SUPPORTED,
    };
    let mut flags = FILE_DISPOSITION_FLAG_DELETE | FILE_DISPOSITION_FLAG_POSIX_SEMANTICS;
    if readonly {
        flags |= FILE_DISPOSITION_FLAG_IGNORE_READONLY_ATTRIBUTE;
    }
    let info = FILE_DISPOSITION_INFO_EX { Flags: flags };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileDispositionInfoEx,
            (&info as *const FILE_DISPOSITION_INFO_EX).cast(),
            size_of::<FILE_DISPOSITION_INFO_EX>() as u32,
        )
    } != 0
    {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if matches!(
        error.raw_os_error().map(|c| c as u32),
        Some(ERROR_INVALID_FUNCTION | ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
    ) {
        dispose(file)
    } else {
        Err(error)
    }
}
static UNIQUE: AtomicU64 = AtomicU64::new(1);
pub(super) fn unique() -> String {
    format!(
        "{:x}-{:x}-{:x}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos(),
        UNIQUE.fetch_add(1, Ordering::Relaxed)
    )
}
pub(super) fn numbered(path: &Path, index: u64, is_dir: bool) -> PathBuf {
    let original = path.file_name().unwrap_or_default();
    let mut name = OsString::from(if is_dir {
        original
    } else {
        path.file_stem().unwrap_or(original)
    });
    name.push(format!(" ({index})"));
    if !is_dir && let Some(ext) = path.extension() {
        name.push(".");
        name.push(ext);
    }
    path.with_file_name(name)
}
pub(super) fn canceled(stop: &AtomicBool) -> io::Result<()> {
    if stop.load(Ordering::Acquire) {
        Err(err("Stopped. Retry to finish this item."))
    } else {
        Ok(())
    }
}
fn dacl(file: &File) -> io::Result<Vec<usize>> {
    let protected_fields = DACL_SECURITY_INFORMATION
        | OWNER_SECURITY_INFORMATION
        | GROUP_SECURITY_INFORMATION
        | LABEL_SECURITY_INFORMATION;
    let mut size = 0;
    unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            protected_fields,
            null_mut(),
            0,
            &mut size,
        );
    }
    if size == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut descriptor = vec![0usize; (size as usize).div_ceil(size_of::<usize>())];
    if unsafe {
        GetKernelObjectSecurity(
            file.as_raw_handle(),
            protected_fields,
            descriptor.as_mut_ptr().cast(),
            size,
            &mut size,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(descriptor)
}
fn principals_and_label(sd: &[usize]) -> io::Result<(Vec<u8>, Vec<u8>, Vec<u8>)> {
    let ptr = sd.as_ptr().cast_mut().cast();
    let (mut owner, mut group, mut label) = (null_mut(), null_mut(), null_mut());
    let (mut present, mut defaulted) = (0, 0);
    if unsafe { GetSecurityDescriptorOwner(ptr, &mut owner, &mut defaulted) } == 0
        || unsafe { GetSecurityDescriptorGroup(ptr, &mut group, &mut defaulted) } == 0
        || unsafe { GetSecurityDescriptorSacl(ptr, &mut present, &mut label, &mut defaulted) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let copy_sid = |p: *mut std::ffi::c_void| {
        if p.is_null() {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(p.cast::<u8>(), GetLengthSid(p) as usize) }.to_vec()
        }
    };
    let label = if present == 0 || label.is_null() {
        vec![]
    } else {
        unsafe { std::slice::from_raw_parts(label.cast::<u8>(), (*label).AclSize as usize) }
            .to_vec()
    };
    Ok((copy_sid(owner), copy_sid(group), label))
}
fn set_attributes(file: &File, attributes: u32) -> io::Result<()> {
    let basic = FILE_BASIC_INFO {
        FileAttributes: attributes,
        ..Default::default()
    };
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (&basic as *const FILE_BASIC_INFO).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
fn acl_bytes(sd: &[usize]) -> io::Result<(bool, Vec<u8>)> {
    let ptr = sd.as_ptr().cast_mut().cast();
    let (mut present, mut defaulted, mut acl) = (0, 0, null_mut());
    let (mut control, mut revision) = (0, 0);
    if unsafe { GetSecurityDescriptorDacl(ptr, &mut present, &mut acl, &mut defaulted) } == 0
        || unsafe { GetSecurityDescriptorControl(ptr, &mut control, &mut revision) } == 0
    {
        return Err(io::Error::last_os_error());
    }
    if present == 0 || acl.is_null() {
        return Err(err(
            "A file with an absent access-control list is unsupported for replacement.",
        ));
    }
    let bytes =
        unsafe { std::slice::from_raw_parts(acl.cast::<u8>(), (*acl).AclSize as usize) }.to_vec();
    Ok((control & SE_DACL_PROTECTED != 0, bytes))
}
pub(super) struct StageStreams<'a> {
    pub inputs: Streams,
    pub source_ntfs: bool,
    pub dest_ntfs: bool,
    pub omit_download_mark: Option<&'a [u8]>,
}

pub(super) struct Stage {
    pub file: File,
    pub path: PathBuf,
    pub digest: Vec<u8>,
    pub source_digest: Vec<u8>,
    pub inputs: Streams,
    pub outputs: Streams,
    remove_on_drop: bool,
}
impl Drop for Stage {
    fn drop(&mut self) {
        if self.remove_on_drop
            && dispose(&self.file).is_err()
            && self
                .file
                .metadata()
                .is_ok_and(|m| m.permissions().readonly())
        {
            let _ = set_attributes(&self.file, FILE_ATTRIBUTE_NORMAL);
            let _ = dispose(&self.file);
        }
    }
}
impl Stage {
    pub(super) fn create(
        source: &Path,
        from: &File,
        destination: &Path,
        streams: StageStreams<'_>,
        reviewed: Option<&File>,
        stop: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> io::Result<Self> {
        let StageStreams {
            inputs,
            source_ntfs,
            dest_ntfs,
            omit_download_mark,
        } = streams;
        if let Some(reviewed_mark) = omit_download_mark
            && (dest_ntfs || inputs.download_mark(stop)?.as_deref() != Some(reviewed_mark))
        {
            return Err(err(
                "The download mark no longer matches the reviewed transfer.",
            ));
        }
        let path = destination.with_file_name(format!(".absolute-stage-{}", unique()));
        let mut security = reviewed.map(dacl).transpose()?;
        let sa = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: security
                .as_mut()
                .map_or(null_mut(), |s| s.as_mut_ptr().cast()),
            bInheritHandle: 0,
        };
        let access =
            GENERIC_READ | GENERIC_WRITE | DELETE | if security.is_some() { WRITE_DAC } else { 0 };
        let handle = unsafe {
            CreateFileW(
                wide(path.as_os_str()).as_ptr(),
                access,
                FILE_SHARE_READ,
                if security.is_some() { &sa } else { null() },
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        let file = unsafe { File::from_raw_handle(handle) };
        let mut stage = Stage {
            file,
            path,
            digest: vec![],
            source_digest: vec![],
            inputs,
            outputs: Streams::default(),
            remove_on_drop: true,
        };
        if let Some(mut sd) = security {
            let expected = acl_bytes(&sd)?;
            let flags = DACL_SECURITY_INFORMATION
                | if expected.0 {
                    PROTECTED_DACL_SECURITY_INFORMATION
                } else {
                    UNPROTECTED_DACL_SECURITY_INFORMATION
                };
            if unsafe {
                SetKernelObjectSecurity(stage.file.as_raw_handle(), flags, sd.as_mut_ptr().cast())
            } == 0
            {
                return Err(io::Error::last_os_error());
            }
            let actual = dacl(&stage.file)?;
            if acl_bytes(&actual)? != expected
                || principals_and_label(&actual)? != principals_and_label(&sd)?
            {
                return Err(err(
                    "Cannot preserve the existing file’s access permissions.",
                ));
            }
        }
        let unnamed_only = Streams::default();
        let copied_streams = if omit_download_mark.is_some() {
            &unnamed_only
        } else {
            &stage.inputs
        };
        stage.outputs = copied_streams.create(&stage.path, dest_ntfs)?;
        stage.digest = copied_streams.content_with_progress(
            from,
            Some((&stage.file, &stage.outputs)),
            stop,
            progress,
        )?;
        stage.source_digest = match omit_download_mark {
            Some(mark) => digest_with_download_mark(&stage.digest, mark),
            None => stage.digest.clone(),
        };
        stage.inputs.check(source, from, source_ntfs)?;
        stage.outputs.check(&stage.path, &stage.file, dest_ntfs)?;
        stage.outputs.sync()?;
        let meta = from.metadata()?;
        if let Ok(t) = meta.modified() {
            stage.file.set_modified(t)?;
        }
        let flags = meta.file_attributes()
            & (FILE_ATTRIBUTE_READONLY
                | FILE_ATTRIBUTE_HIDDEN
                | FILE_ATTRIBUTE_SYSTEM
                | FILE_ATTRIBUTE_ARCHIVE
                | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED);
        set_attributes(
            &stage.file,
            if flags == 0 {
                FILE_ATTRIBUTE_NORMAL
            } else {
                flags
            },
        )?;
        stage.file.sync_all()?;
        if stage.file.metadata()?.len() != meta.len() {
            return Err(err("The staged length changed."));
        }
        Ok(stage)
    }
    pub(super) fn verify(
        &self,
        ntfs: bool,
        stop: &AtomicBool,
        progress: impl FnMut(u64, u64),
    ) -> io::Result<()> {
        self.outputs.check(&self.path, &self.file, ntfs)?;
        if self
            .outputs
            .content_with_progress(&self.file, None, stop, progress)?
            != self.digest
        {
            return Err(err("The staged bytes did not verify."));
        }
        Ok(())
    }
    pub(super) fn publish(&mut self, path: &Path) -> io::Result<()> {
        if let Err(e) = rename(&self.file, path) {
            // An acknowledgement can be lost when a drive goes away. A possibly
            // published handle must never be treated as disposable staging.
            if e.kind() != io::ErrorKind::AlreadyExists {
                self.remove_on_drop = false;
            }
            return Err(e);
        }
        self.remove_on_drop = false;
        if snapshot(path)?.id != identity(&self.file)? {
            return Err(err("Cannot confirm the published file's identity."));
        }
        Ok(())
    }
}
