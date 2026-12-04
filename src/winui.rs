use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::{null, null_mut};
use std::time::{SystemTime, UNIX_EPOCH};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Time::FileTimeToSystemTime;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub const UI_FACE: &str = "Segoe UI";

pub fn text_scale() -> f64 {
    use windows::UI::ViewManagement::UISettings;
    use windows::Win32::System::WinRT::IActivationFactory;
    use windows::core::{Interface, factory};

    // Dialogs also run on short-lived STAs. Release the WinRT object in the
    // calling apartment and avoid a cached factory surviving its teardown.
    factory::<UISettings, IActivationFactory>()
        .and_then(|factory| unsafe { factory.ActivateInstance() })
        .and_then(|object| object.cast::<UISettings>())
        .and_then(|settings| settings.TextScaleFactor())
        .unwrap_or(1.0)
        .clamp(1.0, 2.25)
}

// Standard Win32 proxies use these names when a control has no visible caption
// (a virtual list or address field), or when a caption has to be shortened.
pub struct AccessibleNames {
    service: Option<windows::Win32::UI::Accessibility::IAccPropServices>,
    cached: std::cell::RefCell<std::collections::HashMap<usize, String>>,
}
impl AccessibleNames {
    pub fn new() -> Self {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
        use windows::Win32::UI::Accessibility::CAccPropServices;
        Self {
            service: unsafe { CoCreateInstance(&CAccPropServices, None, CLSCTX_INPROC_SERVER) }
                .ok(),
            cached: Default::default(),
        }
    }
    pub fn set(&self, h: HWND, name: String) {
        let Some(service) = &self.service else { return };
        if self.cached.borrow().get(&(h as usize)) == Some(&name) {
            return;
        }
        let value = wide(&name);
        let result = unsafe {
            service.SetHwndPropStr(
                windows::Win32::Foundation::HWND(h),
                OBJID_CLIENT as u32,
                0,
                windows::Win32::UI::Accessibility::PROPID_ACC_NAME,
                windows::core::PCWSTR(value.as_ptr()),
            )
        };
        if result.is_ok() {
            self.cached.borrow_mut().insert(h as usize, name);
        }
    }
    pub fn set_button(&self, h: HWND, name: String) {
        crate::shell::name_button(windows::Win32::Foundation::HWND(h), &name);
        self.set(h, name);
    }
    pub fn clear(&self) {
        if let Some(service) = &self.service {
            for h in self.cached.borrow_mut().drain().map(|(h, _)| h) {
                let _ = unsafe {
                    service.ClearHwndProps(
                        windows::Win32::Foundation::HWND(h as HWND),
                        OBJID_CLIENT as u32,
                        0,
                        &[windows::Win32::UI::Accessibility::PROPID_ACC_NAME],
                    )
                };
            }
        }
    }
}

pub fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain(Some(0)).collect()
}

pub fn text(hwnd: HWND, value: impl AsRef<OsStr>) {
    unsafe {
        SetWindowTextW(hwnd, wide(value).as_ptr());
    }
}

