use super::{Input, enqueue};
use crate::activity::summary_label;
use crate::shell::dialogs::{aligned_template, control, header};
use crate::shell::{DeletePhase, DeleteProgress};
use crate::transfer::{Action, Choice, Decision, ItemRecord, State, Summary};
use crate::winui as ui;
use std::cell::Cell;
use std::ffi::OsStr;
use std::ptr::{null, null_mut};
use windows::Win32::System::SystemServices::{SS_ENDELLIPSIS, SS_NOPREFIX, SS_PATHELLIPSIS};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetActiveWindow, GetFocus, SetActiveWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

// Native dialog units follow the system font and text-size preference.
const LOCATION: u16 = 301;
const CURRENT: u16 = 302;
const BAR: u16 = 303;
const STATUS: u16 = 304;
const REVIEW: u16 = 305;
const DETAILS: u16 = 306;
const RETRY: u16 = 307;
const COMPARISON: u16 = 308;
const BOTH: u16 = 309;
const SKIP: u16 = 310;
const LATER: u16 = 311;
const REPLACE: u16 = 312;
const COMPARE_CONTROLS: [u16; 5] = [BOTH, SKIP, LATER, REPLACE, COMPARISON];
const EXTRA_HEIGHT: i32 = 61;
const CLOSE: u16 = IDCANCEL as u16;
const BUTTON_Y: u16 = 93;
const BUTTON_H: u16 = 18;
const STOP_BUTTON: (u16, u16, u16, &str) = (CLOSE, 238, 54, "Stop");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Command {
    Review,
    Resolve(Choice),
    Later,
    Details,
    Retry,
    Close,
}

