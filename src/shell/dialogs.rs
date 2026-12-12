use super::*;
use crate::transfer::{Action, Choice, Conflict, FileInfo};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::*;
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConflictChoice {
    KeepBoth,
    Skip,
    Replace,
    Later,
}

const BODY_ID: i32 = 202;

struct Decision<'a> {
    text: Vec<u16>,
    options: &'a [(i32, &'a str)],
    default: i32,
}

unsafe extern "system" fn decision_proc(
    dialog: HWND,
    message: u32,
    word: WPARAM,
    param: LPARAM,
) -> isize {
    unsafe {
        match message {
            WM_INITDIALOG => {
                SetWindowLongPtrW(dialog, GWLP_USERDATA, param.0);
                let state = &*(param.0 as *const Decision);
                for (id, label) in state.options {
                    if let Ok(button) = GetDlgItem(Some(dialog), *id) {
                        super::button_provider::attach(button, label);
                    }
                }
                let _ = SetDlgItemTextW(dialog, BODY_ID, PCWSTR(state.text.as_ptr()));
                SendMessageW(
                    dialog,
                    DM_SETDEFID,
                    Some(WPARAM(state.default as usize)),
                    None,
                );
                if let Ok(button) = GetDlgItem(Some(dialog), state.default) {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(button.0);
                }
                0
            }
            WM_COMMAND if (word.0 >> 16) as u32 == BN_CLICKED => {
                let id = (word.0 & 0xffff) as i32;
                let ptr = GetWindowLongPtrW(dialog, GWLP_USERDATA) as *const Decision;
                if ptr.is_null()
                    || (id != IDCANCEL.0 && !(*ptr).options.iter().any(|(button, _)| *button == id))
                {
                    return 0;
                }
                let _ = EndDialog(dialog, id as isize);
                1
            }
            WM_CLOSE => {
                let _ = EndDialog(dialog, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

fn task(owner: isize, title: &str, body: &str, options: &[(i32, &str)], default: i32) -> i32 {
    let rows = options.len().div_ceil(2) as u16;
    let extra = if body.lines().count() > 7 { 48 } else { 0 };
    let mut template = header(
        "Absolute Commander",
        options.len() as u16 + 2,
        312,
        122 + rows * 24 + extra,
    );
    control(
        &mut template,
        windows::Win32::System::SystemServices::SS_NOPREFIX.0,
        [10, 8, 292, 15],
        200,
        "STATIC",
        title,
    );
    // Native multiline edit wraps long paths, permits copying them, and keeps
    // every line reachable with keyboard scrolling and Windows UI Automation.
    control(
        &mut template,
        WS_BORDER.0
            | WS_TABSTOP.0
            | WS_VSCROLL.0
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32,
        [10, 25, 292, 85 + extra],
        BODY_ID as u16,
        "EDIT",
        "",
    );
    for (index, (id, label)) in options.iter().enumerate() {
        let x = 10 + (index as u16 % 2) * 148;
        let y = 116 + extra + (index as u16 / 2) * 24;
        let style = WS_TABSTOP.0
            | if *id == default {
                BS_DEFPUSHBUTTON as u32
            } else {
                BS_PUSHBUTTON as u32
            };
        control(
            &mut template,
            style,
            [x, y, 144, 18],
            *id as u16,
            "BUTTON",
            label,
        );
    }
    let body = body.replace("\r\n", "\n").replace('\n', "\r\n");
    let mut state = Decision {
        text: wide(OsStr::new(&body)),
        options,
        default,
    };
    modal(
        owner,
        template,
        Some(decision_proc),
        (&mut state as *mut Decision) as isize,
    ) as i32
}
pub fn transfer_details(owner: isize, details: &str) {
    operation_details(owner, "Transfer details", details);
}
pub(crate) fn operation_details(owner: isize, title: &str, details: &str) {
    task(owner, title, details, &[(IDOK.0, "Close")], IDOK.0);
}
pub(crate) fn outcome_pages(owner: isize, count: usize, page: impl Fn(usize) -> String) {
    if count == 1 {
        return transfer_details(owner, &page(0));
    }
    let mut index = 0;
    while index < count {
        let mut options = vec![(IDOK.0, "Close")];
        if index + 1 < count {
            options.push((101, "Next page"));
        }
        if index > 0 {
            options.push((102, "Previous page"));
        }
        let title = format!("Transfer details · Page {} of {count}", index + 1);
        match task(owner, &title, &page(index), &options, IDOK.0) {
            101 => index += 1,
            102 if index > 0 => index -= 1,
            _ => break,
        }
    }
}

pub(crate) fn comparison(conflict: &Conflict) -> (String, String) {
    fn file_info(file: &FileInfo) -> String {
        let size = if file.is_dir {
            "Folder".to_owned()
        } else {
            crate::winui::byte_size(file.size)
        };
        let date = crate::winui::date(file.modified);
        if date.is_empty() {
            size
        } else {
            format!("{size}  ·  {date}")
        }
    }
    let name = conflict.existing.path.file_name().unwrap_or_default();
    let title = format!("{} already exists", name.to_string_lossy());
    let suggestion = conflict
        .suggested
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| {
            format!(
                "Keep both will try {}. The final name may change.",
                n.to_string_lossy()
            )
        })
        .unwrap_or_else(|| "Keep both will use the next available numbered name.".to_owned());
    let a = &conflict.incoming;
    let b = &conflict.existing;
    let mut differences = Vec::new();
    if !a.is_dir && !b.is_dir {
        if let (Some(first), Some(second)) = (a.modified, b.modified)
            && crate::winui::date(a.modified) != crate::winui::date(b.modified)
        {
            differences.push(if first > second { "newer" } else { "older" });
        }
        differences.push(match a.size.cmp(&b.size) {
            std::cmp::Ordering::Less => "smaller",
            std::cmp::Ordering::Greater => "larger",
            std::cmp::Ordering::Equal => "same size",
        });
    }
    let note = if differences.is_empty() {
        String::new()
    } else {
        format!("  ·  {}", differences.join(", "))
    };
    let description = format!(
        "Incoming   ·  {}{note}\n{}\n\nExisting     ·  {}\n{}\n\n{}",
        file_info(&conflict.incoming),
        conflict.incoming.path.display(),
        file_info(&conflict.existing),
        conflict.existing.path.display(),
        suggestion
    );
    (title, description)
}

pub fn compare(owner: isize, conflict: &Conflict) -> ConflictChoice {
    let (title, description) = comparison(conflict);
    let can_replace = conflict.choices.contains(&Choice::Replace);
    let mut options = vec![(101, "Keep both"), (102, "Skip"), (104, "Decide later")];
    if can_replace {
        options.push((103, "Replace existing file"));
    }
    match task(owner, &title, &description, &options, 101) {
        101 => ConflictChoice::KeepBoth,
        102 => ConflictChoice::Skip,
        103 if can_replace => ConflictChoice::Replace,
        _ => ConflictChoice::Later,
    }
}

pub fn review_download_mark(
    owner: isize,
    action: Action,
    source: &Path,
    destination: &Path,
) -> Option<Choice> {
    let (label, effect) = match action {
        Action::Copy => (
            "Copy without mark",
            "The original will keep its download mark.",
        ),
        Action::Move => (
            "Move without mark",
            "After verifying the file contents at the destination, the move will remove the original and its download mark.",
        ),
    };
    let body = format!(
        "This destination cannot store the Windows download mark (Zone.Identifier). Windows may no longer warn you when you open the transferred file.\n\n{effect}\n\nSource: {}\nDestination: {}",
        source.display(),
        destination.display()
    );
    match task(
        owner,
        "Transfer this file without its download mark?",
        &body,
        &[(101, label), (102, "Skip"), (103, "Decide later")],
        103,
    ) {
        101 => Some(Choice::OmitDownloadMark),
        102 => Some(Choice::Skip),
        _ => None,
    }
}

pub(crate) fn confirm_delete(owner: isize, paths: &[&Path], explanation: &str) -> bool {
    let body = paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join("\n");
    task(
        owner,
        &format!(
            "Permanently delete {} {}?",
            paths.len(),
            if paths.len() == 1 { "item" } else { "items" }
        ),
        &format!("{explanation}\n\n{body}"),
        &[(101, "Cancel"), (102, "Permanently delete")],
        101,
    ) == 102
}
// Standard dialog templates are WORD sequences. Each control starts on a DWORD boundary.
fn dword(words: &mut Vec<u16>, value: u32) {
    words.extend([value as u16, (value >> 16) as u16]);
}
fn string(words: &mut Vec<u16>, text: &str) {
    words.extend(text.encode_utf16().chain(Some(0)));
}
pub(crate) fn control(
    words: &mut Vec<u16>,
    style: u32,
    bounds: [u16; 4],
    id: u16,
    class: &str,
    title: &str,
) {
    if !words.len().is_multiple_of(2) {
        words.push(0);
    }
    dword(words, WS_CHILD.0 | WS_VISIBLE.0 | style);
    dword(words, 0);
    words.extend(bounds);
    words.push(id);
    string(words, class);
    string(words, title);
    words.push(0);
}

pub(crate) fn header(title: &str, controls: u16, width: u16, height: u16) -> Vec<u16> {
    styled_header(
        title,
        controls,
        width,
        height,
        WS_POPUP.0 | WS_CAPTION.0 | WS_SYSMENU.0 | DS_MODALFRAME as u32 | DS_CENTER as u32,
    )
}

pub(super) fn styled_header(
    title: &str,
    controls: u16,
    width: u16,
    height: u16,
    style: u32,
) -> Vec<u16> {
    let mut template = Vec::new();
    dword(&mut template, style | DS_SETFONT as u32);
    dword(&mut template, 0);
    template.extend([controls, 0, 0, width, height, 0, 0]);
    string(&mut template, title);
    template.push((9.0 * crate::winui::text_scale()).round() as u16);
    string(&mut template, crate::winui::UI_FACE);
    template
}

pub(crate) fn aligned_template(mut template: Vec<u16>) -> Vec<u32> {
    if !template.len().is_multiple_of(2) {
        template.push(0);
    }
    template
        .as_chunks::<2>()
        .0
        .iter()
        .map(|w| w[0] as u32 | (w[1] as u32) << 16)
        .collect()
}
pub(super) fn modal(owner: isize, template: Vec<u16>, proc: DLGPROC, state: isize) -> isize {
    let aligned = aligned_template(template);
    unsafe {
        let module = GetModuleHandleW(None).ok().map(|m| m.into());
        DialogBoxIndirectParamW(
            module,
            aligned.as_ptr().cast(),
            hwnd(owner),
            proc,
            LPARAM(state),
        )
    }
}
struct NameState {
    initial: Vec<u16>,
    select_end: usize,
    result: Option<OsString>,
}
const EDIT_ID: i32 = 201;

unsafe extern "system" fn name_proc(
    dialog: HWND,
    message: u32,
    word: WPARAM,
    param: LPARAM,
) -> isize {
    unsafe {
        match message {
            WM_INITDIALOG => {
                SetWindowLongPtrW(dialog, GWLP_USERDATA, param.0);
                let state = &*(param.0 as *const NameState);
                for (id, label) in [(IDOK.0, "OK"), (IDCANCEL.0, "Cancel")] {
                    if let Ok(button) = GetDlgItem(Some(dialog), id) {
                        super::button_provider::attach(button, label);
                    }
                }
                let _ = SetDlgItemTextW(dialog, EDIT_ID, PCWSTR(state.initial.as_ptr()));
                if let Ok(edit) = GetDlgItem(Some(dialog), EDIT_ID) {
                    windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus(edit.0);
                }
                SendDlgItemMessageW(
                    dialog,
                    EDIT_ID,
                    EM_SETSEL,
                    WPARAM(0),
                    LPARAM(state.select_end as isize),
                );
                // We set focus explicitly so the dialog manager preserves the stem selection.
                0
            }
            WM_COMMAND => {
                let id = (word.0 & 0xffff) as i32;
                if id == IDOK.0 {
                    let state = &mut *(GetWindowLongPtrW(dialog, GWLP_USERDATA) as *mut NameState);
                    if let Ok(edit) = GetDlgItem(Some(dialog), EDIT_ID) {
                        let mut text = vec![0; GetWindowTextLengthW(edit).max(0) as usize + 1];
                        let n = GetDlgItemTextW(dialog, EDIT_ID, &mut text) as usize;
                        state.result = Some(OsString::from_wide(&text[..n]));
                    }
                } else if id != IDCANCEL.0 {
                    return 0;
                }
                let _ = EndDialog(dialog, id as isize);
                1
            }
            WM_CLOSE => {
                let _ = EndDialog(dialog, IDCANCEL.0 as isize);
                1
            }
            _ => 0,
        }
    }
}

pub fn ask_name(owner: isize, title: &str, label: &str, initial: &str) -> Option<OsString> {
    let mut template = header(title, 4, 290, 76);
    control(&mut template, 0, [10, 8, 270, 12], 200, "STATIC", label);
    control(
        &mut template,
        WS_BORDER.0 | WS_TABSTOP.0 | ES_AUTOHSCROLL as u32,
        [10, 22, 270, 15],
        EDIT_ID as u16,
        "EDIT",
        "",
    );
    control(
        &mut template,
        WS_TABSTOP.0 | BS_DEFPUSHBUTTON as u32,
        [170, 51, 52, 15],
        IDOK.0 as u16,
        "BUTTON",
        "OK",
    );
    control(
        &mut template,
        WS_TABSTOP.0,
        [228, 51, 52, 15],
        IDCANCEL.0 as u16,
        "BUTTON",
        "Cancel",
    );
    let stem = Path::new(initial)
        .file_stem()
        .unwrap_or_else(|| OsStr::new(initial));
    let mut state = NameState {
        initial: wide(OsStr::new(initial)),
        select_end: stem.encode_wide().count(),
        result: None,
    };
    modal(
        owner,
        template,
        Some(name_proc),
        (&mut state as *mut NameState) as isize,
    );
    state.result
}
