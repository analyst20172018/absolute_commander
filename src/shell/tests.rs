use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) struct Fixture(pub PathBuf);

impl Fixture {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "absolute-shell-test-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }
    pub fn write(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, name).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn create_junction(link: &Path, target: &Path) {
    use std::os::windows::process::CommandExt;

    let created = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command",
            "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:AC_TEST_LINK -Target $env:AC_TEST_TARGET | Out-Null"])
        .env("AC_TEST_LINK", link)
        .env("AC_TEST_TARGET", target)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
}

#[test]
fn stopping_delete_while_scanning_preserves_the_tree() {
    let fixture = Fixture::new();
    let file = fixture.write("drawing.txt");
    let stop = std::sync::atomic::AtomicBool::new(false);
    let result = delete(0, std::slice::from_ref(&fixture.0), &stop, |progress| {
        assert_eq!(progress.phase, DeletePhase::Scanning);
        assert_eq!(progress.total, None);
        stop.store(true, Ordering::Relaxed);
    });
    assert!(result.stopped);
    assert_eq!(result.unprocessed, None);
    assert_eq!(result.deleted, 0);
    assert!(result.issues.is_empty());
    assert!(file.exists());
}

#[test]
fn stopping_delete_after_scan_counts_files_folders_and_failures() {
    let fixture = Fixture::new();
    let file = fixture.write("drawing.txt");
    let missing = fixture.0.join("missing");
    let stop = std::sync::atomic::AtomicBool::new(false);
    let result = delete(
        0,
        &[fixture.0.clone(), missing.clone()],
        &stop,
        |progress| {
            if progress.phase == DeletePhase::Recycling {
                assert_eq!(progress.current, file);
                assert_eq!(progress.total, Some(3));
                assert_eq!(progress.processed, 1);
                assert_eq!(progress.failed, 1);
                assert_eq!(progress.deleted, 0);
                stop.store(true, Ordering::Relaxed);
            }
        },
    );
    assert!(result.stopped);
    assert_eq!(result.unprocessed, Some(2));
    assert_eq!(result.deleted, 0);
    assert_eq!(result.issues.len(), 1);
    assert_eq!(result.issues[0].0, missing);
    assert!(file.exists());
}

#[test]
fn permanent_delete_confirms_once_before_walking_overlapping_selections() {
    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    std::fs::create_dir_all(selected.join("nested")).unwrap();
    let file = fixture.write("selected/nested/read-only.txt");
    let other_link = fixture.0.join("surviving-link.txt");
    std::fs::hard_link(&file, &other_link).unwrap();
    let mut permissions = file.metadata().unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&file, permissions).unwrap();
    let _shared_reader = std::fs::File::open(&file).unwrap();
    let selection = [file, selected.clone(), selected.clone()];
    let stop = std::sync::atomic::AtomicBool::new(false);

    for approve in [false, true] {
        let result = delete_permanently(
            &selection,
            &stop,
            |roots| {
                assert_eq!(roots, &[selected.as_path()]);
                assert!(selection[0].exists());
                approve
            },
            |progress| {
                assert!(matches!(
                    progress.phase,
                    DeletePhase::ConfirmingPermanent | DeletePhase::PermanentlyDeleting
                ));
                assert_eq!(progress.total, None);
                if !approve {
                    assert_eq!(progress.phase, DeletePhase::ConfirmingPermanent);
                }
            },
        );
        assert_eq!(result.stopped, !approve);
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.deleted, if approve { 3 } else { 0 });
        assert_eq!(selected.exists(), !approve);
    }
    assert_eq!(
        std::fs::read(&other_link).unwrap(),
        b"selected/nested/read-only.txt"
    );
    assert!(other_link.metadata().unwrap().permissions().readonly());
}

