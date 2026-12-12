//! A native workspace with two palettes. Windows owns selection, focus,
//! accessibility and high-contrast rendering. Custom draw changes appearance only.

use super::*;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    r as u32 | (g as u32) << 8 | (b as u32) << 16
}
#[derive(Clone, Copy)]
struct Palette {
    paper: COLORREF,
    surface: COLORREF,
    ink: COLORREF,
    muted: COLORREF,
    rule: COLORREF,
    accent: COLORREF,
    on_accent: COLORREF,
    marked: COLORREF,
    check: COLORREF,
    hover: COLORREF,
    bar: COLORREF,
    disabled: COLORREF,
}
impl Palette {
    fn new(dark: bool, blue: bool) -> Self {
        if dark {
            Self {
                paper: rgb(21, 30, 39),
                surface: rgb(17, 25, 35),
                ink: rgb(238, 244, 251),
                muted: rgb(174, 192, 205),
                rule: rgb(66, 83, 93),
                accent: if blue {
                    rgb(145, 201, 255)
                } else {
                    rgb(133, 230, 223)
                },
                on_accent: rgb(14, 36, 39),
                marked: rgb(77, 64, 33),
                check: rgb(255, 218, 121),
                hover: rgb(51, 72, 87),
                bar: rgb(32, 46, 57),
                disabled: rgb(133, 151, 162),
            }
        } else {
            Self {
                paper: rgb(255, 255, 255),
                surface: rgb(250, 252, 253),
                ink: rgb(22, 37, 51),
                muted: rgb(80, 97, 112),
                rule: rgb(199, 209, 217),
                accent: if blue {
                    rgb(22, 78, 149)
                } else {
                    rgb(0, 94, 99)
                },
                on_accent: rgb(255, 255, 255),
                marked: rgb(255, 242, 199),
                check: rgb(116, 80, 6),
                hover: rgb(210, 228, 234),
                bar: rgb(239, 243, 246),
                disabled: rgb(109, 123, 136),
            }
        }
    }
}
const CLR_DEFAULT: u32 = 0xFF00_0000;

pub(super) struct Theme {
    scale: f32,
    body: HFONT,
    label: HFONT,
    row_bold: HFONT,
    colors: Palette,
    bar: HBRUSH,
    bold: HFONT,
    small: HFONT,
    paper: HBRUSH,
    surface: HBRUSH,
    // An empty image list sets the list row height; rows draw no icons.
    rows: HIMAGELIST,
}

impl Theme {
    fn new(scale: f32, settings: &workspace::Preferences) -> Self {
        let c = Palette::new(settings.dark, settings.blue);
        let px = |n: i32| (n as f32 * scale).round() as i32;
        Self {
            scale,
            body: if settings.mono {
                ui::font("Consolas", px(settings.text), FW_NORMAL)
            } else {
                ui::ui_font(px(settings.text), false)
            },
            row_bold: if settings.mono {
                ui::font("Consolas", px(settings.text), FW_BOLD)
            } else {
                ui::ui_font(px(settings.text), true)
            },
            label: ui::ui_font(px(14), false),
            bold: ui::ui_font(px(BODY_FONT_SIZE), true),
            small: ui::ui_font(px(13), false),
            colors: c,
            paper: unsafe { CreateSolidBrush(c.paper) },
            surface: unsafe { CreateSolidBrush(c.surface) },
            bar: unsafe { CreateSolidBrush(c.bar) },
            rows: unsafe {
                ImageList_Create(
                    1,
                    px(settings.text + if settings.compact { 9 } else { 16 }),
                    ILC_COLOR32,
                    1,
                    0,
                )
            },
        }
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }
}

