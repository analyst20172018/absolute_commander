use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use windows::Win32::System::SystemServices::SS_NOPREFIX;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::NotifyWinEvent;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use crate::activity::{state_label, summary_label};
use crate::catalog::{self, BrowseAccess, Catalog, SortKey};
use crate::shell;
use crate::transfer::{Action, Choice, Engine, Event, ItemRecord, Recovery, State, Summary};
use crate::winui as ui;

const BODY_FONT_SIZE: i32 = 15;
const PROGRESS_DELAY: Duration = Duration::from_millis(300);

const NEW: u16 = 102;
const RENAME: u16 = 103;
const DELETE: u16 = 104;
const REFRESH: u16 = 105;
const TRANSFER_COPY: u16 = 107;
const TRANSFER_MOVE: u16 = 108;
const PICK: u16 = 109;
const SELECT_ALL: u16 = 110;
const CLIP_COPY: u16 = 111;
const CUT: u16 = 112;
const PASTE: u16 = 113;
const BACK: u16 = 114;
const UP: u16 = 115;
const REVEAL: u16 = 116;
const OPEN: u16 = 117;
const EXIT: u16 = 118;
const SORT_NAME: u16 = 119;
const SORT_DATE: u16 = 120;
const SORT_SIZE: u16 = 121;
const REVERSE: u16 = 122;
const RECOVER: u16 = 135;
const ADDRESS: u16 = 140;
const SEARCH: u16 = 141;
const ITEM_INFO: u16 = 142;
const VIEW_FILE: u16 = 143;
const EDIT_FILE: u16 = 144;
const SHORTCUTS: u16 = 145;
const MENU_BAR: u16 = 146;
const DRIVE_ROOT: u16 = 147;
const OPEN_IN_OTHER_PANE: u16 = 148;
const SWAP_PANES: u16 = 150;
const CHOOSE_LEFT_DRIVE: u16 = 151;
const CHOOSE_RIGHT_DRIVE: u16 = 152;
const PERMANENT_DELETE: u16 = 153;
const COMMAND_EDIT: u16 = 154;
const RUN_COMMAND: u16 = 155;
const COMMAND_HISTORY_LIST: u16 = 156;
const FOCUS_COMMAND_LINE: u16 = 157;
const QUICK_VIEW: u16 = 158;
const FAVORITES: u16 = 159;
const RESULT_DETAILS: u16 = 160;
const RESULT_REVEAL: u16 = 161;
const RESULT_DISMISS: u16 = 162;
const PROMPT: u16 = 163;
const KEY_IDS: [u16; 10] = [
    SHORTCUTS,
    RENAME,
    VIEW_FILE,
    EDIT_FILE,
    TRANSFER_COPY,
    TRANSFER_MOVE,
    NEW,
    DELETE,
    MENU_BAR,
    EXIT,
];
const KEY_LABELS: [&str; 10] = [
    "F1 Help",
    "F2 Rename",
    "F3 View",
    "F4 Edit",
    "F5 Copy",
    "F6 Move",
    "F7 Folder",
    "F8 Delete",
    "F9 Menu",
    "F10 Exit",
];
const PANE_BASE: u16 = 200;
const PANE_STEP: u16 = 20;
const PATH: u16 = 1;
const GO: u16 = 2;
const QUERY: u16 = 3;
const FIND: u16 = 4;
const LIST: u16 = 5;
const SUMMARY: u16 = 6;
const HEADER: u16 = 7;
const DETAIL: u16 = 8;
const SPACE_FREE: u16 = 9;
const PANE_BACK: u16 = 10;
const PANE_UP: u16 = 11;
const ROOT_BASE: u16 = 500;
fn pid(p: usize, control: u16) -> u16 {
    PANE_BASE + p as u16 * PANE_STEP + control
}
fn pane_id(id: u16) -> Option<(usize, u16)> {
    (PANE_BASE..PANE_BASE + PANE_STEP * 2)
        .contains(&id)
        .then(|| {
            (
                ((id - PANE_BASE) / PANE_STEP) as usize,
                (id - PANE_BASE) % PANE_STEP,
            )
        })
}

fn key_down(key: u16) -> bool {
    unsafe { GetKeyState(i32::from(key)) < 0 }
}

