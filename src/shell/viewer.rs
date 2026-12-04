use super::dialogs::{control, modal, styled_header};
use crate::winui as ui;
use std::cell::Cell;
use std::io;
use std::path::Path;
use std::ptr::null_mut;
use windows::Win32::Foundation as win;
use windows::Win32::System::SystemServices::{
    SS_CENTERIMAGE, SS_ENDELLIPSIS, SS_NOPREFIX, SS_RIGHT,
};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const DOCUMENT: u16 = 401;
const STATUS: u16 = 402;
const HINT: u16 = 403;
const CLOSE_HINT: &str = "Esc to close";

struct Viewer<'a> {
    contents: &'a str,
    status: &'a str,
    document_name: String,
    names: ui::AccessibleNames,
    scale: Cell<f64>,
    fonts: Cell<[HFONT; 2]>,
}

pub(super) fn show(owner: isize, path: &Path, contents: &str, status: &str) -> io::Result<()> {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let mut title = format!("{name} — Text viewer");
    if let Some(folder) = path.parent() {
        title.push_str(&format!(" — {}", folder.display()));
    }
    let mut template = styled_header(
        &title,
        3,
        320,
        200,
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MAXIMIZEBOX | WS_CLIPCHILDREN,
    );
    control(
        &mut template,
        WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
        [0, 0, 320, 184],
        DOCUMENT,
        "EDIT",
        "",
    );
    let label = SS_NOPREFIX.0 | SS_CENTERIMAGE.0;
    control(
        &mut template,
        label | SS_ENDELLIPSIS.0,
        [8, 184, 232, 16],
        STATUS,
        "STATIC",
        status,
    );
    control(
        &mut template,
        label | SS_RIGHT.0,
        [240, 184, 72, 16],
        HINT,
        "STATIC",
        CLOSE_HINT,
    );

    let viewer = Viewer {
        contents,
        status,
        document_name: format!("Contents of {name}"),
        names: ui::AccessibleNames::new(),
        scale: Cell::new(1.0),
        fonts: Cell::new([null_mut(); 2]),
    };
    // The modal call keeps this state alive through the last dialog message.
    let result = modal(
        owner,
        template,
        Some(viewer_proc),
        &viewer as *const _ as isize,
    );
    if result == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn item(dialog: HWND, id: u16) -> HWND {
    unsafe { GetDlgItem(dialog, i32::from(id)) }
}

fn px(value: i32, dpi: u32) -> i32 {
    (value * dpi.max(96) as i32 + 48) / 96
}

fn place_over_workspace(dialog: HWND) {
    unsafe {
        let owner = GetWindow(dialog, GW_OWNER);
        let monitor = MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let work = info.rcWork;
        let mut anchor = RECT::default();
        if GetWindowRect(owner, &mut anchor) == 0 {
            anchor = work;
        }
        let dpi = GetDpiForWindow(owner);
        let width = px(1000, dpi).min(work.right - work.left);
        let height = px(720, dpi).min(work.bottom - work.top);
        let x = (anchor.left + (anchor.right - anchor.left - width) / 2)
            .clamp(work.left, work.right - width);
        let y = (anchor.top + (anchor.bottom - anchor.top - height) / 2)
            .clamp(work.top, work.bottom - height);
        SetWindowPos(
            dialog,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

impl Viewer<'_> {
    fn apply_fonts(&self, dialog: HWND) {
        let dpi = unsafe { GetDpiForWindow(dialog) }.max(96);
        self.scale.set(f64::from(dpi) / 96.0 * ui::text_scale());
        let fonts = [
            ui::font("Consolas", self.scaled(16), FW_NORMAL),
            ui::ui_font(self.scaled(13), false),
        ];
        for (id, font) in [(DOCUMENT, fonts[0]), (STATUS, fonts[1]), (HINT, fonts[1])] {
            ui::send(item(dialog, id), WM_SETFONT, font as usize, 1);
        }
        for old in self.fonts.replace(fonts) {
            if !old.is_null() {
                unsafe { DeleteObject(old) };
            }
        }
    }

    fn scaled(&self, dip: i32) -> i32 {
        (f64::from(dip) * self.scale.get()).round() as i32
    }

    fn layout(&self, dialog: HWND) {
        let (width, height) = ui::client(dialog);
        let inset = self.scaled(16);
        let footer = self.scaled(28);
        let doc = item(dialog, DOCUMENT);
        ui::place(doc, 0, 0, width, height - footer);
        let (w, h) = ui::client(doc);
        let page = RECT {
            left: inset,
            top: inset,
            right: (w - inset).max(inset + 1),
            bottom: (h - inset).max(inset + 1),
        };
        ui::send(doc, EM_SETRECT, 0, &page as *const _ as isize);

        let status = item(dialog, STATUS);
        let hint = item(dialog, HINT);
        let hint_width = ui::text_width(hint, CLOSE_HINT) + 2;
        let room = width - 2 * inset;
        let show_hint = room >= ui::text_width(status, self.status) + inset + hint_width + 2;
        let status_width = if show_hint {
            room - inset - hint_width
        } else {
            room
        };
        ui::place(status, inset, height - footer, status_width, footer);
        ui::visible(hint, show_hint);
        if show_hint {
            ui::place(
                hint,
                width - inset - hint_width,
                height - footer,
                hint_width,
                footer,
            );
        }
    }
}

impl Drop for Viewer<'_> {
    fn drop(&mut self) {
        for font in self.fonts.get() {
            if !font.is_null() {
                unsafe { DeleteObject(font) };
            }
        }
    }
}

unsafe extern "system" fn document_proc(
    doc: HWND,
    msg: u32,
    word: WPARAM,
    param: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if msg == WM_CHAR && word == 1 {
        // Ctrl+A in a standard multiline EDIT.
        return ui::send(doc, EM_SETSEL, 0, -1);
    }
    if msg == WM_NCDESTROY {
        unsafe { RemoveWindowSubclass(doc, Some(document_proc), id) };
    }
    unsafe { DefSubclassProc(doc, msg, word, param) }
}

unsafe extern "system" fn viewer_proc(
    window: win::HWND,
    msg: u32,
    word: win::WPARAM,
    param: win::LPARAM,
) -> isize {
    let dialog = window.0;
    unsafe {
        if msg == WM_INITDIALOG {
            SetWindowLongPtrW(dialog, GWLP_USERDATA, param.0);
            let viewer = &*(param.0 as *const Viewer);
            let doc = item(dialog, DOCUMENT);
            // Windows scales the frame. The viewer sizes its children to the Windows text setting.
            SetDialogDpiChangeBehavior(
                dialog,
                DDC_DISABLE_CONTROL_RELAYOUT,
                DDC_DISABLE_CONTROL_RELAYOUT,
            );
            for id in [DOCUMENT, STATUS, HINT] {
                SetDialogControlDpiChangeBehavior(
                    item(dialog, id),
                    DCDC_DISABLE_FONT_UPDATE,
                    DCDC_DISABLE_FONT_UPDATE,
                );
            }
            SetWindowSubclass(doc, Some(document_proc), 1, 0);
            place_over_workspace(dialog);
            viewer.apply_fonts(dialog);
            ui::text(doc, viewer.contents);
            viewer.names.set(doc, viewer.document_name.clone());
            viewer.layout(dialog);
            ui::focus(doc);
            ui::send(doc, EM_SETSEL, 0, 0);
            return 0;
        }
        let state = GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Viewer;
        let Some(viewer) = state.as_ref() else {
            return 0;
        };
        match msg {
            WM_SIZE => viewer.layout(dialog),
            WM_DPICHANGED | WM_SETTINGCHANGE => {
                viewer.apply_fonts(dialog);
                viewer.layout(dialog);
            }
            WM_GETMINMAXINFO => {
                let min = &mut (*(param.0 as *mut MINMAXINFO)).ptMinTrackSize;
                let dpi = GetDpiForWindow(dialog);
                min.x = min.x.max(px(320, dpi));
                min.y = min.y.max(px(180, dpi));
                return 1;
            }
            WM_CTLCOLORSTATIC if param.0 as HWND == item(dialog, DOCUMENT) => {
                let dc = word.0 as HDC;
                SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
                SetBkColor(dc, GetSysColor(COLOR_WINDOW));
                return GetSysColorBrush(COLOR_WINDOW) as isize;
            }
            WM_COMMAND if word.0 as u16 == IDCANCEL as u16 => {
                EndDialog(dialog, 0);
                return 1;
            }
            WM_CLOSE => {
                EndDialog(dialog, 0);
                return 1;
            }
            WM_DESTROY => viewer.names.clear(),
            _ => {}
        }
        0
    }
}
