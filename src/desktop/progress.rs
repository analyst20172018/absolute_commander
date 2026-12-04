use super::{Input, enqueue};
use crate::activity::summary_label;
use crate::shell::dialogs::{aligned_template, control, header};
use crate::shell::{DeletePhase, DeleteProgress};
use crate::transfer::{Action, Decision, ItemRecord, State, Summary};
use crate::winui as ui;
use std::cell::Cell;
use std::ffi::OsStr;
use std::ptr::null;
use windows::Win32::System::SystemServices::{SS_ENDELLIPSIS, SS_NOPREFIX, SS_PATHELLIPSIS};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Native dialog units follow the system font and text-size preference.
const LOCATION: u16 = 301;
const CURRENT: u16 = 302;
const BAR: u16 = 303;
const STATUS: u16 = 304;
const REVIEW: u16 = 305;
const DETAILS: u16 = 306;
const RETRY: u16 = 307;
const CLOSE: u16 = IDCANCEL as u16;
const BUTTON_Y: u16 = 93;
const BUTTON_H: u16 = 18;
const STOP_BUTTON: (u16, u16, u16, &str) = (CLOSE, 238, 54, "Stop");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Command {
    Review,
    Details,
    Retry,
    Close,
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, word: WPARAM, _: LPARAM) -> isize {
    let command = match msg {
        WM_CLOSE => Command::Close,
        WM_COMMAND if (word >> 16) as u32 == BN_CLICKED => match word as u16 {
            CLOSE => Command::Close,
            REVIEW => Command::Review,
            DETAILS => Command::Details,
            RETRY => Command::Retry,
            _ => return 0,
        },
        _ => return 0,
    };
    enqueue(Input::Progress(hwnd, command));
    1
}

pub(super) struct ProgressWindow {
    pub(super) hwnd: HWND,
    shown: Cell<bool>,
}

impl ProgressWindow {
    pub(super) fn new(owner: HWND, action: Action) -> Result<Self, String> {
        let title = match action {
            Action::Copy => "Copying files",
            Action::Move => "Moving files",
        };
        Self::create(
            owner,
            title,
            "Transfer progress",
            &[
                (REVIEW, 10, 76, "Review conflict…"),
                (DETAILS, 90, 43, "Details…"),
                (RETRY, 137, 79, "Retry unfinished"),
                STOP_BUTTON,
            ],
        )
    }

    pub(super) fn new_delete(owner: HWND) -> Result<Self, String> {
        let window = Self::create(owner, "Delete progress", "Delete progress", &[STOP_BUTTON])?;
        crate::shell::name_button(windows::Win32::Foundation::HWND(window.item(CLOSE)), "Stop");
        Ok(window)
    }