fn key_repeated(message: &MSG) -> bool {
    // Win32 sets bit 30 when this key was already down.
    message.lParam & (1 << 30) != 0
}

fn backslash_key(message: &MSG) -> bool {
    let key = message.wParam as u16;
    // Far recognizes the ANSI and ISO backslash positions across keyboard layouts.
    match (message.lParam >> 16) & 0xff {
        0x2b | 0x56 => matches!(key, VK_OEM_1..=VK_OEM_3 | VK_OEM_4..=VK_OEM_8 | VK_OEM_102),
        0 => matches!(key, VK_OEM_5 | VK_OEM_102), // Input without a hardware scan code.
        _ => false,
    }
}

enum Input {
    Command(u16, u16),
    KeyButton(usize),
    Size,
    Fonts,
    Tick,
    Focus(usize),
    Selection(usize),
    Open(usize, usize),
    Sort(usize, usize),
    Context(usize),
    Progress(HWND, progress::Command),
    Close,
}
thread_local! {
    static INPUT:RefCell<VecDeque<Input>>=const{RefCell::new(VecDeque::new())};
    static DISPLAY:RefCell<Option<Display>>=const{RefCell::new(None)};
    static MIN_TRACK_SIZE: Cell<POINT> = const { Cell::new(POINT { x: 440, y: 440 }) };
    static FOCUS_BEFORE_DEACTIVATION: Cell<HWND> = const { Cell::new(null_mut()) };
}
struct Display {
    listings: [FolderListing; 2],
    folder_icon: i32,
    file_icon: i32,
}
/// The native list can have a navigation row before the catalog's first entry.
struct FolderListing {
    catalog: Catalog,
    has_parent: bool,
}

impl FolderListing {
    fn new() -> Result<Self, String> {
        Ok(Self {
            catalog: Catalog::new()?,
            has_parent: false,
        })
    }

    fn start(&mut self, pane: &Pane) {
        self.has_parent = pane.query.is_none() && pane.root.parent().is_some();
        self.catalog.start(
            pane.root.clone(),
            pane.query.clone(),
            pane.sort,
            pane.descending,
        );
    }

    fn list_index(&self, catalog_index: usize) -> usize {
        catalog_index + usize::from(self.has_parent)
    }

    fn catalog_index(&self, list_index: usize) -> Option<usize> {
        list_index.checked_sub(usize::from(self.has_parent))
    }

    fn entry(&mut self, list_index: usize) -> Option<&catalog::Entry> {
        let index = self.catalog_index(list_index)?;
        self.catalog.row(index)
    }
}
fn display<R>(f: impl FnOnce(&mut Display) -> R) -> R {
    DISPLAY.with(|d| f(d.borrow_mut().as_mut().expect("display initialized")))
}
fn enqueue(input: Input) {
    INPUT.with(|q| {
        let mut q = q.borrow_mut();
        let repeated = q.back().is_some_and(|last| match (&input, last) {
            (Input::Selection(a), Input::Selection(b)) => a == b,
            (Input::Size, Input::Size) | (Input::Fonts, Input::Fonts) => true,
            _ => false,
        });
        if repeated || matches!(input, Input::Tick) && q.iter().any(|e| matches!(e, Input::Tick)) {
            return;
        }
        q.push_back(input);
    });
}

