use super::*;
use std::cell::{Cell, RefCell};
use std::mem::ManuallyDrop;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::RegisterClipboardFormatW;
use windows::Win32::System::Memory::*;
use windows::Win32::System::Ole::*;
use windows::core::{BOOL, Error, Interface, Ref, implement};

const DROP_FILES: u16 = 15; // CF_HDROP
const COPY: u32 = 1;
const MOVE: u32 = 2;

#[derive(Clone, Copy)]
struct Formats {
    preferred: u16,
    performed: u16,
    logical: u16,
    pasted: u16,
}
impl Formats {
    fn new() -> io::Result<Self> {
        fn register(name: PCWSTR) -> io::Result<u16> {
            let id = unsafe { RegisterClipboardFormatW(name) };
            if id == 0 {
                Err(io::Error::last_os_error())
            } else {
                Ok(id as u16)
            }
        }
        Ok(Self {
            preferred: register(w!("Preferred DropEffect"))?,
            performed: register(w!("Performed DropEffect"))?,
            logical: register(w!("Logical Performed DropEffect"))?,
            pasted: register(w!("Paste Succeeded"))?,
        })
    }
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
        ..Default::default()
    }
}

struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) }
    }
}

fn medium(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
        let data = GlobalLock(mem);
        if data.is_null() {
            let err = Error::from_thread();
            let _ = GlobalFree(Some(mem));
            return Err(err);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), bytes.len());
        let _ = GlobalUnlock(mem);
        Ok(STGMEDIUM {
            tymed: TYMED_HGLOBAL.0 as u32,
            u: STGMEDIUM_0 { hGlobal: mem },
            pUnkForRelease: ManuallyDrop::new(None),
        })
    }
}

fn dword(data: &STGMEDIUM) -> windows::core::Result<u32> {
    if data.tymed != TYMED_HGLOBAL.0 as u32 {
        return Err(DV_E_TYMED.into());
    }
    unsafe {
        let handle = data.u.hGlobal;
        if GlobalSize(handle) < 4 {
            return Err(DV_E_FORMATETC.into());
        }
        let ptr = GlobalLock(handle).cast::<u32>();
        if ptr.is_null() {
            return Err(Error::from_thread());
        }
        let value = ptr.read_unaligned();
        let _ = GlobalUnlock(handle);
        Ok(value)
    }
}

thread_local! {
    static CLEANUP: RefCell<Vec<BoundEntry>> = const { RefCell::new(Vec::new()) };
    static POSTED: RefCell<Option<IDataObject>> = const { RefCell::new(None) };
}

// The projected windows-rs method maps both S_OK and S_FALSE to Ok(()). Here
// the distinction determines whether flushing would affect another application.
fn is_current(object: &IDataObject) -> bool {
    #[link(name = "ole32")]
    unsafe extern "system" {
        fn OleIsCurrentClipboard(data: *mut std::ffi::c_void) -> i32;
    }
    unsafe { OleIsCurrentClipboard(object.as_raw()) == S_OK.0 }
}

pub(super) fn on_shutdown() {
    if let Some(object) = POSTED.take()
        && is_current(&object)
    {
        unsafe {
            let _ = OleFlushClipboard();
        }
    }
}

/// Run on the clipboard apartment while the coordinator has a free mutation slot.
pub fn drain_clipboard_cleanup() -> Vec<(PathBuf, io::Result<()>)> {
    if POSTED.with_borrow(|slot| slot.as_ref().is_some_and(|object| !is_current(object))) {
        POSTED.take();
    }
    let mut pending = CLEANUP.take().into_iter();
    let mut results = Vec::new();
    while let Some(source) = pending.next() {
        let result = source.remove();
        if result
            .as_ref()
            .is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock)
        {
            CLEANUP.with_borrow_mut(|queue| {
                queue.push(source);
                queue.extend(pending);
            });
            break;
        }
        results.push((source.path, result));
    }
    results
}

#[implement(IDataObject)]
struct FileData {
    bytes: Vec<u8>,
    cut: bool,
    formats: Formats,
    bound: RefCell<Option<Vec<BoundEntry>>>,
    performed_move: Cell<bool>,
}