#[test]
fn permanent_delete_rechecks_the_root_after_confirmation() {
    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    std::fs::create_dir(&selected).unwrap();
    fixture.write("selected/original");
    let renamed = fixture.0.join("renamed");
    let result = delete_permanently(
        std::slice::from_ref(&selected),
        &std::sync::atomic::AtomicBool::new(false),
        |_| {
            std::fs::rename(&selected, &renamed).unwrap();
            std::fs::create_dir(&selected).unwrap();
            fixture.write("selected/replacement");
            true
        },
        |_| {},
    );
    assert_eq!(result.deleted, 0);
    assert_eq!(result.issues.len(), 1);
    assert_eq!(result.issues[0].0, selected);
    assert!(selected.join("replacement").is_file());
    assert!(renamed.join("original").is_file());
}

#[test]
fn permanent_delete_stops_between_entries_and_retains_a_new_child() {
    for stop_after_first in [false, true] {
        let fixture = Fixture::new();
        let first = fixture.write("first");
        let late = fixture.0.join("late");
        let stop = std::sync::atomic::AtomicBool::new(false);
        let result = delete_permanently(
            std::slice::from_ref(&fixture.0),
            &stop,
            |_| true,
            |progress| {
                if progress.current == fixture.0 && progress.deleted == 1 {
                    std::fs::write(&late, b"keep").unwrap();
                    stop.store(stop_after_first, Ordering::Relaxed);
                }
            },
        );
        assert!(!first.exists());
        assert!(late.exists());
        assert_eq!(result.stopped, stop_after_first);
        assert_eq!(result.deleted, 1);
        assert_eq!(result.issues.len(), usize::from(!stop_after_first));
    }
}

#[test]
fn permanent_delete_keeps_ancestor_paths_bound_and_removes_special_entries() {
    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    let outside = fixture.0.join("outside");
    std::fs::create_dir(&selected).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let sentinel = fixture.write("outside/sentinel");
    let link = selected.join("junction");
    create_junction(&link, &outside);
    let offline = fixture.write("selected/offline");
    unsafe {
        SetFileAttributesW(
            PCWSTR(wide(offline.as_os_str()).as_ptr()),
            FILE_ATTRIBUTE_OFFLINE,
        )
        .unwrap();
    }

    let result = delete_permanently(
        std::slice::from_ref(&selected),
        &std::sync::atomic::AtomicBool::new(false),
        |_| true,
        |progress| {
            if progress.current == link {
                for access in [DELETE.0, FILE_WRITE_DATA.0] {
                    let error = open_entry(&fixture.0, access, SHARE).unwrap_err();
                    assert_eq!(error.raw_os_error(), Some(32), "{error}");
                }
            }
        },
    );
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    assert_eq!(result.deleted, 3);
    assert!(!selected.try_exists().unwrap());
    assert_eq!(std::fs::read(sentinel).unwrap(), b"outside/sentinel");
}

#[test]
fn delete_scans_junctions_as_single_entries_and_rejects_linked_ancestors() {
    use std::sync::atomic::AtomicBool;

    let fixture = Fixture::new();
    let selected = fixture.0.join("selected");
    let outside = fixture.0.join("outside");
    std::fs::create_dir(&selected).unwrap();
    std::fs::create_dir(&outside).unwrap();
    let sentinel = fixture.write("outside/sentinel");
    let link = selected.join("lib64");
    create_junction(&link, &outside);

    for (selection, total) in [(&link, 1), (&selected, 2)] {
        let stop = AtomicBool::new(false);
        let result = delete(0, std::slice::from_ref(selection), &stop, |progress| {
            assert!(progress.current == *selection || progress.current == link);
            if progress.phase == DeletePhase::Recycling {
                assert_eq!(progress.current, link);
                assert_eq!(progress.total, Some(total));
                stop.store(true, Ordering::Relaxed);
            }
        });
        assert!(result.issues.is_empty(), "{:?}", result.issues);
        assert_eq!(result.unprocessed, Some(total));
    }
    let through_link = link.join("sentinel");
    let stop = AtomicBool::new(false);
    let rejected = delete_permanently(
        &[through_link],
        &stop,
        |_| panic!("Cannot authorize a deletion through a junction"),
        |_| {},
    );
    assert_eq!(rejected.issues.len(), 1);
    let (_, cut_issues) = capture_clipboard_tree(std::slice::from_ref(&link));
    assert_eq!(cut_issues.len(), 1);

    let result = delete_permanently(
        std::slice::from_ref(&link),
        &stop,
        |roots| roots == [link.as_path()],
        |_| {},
    );
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    assert_eq!(result.deleted, 1);
    assert!(selected.is_dir());
    assert!(std::fs::symlink_metadata(link).is_err_and(|e| e.kind() == io::ErrorKind::NotFound));
    assert_eq!(std::fs::read(sentinel).unwrap(), b"outside/sentinel");
}

