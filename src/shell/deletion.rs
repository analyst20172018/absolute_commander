use super::*;
use std::cell::Cell;
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::E_ABORT;
use windows::core::{Error, Ref, implement};

type WResult = windows::core::Result<()>;
type Item<'a> = Ref<'a, IShellItem>;

#[derive(Default)]
struct Status {
    permanent_only: Cell<bool>,
    result: Cell<Option<HRESULT>>,
    recycled: Cell<bool>,
}

#[implement(IFileOperationProgressSink)]
struct RecycleSink {
    entry: Rc<BoundEntry>,
    status: Rc<Status>,
}

// The Shell interface requires callbacks for every kind of operation. This sink
// is attached to one DeleteItem. Only its pre/post delete callbacks carry state.
impl IFileOperationProgressSink_Impl for RecycleSink_Impl {
    fn StartOperations(&self) -> WResult {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> WResult {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> WResult {
        Ok(())
    }
    fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> WResult {
        Ok(())
    }
    fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> WResult {
        Ok(())
    }
    fn PostMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> WResult {
        Ok(())
    }
    fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> WResult {
        Ok(())
    }
    fn PostCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> WResult {
        Ok(())
    }
    fn PreDeleteItem(&self, flags: u32, item: Item) -> WResult {
        let callback_path = shell_path(item.ok()?)?;
        // A recursive provider callback or a different hard-link spelling
        // must never inherit the decision made for the selected directory entry.
        if callback_path.file_name() != self.entry.path.file_name() {
            return Err(E_ABORT.into());
        }
        let parents = crate::transfer::storage::pin_delete_parent(&callback_path)
            .map_err(|_| Error::from(E_ABORT))?;
        self.entry
            .verify_parent(&parents)
            .map_err(|_| Error::from(E_ABORT))?;
        let file = self
            .entry
            .open_for_delete(&parents, FILE_READ_ATTRIBUTES.0, SHARE)
            .map_err(|_| Error::from(E_ABORT))?;
        self.entry.verify(&file).map_err(|_| Error::from(E_ABORT))?;
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0
            || !can_recycle(&file).map_err(|_| Error::from(E_ABORT))?
        {
            self.status.permanent_only.set(true);
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, _: Item, result: HRESULT, recycled: Item) -> WResult {
        self.status.result.set(Some(result));
        self.status.recycled.set(!recycled.is_null());
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> WResult {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Item,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Item,
    ) -> WResult {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> WResult {
        Ok(())
    }
    fn ResetTimer(&self) -> WResult {
        Ok(())
    }
    fn PauseTimer(&self) -> WResult {
        Ok(())
    }
    fn ResumeTimer(&self) -> WResult {
        Ok(())
    }
}

enum Recycle {
    Done,
    PermanentOnly,
}

fn can_recycle(file: &File) -> io::Result<bool> {
    let metadata = file.metadata()?;
    let attributes = metadata.file_attributes();
    // The Shell can move an entire directory into the bin in a single rename.
    // For a directory whose children we cannot inspect, only a link is safe
    // to recycle as a leaf. Unlinking a confirmed physical directory by
    // handle lets the filesystem enforce empty-only removal.
    Ok(attributes & FILE_ATTRIBUTE_DIRECTORY.0 == 0
        || crate::transfer::storage::is_walkable_directory(attributes)
        || metadata.is_symlink())
}

fn recycle(owner: isize, entry: Rc<BoundEntry>) -> io::Result<Recycle> {
    let _slot = mutation_slot()?;
    let parents = entry.pin_delete_parent()?;
    // Shell needs delete sharing in order to rename into the Recycle Bin.
    // Hold off writers for the duration of this attempt.
    let file = entry.open_for_delete(
        &parents,
        FILE_READ_ATTRIBUTES.0,
        FILE_SHARE_READ.0 | FILE_SHARE_DELETE.0,
    )?;
    entry.verify(&file)?;
    if !can_recycle(&file)? {
        return Ok(Recycle::PermanentOnly);
    }
    let status = Rc::new(Status::default());
    unsafe {
        let service: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        if let Some(window) = hwnd(owner) {
            service.SetOwnerWindow(window)?;
        }
        service.SetOperationFlags(
            FOFX_RECYCLEONDELETE
                | FOF_SILENT
                | FOF_WANTNUKEWARNING
                | FOF_NORECURSION
                | FOF_NO_CONNECTED_ELEMENTS
                | FOFX_EARLYFAILURE,
        )?;
        // The parent chain and the leaf are bound above. Generic Shell path
        // validation rejects links even when the operation acts on the link itself.
        let name = wide(std::path::absolute(&entry.path)?.as_os_str());
        let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
        let sink: IFileOperationProgressSink = RecycleSink {
            entry: entry.clone(),
            status: status.clone(),
        }
        .into();
        service.DeleteItem(&item, &sink)?;
        let result = service.PerformOperations();
        let aborted = service.GetAnyOperationsAborted()?.as_bool();
        let hr = status
            .result
            .get()
            .or_else(|| result.as_ref().err().map(|e| e.code()));
        if status.permanent_only.get()
            || hr.is_some_and(|hr| {
                [
                    COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
                    COPYENGINE_E_RECYCLE_FORCE_NUKE,
                    COPYENGINE_E_RECYCLE_SIZE_TOO_BIG,
                    COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
                ]
                .contains(&hr)
            })
        {
            return Ok(Recycle::PermanentOnly);
        }
        if hr == Some(COPYENGINE_E_USER_CANCELLED)
            || result
                .as_ref()
                .is_err_and(|error| error.code() == COPYENGINE_E_USER_CANCELLED)
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "The Recycle Bin operation was canceled.",
            ));
        }
        result?;
        if let Some(hr) = hr {
            hr.ok()?;
        }
        let moved_to_bin = entry.is_in_recycle_bin();
        let received_item = status.recycled.get()
            && matches!(std::fs::symlink_metadata(&entry.path), Err(error) if error.kind() == io::ErrorKind::NotFound);
        if aborted || hr.is_none() || !(received_item || moved_to_bin) {
            return Err(io::Error::other(
                "Windows could not verify the result. Inspect the original location and the Recycle Bin before retrying.",
            ));
        }
    }
    Ok(Recycle::Done)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeletePhase {
    Scanning,
    Recycling,
    ConfirmingPermanent,
    PermanentlyDeleting,
}

#[derive(Clone, Debug)]
pub struct DeleteProgress {
    pub phase: DeletePhase,
    pub current: PathBuf,
    /// Entries checked while scanning, then entries with a settled outcome.
    pub processed: usize,
    pub total: Option<usize>,
    pub deleted: usize,
    pub failed: usize,
}

pub struct DeleteOutcome {
    pub deleted: usize,
    pub issues: Vec<(PathBuf, io::Error)>,
    pub stopped: bool,
    /// Unknown when the tree was not fully counted before stopping.
    pub unprocessed: Option<usize>,
}

impl DeleteOutcome {
    fn processed(&self) -> usize {
        self.deleted + self.issues.len()
    }
}

pub fn delete(
    owner: isize,
    paths: &[PathBuf],
    stop: &AtomicBool,
    mut progress: impl FnMut(DeleteProgress),
) -> DeleteOutcome {
    let stopped = || stop.load(Ordering::Relaxed);
    let (plan, issues) = selection::capture_delete_tree(paths, stopped, |path, checked, failed| {
        progress(DeleteProgress {
            phase: DeletePhase::Scanning,
            current: path.to_owned(),
            processed: checked,
            total: None,
            deleted: 0,
            failed,
        });
    });
    let total = plan.len() + issues.len();
    let mut outcome = DeleteOutcome {
        deleted: 0,
        issues,
        stopped: stopped(),
        unprocessed: None,
    };
    if outcome.stopped {
        return outcome;
    }
    let mut update = |phase, path: &Path, outcome: &DeleteOutcome| {
        progress(DeleteProgress {
            phase,
            current: path.to_owned(),
            processed: outcome.processed(),
            total: Some(total),
            deleted: outcome.deleted,
            failed: outcome.issues.len(),
        });
    };
    let mut items = plan.into_iter().peekable();
    'deleting: while let Some(first) = items.peek() {
        // Settle children together before their parents are considered.
        let depth = first.path.components().count();
        let mut permanent = Vec::new();
        while items
            .peek()
            .is_some_and(|entry| entry.path.components().count() == depth)
        {
            let entry = Rc::new(items.next().expect("peeked entry"));
            update(DeletePhase::Recycling, &entry.path, &outcome);
            if stopped() {
                break 'deleting;
            }
            match recycle(owner, entry.clone()) {
                Ok(Recycle::Done) => outcome.deleted += 1,
                Ok(Recycle::PermanentOnly) => permanent.push(entry),
                Err(error) => outcome.issues.push((entry.path.clone(), error)),
            }
        }
        if let Some(first) = permanent.first() {
            update(DeletePhase::ConfirmingPermanent, &first.path, &outcome);
            if stopped() {
                break;
            }
            let names: Vec<_> = permanent.iter().map(|entry| entry.path.as_path()).collect();
            let confirmed = dialogs::confirm_delete(
                owner,
                &names,
                "The following entries cannot be safely moved to the Recycle Bin.",
            );
            for entry in permanent {
                let result = if confirmed {
                    update(DeletePhase::PermanentlyDeleting, &entry.path, &outcome);
                    if stopped() {
                        break 'deleting;
                    }
                    entry.remove_for_delete()
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::Interrupted,
                        "Permanent deletion canceled. The item was retained.",
                    ))
                };
                match result {
                    Ok(()) => outcome.deleted += 1,
                    Err(error) => outcome.issues.push((entry.path.clone(), error)),
                }
            }
        }
    }
    let remaining = total - outcome.processed();
    outcome.unprocessed = Some(remaining);
    outcome.stopped = remaining > 0;
    outcome
}