pub fn value(hwnd: HWND) -> OsString {
    unsafe {
        let mut buf = vec![0; GetWindowTextLengthW(hwnd) as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        OsString::from_wide(&buf[..n as usize])
    }
}

pub fn child(parent: HWND, id: u16, class: &str, title: &str, style: u32, ex: u32) -> HWND {
    unsafe {
        CreateWindowExW(
            ex,
            wide(class).as_ptr(),
            wide(title).as_ptr(),
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            1,
            1,
            parent,
            id as usize as HMENU,
            GetModuleHandleW(null()),
            null(),
        )
    }
}

pub fn button(parent: HWND, id: u16, label: &str) -> HWND {
    child(
        parent,
        id,
        "BUTTON",
        label,
        WS_TABSTOP | BS_PUSHBUTTON as u32 | BS_MULTILINE as u32,
        0,
    )
}
pub fn text_width(h: HWND, s: &str) -> i32 {
    unsafe {
        let dc = GetDC(h);
        if dc.is_null() {
            return 0;
        }
        let font = send(h, WM_GETFONT, 0, 0) as HGDIOBJ;
        let old = SelectObject(dc, font);
        let buf = wide(s);
        let mut size = SIZE::default();
        GetTextExtentPoint32W(dc, buf.as_ptr(), (buf.len() - 1) as i32, &mut size);
        SelectObject(dc, old);
        ReleaseDC(h, dc);
        size.cx
    }
}
pub fn wrapped_text_height(h: HWND, text: &str, width: i32) -> i32 {
    unsafe {
        let dc = GetDC(h);
        if dc.is_null() {
            return 0;
        }
        let old = SelectObject(dc, send(h, WM_GETFONT, 0, 0) as HGDIOBJ);
        let buf = wide(text);
        let mut bounds = RECT {
            right: width.max(1),
            ..Default::default()
        };
        let height = DrawTextW(
            dc,
            buf.as_ptr(),
            (buf.len() - 1) as i32,
            &mut bounds,
            DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        ReleaseDC(h, dc);
        height
    }
}
pub fn label(parent: HWND, id: u16, title: &str) -> HWND {
    child(parent, id, "STATIC", title, 0x0080 | 0x0200, 0) // SS_NOPREFIX | SS_CENTERIMAGE
}
pub fn edit(parent: HWND, id: u16, hint: &str) -> HWND {
    let h = child(
        parent,
        id,
        "EDIT",
        "",
        WS_TABSTOP | ES_AUTOHSCROLL as u32,
        WS_EX_CLIENTEDGE,
    );
    send(h, EM_SETCUEBANNER, 1, wide(hint).as_ptr() as isize);
    h
}
pub fn send(h: HWND, msg: u32, w: usize, l: isize) -> isize {
    unsafe { SendMessageW(h, msg, w, l) }
}
pub fn visible(h: HWND, show: bool) {
    unsafe {
        ShowWindow(h, if show { SW_SHOWNA } else { SW_HIDE });
    }
}
pub fn enable(h: HWND, yes: bool) {
    unsafe {
        EnableWindow(h, yes.into());
    }
}
pub fn focus(h: HWND) {
    unsafe {
        SetFocus(h);
    }
}
pub fn place(h: HWND, x: i32, y: i32, w: i32, height: i32) {
    unsafe {
        SetWindowPos(
            h,
            null_mut(),
            x,
            y,
            w.max(1),
            height.max(1),
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}
pub fn client(h: HWND) -> (i32, i32) {
    unsafe {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        (r.right, r.bottom)
    }
}
pub fn invalidate(h: HWND) {
    unsafe {
        InvalidateRect(h, null(), 0);
    }
}
pub fn msg(h: HWND, title: &str, body: &str, kind: u32) -> i32 {
    unsafe { MessageBoxW(h, wide(body).as_ptr(), wide(title).as_ptr(), kind) }
}

pub fn list(parent: HWND, id: u16, columns: &[&str], single: bool) -> HWND {
    let h = child(
        parent,
        id,
        "SysListView32",
        "",
        WS_TABSTOP
            | LVS_REPORT
            | LVS_SHAREIMAGELISTS
            | LVS_OWNERDATA
            | LVS_SHOWSELALWAYS
            | if single { LVS_SINGLESEL } else { 0 },
        WS_EX_CLIENTEDGE,
    );
    send(
        h,
        LVM_SETEXTENDEDLISTVIEWSTYLE,
        0,
        (LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER | LVS_EX_LABELTIP | LVS_EX_HEADERDRAGDROP)
            as isize,
    );
    unsafe {
        SetWindowTheme(h, wide("Explorer").as_ptr(), null());
    }
    for (i, name) in columns.iter().enumerate() {
        let mut buf = wide(name);
        let c = LVCOLUMNW {
            mask: LVCF_FMT | LVCF_SUBITEM | LVCF_TEXT | LVCF_WIDTH,
            fmt: if *name == "Size" {
                LVCFMT_RIGHT
            } else {
                LVCFMT_LEFT
            },
            cx: 120,
            pszText: buf.as_mut_ptr(),
            iSubItem: i as i32,
            ..Default::default()
        };
        send(h, LVM_INSERTCOLUMNW, i, &c as *const _ as isize);
    }
    h
}
pub fn column(h: HWND, col: usize, width: i32) {
    send(h, LVM_SETCOLUMNWIDTH, col, width.max(0) as isize);
}
pub fn sort_indicator(list: HWND, active_column: usize, descending: bool) {
    let header = send(list, LVM_GETHEADER, 0, 0) as HWND;
    for column in 0..3 {
        let mut item = HDITEMW {
            mask: HDI_FORMAT,
            ..Default::default()
        };
        if send(header, HDM_GETITEMW, column, &mut item as *mut _ as isize) == 0 {
            continue;
        }
        item.fmt &= !(HDF_SORTUP | HDF_SORTDOWN);
        if column == active_column {
            item.fmt |= if descending { HDF_SORTDOWN } else { HDF_SORTUP };
        }
        send(header, HDM_SETITEMW, column, &item as *const _ as isize);
    }
}
pub fn count(h: HWND, n: usize) {
    send(
        h,
        LVM_SETITEMCOUNT,
        n.min(i32::MAX as usize),
        (LVSICF_NOSCROLL | LVSICF_NOINVALIDATEALL) as isize,
    );
}
pub fn set_state(h: HWND, row: isize, mask: u32, state: u32) {
    let item = LVITEMW {
        stateMask: mask,
        state,
        ..Default::default()
    };
    send(
        h,
        LVM_SETITEMSTATE,
        row as usize,
        &item as *const _ as isize,
    );
}
pub fn chosen(h: HWND) -> Option<usize> {
    let i = send(h, LVM_GETNEXTITEM, usize::MAX, LVNI_SELECTED as isize);
    (i >= 0).then_some(i as usize)
}
pub fn focused_row(h: HWND) -> Option<usize> {
    let i = send(h, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
    (i >= 0).then_some(i as usize)
}
pub fn select(h: HWND, row: usize) {
    set_state(
        h,
        row as isize,
        LVIS_SELECTED | LVIS_FOCUSED,
        LVIS_SELECTED | LVIS_FOCUSED,
    );
    send(h, LVM_ENSUREVISIBLE, row, 0);
}
pub fn parent_selected(h: HWND, has_parent: bool) -> bool {
    has_parent && send(h, LVM_GETITEMSTATE, 0, LVIS_SELECTED as isize) != 0
}
pub fn selected_entry_count(h: HWND, has_parent: bool) -> usize {
    let selected = send(h, LVM_GETSELECTEDCOUNT, 0, 0) as usize;
    selected - usize::from(parent_selected(h, has_parent))
}
pub fn select_all_entries(h: HWND, has_parent: bool) {
    set_state(h, -1, LVIS_SELECTED, LVIS_SELECTED);
    if has_parent {
        set_state(h, 0, LVIS_SELECTED, 0);
    }
}
/// Inclusive catalog indices for file commands, including selections spanning uncached pages.
pub fn selected_entry_ranges(h: HWND, has_parent: bool) -> Vec<(usize, usize)> {
    let offset = usize::from(has_parent);
    let n = (send(h, LVM_GETITEMCOUNT, 0, 0) as usize).saturating_sub(offset);
    let selected = selected_entry_count(h, has_parent);
    if selected == 0 {
        return vec![];
    }
    if n == selected {
        return vec![(0, n - 1)];
    }
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let mut last = offset as isize - 1;
    loop {
        last = send(h, LVM_GETNEXTITEM, last as usize, LVNI_SELECTED as isize);
        if last < 0 {
            break;
        }
        let i = last as usize - offset;
        if let Some((_, end)) = ranges.last_mut()
            && end.checked_add(1) == Some(i)
        {
            *end = i;
        } else {
            ranges.push((i, i));
        }
    }
    ranges
}
pub fn ui_font(px: i32, semibold: bool) -> HFONT {
    // GDI may synthesize weight 600 from the regular face unless the
    // installed Semibold face is requested by name.
    if semibold {
        font("Segoe UI Semibold", px, FW_SEMIBOLD)
    } else {
        font(UI_FACE, px, FW_NORMAL)
    }
}

pub fn font(face: &str, px: i32, weight: FONT_WEIGHT) -> HFONT {
    let mut lf = LOGFONTW {
        lfHeight: -px,
        lfWeight: weight as i32,
        lfQuality: CLEARTYPE_QUALITY,
        ..Default::default()
    };
    let name = wide(face);
    lf.lfFaceName[..name.len()].copy_from_slice(&name);
    unsafe { CreateFontIndirectW(&lf) }
}
pub fn byte_size(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1_048_575 => format!("{:.1} KB", n as f64 / 1024.0),
        1_048_576..=1_073_741_823 => format!("{:.1} MB", n as f64 / 1_048_576.0),
        _ => format!("{:.2} GB", n as f64 / 1_073_741_824.0),
    }
}
pub fn date(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return String::new() };
    let ticks = match t.duration_since(UNIX_EPOCH) {
        Ok(d) => 116_444_736_000_000_000i128 + (d.as_nanos() / 100) as i128,
        Err(e) => 116_444_736_000_000_000i128 - (e.duration().as_nanos() / 100) as i128,
    };
    if ticks < 0 {
        return String::new();
    }
    let f = FILETIME {
        dwLowDateTime: ticks as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    };
    unsafe {
        let mut local = FILETIME::default();
        let mut st = SYSTEMTIME::default();
        if FileTimeToLocalFileTime(&f, &mut local) == 0
            || FileTimeToSystemTime(&local, &mut st) == 0
        {
            return String::new();
        }
        let mut d = [0u16; 80];
        let mut time = [0u16; 80];
        let nd = GetDateFormatEx(
            null(),
            DATE_SHORTDATE,
            &st,
            null(),
            d.as_mut_ptr(),
            80,
            null(),
        );
        let nt = GetTimeFormatEx(null(), TIME_NOSECONDS, &st, null(), time.as_mut_ptr(), 80);
        if nd <= 0 || nt <= 0 {
            return String::new();
        }
        format!(
            "{}  {}",
            String::from_utf16_lossy(&d[..nd as usize - 1]),
            String::from_utf16_lossy(&time[..nt as usize - 1])
        )
    }
}
pub fn file_icons() -> (usize, i32, i32) {
    unsafe {
        let mut info = SHFILEINFOW::default();
        let flags = SHGFI_SYSICONINDEX | SHGFI_SMALLICON | SHGFI_USEFILEATTRIBUTES;
        let images = SHGetFileInfoW(
            wide("folder").as_ptr(),
            FILE_ATTRIBUTE_DIRECTORY,
            &mut info,
            std::mem::size_of_val(&info) as u32,
            flags,
        );
        let folder = info.iIcon;
        SHGetFileInfoW(
            wide("file").as_ptr(),
            FILE_ATTRIBUTE_NORMAL,
            &mut info,
            std::mem::size_of_val(&info) as u32,
            flags,
        );
        (images, folder, info.iIcon)
    }
}

#[cfg(test)]
#[test]
fn file_selection_excludes_the_parent_row_only_when_present() {
    let classes = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES,
    };
    assert_ne!(unsafe { InitCommonControlsEx(&classes) }, 0);
    let list = list(HWND_MESSAGE, 1, &["Name"], false);
    assert!(!list.is_null());
    count(list, 6);

    select(list, 0);
    assert_eq!(selected_entry_count(list, true), 0);
    assert!(selected_entry_ranges(list, true).is_empty());
    assert_eq!(selected_entry_count(list, false), 1);
    assert_eq!(selected_entry_ranges(list, false), [(0, 0)]);

    for row in [1, 2, 4] {
        set_state(list, row, LVIS_SELECTED, LVIS_SELECTED);
    }
    assert_eq!(selected_entry_count(list, true), 3);
    assert_eq!(selected_entry_ranges(list, true), [(0, 1), (3, 3)]);
    assert_eq!(selected_entry_count(list, false), 4);
    assert_eq!(selected_entry_ranges(list, false), [(0, 2), (4, 4)]);

    select_all_entries(list, true);
    assert_eq!(chosen(list), Some(1));
    assert_eq!(selected_entry_count(list, true), 5);
    assert_eq!(selected_entry_ranges(list, true), [(0, 4)]);
    select_all_entries(list, false);
    assert_eq!(chosen(list), Some(0));
    assert_eq!(selected_entry_count(list, false), 6);
    assert_eq!(selected_entry_ranges(list, false), [(0, 5)]);

    unsafe { DestroyWindow(list) };
}