    fn create(
        owner: HWND,
        title: &str,
        bar_name: &str,
        buttons: &[(u16, u16, u16, &str)],
    ) -> Result<Self, String> {
        let classes = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_PROGRESS_CLASS,
        };
        if unsafe { InitCommonControlsEx(&classes) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut template = header(title, 4 + buttons.len() as u16, 302, 119);
        for (id, y, height, style) in [
            (LOCATION, 8, 12, SS_PATHELLIPSIS.0),
            (CURRENT, 26, 13, SS_ENDELLIPSIS.0),
            (STATUS, 55, 34, 0),
        ] {
            control(
                &mut template,
                SS_NOPREFIX.0 | style,
                [10, y, 282, height],
                id,
                "STATIC",
                "",
            );
        }
        control(
            &mut template,
            0,
            [10, 42, 282, 8],
            BAR,
            "msctls_progress32",
            bar_name,
        );
        for &(id, x, width, label) in buttons {
            control(
                &mut template,
                WS_TABSTOP,
                [x, BUTTON_Y, width, BUTTON_H],
                id,
                "BUTTON",
                label,
            );
        }
        let template = aligned_template(template);
        let hwnd = unsafe {
            CreateDialogIndirectParamW(
                GetModuleHandleW(null()),
                template.as_ptr().cast(),
                owner,
                Some(dialog_proc),
                0,
            )
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let window = Self {
            hwnd,
            shown: Cell::new(false),
        };
        ui::send(window.item(BAR), PBM_SETRANGE32, 0, 100);
        Ok(window)
    }

    fn item(&self, id: u16) -> HWND {
        unsafe { GetDlgItem(self.hwnd, i32::from(id)) }
    }

    fn caption(&self, id: u16, text: &str) {
        let child = self.item(id);
        if ui::value(child) != OsStr::new(text) {
            ui::text(child, text);
        }
    }

    fn bar(&self, percentage: Option<usize>) {
        let bar = self.item(BAR);
        let style = unsafe { GetWindowLongW(bar, GWL_STYLE) } as u32;
        let marquee = style & PBS_MARQUEE != 0;
        if percentage.is_none() && !marquee {
            unsafe { SetWindowLongW(bar, GWL_STYLE, (style | PBS_MARQUEE) as i32) };
            ui::send(bar, PBM_SETMARQUEE, 1, 0);
        } else if percentage.is_some() && marquee {
            ui::send(bar, PBM_SETMARQUEE, 0, 0);
            unsafe { SetWindowLongW(bar, GWL_STYLE, (style & !PBS_MARQUEE) as i32) };
        }
        if let Some(value) = percentage {
            ui::send(bar, PBM_SETPOS, value, 0);
        }
    }

    pub(super) fn update_delete(&self, progress: &DeleteProgress, stopping: bool) {
        let phase = match (stopping, progress.phase) {
            (true, DeletePhase::Recycling | DeletePhase::PermanentlyDeleting) => {
                "Stopping after the current item…"
            }
            (true, _) => "Stopping…",
            (false, DeletePhase::Scanning) => "Checking files and folders…",
            (false, DeletePhase::Recycling) => "Moving items to the Recycle Bin…",
            (false, DeletePhase::ConfirmingPermanent) => "Waiting for a permanent-delete decision",
            (false, DeletePhase::PermanentlyDeleting) => "Permanently deleting items…",
        };
        self.caption(LOCATION, &progress.current.to_string_lossy());
        self.caption(CURRENT, phase);

        let mut counts = if let Some(total) = progress.total {
            let noun = if total == 1 { "item" } else { "items" };
            format!(
                "{} of {total} {noun} processed\r\n{} deleted",
                progress.processed, progress.deleted
            )
        } else if progress.phase == DeletePhase::Scanning {
            let noun = if progress.processed == 1 {
                "item"
            } else {
                "items"
            };
            format!("{} {noun} checked", progress.processed)
        } else {
            format!("{} deleted", progress.deleted)
        };
        if progress.failed > 0 {
            let noun = if progress.failed == 1 {
                "issue"
            } else {
                "issues"
            };
            counts.push_str(&format!("  ·  {} {noun}", progress.failed));
        }
        self.caption(STATUS, &counts);
        self.bar(
            progress
                .total
                .filter(|&n| n > 0)
                .map(|n| (progress.processed.min(n) as u128 * 100 / n as u128) as usize),
        );
        ui::enable(self.item(CLOSE), !stopping);
        self.show_without_activation();
    }

    pub(super) fn update(
        &self,
        summary: &Summary,
        stopping: bool,
        issue: Option<&ItemRecord>,
        details_ready: bool,
    ) {
        let active = summary.working + summary.queued > 0;
        self.caption(LOCATION, &format!("To {}", summary.destination.display()));
        let mut status = summary_label(summary);
        let mut percent = None;
        let current = if stopping {
            "Stopping…".into()
        } else if let Some(file) = &summary.file_progress {
            let name = file
                .source
                .file_name()
                .unwrap_or(file.source.as_os_str())
                .to_string_lossy();
            if file.bytes_total > 0 {
                let value =
                    ((u128::from(file.bytes_done) * 100) / u128::from(file.bytes_total)).min(100);
                percent = Some(value as usize);
                status = format!(
                    "{} of {}  ·  {value}%\r\n{status}",
                    ui::byte_size(file.bytes_done),
                    ui::byte_size(file.bytes_total)
                );
            }
            if file.verifying {
                format!("Verifying {name}")
            } else {
                name.into_owned()
            }
        } else if let Some(item) = issue {
            let name = item
                .source
                .file_name()
                .unwrap_or(item.source.as_os_str())
                .to_string_lossy();
            match item.state {
                State::NeedsDecision
                    if matches!(item.decision, Some(Decision::DownloadMark(_))) =>
                {
                    format!("Destination cannot store the download mark on {name}")
                }
                State::NeedsDecision => format!("A name is already in use: {name}"),
                State::OriginalRemains => format!("Original remains: {name}"),
                State::NeedsInspection => format!("Check the destination for {name}"),
                State::Unfinished => format!("Couldn’t finish transferring {name}"),
                _ => name.into_owned(),
            }
        } else if summary.inspection + summary.unfinished > 0 {
            "Some items need attention".into()
        } else if summary.completed + summary.skipped == 0 {
            "Preparing files…".into()
        } else {
            format!(
                "{} of {} items processed",
                summary.completed + summary.skipped,
                summary.total
            )
        };
        self.caption(CURRENT, &current);
        self.caption(STATUS, &status);
        let done = summary.completed + summary.skipped;
        if percent.is_none() && summary.total > 0 && (!active || done > 0) {
            percent = Some(done.saturating_mul(100) / summary.total);
        }
        self.bar(percent);
        self.update_actions(summary, active, stopping, issue, details_ready);
        self.show_without_activation();
    }

    fn show_without_activation(&self) {
        if !self.shown.replace(true) {
            unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
    }

    fn update_actions(
        &self,
        summary: &Summary,
        active: bool,
        stopping: bool,
        issue: Option<&ItemRecord>,
        details_ready: bool,
    ) {
        let review = match issue.map(|i| (i.state, &i.decision)) {
            Some((State::NeedsDecision, Some(Decision::DownloadMark(_)))) => Some("Review mark…"),
            Some((State::NeedsDecision, Some(Decision::NameConflict(_)))) => {
                Some("Review conflict…")
            }
            Some((State::OriginalRemains, _)) => Some("Finish move…"),
            _ => None,
        };
        let details =
            details_ready && summary.unfinished + summary.inspection + summary.original_remains > 0;
        let close = if active || summary.conflicts > 0 {
            "Stop"
        } else {
            "Close"
        };
        self.caption(CLOSE, close);
        crate::shell::name_button(windows::Win32::Foundation::HWND(self.item(CLOSE)), close);
        ui::enable(self.item(CLOSE), !stopping);
        let mut x = 10;
        for (id, width, label) in [
            (REVIEW, 76, review.filter(|_| !stopping)),
            (DETAILS, 43, details.then_some("Details…")),
            (
                RETRY,
                79,
                (summary.unfinished > 0 && !active && !stopping).then_some("Retry unfinished"),
            ),
        ] {
            let child = self.item(id);
            if let Some(label) = label {
                self.caption(id, label);
                crate::shell::name_button(windows::Win32::Foundation::HWND(child), label);
                let mut bounds = RECT {
                    left: x,
                    top: i32::from(BUTTON_Y),
                    right: x + width,
                    bottom: i32::from(BUTTON_Y + BUTTON_H),
                };
                unsafe { MapDialogRect(self.hwnd, &mut bounds) };
                ui::place(
                    child,
                    bounds.left,
                    bounds.top,
                    bounds.right - bounds.left,
                    bounds.bottom - bounds.top,
                );
                x += width + 4;
            } else if unsafe { GetFocus() } == child {
                ui::focus(self.item(CLOSE));
            }
            ui::visible(child, label.is_some());
        }
    }
}

impl Drop for ProgressWindow {
    fn drop(&mut self) {
        unsafe { DestroyWindow(self.hwnd) };
    }
}

#[cfg(test)]
fn test_owner() -> HWND {
    use std::ptr::null_mut;
    let owner = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            ui::wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    assert!(!owner.is_null());
    owner
}

#[cfg(test)]
#[test]
fn current_file_progress_preserves_focus_and_only_clicks_request_actions() {
    use super::INPUT;
    use crate::transfer::FileProgress;

    let owner = test_owner();
    ui::focus(owner);
    let dialog = ProgressWindow::new(owner, Action::Move).unwrap();
    assert_eq!(unsafe { IsWindowVisible(dialog.hwnd) }, 0);
    dialog.bar(None);
    dialog.update(
        &Summary {
            job: 1,
            action: Action::Move,
            destination: r"C:\Delivery".into(),
            total: 1,
            queued: 0,
            working: 1,
            completed: 0,
            conflicts: 0,
            skipped: 0,
            unfinished: 0,
            original_remains: 0,
            inspection: 0,
            file_progress: Some(FileProgress {
                source: r"C:\Atlas\drawing.pdf".into(),
                bytes_done: 512,
                bytes_total: 2048,
                verifying: true,
            }),
        },
        false,
        None,
        true,
    );
    assert_eq!(unsafe { GetFocus() }, owner);
    assert_eq!(ui::value(dialog.item(CURRENT)), "Verifying drawing.pdf");
    assert_eq!(ui::send(dialog.item(BAR), PBM_GETPOS, 0, 0), 25);
    assert!(
        ui::value(dialog.item(STATUS))
            .to_string_lossy()
            .contains("25%")
    );
    let button = dialog.item(CLOSE);
    ui::send(
        dialog.hwnd,
        WM_COMMAND,
        usize::from(CLOSE) | ((BN_SETFOCUS as usize) << 16),
        button as isize,
    );
    assert!(INPUT.with(|q| q.borrow().is_empty()));
    ui::send(button, BM_CLICK, 0, 0);
    assert!(
        matches!(INPUT.with(|q| q.borrow_mut().pop_front()), Some(Input::Progress(h, Command::Close)) if h == dialog.hwnd)
    );
    drop(dialog);
    unsafe { DestroyWindow(owner) };
}

#[cfg(test)]
#[test]
fn delete_window_shows_discovery_then_measured_progress_without_stealing_focus() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;

    let owner = test_owner();
    ui::focus(owner);
    let dialog = ProgressWindow::new_delete(owner).unwrap();
    assert_eq!(unsafe { IsWindowVisible(dialog.hwnd) }, 0);
    let mut progress = DeleteProgress {
        phase: DeletePhase::Scanning,
        current: r"C:\Atlas\Drafts".into(),
        processed: 1,
        total: None,
        deleted: 0,
        failed: 0,
    };
    dialog.update_delete(&progress, false);
    let bar = dialog.item(BAR);
    assert_ne!(
        unsafe { GetWindowLongW(bar, GWL_STYLE) } as u32 & PBS_MARQUEE,
        0
    );
    assert_eq!(
        ui::value(dialog.item(LOCATION)),
        progress.current.as_os_str()
    );
    assert_eq!(ui::value(dialog.item(STATUS)), "1 item checked");

    progress.phase = DeletePhase::PermanentlyDeleting;
    progress.processed = 8;
    progress.deleted = 8;
    dialog.update_delete(&progress, false);
    assert_eq!(ui::value(dialog.item(STATUS)), "8 deleted");
    assert_ne!(
        unsafe { GetWindowLongW(bar, GWL_STYLE) } as u32 & PBS_MARQUEE,
        0
    );

    progress.phase = DeletePhase::Recycling;
    progress.processed = 3;
    progress.total = Some(12);
    progress.deleted = 2;
    progress.failed = 1;
    dialog.update_delete(&progress, false);
    assert_eq!(
        unsafe { GetWindowLongW(bar, GWL_STYLE) } as u32 & PBS_MARQUEE,
        0
    );
    assert_eq!(ui::send(bar, PBM_GETPOS, 0, 0), 25);
    assert_eq!(
        ui::value(dialog.item(STATUS)),
        "3 of 12 items processed\r\n2 deleted  ·  1 issue"
    );
    assert_eq!(unsafe { GetFocus() }, owner);

    ui::send(dialog.hwnd, WM_CLOSE, 0, 0);
    assert!(
        matches!(super::INPUT.with(|q| q.borrow_mut().pop_front()), Some(Input::Progress(h, Command::Close)) if h == dialog.hwnd)
    );
    dialog.update_delete(&progress, true);
    assert_eq!(
        ui::value(dialog.item(CURRENT)),
        "Stopping after the current item…"
    );
    assert_eq!(unsafe { IsWindowEnabled(dialog.item(CLOSE)) }, 0);
    drop(dialog);
    unsafe { DestroyWindow(owner) };
}