pub fn startup_error(error: &str) {
    ui::msg(null_mut(), "Absolute Commander", error, MB_ICONERROR);
}
pub fn run() -> Result<(), String> {
    let _ole = shell::initialize().map_err(|e| e.to_string())?;
    unsafe {
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES | ICC_PROGRESS_CLASS,
        });
    }
    let (images, folder, file) = ui::file_icons();
    let data = Display {
        listings: [FolderListing::new()?, FolderListing::new()?],
        folder_icon: folder,
        file_icon: file,
    };
    DISPLAY.with(|d| *d.borrow_mut() = Some(data));
    let class = ui::wide("AbsoluteCommanderWorkspace");
    let instance = unsafe { GetModuleHandleW(null()) };
    let icon = unsafe { LoadIconW(instance, 101usize as *const u16) };
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd_proc),
        hInstance: instance,
        hbrBackground: unsafe { GetSysColorBrush(COLOR_WINDOW) },
        hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
        hIcon: icon,
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    if unsafe { RegisterClassW(&wc) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let roots = catalog::roots();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            ui::wide("Absolute Commander").as_ptr(),
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            1120,
            750,
            null_mut(),
            menu(&roots),
            instance,
            null(),
        )
    };
    if hwnd.is_null() {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let args = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .map(|path| std::path::absolute(&path).unwrap_or(path));
    let mut app = App::new(hwnd, images, roots);
    app.start_workspace(args);
    app.apply_fonts();
    unsafe {
        ShowWindow(hwnd, SW_SHOWNORMAL);
        UpdateWindow(hwnd);
        SetTimer(hwnd, 1, 80, None);
    }
    app.panes[app.active].focus_list();
    let mut message = MSG::default();
    loop {
        let r = unsafe { GetMessageW(&mut message, null_mut(), 0, 0) };
        if r == 0 {
            break;
        }
        if r < 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        app.update_keybar(&message);
        if !app.route_message(&message) {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        while let Some(e) = INPUT.with(|q| q.borrow_mut().pop_front()) {
            if !app.closing {
                app.handle(e);
            }
        }
    }
    DISPLAY.with(|d| {
        d.borrow_mut().take();
    });
    Ok(())
}

unsafe extern "system" fn wnd_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_ACTIVATE if w as u16 == WA_INACTIVE as u16 => unsafe {
            let child = GetFocus();
            if IsChild(h, child) != 0 {
                FOCUS_BEFORE_DEACTIVATION.set(child);
            }
            return DefWindowProcW(h, msg, w, l);
        },
        WM_SETFOCUS => unsafe {
            let previous = FOCUS_BEFORE_DEACTIVATION.replace(null_mut());
            if IsChild(h, previous) != 0 {
                let target = match pane_id(GetDlgCtrlID(previous) as u16) {
                    Some((p, SUMMARY | LIST)) => {
                        let list = GetDlgItem(h, pid(p, LIST).into());
                        let summary = GetDlgItem(h, pid(p, SUMMARY).into());
                        list_focus_target(list, summary, IsWindowEnabled(list) == 0)
                    }
                    _ if IsWindowVisible(previous) != 0 && IsWindowEnabled(previous) != 0 => {
                        previous
                    }
                    _ => GetNextDlgTabItem(h, previous, 0),
                };
                if !target.is_null() {
                    ui::focus(target);
                }
            }
        },
        WM_SIZE => enqueue(Input::Size),
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => enqueue(Input::Fonts),
        WM_DPICHANGED => {
            if let Some(r) = unsafe { (l as *const RECT).as_ref() } {
                unsafe {
                    SetWindowPos(
                        h,
                        null_mut(),
                        r.left,
                        r.top,
                        r.right - r.left,
                        r.bottom - r.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
            enqueue(Input::Fonts);
        }
        WM_GETMINMAXINFO => {
            if let Some(info) = unsafe { (l as *mut MINMAXINFO).as_mut() } {
                info.ptMinTrackSize = MIN_TRACK_SIZE.get();
            }
        }
        WM_ERASEBKGND => {
            theme::erase(h, w as HDC);
            return 1;
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORLISTBOX => {
            if let Some(brush) = theme::ctl_color(w as HDC, l as HWND, true) {
                return brush;
            }
            return unsafe { DefWindowProcW(h, msg, w, l) };
        }
        WM_CTLCOLORSTATIC => unsafe {
            if let Some(brush) = theme::ctl_color(w as HDC, l as HWND, false) {
                return brush;
            }
            SetBkMode(w as HDC, TRANSPARENT as i32);
            SetTextColor(w as HDC, GetSysColor(COLOR_WINDOWTEXT));
            return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
        },
        WM_TIMER => enqueue(Input::Tick),
        WM_SETCURSOR if w as HWND == h && theme::on_divider(h) => unsafe {
            SetCursor(LoadCursorW(null_mut(), IDC_SIZEWE));
            return 1;
        },
        WM_LBUTTONDOWN if theme::on_divider(h) => unsafe {
            SetCapture(h);
        },
        WM_LBUTTONUP if unsafe { GetCapture() } == h => unsafe {
            ReleaseCapture();
        },
        WM_MOUSEMOVE if unsafe { GetCapture() } == h => {
            let x = i32::from(l as i16);
            let percent = (100 * x / ui::client(h).0.max(1)).clamp(15, 85);
            enqueue(Input::Command(workspace::DRAG, percent as u16));
        }
        WM_CLOSE => enqueue(Input::Close),
        WM_DESTROY => unsafe {
            theme::clear();
            KillTimer(h, 1);
            PostQuitMessage(0);
        },
        WM_COMMAND => {
            let id = w as u16;
            let code = (w >> 16) as u16;
            if l != 0
                && code == BN_CLICKED as u16
                && let Some(index) = KEY_IDS.iter().position(|&button| button == id)
            {
                enqueue(Input::KeyButton(index));
            } else {
                enqueue(Input::Command(id, code));
            }
        }
        WM_NOTIFY => {
            let Some(hdr) = (unsafe { (l as *const NMHDR).as_ref() }) else {
                return 0;
            };
            let id = hdr.idFrom as u16;
            if hdr.code == NM_CUSTOMDRAW {
                if let Some((p, LIST)) = pane_id(id) {
                    return theme::paint_list(p, unsafe { &*(l as *const NMLVCUSTOMDRAW) });
                }
                return theme::paint_button(id, unsafe { &*(l as *const NMCUSTOMDRAW) });
            } else if hdr.code == LVN_GETDISPINFOW {
                // No app mutable reference crosses a window message or a modal dialog.
                let info = unsafe { &mut *(l as *mut NMLVDISPINFOW) };
                paint_row(id, &mut info.item);
            } else if let Some((p, LIST)) = pane_id(id) {
                match hdr.code {
                    NM_SETFOCUS => enqueue(Input::Focus(p)),
                    LVN_ITEMCHANGED | LVN_ODSTATECHANGED => enqueue(Input::Selection(p)),
                    NM_DBLCLK => {
                        let mut hit = LVHITTESTINFO {
                            pt: unsafe { (*(l as *const NMITEMACTIVATE)).ptAction },
                            ..Default::default()
                        };
                        let row = ui::send(
                            hdr.hwndFrom,
                            LVM_SUBITEMHITTEST,
                            0,
                            &mut hit as *mut _ as isize,
                        );
                        if let Ok(index) = usize::try_from(row) {
                            enqueue(Input::Open(p, index));
                        }
                    }
                    LVN_COLUMNCLICK => enqueue(Input::Sort(p, unsafe {
                        (*(l as *const NMLISTVIEW)).iSubItem as usize
                    })),
                    NM_RCLICK => enqueue(Input::Context(p)),
                    _ => {}
                }
            }
        }
        _ => return unsafe { DefWindowProcW(h, msg, w, l) },
    }
    0
}

fn paint_row(id: u16, item: &mut LVITEMW) {
    if item.mask & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
        unsafe {
            *item.pszText = 0;
        }
    }
    if item.mask & LVIF_IMAGE != 0 {
        item.iImage = -1;
    }
    if item.iItem < 0 {
        return;
    }
    let index = item.iItem as usize;
    let col = item.iSubItem;
    DISPLAY.with(|state| {
        let Ok(mut guard) = state.try_borrow_mut() else {
            return;
        };
        let Some(d) = guard.as_mut() else { return };
        let Some((p, LIST)) = pane_id(id) else { return };
        let listing = &mut d.listings[p];
        let Some((is_dir, label)) = cell_text(listing, index, col) else {
            return;
        };
        if item.mask & LVIF_IMAGE != 0 {
            item.iImage = if is_dir { d.folder_icon } else { d.file_icon };
        }
        if item.mask & LVIF_TEXT != 0 && !item.pszText.is_null() && item.cchTextMax > 0 {
            let cap = item.cchTextMax as usize;
            let buf = unsafe { std::slice::from_raw_parts_mut(item.pszText, cap) };
            let mut n = 0;
            for c in label.encode_utf16().take(cap - 1) {
                buf[n] = c;
                n += 1
            }
            buf[n] = 0;
        }
    })
}

/// The text of one list cell and whether its row is a folder; `..` counts as one.
fn cell_text(listing: &mut FolderListing, index: usize, col: i32) -> Option<(bool, String)> {
    if listing.has_parent && index == 0 {
        return Some((
            true,
            if col == 0 {
                "..".to_owned()
            } else {
                String::new()
            },
        ));
    }
    let row = listing.entry(index)?;
    let label = match col {
        0 => row.name.to_string_lossy().into_owned(),
        1 => ui::date(row.modified),
        2 if !row.is_dir => ui::byte_size(row.size),
        3 => row
            .path
            .parent()
            .unwrap_or(Path::new(""))
            .display()
            .to_string(),
        _ => String::new(),
    };
    Some((row.is_dir, label))
}

/// Row text for custom painting. Returns nothing while the display is busy.
fn row_cell(pane: usize, index: usize, col: i32) -> Option<(bool, String)> {
    DISPLAY.with(|state| {
        let mut guard = state.try_borrow_mut().ok()?;
        cell_text(&mut guard.as_mut()?.listings[pane], index, col)
    })
}

fn menu(roots: &[PathBuf]) -> HMENU {
    fn add(menu: HMENU, id: u16, label: &str) {
        unsafe {
            AppendMenuW(menu, MF_STRING, id as usize, ui::wide(label).as_ptr());
        }
    }
    unsafe {
        let root = CreateMenu();
        for (name, items) in [
            (
                "&File",
                vec![
                    (OPEN, "&Open\tEnter"),
                    (PICK, "Open &folder…\tCtrl+O"),
                    (VIEW_FILE, "&View file…\tF3"),
                    (EDIT_FILE, "&Edit file\tF4"),
                    (FOCUS_COMMAND_LINE, "PowerShell &command line\tAlt+P"),
                    (NEW, "&New folder…\tF7"),
                    (RENAME, "&Rename…\tF2 / Shift+F6"),
                    (DELETE, "&Delete…\tF8 / Del"),
                    (PERMANENT_DELETE, "&Permanently delete…\tShift+Delete"),
                    (EXIT, "E&xit\tF10"),
                ],
            ),
            (
                "&Edit",
                vec![
                    (CLIP_COPY, "&Copy\tCtrl+C"),
                    (CUT, "Cu&t\tCtrl+X"),
                    (PASTE, "&Paste\tCtrl+V"),
                    (SELECT_ALL, "Select &all\tCtrl+A"),
                    (navigation::MARK_MASK, "Mark by mask…\tNum +"),
                    (navigation::UNMARK_MASK, "Unmark by mask…\tNum −"),
                    (navigation::INVERT, "Invert marks\tNum *"),
                    (navigation::CLEAR, "Clear marks\tEsc"),
                    (TRANSFER_COPY, "Copy to other folder\tF5"),
                    (TRANSFER_MOVE, "Move to other folder\tF6"),
                ],
            ),
            (
                "&View",
                vec![
                    (REFRESH, "&Refresh\tCtrl+R"),
                    (QUICK_VIEW, "&Quick view in other pane\tCtrl+Q"),
                    (SORT_NAME, "Sort by &name"),
                    (SORT_DATE, "Sort by &date"),
                    (SORT_SIZE, "Sort by &size"),
                    (REVERSE, "Reverse sort direction"),
                    (REVEAL, "Show in folder"),
                    (ITEM_INFO, "Item details\tAlt+Enter"),
                ],
            ),
            (
                "&Go",
                vec![
                    (BACK, "&Back\tAlt+Left"),
                    (UP, "&Up\tAlt+Up"),
                    (DRIVE_ROOT, "Drive &root\tCtrl+\\ / Alt+Home"),
                    (CHOOSE_LEFT_DRIVE, "Choose drive for &left pane…\tAlt+F1"),
                    (CHOOSE_RIGHT_DRIVE, "Choose drive for r&ight pane…\tAlt+F2"),
                    (
                        OPEN_IN_OTHER_PANE,
                        "Open current folder in &other pane\tCtrl+Shift+\\",
                    ),
                    (SWAP_PANES, "S&wap folders\tCtrl+U"),
                    (ADDRESS, "Folder &path\tCtrl+L"),
                    (SEARCH, "&Search this folder\tCtrl+F"),
                    (navigation::FAST_FIND, "Fast find in list…\tCtrl+Shift+F"),
                    (FAVORITES, "Folder pairs…\tCtrl+D"),
                ],
            ),
            ("&Options", workspace::options()),
            ("&Help", vec![(SHORTCUTS, "&Keyboard shortcuts…\tF1")]),
        ] {
            let sub = CreatePopupMenu();
            for (id, label) in items {
                add(sub, id, label)
            }
            if name == "&Go" {
                AppendMenuW(sub, MF_SEPARATOR, 0, null());
                for (i, path) in roots.iter().enumerate() {
                    add(sub, ROOT_BASE + i as u16, &path.display().to_string());
                }
            }
            AppendMenuW(root, MF_POPUP, sub as usize, ui::wide(name).as_ptr());
        }
        root
    }
}

struct Pane {
    pane_back: HWND,
    up: HWND,
    header: HWND,
    detail: HWND,
    free: HWND,
    nav: navigation::State,
    search_open: bool,
    editing_path: bool,
    columns: u8,
    path_edit: HWND,
    go: HWND,
    query_edit: HWND,
    find: HWND,
    list: HWND,
    summary: HWND,
    root: PathBuf,
    history: Vec<PathBuf>,
    query: Option<String>,
    sort: SortKey,
    descending: bool,
    listing: bool,
}
impl Pane {
    fn new(h: HWND, i: usize, images: usize) -> Self {
        let list = ui::list(
            h,
            pid(i, LIST),
            &["Name", "Modified", "Size", "Folder"],
            false,
        );
        navigation::install(list, true);
        if images != 0 {
            ui::send(
                list,
                LVM_SETIMAGELIST,
                LVSIL_SMALL as usize,
                images as isize,
            );
        }
        Self {
            header: ui::button(h, pid(i, HEADER), ""),
            pane_back: ui::button(h, pid(i, PANE_BACK), "←"),
            up: ui::button(h, pid(i, PANE_UP), "↑"),
            detail: ui::label(h, pid(i, DETAIL), ""),
            free: ui::label(h, pid(i, SPACE_FREE), ""),
            nav: Default::default(),
            search_open: false,
            editing_path: false,
            columns: 3,
            path_edit: ui::edit(h, pid(i, PATH), "Folder path"),
            go: ui::child(
                h,
                pid(i, GO),
                "BUTTON",
                "Go",
                WS_TABSTOP | BS_NOTIFY as u32,
                0,
            ),
            query_edit: ui::edit(h, pid(i, QUERY), "Search this folder"),
            find: ui::button(h, pid(i, FIND), "Find"),
            list,
            summary: {
                let summary = ui::child(h, pid(i, SUMMARY), "STATIC", "", SS_NOPREFIX.0, 0);
                unsafe { SetWindowSubclass(summary, Some(summary_proc), 1, 0) };
                summary
            },
            root: PathBuf::new(),
            history: vec![],
            query: None,
            sort: SortKey::Name,
            descending: false,
            listing: false,
        }
    }
    fn controls(&self) -> [HWND; 11] {
        [
            self.pane_back,
            self.up,
            self.header,
            self.detail,
            self.free,
            self.path_edit,
            self.go,
            self.query_edit,
            self.find,
            self.list,
            self.summary,
        ]
    }

    fn focus_list(&self) {
        ui::focus(list_focus_target(self.list, self.summary, self.listing));
    }
}

// The summary stands in for its list's keyboard focus while the list loads.
fn list_focus_target(list: HWND, summary: HWND, loading: bool) -> HWND {
    if loading { summary } else { list }
}

// A static label has no focus indicator. Let Windows paint a border for the
// short interval when this summary stands in for its disabled list.
unsafe extern "system" fn summary_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    if matches!(msg, WM_SETFOCUS | WM_KILLFOCUS) {
        unsafe {
            let style = GetWindowLongW(h, GWL_STYLE) as u32;
            let style = if msg == WM_SETFOCUS {
                style | WS_BORDER
            } else {
                style & !WS_BORDER
            };
            SetWindowLongW(h, GWL_STYLE, style as i32);
            SetWindowPos(
                h,
                null_mut(),
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
    }
    unsafe { DefSubclassProc(h, msg, w, l) }
}

struct App {
    preferences: workspace::Preferences,
    commander: bool,
    split: i32,
    preview: Option<preview::Preview>,
    outcomes: outcomes::Outcomes,
    result_details: HWND,
    result_reveal: HWND,
    result_dismiss: HWND,
    keybar: [HWND; 10],
    modifiers: u8,
    prompt: HWND,
    mono: HFONT,
    small: HFONT,
    names: ui::AccessibleNames,
    hwnd: HWND,
    panes: [Pane; 2],
    // Pane IDs stay paired with their native controls and catalog across swaps.
    left_pane: usize,
    roots: Vec<PathBuf>,
    images: usize,
    active: usize,
    closing: bool,
    new_btn: HWND,
    rename_btn: HWND,
    delete_btn: HWND,
    copy: HWND,
    mv: HWND,
    status: HWND,
    recover: HWND,
    command_edit: HWND,
    history_list: HWND,
    command_history: command_history::CommandHistory,
    history_matches: Vec<OsString>,
    history_prefix: OsString,
    run_command: HWND,
    engine: Engine,
    transfers: BTreeMap<u64, transfers::Transfer>,
    recovery: BTreeMap<String, Recovery>,
    transfer_status_until: Option<Instant>,
    deletion: Option<deletion::Deletion>,
    font: HFONT,
    strong: HFONT,
    scale: f32,
    list_bottom: i32,
    last_status: String,
    refresh_at: Option<Instant>,
}

impl App {
    fn new(h: HWND, images: usize, roots: Vec<PathBuf>) -> Self {
        let keybar = std::array::from_fn(|i| ui::button(h, KEY_IDS[i], KEY_LABELS[i]));
        Self {
            preferences: workspace::Preferences::default(),
            commander: true,
            split: 50,
            preview: None,
            outcomes: Default::default(),
            result_details: ui::button(h, RESULT_DETAILS, "Details…"),
            result_reveal: ui::button(h, RESULT_REVEAL, "Reveal"),
            result_dismiss: ui::button(h, RESULT_DISMISS, "Dismiss"),
            keybar,
            modifiers: 0,
            prompt: ui::label(h, PROMPT, "PS>"),
            mono: null_mut(),
            small: null_mut(),
            names: ui::AccessibleNames::new(),
            hwnd: h,
            panes: [Pane::new(h, 0, images), Pane::new(h, 1, images)],
            left_pane: 0,
            roots,
            images,
            active: 0,
            closing: false,
            new_btn: keybar[6],
            rename_btn: keybar[1],
            delete_btn: keybar[7],
            copy: keybar[4],
            mv: keybar[5],
            status: ui::label(h, 0, ""),
            recover: ui::button(h, RECOVER, "Review recovery…"),
            command_edit: {
                let edit = ui::edit(h, COMMAND_EDIT, "PowerShell command (Alt+P)");
                // Let the launcher report a Windows command-line limit with the full draft intact.
                ui::send(edit, EM_SETLIMITTEXT, 0, 0);
                edit
            },
            history_list: {
                let list = ui::child(
                    h,
                    COMMAND_HISTORY_LIST,
                    "LISTBOX",
                    "",
                    WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32 | LBS_NOINTEGRALHEIGHT as u32,
                    0,
                );
                ui::visible(list, false);
                list
            },
            command_history: command_history::CommandHistory::load(),
            history_matches: Vec::new(),
            history_prefix: OsString::new(),
            run_command: {
                let button = ui::button(h, RUN_COMMAND, "Run");
                ui::enable(button, false);
                button
            },
            engine: Engine::new(),
            transfers: BTreeMap::new(),
            recovery: BTreeMap::new(),
            transfer_status_until: None,
            deletion: None,
            font: null_mut(),
            strong: null_mut(),
            scale: 1.0,
            list_bottom: 0,
            last_status: String::new(),
            refresh_at: None,
        }
    }
    fn panes_left_to_right(&self) -> [&Pane; 2] {
        [&self.panes[self.left_pane], &self.panes[1 - self.left_pane]]
    }

    fn all_controls(&self) -> Vec<HWND> {
        let mut v = self.keybar.to_vec();
        v.extend([
            self.prompt,
            self.result_details,
            self.result_reveal,
            self.result_dismiss,
            self.status,
            self.recover,
            self.command_edit,
            self.history_list,
            self.run_command,
        ]);
        for p in &self.panes {
            v.extend(p.controls());
        }
        v
    }
    fn apply_fonts(&mut self) {
        let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
        self.scale = dpi as f32 / 96.0 * ui::text_scale() as f32;
        self.update_minimum_size(dpi);
        let old = [self.font, self.strong, self.mono, self.small];
        let previous = theme::configure(self.scale, &self.preferences);
        unsafe {
            use windows_sys::Win32::Graphics::Dwm::{
                DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute,
            };
            let dark = i32::from(theme::themed() && self.preferences.dark);
            DwmSetWindowAttribute(
                self.hwnd,
                DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                (&raw const dark).cast(),
                size_of::<i32>() as u32,
            );
        }
        let body = if theme::themed() { BODY_FONT_SIZE } else { 15 };
        self.font = ui::ui_font(self.px(body), false);
        self.strong = ui::ui_font(self.px(body), true);
        self.mono = ui::font("Consolas", self.px(15), FW_NORMAL);
        self.small = ui::ui_font(self.px(13), false);
        theme::style_command(self.command_edit, theme::themed() && self.preferences.dark);
        for p in &self.panes {
            navigation::install(p.list, self.commander);
            theme::style_list(p.list, self.images);
        }
        drop(previous);
        for h in self.all_controls() {
            ui::send(h, WM_SETFONT, self.font as usize, 1);
        }
        for pane in &self.panes {
            for h in [pane.summary, pane.free, pane.detail] {
                ui::send(h, WM_SETFONT, self.small as usize, 1);
            }
        }
        for h in [self.prompt, self.command_edit, self.history_list] {
            ui::send(h, WM_SETFONT, self.mono as usize, 1);
        }
        ui::send(self.history_list, LB_SETITEMHEIGHT, 0, self.px(24) as isize);
        self.names
            .set(self.history_list, "Matching command history".into());
        self.update_path_fonts();
        self.update_labels();
        unsafe {
            for f in old {
                if !f.is_null() {
                    DeleteObject(f);
                }
            }
        }
        self.layout();
    }
    fn update_path_fonts(&self) {
        theme::active_pane(self.active);
        for button in [self.copy, self.mv] {
            ui::invalidate(button);
        }
        for (i, pane) in self.panes.iter().enumerate() {
            let font = if i == self.active {
                self.strong
            } else {
                self.font
            };
            ui::send(pane.path_edit, WM_SETFONT, font as usize, 1);
            for control in [
                pane.list,
                pane.header,
                pane.find,
                pane.pane_back,
                pane.up,
                pane.go,
            ] {
                ui::invalidate(control);
            }
        }
    }
    fn update_minimum_size(&self, dpi: u32) {
        // Keep both file lists usable at the current text size.
        let mut frame = RECT {
            right: self.px(400),
            bottom: self.px(400),
            ..Default::default()
        };
        unsafe {
            if AdjustWindowRectExForDpi(&mut frame, WS_OVERLAPPEDWINDOW, 1, 0, dpi) == 0 {
                return;
            }
            let min = POINT {
                x: frame.right - frame.left,
                y: frame.bottom - frame.top,
            };
            MIN_TRACK_SIZE.set(min);
            let mut bounds = RECT::default();
            if IsZoomed(self.hwnd) == 0
                && IsIconic(self.hwnd) == 0
                && GetWindowRect(self.hwnd, &mut bounds) != 0
            {
                let width = bounds.right - bounds.left;
                let height = bounds.bottom - bounds.top;
                if width < min.x || height < min.y {
                    SetWindowPos(
                        self.hwnd,
                        null_mut(),
                        0,
                        0,
                        width.max(min.x),
                        height.max(min.y),
                        SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }
    fn px(&self, n: i32) -> i32 {
        (n as f32 * self.scale).round() as i32
    }
    fn say(&mut self, s: impl Into<String>) {
        self.transfer_status_until = None;
        let s = s.into();
        if s != self.last_status {
            self.last_status = s;
            self.layout();
        }
    }
    fn error(&mut self, context: &str, e: impl std::fmt::Display) {
        self.say(format!("{context} · {e}"));
        ui::msg(self.hwnd, context, &e.to_string(), MB_ICONWARNING);
    }
}
mod command_history;
mod command_line;
mod commands;
mod deletion;
mod drive_picker;
#[cfg(test)]
mod keyboard_tests;
mod layout;
mod navigation;
mod outcomes;
mod preview;
mod progress;
mod theme;
mod transfers;
mod workspace;