#[cfg(test)]
#[test]
fn offline_directories_require_confirmed_empty_only_removal() {
    let fixture = crate::shell::tests::Fixture::new();
    for has_child in [true, false] {
        let dir = fixture.0.join(if has_child { "nonempty" } else { "empty" });
        std::fs::create_dir(&dir).unwrap();
        let child = dir.join("child");
        if has_child {
            std::fs::write(&child, b"preserve").unwrap();
        }
        unsafe {
            SetFileAttributesW(
                PCWSTR(wide(dir.as_os_str()).as_ptr()),
                FILE_ATTRIBUTE_OFFLINE,
            )
            .unwrap();
        }
        let entry = Rc::new(BoundEntry::capture_for_delete(&dir).unwrap());
        assert!(matches!(
            recycle(0, entry.clone()),
            Ok(Recycle::PermanentOnly)
        ));
        assert!(dir.is_dir());
        let result = entry.remove_for_delete();
        if has_child {
            assert_eq!(result.unwrap_err().raw_os_error(), Some(145));
            assert_eq!(std::fs::read(child).unwrap(), b"preserve");
        } else {
            result.unwrap();
            assert!(
                std::fs::symlink_metadata(dir).is_err_and(|e| e.kind() == io::ErrorKind::NotFound)
            );
        }
    }
}
