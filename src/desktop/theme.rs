//! Highlighter visual style: paper background, ink text, Segoe UI and a
//! yellow marker for selected names and the primary command. Every control stays
//! a native Win32 control for keyboard, focus and accessibility; this module only
//! paints them. In a Windows contrast theme nothing here is configured and the
//! controls fall back to standard system rendering and colors.

use super::*;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
pub(super) const PAPER: COLORREF = rgb(250, 250, 247);
pub(super) const SURFACE: COLORREF = rgb(255, 255, 255);
pub(super) const INK: COLORREF = rgb(17, 17, 17);
// 6.3:1 on paper, so secondary text still meets the 4.5:1 target.
pub(super) const MUTED: COLORREF = rgb(95, 94, 87);
const RULE: COLORREF = rgb(228, 227, 220);
const MARKER: COLORREF = rgb(255, 225, 77);
const MARKER_HOT: COLORREF = rgb(245, 212, 58);
const MARKER_PRESSED: COLORREF = rgb(232, 197, 38);
const HOVER: COLORREF = rgb(241, 240, 234);
const PRESSED: COLORREF = rgb(228, 227, 220);
const DISABLED: COLORREF = rgb(156, 154, 146);
const CLR_DEFAULT: u32 = 0xFF00_0000;

pub(super) struct Theme {
    scale: f32,
    body: HFONT,
    bold: HFONT,
    small: HFONT,
    paper: HBRUSH,
    surface: HBRUSH,
    // An empty image list sets the list row height; rows draw no icons.
    rows: HIMAGELIST,
}

impl Theme {
    fn new(scale: f32) -> Self {
        let px = |n: i32| (n as f32 * scale).round() as i32;
        Self {
            scale,
            body: ui::ui_font(px(BODY_FONT_SIZE), false),
            bold: ui::ui_font(px(BODY_FONT_SIZE), true),
            small: ui::ui_font(px(13), false),
            paper: unsafe { CreateSolidBrush(PAPER) },
            surface: unsafe { CreateSolidBrush(SURFACE) },
            rows: unsafe { ImageList_Create(1, px(30), ILC_COLOR32, 1, 0) },
        }
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            for font in [self.body, self.bold, self.small] {
                DeleteObject(font);
            }
            DeleteObject(self.paper);
            DeleteObject(self.surface);
            ImageList_Destroy(self.rows);
        }
    }
}

/// Device-pixel positions of the rules painted on the workspace background.
#[derive(Clone, Copy, Default)]
pub(super) struct Decor {
    pub rule_y: i32,
    pub divider_x: i32,
    pub divider_top: i32,
    pub divider_bottom: i32,
}

thread_local! {
    static THEME: RefCell<Option<Theme>> = const { RefCell::new(None) };
    static DECOR: Cell<Decor> = Cell::new(Decor::default());
}

fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..Default::default()
    };
    unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            (&raw mut contrast).cast(),
            0,
        );
    }
    contrast.dwFlags & HCF_HIGHCONTRASTON != 0
}

/// Installs the style for the current contrast setting and returns the previous
/// one, which the caller drops after the controls stop referring to it.
#[must_use]
pub(super) fn configure(scale: f32) -> Option<Theme> {
    let next = (!high_contrast()).then(|| Theme::new(scale));
    THEME.replace(next)
}
pub(super) fn themed() -> bool {
    THEME.with_borrow(|t| t.is_some())
}
pub(super) fn clear() {
    THEME.set(None);
}