impl IDataObject_Impl for FileData_Impl {
    fn QueryGetData(&self, fmt: *const FORMATETC) -> HRESULT {
        let Some(f) = (unsafe { fmt.as_ref() }) else {
            return E_POINTER;
        };
        if f.cfFormat != DROP_FILES && f.cfFormat != self.formats.preferred {
            return DV_E_FORMATETC;
        }
        if f.dwAspect != DVASPECT_CONTENT.0 || f.lindex != -1 {
            return DV_E_FORMATETC;
        }
        if f.tymed & TYMED_HGLOBAL.0 as u32 == 0 {
            return DV_E_TYMED;
        }
        S_OK
    }
    fn GetData(&self, fmt: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        self.QueryGetData(fmt).ok()?;
        if unsafe { (*fmt).cfFormat } == DROP_FILES {
            medium(&self.bytes)
        } else {
            medium(&(if self.cut { MOVE } else { COPY }).to_ne_bytes())
        }
    }
    fn GetDataHere(&self, _: *const FORMATETC, _: *mut STGMEDIUM) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn GetCanonicalFormatEtc(&self, _: *const FORMATETC, output: *mut FORMATETC) -> HRESULT {
        if let Some(output) = unsafe { output.as_mut() } {
            output.ptd = std::ptr::null_mut();
        }
        E_NOTIMPL
    }
    fn SetData(
        &self,
        fmt: *const FORMATETC,
        data: *const STGMEDIUM,
        release: BOOL,
    ) -> windows::core::Result<()> {
        let fmt = unsafe { fmt.as_ref() }.ok_or_else(|| Error::from(E_POINTER))?;
        let data = unsafe { data.as_ref() }.ok_or_else(|| Error::from(E_POINTER))?;
        let fields = self.formats;
        if ![fields.performed, fields.logical, fields.pasted].contains(&fmt.cfFormat) {
            return Err(DV_E_FORMATETC.into());
        }
        let effect = dword(data)?;
        if self.cut && fmt.cfFormat == fields.performed {
            self.performed_move.set(effect == MOVE);
        }
        if self.cut && fmt.cfFormat == fields.pasted {
            let bound = self.bound.take();
            // Optimized moves already disposed their sources. Only this two-message
            // unoptimized completion authorizes a deferred source-cleanup request.
            if self.performed_move.replace(false)
                && effect == MOVE
                && let Some(items) = bound
            {
                CLEANUP.with_borrow_mut(|queue| queue.extend(items));
            }
        }
        if release.as_bool() {
            unsafe {
                // fRelease transfers the contents, never the caller's STGMEDIUM struct.
                let mut owned = std::ptr::read(data);
                ReleaseStgMedium(&mut owned);
            }
        }
        Ok(())
    }
    fn EnumFormatEtc(&self, direction: u32) -> windows::core::Result<IEnumFORMATETC> {
        let ids = if direction == DATADIR_GET.0 as u32 {
            vec![DROP_FILES, self.formats.preferred]
        } else if direction == DATADIR_SET.0 as u32 {
            vec![
                self.formats.performed,
                self.formats.logical,
                self.formats.pasted,
            ]
        } else {
            return Err(E_INVALIDARG.into());
        };
        unsafe { SHCreateStdEnumFmtEtc(&ids.into_iter().map(format).collect::<Vec<_>>()) }
    }
    fn DAdvise(
        &self,
        _: *const FORMATETC,
        _: u32,
        _: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn DUnadvise(&self, _: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

pub fn set_file_clipboard(paths: &[PathBuf], cut: bool) -> io::Result<()> {
    let object = clipboard_object(paths, cut)?;
    unsafe {
        OleSetClipboard(&object)?;
    }
    POSTED.set(Some(object));
    Ok(())
}

fn clipboard_object(paths: &[PathBuf], cut: bool) -> io::Result<IDataObject> {
    if paths.is_empty() {
        return Err(invalid("Select at least one file or folder."));
    }
    // DROPFILES has five 32-bit fields followed by the double-NUL-terminated list.
    let mut bytes = vec![0u8; 20];
    bytes[0..4].copy_from_slice(&20u32.to_le_bytes());
    bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
    for path in paths {
        local(path)?;
        for unit in wide(path.as_os_str()) {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
    }
    bytes.extend_from_slice(&[0, 0]);
    let object: IDataObject = FileData {
        bytes,
        cut,
        formats: Formats::new()?,
        bound: RefCell::new(if cut { Some(capture_cut(paths)?) } else { None }),
        performed_move: Cell::new(false),
    }
    .into();
    Ok(object)
}

fn capture_cut(paths: &[PathBuf]) -> io::Result<Vec<BoundEntry>> {
    let (entries, issues) = capture_clipboard_tree(paths);
    if let Some((path, error)) = issues.into_iter().next() {
        return Err(io::Error::other(format!(
            "Cannot bind {} for a cut: {error}",
            path.display()
        )));
    }
    Ok(entries)
}
pub struct ClipboardFiles {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
    object: IDataObject,
    formats: Formats,
}

pub fn read_file_clipboard() -> io::Result<ClipboardFiles> {
    let object = unsafe { OleGetClipboard()? };
    read_object(object)
}

fn read_object(object: IDataObject) -> io::Result<ClipboardFiles> {
    let formats = Formats::new()?;
    let data = Medium(
        unsafe { object.GetData(&format(DROP_FILES)) }
            .map_err(|_| invalid("The clipboard does not contain local file or folder paths."))?,
    );
    if data.0.tymed != TYMED_HGLOBAL.0 as u32 {
        return Err(invalid("Invalid file list on the clipboard."));
    }
    let hdrop = HDROP(unsafe { data.0.u.hGlobal.0 });
    let count = unsafe { DragQueryFileW(hdrop, u32::MAX, None) };
    if count == 0 {
        return Err(invalid("The clipboard file list is empty."));
    }
    let mut paths = Vec::new();
    for index in 0..count {
        let len = unsafe { DragQueryFileW(hdrop, index, None) } as usize;
        let mut buf = vec![0u16; len + 1];
        let copied = unsafe { DragQueryFileW(hdrop, index, Some(&mut buf)) } as usize;
        if copied == 0 || copied != len {
            return Err(invalid("A clipboard path is incomplete."));
        }
        let path = PathBuf::from(OsString::from_wide(&buf[..copied]));
        local(&path)?;
        paths.push(path);
    }
    let effect = match unsafe { object.GetData(&format(formats.preferred)) } {
        Ok(data) => dword(&Medium(data).0)?,
        Err(error) if [DV_E_FORMATETC, E_NOTIMPL].contains(&error.code()) => COPY,
        Err(error) => return Err(error.into()),
    };
    let cut = if effect == MOVE {
        true
    } else if effect & COPY != 0 {
        false
    } else {
        return Err(invalid("Only file copy and move operations are supported."));
    };
    Ok(ClipboardFiles {
        paths,
        cut,
        object,
        formats,
    })
}

impl ClipboardFiles {
    pub fn finish(self, all_succeeded: bool) -> io::Result<()> {
        if !all_succeeded || !self.cut {
            return Ok(());
        }
        // An optimized move physically removed each source. Never ask the source
        // IDataObject to delete it again, including if its path has since been reused.
        for (id, effect) in [
            (self.formats.performed, 0u32),
            (self.formats.logical, MOVE),
            (self.formats.pasted, MOVE),
        ] {
            let data = Medium(medium(&effect.to_ne_bytes())?);
            let result = unsafe { self.object.SetData(&format(id), &data.0, false) };
            if let Err(error) = result {
                if id == self.formats.logical || [E_NOTIMPL, DV_E_FORMATETC].contains(&error.code())
                {
                    continue;
                }
                return Err(error.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::Fixture;

    fn acknowledge(object: &IDataObject, id: u16, effect: u32) {
        let data = Medium(medium(&effect.to_ne_bytes()).unwrap());
        unsafe {
            object.SetData(&format(id), &data.0, false).unwrap();
        }
    }

    #[test]
    fn clipboard_round_trip_and_partial_move_keep_originals() {
        let _apartment = initialize().unwrap();
        let fixture = Fixture::new();
        let files = vec![fixture.write("one.pdf"), fixture.write("twø.pdf")];
        let object = clipboard_object(&files, true).unwrap();
        let received = read_object(object.clone()).unwrap();
        assert!(received.cut);
        assert_eq!(received.paths, files);
        received.finish(false).unwrap();
        assert!(drain_clipboard_cleanup().is_empty());
        assert!(files.iter().all(|p| p.exists()));
        read_object(object).unwrap().finish(true).unwrap();
        assert!(
            drain_clipboard_cleanup().is_empty(),
            "An optimized target owns source removal."
        );
    }

    #[test]
    fn unoptimized_move_protects_replaced_sources_and_new_children() {
        let _apartment = initialize().unwrap();
        let fixture = Fixture::new();
        let package = fixture.0.join("package");
        std::fs::create_dir(&package).unwrap();
        let unchanged = fixture.write("package/unchanged.pdf");
        let changed = fixture.write("package/changed.pdf");
        let object = clipboard_object(std::slice::from_ref(&package), true).unwrap();
        let formats = Formats::new().unwrap();
        acknowledge(&object, formats.performed, MOVE);
        assert!(drain_clipboard_cleanup().is_empty());
        let original = fixture.0.join("saved.pdf");
        std::fs::rename(&changed, &original).unwrap();
        std::fs::write(&changed, b"new bytes").unwrap();
        let addition = fixture.write("package/late.pdf");
        acknowledge(&object, formats.pasted, MOVE);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        let mut results = Vec::new();
        while results.len() < 3 && std::time::Instant::now() < deadline {
            results.extend(drain_clipboard_cleanup());
            if results.len() < 3 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        assert!(results.iter().any(|(p, r)| p == &unchanged && r.is_ok()));
        assert!(results.iter().any(|(p, r)| p == &changed && r.is_err()));
        assert!(results.iter().any(|(p, r)| p == &package && r.is_err()));
        assert!(!unchanged.exists());
        assert_eq!(std::fs::read(changed).unwrap(), b"new bytes");
        assert!(original.exists() && addition.exists());
    }
}