unsafe extern "system" fn dialog_proc(hwnd: HWND, msg: u32, word: WPARAM, _: LPARAM) -> isize {
    let command = match msg {
        WM_CLOSE if unsafe { IsWindowVisible(GetDlgItem(hwnd, i32::from(LATER))) } != 0 => {
            Command::Later
        }
        WM_CLOSE => Command::Close,
        WM_COMMAND if (word >> 16) as u32 == BN_CLICKED => match word as u16 {
            CLOSE if unsafe { IsWindowVisible(GetDlgItem(hwnd, i32::from(LATER))) } != 0 => {
                Command::Later
            }
            CLOSE => Command::Close,
            REVIEW => Command::Review,
            BOTH => Command::Resolve(Choice::KeepBoth),
            SKIP => Command::Resolve(Choice::Skip),
            REPLACE => Command::Resolve(Choice::Replace),
            LATER => Command::Later,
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
    comparing: Cell<bool>,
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
        let is_transfer = buttons.iter().any(|b| b.0 == REVIEW);
        let mut template = header(
            title,
            4 + buttons.len() as u16 + if is_transfer { 5 } else { 0 },
            302,
            119,
        );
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
        if is_transfer {
            for (id, x, width, label) in [
                (BOTH, 10, 58, "Keep both"),
                (SKIP, 72, 42, "Skip"),
                (LATER, 118, 62, "Decide later"),
                (REPLACE, 197, 95, "Replace existing file"),
            ] {
                control(
                    &mut template,
                    WS_TABSTOP,
                    [x, BUTTON_Y + EXTRA_HEIGHT as u16, width, BUTTON_H],
                    id,
                    "BUTTON",
                    label,
                );
            }
            control(
                &mut template,
                WS_BORDER
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | ES_MULTILINE as u32
                    | ES_READONLY as u32
                    | ES_AUTOVSCROLL as u32,
                [10, 41, 282, 106],
                COMPARISON,
                "EDIT",
                "",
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
            comparing: Cell::new(false),
        };
        if is_transfer {
            for id in COMPARE_CONTROLS {
                let control = window.item(id);
                ui::visible(control, false);
                if id != COMPARISON {
                    crate::shell::name_button(
                        windows::Win32::Foundation::HWND(control),
                        &ui::value(control).to_string_lossy(),
                    );
                }
            }
        }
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

    pub(super) fn activate(&self) {
        unsafe { SetActiveWindow(self.hwnd) };
        self.focus_action();
    }

    fn focus_action(&self) {
        for id in [BOTH, REVIEW, DETAILS, RETRY, CLOSE] {
            let button = self.item(id);
            if unsafe { IsWindowVisible(button) } != 0
                && unsafe {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled(button)
                } != 0
            {
                ui::focus(button);
                break;
            }
        }
    }

    pub(super) fn comparing(&self) -> bool {
        self.comparing.get()
    }

    pub(super) fn resolving(&self) {
        self.caption(CURRENT, "Checking the decision…");
        for id in [BOTH, SKIP, LATER, REPLACE] {
            ui::enable(self.item(id), false);
        }
    }

    // Keep progress modeless. When just one name needs a decision, give
    // the comparison the space occupied by the now idle progress bar.
    fn comparison_mode(&self, show: bool) -> bool {
        if self.comparing.replace(show) == show {
            return false;
        }
        let mut bounds = RECT::default();
        let mut extra = RECT {
            bottom: EXTRA_HEIGHT,
            ..Default::default()
        };
        unsafe {
            GetWindowRect(self.hwnd, &mut bounds);
            MapDialogRect(self.hwnd, &mut extra);
            let delta = if show { extra.bottom } else { -extra.bottom };
            SetWindowPos(
                self.hwnd,
                null_mut(),
                bounds.left,
                bounds.top - delta / 2,
                bounds.right - bounds.left,
                bounds.bottom - bounds.top + delta,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        for id in [BAR, STATUS, CLOSE] {
            ui::visible(self.item(id), !show);
        }
        if show {
            for id in [REVIEW, DETAILS, RETRY] {
                ui::visible(self.item(id), false);
            }
        } else {
            for id in COMPARE_CONTROLS {
                ui::visible(self.item(id), false);
            }
        }
        ui::send(
            self.hwnd,
            DM_SETDEFID,
            if show { BOTH as usize } else { 0 },
            0,
        );
        true
    }

    pub(super) fn compare(&self, summary: &Summary, conflict: &crate::transfer::Conflict) {
        let (title, body) = crate::shell::dialogs::comparison(conflict);
        self.comparison_mode(true);
        self.caption(LOCATION, &title);
        self.caption(CURRENT, &summary_label(summary));
        self.caption(COMPARISON, &body.replace('\n', "\r\n"));
        for id in COMPARE_CONTROLS {
            ui::enable(self.item(id), true);
            ui::visible(
                self.item(id),
                id != REPLACE || conflict.choices.contains(&Choice::Replace),
            );
        }
        self.show_without_activation();
        if unsafe { GetActiveWindow() } == self.hwnd {
            self.focus_action();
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
        let collapsed = self.comparison_mode(false);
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
        if collapsed && unsafe { GetActiveWindow() } == self.hwnd {
            self.focus_action();
        }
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
fn single_conflict_compares_in_place_and_defers_without_taking_focus() {
    use super::INPUT;
    use crate::transfer::{Conflict, FileInfo};

    let owner = test_owner();
    ui::focus(owner);
    let summary = Summary {
        job: 1,
        action: Action::Copy,
        destination: r"C:\Atlas\Delivery".into(),
        total: 1,
        queued: 0,
        working: 0,
        completed: 0,
        conflicts: 1,
        skipped: 0,
        unfinished: 0,
        original_remains: 0,
        inspection: 0,
        file_progress: None,
    };
    let mut conflict = Conflict {
        incoming: FileInfo {
            path: r"C:\Atlas\Revisions\A&B.pdf".into(),
            size: 1024,
            modified: None,
            is_dir: false,
        },
        existing: FileInfo {
            path: r"C:\Atlas\Delivery\A&B.pdf".into(),
            size: 40,
            modified: None,
            is_dir: false,
        },
        suggested: Some(r"C:\Atlas\Delivery\A&B (3).pdf".into()),
        choices: vec![Choice::KeepBoth, Choice::Skip],
    };
    let dialog = ProgressWindow::new(owner, Action::Copy).unwrap();
    let visible = |id| unsafe { IsWindowVisible(dialog.item(id)) != 0 };
    let initial_height = ui::client(dialog.hwnd).1;
    dialog.compare(&summary, &conflict);
    assert_eq!(unsafe { GetFocus() }, owner);
    assert!(dialog.comparing() && visible(BOTH) && visible(SKIP) && visible(LATER));
    assert!(!visible(REPLACE) && !visible(BAR) && !visible(CLOSE));
    assert_eq!(ui::value(dialog.item(LOCATION)), "A&B.pdf already exists");
    let text = ui::value(dialog.item(COMPARISON))
        .to_string_lossy()
        .into_owned();
    assert!(text.contains("A&B (3).pdf") && text.contains("40 B") && text.contains("1.0 KB"));
    let new_height = ui::client(dialog.hwnd).1;
    assert!(new_height > initial_height);
    conflict.choices.push(Choice::Replace);
    dialog.compare(&summary, &conflict);
    assert!(visible(REPLACE));
    assert_eq!(ui::client(dialog.hwnd).1, new_height);
    dialog.activate();
    assert_eq!(unsafe { GetFocus() }, dialog.item(BOTH));
    let enter = MSG {
        hwnd: dialog.item(BOTH),
        message: WM_KEYDOWN,
        wParam: usize::from(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_RETURN),
        ..Default::default()
    };
    assert_ne!(unsafe { IsDialogMessageW(dialog.hwnd, &enter) }, 0);
    assert!(matches!(
        INPUT.with(|q| q.borrow_mut().pop_front()),
        Some(Input::Progress(_, Command::Resolve(Choice::KeepBoth)))
    ));
    ui::send(dialog.item(LATER), BM_CLICK, 0, 0);
    assert!(matches!(
        INPUT.with(|q| q.borrow_mut().pop_front()),
        Some(Input::Progress(_, Command::Later))
    ));
    let item = ItemRecord {
        job: 1,
        id: 1,
        revision: 1,
        source: conflict.incoming.path.clone(),
        destination: conflict.existing.path.clone(),
        state: State::NeedsDecision,
        detail: String::new(),
        decision: Some(Decision::NameConflict(conflict)),
    };
    dialog.update(&summary, false, Some(&item), true);
    assert!(!dialog.comparing() && !visible(REPLACE));
    assert!(visible(REVIEW) && visible(CLOSE));
    assert_eq!(ui::client(dialog.hwnd).1, initial_height);
    drop(dialog);
    unsafe { DestroyWindow(owner) };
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
