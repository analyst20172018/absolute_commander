use super::*;
use std::fmt::Write;
use windows::Win32::UI::Controls::RichEdit::{
    EM_EXLIMITTEXT, EM_SETBKGNDCOLOR, EM_SETTEXTEX, SETTEXTEX,
};
use windows_sys::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};

static RICH: OnceLock<bool> = OnceLock::new();

pub(super) fn create(parent: HWND) -> HWND {
    // Keep the system Rich Edit class registered across preview sessions.
    let loaded = *RICH.get_or_init(|| unsafe {
        !LoadLibraryExW(
            ui::wide("Msftedit.dll").as_ptr(),
            null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .is_null()
    });
    let style = WS_VSCROLL | ES_MULTILINE as u32 | ES_READONLY as u32 | ES_AUTOVSCROLL as u32;
    let h = ui::child(
        parent,
        1,
        if loaded { "RICHEDIT50W" } else { "EDIT" },
        "",
        style,
        0,
    );
    ui::visible(h, false);
    h
}

pub(super) fn populate(h: HWND, body: &str, markdown: bool, frame: &Frame) {
    let (bg, ink, _) = frame.colors;
    ui::send(h, WM_SETFONT, frame.font as usize, 0);
    if RICH.get() != Some(&true) {
        ui::text(h, body);
        return;
    }
    let dpi = unsafe { GetDpiForWindow(h) }.max(96);
    let half_points = (BODY_FONT_SIZE as f32 * frame.scale * 144.0 / dpi as f32).round() as i32;
    let document = document(body, markdown, half_points, ink);
    let mut encoded = document.into_bytes();
    encoded.push(0);
    let options = SETTEXTEX::default();
    ui::send(h, EM_SETBKGNDCOLOR, 0, bg as isize);
    ui::send(h, EM_EXLIMITTEXT, 0, encoded.len() as isize);
    if ui::send(
        h,
        EM_SETTEXTEX,
        &options as *const _ as usize,
        encoded.as_ptr() as isize,
    ) == 0
    {
        ui::text(
            h,
            "Windows could not format this preview. Press F3 for plain text.",
        );
    }
    ui::send(h, EM_SETSEL, 0, 0);
    ui::send(h, EM_SCROLLCARET, 0, 0);
}

#[test]
fn native_markdown_preview_shows_formatted_unicode_and_ignores_rtf_source() {
    let h = create(HWND_MESSAGE);
    assert!(!h.is_null());
    let frame = Frame {
        font: null_mut(),
        strong: null_mut(),
        scale: 1.0,
        colors: (0xffffff, 0, 0),
        title: String::new(),
        content: Content::notice(""),
    };
    populate(h, "# Atlas\r\n- **East** {\\object} ő", true, &frame);
    let first = ui::value(h).to_string_lossy().into_owned();
    assert!(
        first.contains("East") && first.contains("ő") && !first.contains("**"),
        "{first:?}"
    );
    populate(h, r"{\rtf1\ansi hello}", false, &frame);
    assert_eq!(ui::value(h), r"{\rtf1\ansi hello}");
    unsafe { DestroyWindow(h) };
}

// Generate only a tiny allowlist of formatting instructions. Never interpret
// a file as an RTF stream, open links, or fetch embedded objects.
fn document(body: &str, markdown: bool, half_points: i32, ink: COLORREF) -> String {
    let mut out = String::from(r"{\rtf1\ansi\uc1{\fonttbl{\f0 Segoe UI;}{\f1 Consolas;}}");
    let _ = write!(
        out,
        r"{{\colortbl;\red{}\green{}\blue{};}}\cf1\fs{half_points} ",
        ink & 255,
        (ink >> 8) & 255,
        (ink >> 16) & 255
    );
    if !markdown {
        out.push_str(r"\f1 ")
    }
    let mut code = false;
    for (i, line) in body.split("\r\n").enumerate() {
        if i != 0 {
            out.push_str(r"\par ")
        }
        if !markdown {
            literal(&mut out, line);
            continue;
        }
        if line.starts_with("\x60\x60\x60") {
            code = !code;
            continue;
        }
        if code {
            out.push_str(r"{\f1 ");
            literal(&mut out, line);
            out.push('}');
            continue;
        }
        let line_body = line.trim_start_matches('#');
        let hashes = line.len() - line_body.len();
        let heading = (1..=6).contains(&hashes) && line_body.starts_with(' ');
        let value = if heading {
            let _ = write!(
                out,
                r"{{\b\fs{} ",
                half_points + if hashes == 1 { 8 } else { 4 }
            );
            line_body.trim_start()
        } else if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push_str(r"\bullet  ");
            item
        } else {
            line
        };
        let mut rest = value;
        while let Some((before, after)) = rest.split_once("**") {
            let Some((bold, remaining)) = after.split_once("**") else {
                break;
            };
            literal(&mut out, before);
            out.push_str(r"{\b ");
            literal(&mut out, bold);
            out.push('}');
            rest = remaining;
        }
        literal(&mut out, rest);
        if heading {
            out.push('}')
        }
    }
    out.push('}');
    out
}

fn literal(out: &mut String, text: &str) {
    for u in text.encode_utf16() {
        match u {
            9 => out.push_str(r"\tab "),
            92 | 123 | 125 => {
                out.push('\\');
                out.push(u as u8 as char);
            }
            32..=126 => out.push(u as u8 as char),
            _ => {
                let _ = write!(out, "\\u{}?", u as i16);
            }
        }
    }
}

#[test]
fn markdown_formatting_escapes_control_sequences_and_unicode() {
    let raw = "# Atlas\r\n- **East** {\\object} ő";
    let formatted = document(raw, true, 22, 0);
    assert!(formatted.contains(r"{\b\fs30 Atlas}"));
    assert!(formatted.contains(r"\bullet  {\b East} \{\\object\} \u337?"));
    let plain = document(raw, false, 22, 0);
    assert!(plain.contains("# Atlas"));
    assert!(plain.contains("**East**"));
}