fn create_wsl_venv(fixture: &Fixture) -> PathBuf {
    let selected = fixture.0.join(".venv");
    std::fs::create_dir_all(selected.join("bin")).unwrap();
    std::fs::create_dir(fixture.0.join("library")).unwrap();
    fixture.write("library/sentinel");
    fixture.write("interpreter");
    let created = std::process::Command::new("wsl.exe")
        .arg("--cd")
        .arg(&fixture.0)
        .args([
            "--exec",
            "sh",
            "-ec",
            "ln -s ../../interpreter .venv/bin/python
             ln -s python .venv/bin/python3
             ln -s /missing/python .venv/bin/python3.10
             ln -s ../library .venv/lib64",
        ])
        .output()
        .unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    selected
}

#[test]
#[ignore = "requires WSL with a registered Linux distribution"]
fn permanent_delete_removes_a_wsl_virtualenv_with_dangling_links() {
    let fixture = Fixture::new();
    let selected = create_wsl_venv(&fixture);
    let result = delete_permanently(
        std::slice::from_ref(&selected),
        &std::sync::atomic::AtomicBool::new(false),
        |_| true,
        |_| {},
    );
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    assert_eq!(result.deleted, 6);
    assert!(!selected.try_exists().unwrap());
    assert_eq!(
        std::fs::read(fixture.0.join("interpreter")).unwrap(),
        b"interpreter"
    );
    assert_eq!(
        std::fs::read(fixture.0.join("library/sentinel")).unwrap(),
        b"library/sentinel"
    );
}

#[test]
#[ignore = "requires WSL and a working Windows Recycle Bin; recycles disposable fixture entries"]
fn recycle_moves_links_and_offline_files_to_the_bin() {
    let _apartment = initialize().unwrap();
    let fixture = Fixture::new();
    let selected = create_wsl_venv(&fixture);
    create_junction(&selected.join("junction"), &fixture.0.join("library"));
    let offline = fixture.write(".venv/offline");
    unsafe {
        SetFileAttributesW(
            PCWSTR(wide(offline.as_os_str()).as_ptr()),
            FILE_ATTRIBUTE_OFFLINE,
        )
        .unwrap();
    }
    let paths = [
        "bin/python",
        "bin/python3",
        "bin/python3.10",
        "bin",
        "lib64",
        "junction",
        "offline",
    ];
    let entries: Vec<_> = paths
        .iter()
        .map(|p| selected.join(p))
        .chain(std::iter::once(selected.clone()))
        .map(|p| BoundEntry::capture_for_delete(&p).unwrap())
        .collect();
    let stop = std::sync::atomic::AtomicBool::new(false);
    let result = delete(0, std::slice::from_ref(&selected), &stop, |progress| {
        if progress.phase == DeletePhase::ConfirmingPermanent {
            stop.store(true, Ordering::Relaxed);
        }
    });
    assert!(result.issues.is_empty(), "{:?}", result.issues);
    assert_eq!(result.deleted, entries.len());
    assert!(entries.iter().all(|entry| entry.is_in_recycle_bin()));
    assert!(!selected.try_exists().unwrap());
    assert_eq!(
        std::fs::read(fixture.0.join("interpreter")).unwrap(),
        b"interpreter"
    );
    assert_eq!(
        std::fs::read(fixture.0.join("library/sentinel")).unwrap(),
        b"library/sentinel"
    );
}