pub(super) fn style_list(list: HWND, system_images: usize) {
    let rows = THEME.with_borrow(|t| t.as_ref().map(|t| t.rows));
    let (images, background, text) = match rows {
        Some(rows) => (rows, PAPER, INK),
        None => (system_images as isize, CLR_DEFAULT, CLR_DEFAULT),
    };
    if images != 0 {
        ui::send(list, LVM_SETIMAGELIST, LVSIL_SMALL as usize, images);
    }
    ui::send(list, LVM_SETBKCOLOR, 0, background as isize);
    ui::send(list, LVM_SETTEXTBKCOLOR, 0, background as isize);
    ui::send(list, LVM_SETTEXTCOLOR, 0, text as isize);
    unsafe {
        let ex = GetWindowLongW(list, GWL_EXSTYLE) as u32;
        let ex = if rows.is_some() {
            ex & !WS_EX_CLIENTEDGE
        } else {
            ex | WS_EX_CLIENTEDGE
        };
        SetWindowLongW(list, GWL_EXSTYLE, ex as i32);
        SetWindowPos(
            list,
            null_mut(),
            0,
            0,
            0,
            0,
            SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
        SetWindowSubclass(list, Some(list_proc), 1, 0);
    }
}

pub(super) fn update_decor(f: impl FnOnce(&mut Decor)) {
    let mut decor = DECOR.get();
    f(&mut decor);
    DECOR.set(decor);
}

// --- Drawing helpers -------------------------------------------------------

fn measure(dc: HDC, font: HFONT, s: &str) -> i32 {
    let text = ui::wide(s);
    let mut size = SIZE::default();
    unsafe {
        SelectObject(dc, font);
        GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut size);
    }
    size.cx
}
fn draw(dc: HDC, font: HFONT, color: COLORREF, s: &str, rect: RECT, flags: DRAW_TEXT_FORMAT) {
    let text = ui::wide(s);
    let mut rect = rect;
    unsafe {
        SelectObject(dc, font);
        SetTextColor(dc, color);
        SetBkMode(dc, TRANSPARENT as i32);
        DrawTextW(
            dc,
            text.as_ptr(),
            text.len() as i32 - 1,
            &mut rect,
            flags | DT_NOPREFIX | DT_SINGLELINE | DT_VCENTER,
        );
    }
}
fn fill(dc: HDC, rect: &RECT, color: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, color);
        FillRect(dc, rect, GetStockObject(DC_BRUSH) as HBRUSH);
    }
}
fn round_fill(dc: HDC, r: &RECT, radius: i32, color: COLORREF) {
    unsafe {
        SetDCBrushColor(dc, color);
        SelectObject(dc, GetStockObject(DC_BRUSH));
        SelectObject(dc, GetStockObject(NULL_PEN));
        // A null pen leaves the right and bottom edges one pixel short.
        RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, radius, radius);
    }
}
fn round_frame(dc: HDC, r: &RECT, radius: i32, color: COLORREF) {
    unsafe {
        SetDCPenColor(dc, color);
        SelectObject(dc, GetStockObject(DC_PEN));
        SelectObject(dc, GetStockObject(NULL_BRUSH));
        RoundRect(dc, r.left, r.top, r.right, r.bottom, radius, radius);
    }
}
fn frame(dc: HDC, r: &RECT, color: COLORREF, thickness: i32) {
    for i in 0..thickness.max(1) {
        let edge = RECT {
            left: r.left + i,
            top: r.top + i,
            right: r.right - i,
            bottom: r.bottom - i,
        };
        unsafe {
            SetDCBrushColor(dc, color);
            FrameRect(dc, &edge, GetStockObject(DC_BRUSH) as HBRUSH);
        }
    }
}
fn shows_focus(h: HWND) -> bool {
    let focused = unsafe { GetFocus() } == h;
    focused && ui::send(h, WM_QUERYUISTATE, 0, 0) & UISF_HIDEFOCUS as isize == 0
}

/// "F5 Copy" draws as the command name followed by its muted shortcut.
fn split_caption(caption: &str) -> (&str, Option<&str>) {
    match caption.split_once(' ') {
        Some((key, rest))
            if key.len() >= 2
                && key.starts_with('F')
                && key[1..].chars().all(|c| c.is_ascii_digit()) =>
        {
            (rest, Some(key))
        }
        _ => (caption, None),
    }
}

// --- Workspace background --------------------------------------------------

pub(super) fn erase(hwnd: HWND, dc: HDC) {
    let (w, h) = ui::client(hwnd);
    let d = DECOR.get();
    let themed = themed();
    let sys = |index| unsafe { GetSysColor(index) };
    let (background, rule) = if themed {
        (PAPER, RULE)
    } else {
        (sys(COLOR_WINDOW), sys(COLOR_WINDOWTEXT))
    };
    fill(
        dc,
        &RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        },
        background,
    );
    let line = |left, top, right, bottom, color| {
        fill(
            dc,
            &RECT {
                left,
                top,
                right,
                bottom,
            },
            color,
        );
    };
    if d.rule_y > 0 {
        line(0, d.rule_y, w, d.rule_y + 1, rule);
    }
    if themed && d.divider_x > 0 {
        line(
            d.divider_x,
            d.divider_top,
            d.divider_x + 1,
            d.divider_bottom,
            rule,
        );
    }
}

// --- Command buttons -------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Flat,
    Outline,
}

fn button_kind(id: u16) -> Option<Kind> {
    match id {
        TRANSFER_COPY => Some(Kind::Primary),
        BACK | REFRESH | NEW | TRANSFER_MOVE | RENAME | DELETE => Some(Kind::Flat),
        RECOVER | RUN_COMMAND => Some(Kind::Outline),
        _ if matches!(pane_id(id), Some((_, GO | FIND))) => Some(Kind::Outline),
        _ => None,
    }
}

