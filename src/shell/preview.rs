use super::*;
use std::io::Read;

const PREVIEW_BYTES: usize = 64 * 1024;
const UNSUPPORTED: &str = "This file has no text preview. Use a UTF-8 text file or a UTF-16 text file with a byte-order mark.";

pub fn view(owner: isize, path: &Path) -> io::Result<()> {
    local(path)?;
    let file = open_entry(
        path,
        FILE_GENERIC_READ.0,
        FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0,
    )?;
    let mut bytes = Vec::new();
    (&file)
        .take(PREVIEW_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    let truncated = bytes.len() > PREVIEW_BYTES;
    bytes.truncate(PREVIEW_BYTES);
    let text = preview_text(&bytes, truncated).ok_or_else(|| invalid(UNSUPPORTED))?;
    let details = if truncated {
        match file.metadata() {
            Ok(meta) if meta.len() > PREVIEW_BYTES as u64 => {
                format!("First 64 KiB of {}", crate::winui::byte_size(meta.len()))
            }
            _ => "First 64 KiB".to_owned(),
        }
    } else if bytes.is_empty() {
        "Empty file · 0 B".to_owned()
    } else if text.is_empty() {
        format!("No text · {}", crate::winui::byte_size(bytes.len() as u64))
    } else {
        crate::winui::byte_size(bytes.len() as u64)
    };
    drop(file);
    super::viewer::show(owner, path, &text, &format!("{details} · Read-only"))
}

pub(crate) fn preview_text(bytes: &[u8], truncated: bool) -> Option<String> {
    let text = if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let (pairs, tail) = bytes[2..].as_chunks::<2>();
        if !tail.is_empty() && !truncated {
            return None;
        }
        let decode = if bytes[0] == 0xff {
            u16::from_le_bytes
        } else {
            u16::from_be_bytes
        };
        let mut units: Vec<_> = pairs.iter().copied().map(decode).collect();
        if truncated && units.last().is_some_and(|u| (0xd800..=0xdbff).contains(u)) {
            units.pop();
        }
        String::from_utf16(&units).ok()?
    } else {
        let bytes = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes);
        match std::str::from_utf8(bytes) {
            Ok(text) => text.to_owned(),
            Err(error) if truncated && error.error_len().is_none() => {
                std::str::from_utf8(&bytes[..error.valid_up_to()])
                    .ok()?
                    .to_owned()
            }
            Err(_) => return None,
        }
    };
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\r' | '\n' | '\t'))
    {
        return None;
    }
    // The native multiline edit uses CRLF for hard line breaks.
    Some(text.replace("\r\n", "\n").replace(['\r', '\n'], "\r\n"))
}

#[cfg(test)]
#[test]
fn text_preview_respects_encoding_boundaries_and_rejects_binary() {
    assert_eq!(preview_text(b"hello", false).as_deref(), Some("hello"));
    assert_eq!(
        preview_text(b"\xef\xbb\xbfhello", false).as_deref(),
        Some("hello")
    );
    assert_eq!(preview_text(b"a\xf0\x9f", true).as_deref(), Some("a"));
    assert_eq!(
        preview_text(b"\xff\xfea\0=\xd8", true).as_deref(),
        Some("a")
    );
    assert_eq!(preview_text(b"\xfe\xff\0a", false).as_deref(), Some("a"));
    assert_eq!(preview_text(b"\xff\xfea\0=\xd8", false), None);
    assert_eq!(preview_text(b"a\xf0\x9f", false), None);
    assert_eq!(preview_text(b"MZ\0", false), None);
}

#[cfg(test)]
#[test]
fn text_preview_preserves_line_breaks_and_empty_contents_for_the_reader() {
    assert_eq!(
        preview_text(b"A\r\nB\rC\nD\n\nE\r", false).as_deref(),
        Some("A\r\nB\r\nC\r\nD\r\n\r\nE\r\n")
    );
    assert_eq!(preview_text(b"", false).as_deref(), Some(""));
    assert_eq!(preview_text(b"\xff\xfe", false).as_deref(), Some(""));
}