#[test]
fn permanent_delete_reports_a_locked_file_and_removes_empty_siblings() {
    use std::os::windows::fs::OpenOptionsExt;
    use std::sync::atomic::AtomicBool;

    let fixture = Fixture::new();
    let locked = fixture.write("locked.txt");
    let _reader = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(&locked)
        .unwrap();
    let empty = fixture.0.join("empty");
    std::fs::create_dir(&empty).unwrap();
    let removed = fixture.write("removable.txt");
    let result = delete_permanently(
        std::slice::from_ref(&fixture.0),
        &AtomicBool::new(false),
        |_| true,
        |_| {},
    );
    assert!(!result.stopped);
    assert_eq!(result.deleted, 2);
    assert!(result.issues.iter().any(|(path, _)| path == &locked));
    assert!(result.issues.iter().any(|(path, _)| path == &fixture.0));
    assert!(!empty.exists() && !removed.exists());
    assert_eq!(std::fs::read(&locked).unwrap(), b"locked.txt");
}

#[test]
fn create_and_rename_refuse_invalid_or_occupied_names() {
    let fixture = Fixture::new();
    let file = fixture.write("original.txt");
    let occupied = fixture.write("occupied.txt");
    assert!(rename(&file, OsStr::new("occupied.txt")).is_err());
    assert!(rename(&file, OsStr::new("..\\outside.txt")).is_err());
    assert_eq!(std::fs::read(&occupied).unwrap(), b"occupied.txt");
    assert_eq!(std::fs::read(&file).unwrap(), b"original.txt");
    let renamed = rename(&file, OsStr::new("renamed.txt")).unwrap();
    assert_eq!(std::fs::read(renamed).unwrap(), b"original.txt");
    assert!(create_folder(&fixture.0, OsStr::new("NUL.txt")).is_err());
    let folder = create_folder(&fixture.0, OsStr::new("deliveries")).unwrap();
    assert!(folder.is_dir());
    assert!(create_folder(&fixture.0, OsStr::new("deliveries")).is_err());
}

#[test]
fn download_mark_dialog_requires_explicit_approval() {
    use crate::transfer::{Action, Choice};
    use std::cell::Cell;
    use std::ptr::null_mut;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, SetFocus};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;

    thread_local! {
        static APPROVE: Cell<bool> = const { Cell::new(false) };
        static FOCUSED_DEFAULT: Cell<bool> = const { Cell::new(false) };
    }

    unsafe extern "system" fn drive_dialog(_: HWND, _: u32, timer: usize, _: u32) {
        unsafe {
            KillTimer(null_mut(), timer);
            let dialog = GetActiveWindow();
            let approve = GetDlgItem(dialog, 101);
            let later = GetDlgItem(dialog, 103);
            if approve.is_null() || later.is_null() {
                PostQuitMessage(0);
                return;
            }
            let default = SendMessageW(dialog, DM_GETDEFID, 0, 0) as u16;
            FOCUSED_DEFAULT.set(default == 103 && GetFocus() == later);
            SetFocus(approve);
            SendMessageW(
                dialog,
                WM_COMMAND,
                101 | ((BN_SETFOCUS as usize) << 16),
                approve as isize,
            );
            // Post the final action so a spurious decision during focus change
            // would end the modal loop before it can process this action.
            if APPROVE.get() {
                PostMessageW(approve, BM_CLICK, 0, 0);
            } else {
                PostMessageW(dialog, WM_COMMAND, IDCANCEL as usize, 0);
            }
        }
    }

    for (action, approve) in [(Action::Copy, false), (Action::Move, true)] {
        APPROVE.set(approve);
        FOCUSED_DEFAULT.set(false);
        assert_ne!(
            unsafe { SetTimer(null_mut(), 0, 20, Some(drive_dialog)) },
            0
        );
        let decision = review_download_mark(
            0,
            action,
            Path::new(r"C:\Source\drawing.csv"),
            Path::new(r"G:\My Drive\drawing.csv"),
        );
        assert!(FOCUSED_DEFAULT.get());
        assert_eq!(decision, approve.then_some(Choice::OmitDownloadMark));
    }
}