/// The width a themed command needs for its name and shortcut, in device pixels.
pub(super) fn button_width(h: HWND) -> Option<i32> {
    let caption = ui::value(h).to_string_lossy().into_owned();
    THEME.with_borrow(|t| {
        let t = t.as_ref()?;
        let (label, key) = split_caption(&caption);
        unsafe {
            let dc = GetDC(h);
            if dc.is_null() {
                return None;
            }
            let saved = SaveDC(dc);
            let width = measure(dc, t.bold, label)
                + key.map_or(0, |k| t.px(8) + measure(dc, t.body, k))
                + t.px(28);
            RestoreDC(dc, saved);
            ReleaseDC(h, dc);
            Some(width)
        }
    })
}

// Keep real BUTTON controls for keyboard, accessibility and hit testing. Only
// their visual content is painted here.
pub(super) fn paint_button(id: u16, draw_info: &NMCUSTOMDRAW) -> LRESULT {
    if draw_info.dwDrawStage != CDDS_PREPAINT {
        return CDRF_DODEFAULT as LRESULT;
    }
    let Some(kind) = button_kind(id) else {
        return CDRF_DODEFAULT as LRESULT;
    };
    THEME.with_borrow(|t| {
        let Some(t) = t else {
            return CDRF_DODEFAULT as LRESULT;
        };
        let hwnd = draw_info.hdr.hwndFrom;
        let dc = draw_info.hdc;
        let rc = draw_info.rc;
        let enabled = unsafe { IsWindowEnabled(hwnd) } != 0;
        let hot = draw_info.uItemState & CDIS_HOT != 0;
        let pressed = draw_info.uItemState & CDIS_SELECTED != 0;
        let caption = ui::value(hwnd).to_string_lossy().into_owned();
        let (label, key) = split_caption(&caption);
        unsafe {
            let saved = SaveDC(dc);
            if saved == 0 {
                return CDRF_DODEFAULT as LRESULT;
            }
            fill(dc, &rc, PAPER);
            let background = match (kind, enabled) {
                (Kind::Primary, true) if pressed => MARKER_PRESSED,
                (Kind::Primary, true) if hot => MARKER_HOT,
                (Kind::Primary, true) => MARKER,
                (_, true) if pressed => PRESSED,
                (_, true) if hot => HOVER,
                (Kind::Outline, _) => SURFACE,
                _ => PAPER,
            };
            let radius = t.px(6);
            round_fill(dc, &rc, radius, background);
            if kind == Kind::Outline {
                round_frame(dc, &rc, radius, if enabled { INK } else { RULE });
            }
            let color = if enabled { INK } else { DISABLED };
            let width = rc.right - rc.left;
            let label_width = measure(dc, t.bold, label);
            let gap = t.px(8);
            let key =
                key.filter(|k| label_width + gap + measure(dc, t.body, k) + t.px(12) <= width);
            let total = label_width + key.map_or(0, |k| gap + measure(dc, t.body, k));
            let x = rc.left + (width - total).max(0) / 2;
            let row = |left, right| RECT {
                left,
                top: rc.top,
                right,
                bottom: rc.bottom,
            };
            draw(
                dc,
                t.bold,
                color,
                label,
                row(x, rc.right),
                DT_LEFT | DT_END_ELLIPSIS,
            );
            if let Some(key) = key {
                let key_color = if enabled { MUTED } else { DISABLED };
                draw(
                    dc,
                    t.body,
                    key_color,
                    key,
                    row(x + label_width + gap, rc.right),
                    DT_LEFT,
                );
            }
            if shows_focus(hwnd) {
                frame(dc, &rc, INK, t.px(2));
            }
            RestoreDC(dc, saved);
        }
        CDRF_SKIPDEFAULT as LRESULT
    })
}

// --- File lists ----------------------------------------------------------

pub(super) fn paint_list(pane: usize, cd: &NMLVCUSTOMDRAW) -> LRESULT {
    THEME.with_borrow(|t| {
        let Some(t) = t else {
            return CDRF_DODEFAULT as LRESULT;
        };
        (match cd.nmcd.dwDrawStage {
            CDDS_PREPAINT => CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT,
            CDDS_ITEMPREPAINT => {
                paint_row(t, pane, cd);
                CDRF_SKIPDEFAULT
            }
            CDDS_POSTPAINT => {
                paint_empty_area(cd.nmcd.hdr.hwndFrom, cd.nmcd.hdc);
                CDRF_DODEFAULT
            }
            _ => CDRF_DODEFAULT,
        }) as LRESULT
    })
}