impl Drop for Theme {
    fn drop(&mut self) {
        unsafe {
            for font in [self.body, self.bold, self.small, self.label, self.row_bold] {
                DeleteObject(font);
            }
            DeleteObject(self.bar);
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
    pub active: usize,
    pub dest: Option<usize>,
    pub left: usize,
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
pub(super) fn configure(scale: f32, settings: &workspace::Preferences) -> Option<Theme> {
    let next = (!high_contrast()).then(|| Theme::new(scale, settings));
    THEME.replace(next)
}
pub(super) fn active_pane(p: usize) {
    update_decor(|d| d.active = p)
}
pub(super) fn on_divider(h: HWND) -> bool {
    let mut pt = POINT::default();
    unsafe {
        GetCursorPos(&mut pt);
        ScreenToClient(h, &mut pt);
    }
    let d = DECOR.get();
    pt.y >= d.divider_top && pt.y < d.divider_bottom && (pt.x - d.divider_x).abs() <= 5
}
pub(super) fn preview_colors() -> (COLORREF, COLORREF, COLORREF) {
    THEME.with_borrow(|theme| match theme {
        Some(t) => (t.colors.paper, t.colors.ink, t.colors.muted),
        None => unsafe {
            (
                GetSysColor(COLOR_WINDOW),
                GetSysColor(COLOR_WINDOWTEXT),
                GetSysColor(COLOR_WINDOWTEXT),
            )
        },
    })
}
pub(super) fn themed() -> bool {
    THEME.with_borrow(|t| t.is_some())
}
pub(super) fn clear() {
    THEME.set(None);
}

const COMMAND_CUE: &str = "PowerShell command (Alt+P)";

pub(super) fn style_command(edit: HWND, dark: bool) {
    // The system cue uses a fixed gray which is too dark on our edit surface.
    // Keep the OS cue in light and system contrast modes.
    let cue = if dark { "" } else { COMMAND_CUE };
    ui::send(edit, EM_SETCUEBANNER, 1, ui::wide(cue).as_ptr() as isize);
    unsafe {
        SetWindowSubclass(edit, Some(command_proc), 1, usize::from(dark));
    }
    ui::invalidate(edit);
}

unsafe extern "system" fn command_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    dark: usize,
) -> LRESULT {
    let result = unsafe { DefSubclassProc(h, msg, w, l) };
    if dark == 0 {
        return result;
    }
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
        ui::invalidate(h);
    } else if msg == WM_PAINT && unsafe { GetFocus() != h && GetWindowTextLengthW(h) == 0 } {
        THEME.with_borrow(|theme| {
            let Some(t) = theme else { return };
            let dc = unsafe { GetDC(h) };
            if dc.is_null() {
                return;
            }
            let mut r = RECT::default();
            ui::send(h, EM_GETRECT, 0, (&raw mut r) as isize);
            let font = ui::send(h, WM_GETFONT, 0, 0) as HFONT;
            unsafe {
                let saved = SaveDC(dc);
                draw(
                    dc,
                    font,
                    t.colors.muted,
                    COMMAND_CUE,
                    r,
                    DT_LEFT | DT_END_ELLIPSIS,
                );
                RestoreDC(dc, saved);
                ReleaseDC(h, dc);
            }
        });
    }
    result
}

pub(super) fn style_list(list: HWND, system_images: usize) {
    let rows = THEME.with_borrow(|t| t.as_ref().map(|t| t.rows));
    // The full cursor name already has its own line. A native label tip
    // would mask adjacent rows while the user moves with the keyboard.
    let tip = ui::send(list, LVM_GETTOOLTIPS, 0, 0) as HWND;
    if !tip.is_null() {
        ui::send(tip, TTM_ACTIVATE, usize::from(rows.is_none()), 0);
    }
    let (images, background, text) = match rows {
        Some(rows) => {
            let (paper, ink, _) = preview_colors();
            (rows, paper, ink)
        }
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
// Use a single stroke at the scaled thickness for keyboard focus.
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

/// Keep Native UIA captions intact, but render shortcut and action separately.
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
        THEME.with_borrow(|theme| {
            let c = theme.as_ref().unwrap().colors;
            (c.rule, c.rule)
        })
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

// Fit to the rendered advance, preserving the distinguishing end of a
// filename, or the drive and as much of the parent path as fits.
pub(super) fn shortened(
    s: &str,
    limit: i32,
    path: bool,
    mut width: impl FnMut(&str) -> i32,
) -> String {
    if width(s) <= limit {
        return s.to_owned();
    }
    let mut cuts: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    cuts.push(s.len());
    let last = cuts.len() - 1;
    let mut lo = 0;
    let mut hi = last;
    let extension = s
        .rsplit_once('.')
        .map_or(0, |(_, ext)| ext.chars().count() + 1);
    let mut best = String::from("…");
    while lo <= hi {
        let n = (lo + hi) / 2;
        let head = if path {
            n.min(3)
        } else {
            (n * 3 / 5).min(n.saturating_sub(extension.max(12)))
        };
        let candidate = format!("{}…{}", &s[..cuts[head]], &s[cuts[last - (n - head)]..]);
        if width(&candidate) <= limit {
            best = candidate;
            lo = n + 1;
        } else if n == 0 {
            break;
        } else {
            hi = n - 1;
        }
    }
    if path
        && let Some((drive, tail)) = best.split_once('…')
        && let Some(idx) = tail.find('\\')
        && tail[idx + 1..].contains('\\')
    {
        return format!("{drive}…{}", &tail[idx..]);
    }
    best
}

/// If neighboring revisions would show the same beginning and ending,
/// spend some of the prefix on the part where the filenames differ.
fn filename(
    s: &str,
    limit: i32,
    mut width: impl FnMut(&str) -> i32,
    mut neighbor: impl FnMut(bool) -> Option<String>,
) -> String {
    let normal = shortened(s, limit, false, &mut width);
    if normal == s {
        return normal;
    }
    let Some((head, tail)) = normal.split_once('…') else {
        return normal;
    };
    for next in [true, false] {
        let Some(other) = neighbor(next) else {
            continue;
        };
        if other == s || !other.starts_with(head) || !other.ends_with(tail) {
            continue;
        }
        let shared = s
            .chars()
            .zip(other.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let chars: Vec<_> = s.chars().collect();
        let end = (shared + 4).min(chars.len());
        let suffix: String = chars[chars.len().saturating_sub(12).max(end)..]
            .iter()
            .collect();
        let mut start = shared.saturating_sub(5);
        while start <= shared && start < end {
            let middle: String = chars[start..end].iter().collect();
            let candidate = format!("…{middle}…{suffix}");
            if width(&candidate) <= limit && !suffix.is_empty() {
                return candidate;
            }
            start += 1;
        }
    }
    normal
}

pub(super) fn paint_button(id: u16, cd: &NMCUSTOMDRAW) -> LRESULT {
    if cd.dwDrawStage != CDDS_PREPAINT {
        return CDRF_DODEFAULT as LRESULT;
    }
    THEME.with_borrow(|theme| {
        let Some(t) = theme else {
            return CDRF_DODEFAULT as LRESULT;
        };
        let (h, dc, r) = (cd.hdr.hwndFrom, cd.hdc, cd.rc);
        let c = t.colors;
        let d = DECOR.get();
        let enabled = unsafe { IsWindowEnabled(h) } != 0;
        let hot = enabled && cd.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
        let caption = ui::value(h).to_string_lossy().into_owned();
        let control = pane_id(id);
        let active = control.is_some_and(|(p, _)| p == d.active);
        let bg = if active {
            c.accent
        } else if hot {
            c.hover
        } else {
            c.bar
        };
        let fg = if active && !enabled {
            ((c.accent & 0xfefefe) >> 1) + ((c.on_accent & 0xfefefe) >> 1)
        } else if active {
            c.on_accent
        } else if enabled {
            c.ink
        } else {
            c.disabled
        };
        let saved = unsafe { SaveDC(dc) };
        if saved == 0 {
            return CDRF_DODEFAULT as LRESULT;
        }
        fill(dc, &r, bg);
        let width = r.right - r.left;
        let pad = t.px(7);
        if let Some((p, HEADER)) = control {
            let arrow = if p == d.left { "←" } else { "→" };
            let badge = if d.dest == Some(p) {
                if width >= t.px(280) {
                    format!("{} Destination", arrow)
                } else {
                    arrow.to_owned()
                }
            } else {
                String::new()
            };
            let end = r.right - pad;
            let badge_w = if badge.is_empty() {
                0
            } else {
                measure(dc, t.small, &badge) + pad
            };
            if badge_w > 0 {
                draw(
                    dc,
                    t.small,
                    c.accent,
                    &badge,
                    RECT { right: end, ..r },
                    DT_RIGHT,
                );
            }
            let font = if active { t.bold } else { t.label };
            let area = RECT {
                left: r.left + pad,
                right: end - badge_w,
                ..r
            };
            let label = shortened(&caption, area.right - area.left, true, |s| {
                measure(dc, font, s)
            });
            draw(dc, font, fg, &label, area, DT_LEFT);
        } else if KEY_IDS.contains(&id) {
            let (action, key) = split_caption(&caption);
            let key = key.unwrap_or("");
            let command = match id {
                TRANSFER_MOVE | TRANSFER_COPY
                    if matches!(action, "Move" | "Copy")
                        && enabled
                        && d.dest.is_some()
                        && width >= t.px(93) =>
                {
                    format!("{} {}", action, if d.active == d.left { "→" } else { "←" })
                }
                _ => action.to_owned(),
            };
            let key_color = if enabled { c.accent } else { fg };
            let kw = measure(dc, t.small, key) + t.px(5);
            let aw = measure(dc, t.label, &command);
            if kw + aw + t.px(6) > width {
                let mid = (r.top + r.bottom) / 2;
                draw(
                    dc,
                    t.small,
                    key_color,
                    key,
                    RECT {
                        bottom: mid + 1,
                        ..r
                    },
                    DT_CENTER,
                );
                draw(
                    dc,
                    t.small,
                    fg,
                    &command,
                    RECT { top: mid - 1, ..r },
                    DT_CENTER | DT_END_ELLIPSIS,
                );
            } else {
                let x = r.left + (width - kw - aw) / 2;
                draw(dc, t.small, key_color, key, RECT { left: x, ..r }, DT_LEFT);
                draw(
                    dc,
                    t.label,
                    fg,
                    &command,
                    RECT { left: x + kw, ..r },
                    DT_LEFT,
                );
            }
        } else {
            let font = if matches!(control, Some((_, PANE_UP | PANE_BACK))) {
                t.bold
            } else {
                t.label
            };
            draw(dc, font, fg, &caption, r, DT_CENTER | DT_END_ELLIPSIS);
        }
        if shows_focus(h) || active && hot {
            frame(dc, &r, fg, t.px(1));
        }
        unsafe {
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
                paint_empty_area(cd.nmcd.hdr.hwndFrom, cd.nmcd.hdc, t.colors.paper);
                CDRF_DODEFAULT
            }
            _ => CDRF_DODEFAULT,
        }) as LRESULT
    })
}

// The themed list would otherwise draw column separators and a loading tint
// below the last row.
fn paint_empty_area(list: HWND, dc: HDC, paper: COLORREF) {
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
        fill(dc, &RECT { top, ..client }, paper);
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
    let c = t.colors;
    let parent = DISPLAY.with(|s| {
        s.try_borrow()
            .ok()
            .is_some_and(|d| row == 0 && d.as_ref().is_some_and(|d| d.listings[pane].has_parent))
    });
    let selected = !parent && state & LVIS_SELECTED != 0;
    let cursor = state & LVIS_FOCUSED != 0;
    let active = cursor && pane == DECOR.get().active;
    let foreground = if active { c.on_accent } else { c.ink };
    let muted = if active { c.on_accent } else { c.muted };
    let focused = state & LVIS_FOCUSED != 0 && unsafe { GetFocus() } == list;
    let mut client = RECT::default();
    unsafe { GetClientRect(list, &mut client) };
    unsafe {
        let saved = SaveDC(dc);
        // The native list invalidates only its columns when the cursor moves.
        if client.right > bounds.right {
            fill(
                dc,
                &RECT {
                    left: bounds.right,
                    right: client.right,
                    ..bounds
                },
                c.paper,
            );
        }
        fill(
            dc,
            &bounds,
            if active {
                c.accent
            } else if selected {
                c.marked
            } else {
                c.paper
            },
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
                    let font = if is_dir && !parent {
                        t.row_bold
                    } else {
                        t.body
                    };
                    let marker = if selected {
                        "✓"
                    } else if active {
                        "›"
                    } else {
                        ""
                    };
                    draw(
                        dc,
                        t.bold,
                        if selected && !active {
                            c.check
                        } else {
                            foreground
                        },
                        marker,
                        area,
                        DT_LEFT,
                    );
                    let mut name = RECT {
                        left: area.left + t.px(19),
                        ..area
                    };
                    if is_dir {
                        let color = if active { foreground } else { c.accent };
                        if parent {
                            draw(dc, t.label, color, "↰", name, DT_LEFT);
                        } else {
                            let y = (name.top + name.bottom) / 2 - t.px(4);
                            let icon = RECT {
                                left: name.left,
                                top: y,
                                right: name.left + t.px(14),
                                bottom: y + t.px(10),
                            };
                            frame(dc, &icon, color, t.px(1));
                            fill(
                                dc,
                                &RECT {
                                    top: y - t.px(2),
                                    bottom: y,
                                    right: icon.left + t.px(6),
                                    ..icon
                                },
                                color,
                            );
                        }
                        name.left += t.px(20);
                    }
                    let fitted = filename(
                        &text,
                        name.right - name.left,
                        |s| measure(dc, font, s),
                        |next| {
                            let adjacent = if next { row + 1 } else { row.checked_sub(1)? };
                            row_cell(pane, adjacent, 0).map(|(_, name)| name)
                        },
                    );
                    draw(dc, font, foreground, &fitted, name, DT_LEFT);
                }
                2 => draw(dc, t.label, foreground, &text, area, DT_RIGHT),
                3 => draw(dc, t.label, muted, &text, area, DT_LEFT | DT_PATH_ELLIPSIS),
                _ => {
                    let date = if measure(dc, t.label, &text) > area.right - area.left {
                        text.split_once("  ")
                            .map_or(text.as_str(), |(date, _)| date)
                    } else {
                        &text
                    };
                    draw(dc, t.label, muted, date, area, DT_LEFT);
                }
            }
        }
        if focused {
            frame(dc, &bounds, foreground, t.px(1));
        } else if cursor && !active {
            fill(
                dc,
                &RECT {
                    right: bounds.left + t.px(3),
                    ..bounds
                },
                c.muted,
            );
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
                t.colors.rule,
            )
        };
        Some(match cd.dwDrawStage {
            CDDS_PREPAINT => {
                fill(dc, &cd.rc, t.colors.surface);
                rule(&cd.rc);
                (CDRF_NOTIFYITEMDRAW | CDRF_NOTIFYPOSTPAINT) as LRESULT
            }
            CDDS_ITEMPREPAINT => {
                let rc = cd.rc;
                let busy = cd.uItemState & (CDIS_HOT | CDIS_SELECTED) != 0;
                fill(
                    dc,
                    &rc,
                    if busy {
                        t.colors.hover
                    } else {
                        t.colors.surface
                    },
                );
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
                let mut label = String::from_utf16_lossy(&text[..end]);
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
                    left: rc.left + pad + if cd.dwItemSpec == 0 { t.px(19) } else { 0 },
                    right: rc.right - pad,
                    ..rc
                };
                draw(
                    dc,
                    t.small,
                    t.colors.muted,
                    &label,
                    area,
                    align | DT_END_ELLIPSIS,
                );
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
                fill(dc, &filler, t.colors.surface);
                rule(&filler);
                CDRF_DODEFAULT as LRESULT
            }
            _ => CDRF_DODEFAULT as LRESULT,
        })
    })
}