// The themed list would otherwise draw column separators and a loading tint
// below the last row.
fn paint_empty_area(list: HWND, dc: HDC) {
    let mut client = RECT::default();
    unsafe { GetClientRect(list, &mut client) };
    let header = ui::send(list, LVM_GETHEADER, 0, 0) as HWND;
    let mut top = 0;
    let mut header_rect = RECT::default();
    if unsafe { GetWindowRect(header, &mut header_rect) } != 0 {
        top = header_rect.bottom - header_rect.top;
    }
    let count = ui::send(list, LVM_GETITEMCOUNT, 0, 0);
    if count > 0 {
        let mut last = RECT {
            left: LVIR_BOUNDS as i32,
            ..Default::default()
        };
        if ui::send(
            list,
            LVM_GETITEMRECT,
            (count - 1) as usize,
            &mut last as *mut _ as isize,
        ) != 0
        {
            top = top.max(last.bottom);
        }
    }
    if top < client.bottom {
        fill(dc, &RECT { top, ..client }, PAPER);
    }
}

fn paint_row(t: &Theme, pane: usize, cd: &NMLVCUSTOMDRAW) {
    let list = cd.nmcd.hdr.hwndFrom;
    let row = cd.nmcd.dwItemSpec;
    let dc = cd.nmcd.hdc;
    let mut bounds = RECT {
        left: LVIR_BOUNDS as i32,
        ..Default::default()
    };
    ui::send(list, LVM_GETITEMRECT, row, &mut bounds as *mut _ as isize);
    let state = ui::send(
        list,
        LVM_GETITEMSTATE,
        row,
        (LVIS_SELECTED | LVIS_FOCUSED) as isize,
    ) as u32;
    let selected = state & LVIS_SELECTED != 0;
    let focused = state & LVIS_FOCUSED != 0 && unsafe { GetFocus() } == list;
    let mut client = RECT::default();
    unsafe { GetClientRect(list, &mut client) };
    unsafe {
        let saved = SaveDC(dc);
        // Include the strip beyond the last column, which the list leaves unpainted.
        fill(
            dc,
            &RECT {
                right: bounds.right.max(client.right),
                ..bounds
            },
            PAPER,
        );
        let header = ui::send(list, LVM_GETHEADER, 0, 0) as HWND;
        let columns = ui::send(header, HDM_GETITEMCOUNT, 0, 0).max(0) as usize;
        let pad = t.px(8);
        for col in 0..columns {
            if ui::send(list, LVM_GETCOLUMNWIDTH, col, 0) <= 0 {
                continue;
            }
            let mut cell = RECT {
                top: col as i32,
                left: if col == 0 { LVIR_LABEL } else { LVIR_BOUNDS } as i32,
                ..Default::default()
            };
            ui::send(list, LVM_GETSUBITEMRECT, row, &mut cell as *mut _ as isize);
            let Some((is_dir, text)) = row_cell(pane, row, col as i32) else {
                continue;
            };
            if text.is_empty() {
                continue;
            }
            let area = RECT {
                left: cell.left + pad,
                right: cell.right - pad,
                ..cell
            };
            match col {
                0 => {
                    let parent = text == "..";
                    let font = if is_dir && !parent { t.bold } else { t.body };
                    let suffix = if is_dir && !parent { "\\" } else { "" };
                    let width = measure(dc, font, &text) + measure(dc, t.body, suffix);
                    if selected {
                        let marker = RECT {
                            left: area.left - t.px(5),
                            top: cell.top + t.px(4),
                            right: (area.left + width + t.px(5)).min(cell.right),
                            bottom: cell.bottom - t.px(4),
                        };
                        round_fill(dc, &marker, t.px(3), MARKER);
                    }
                    draw(
                        dc,
                        font,
                        if parent { MUTED } else { INK },
                        &text,
                        area,
                        DT_LEFT | DT_END_ELLIPSIS,
                    );
                    if !suffix.is_empty() && width <= area.right - area.left {
                        let x = area.left + measure(dc, font, &text);
                        draw(dc, t.body, MUTED, suffix, RECT { left: x, ..area }, DT_LEFT);
                    }
                }
                2 => draw(dc, t.body, INK, &text, area, DT_RIGHT),
                3 => draw(dc, t.body, MUTED, &text, area, DT_LEFT | DT_PATH_ELLIPSIS),
                _ => draw(dc, t.body, MUTED, &text, area, DT_LEFT | DT_END_ELLIPSIS),
            }
        }
        if focused {
            frame(dc, &bounds, INK, t.px(2));
        }
        RestoreDC(dc, saved);
    }
}

// The column header belongs to the list, so its custom-draw notifications
// reach the list rather than the workspace window.
unsafe extern "system" fn list_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _id: usize,
    _data: usize,
) -> LRESULT {
    if msg == WM_NOTIFY
        && let Some(hdr) = unsafe { (l as *const NMHDR).as_ref() }
        && hdr.code == NM_CUSTOMDRAW
        && hdr.hwndFrom == ui::send(h, LVM_GETHEADER, 0, 0) as HWND
        && let Some(result) = paint_column_header(unsafe { &*(l as *const NMCUSTOMDRAW) })
    {
        return result;
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

fn paint_column_header(cd: &NMCUSTOMDRAW) -> Option<LRESULT> {
    THEME.with_borrow(|t| {
        let t = t.as_ref()?;
        let dc = cd.hdc;
        let header = cd.hdr.hwndFrom;
        let rule = |r: &RECT| {
            fill(
                dc,
                &RECT {
                    top: r.bottom - 1,
                    ..*r
                },
                RULE,
            )
        };
        Some(match cd.dwDrawStage {
            CDDS_PREPAINT => {
                fill(dc, &cd.rc, PAPER);
                rule(&cd.rc);
                (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as LRESULT
            }
            CDDS_ITEMPREPAINT => {
                let rc = cd.rc;
                let busy = cd.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
                fill(dc, &rc, if busy { HOVER } else { PAPER });
                rule(&rc);
                let mut text = [0u16; 64];
                let mut item = HDITEMW {
                    mask: HDI_TEXT | HDI_FORMAT,
                    pszText: text.as_mut_ptr(),
                    cchTextMax: text.len() as i32,
                    ..Default::default()
                };
                ui::send(
                    header,
                    HDM_GETITEMW,
                    cd.dwItemSpec,
                    &mut item as *mut _ as isize,
                );
                let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
                let mut label = String::from_utf16_lossy(&text[..end]).to_lowercase();
                if item.fmt & HDF_SORTUP != 0 {
                    label.push_str(" ↑");
                } else if item.fmt & HDF_SORTDOWN != 0 {
                    label.push_str(" ↓");
                }
                let align = if item.fmt & HDF_RIGHT != 0 {
                    DT_RIGHT
                } else {
                    DT_LEFT
                };
                let pad = t.px(8);
                let area = RECT {
                    left: rc.left + pad,
                    right: rc.right - pad,
                    ..rc
                };
                draw(dc, t.small, MUTED, &label, area, align | DT_END_ELLIPSIS);
                CDRF_SKIPDEFAULT as LRESULT
            }
            CDDS_POSTPAINT => {
                // Repaint the empty area after the last column.
                let count = ui::send(header, HDM_GETITEMCOUNT, 0, 0).max(0) as usize;
                let mut right = cd.rc.left;
                for i in 0..count {
                    let mut r = RECT::default();
                    ui::send(header, HDM_GETITEMRECT, i, &mut r as *mut _ as isize);
                    right = right.max(r.right);
                }
                let filler = RECT {
                    left: right,
                    ..cd.rc
                };
                fill(dc, &filler, PAPER);
                rule(&filler);
                CDRF_DODEFAULT as LRESULT
            }
            _ => CDRF_DODEFAULT as LRESULT,
        })
    })
}

pub(super) fn ctl_color(dc: HDC, control: HWND, edit: bool) -> Option<LRESULT> {
    THEME.with_borrow(|t| {
        let t = t.as_ref()?;
        unsafe {
            if edit {
                SetTextColor(dc, INK);
                SetBkColor(dc, SURFACE);
                return Some(t.surface as LRESULT);
            }
            let id = GetDlgCtrlID(control) as u16;
            let muted = matches!(pane_id(id), Some((_, SUMMARY)));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, if muted { MUTED } else { INK });
        }
        Some(t.paper as LRESULT)
    })
}

#[cfg(test)]
#[test]
fn captions_split_into_command_and_shortcut() {
    assert_eq!(split_caption("F5 Copy"), ("Copy", Some("F5")));
    assert_eq!(split_caption("F7 New folder"), ("New folder", Some("F7")));
    assert_eq!(split_caption("F8 Delete…"), ("Delete…", Some("F8")));
    assert_eq!(split_caption("Back"), ("Back", None));
    assert_eq!(
        split_caption("Review recovery…"),
        ("Review recovery…", None)
    );
    assert_eq!(split_caption("Fix it"), ("Fix it", None));
}