pub(super) fn ctl_color(dc: HDC, control: HWND, edit: bool) -> Option<LRESULT> {
    THEME.with_borrow(|theme| {
        let t = theme.as_ref()?;
        let c = t.colors;
        let id = unsafe { GetDlgCtrlID(control) } as u16;
        let muted = matches!(pane_id(id), Some((_, SUMMARY | SPACE_FREE)));
        let (brush, bg) = if edit {
            (t.surface, c.surface)
        } else if muted {
            (t.bar, c.bar)
        } else {
            (t.paper, c.paper)
        };
        unsafe {
            SetBkColor(dc, bg);
            SetTextColor(
                dc,
                if id == PROMPT {
                    c.accent
                } else if muted {
                    c.muted
                } else {
                    c.ink
                },
            );
        }
        Some(brush as LRESULT)
    })
}
#[cfg(test)]
#[test]
fn narrow_duplicate_names_keep_the_differing_revision() {
    let one = "Very long drawing reference - revision 01 - exported from project atlas.pdf";
    let two = one.replace("01", "02");
    let crop =
        |s: &str, peer: &str| filename(s, 26, |x| x.chars().count() as i32, |_| Some(peer.into()));
    assert!(crop(one, &two).contains("01"));
    assert!(crop(&two, one).contains("02"));
    assert!(crop(one, &two).ends_with(".pdf"));
}

#[cfg(test)]
#[test]
fn narrow_cells_keep_file_type_and_project() {
    let crop = |s: &str, path| shortened(s, 22, path, |x| x.chars().count() as i32);
    let name = crop("West wing ventilation layout - rev 02.pdf.exe", false);
    assert!(name.ends_with("02.pdf.exe"));
    let path = crop(r"D:\Clients\Some project\Atlas\Delivery", true);
    assert!(path.starts_with(r"D:\") && path.ends_with(r"Atlas\Delivery"));
    assert_eq!(crop("中λ🙂.txt", false), "中λ🙂.txt");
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
