use super::*;

// The UI owns the Rc throughout the subclass's lifetime. No callback receives
// an App reference, and all drawing uses the completed, current preview only.
pub(super) unsafe extern "system" fn panel_proc(
    h: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    data: usize,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_PAINT => unsafe {
            let mut paint = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut paint);
            let state = &*(data as *const RefCell<Frame>);
            if let Ok(frame) = state.try_borrow() {
                draw(dc, h, &frame);
            }
            EndPaint(h, &paint);
            0
        },
        _ => unsafe { DefSubclassProc(h, msg, w, l) },
    }
}

fn draw(dc: HDC, h: HWND, frame: &Frame) {
    let (width, height) = ui::client(h);
    let (bg, ink, muted) = frame.colors;
    let px = |n: i32| (n as f32 * frame.scale).round() as i32;
    let (pad, edge) = (px(12), px(34));
    let rect = |top, bottom| RECT {
        left: pad,
        top,
        right: (width - pad).max(pad + 1),
        bottom,
    };
    let text = |label: &str,
                font: HFONT,
                color: COLORREF,
                mut area: RECT,
                flags: DRAW_TEXT_FORMAT| unsafe {
        let value = ui::wide(label);
        SelectObject(dc, font);
        SetTextColor(dc, color);
        DrawTextW(
            dc,
            value.as_ptr(),
            value.len() as i32 - 1,
            &mut area,
            flags | DT_NOPREFIX | DT_END_ELLIPSIS,
        );
    };
    let saved = unsafe {
        let saved = SaveDC(dc);
        SetDCBrushColor(dc, bg);
        FillRect(
            dc,
            &RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            },
            GetStockObject(DC_BRUSH),
        );
        SetBkMode(dc, TRANSPARENT as i32);
        saved
    };
    let title = if frame.title.is_empty() {
        "Quick view".to_owned()
    } else {
        let prefix = if width < px(320) {
            "View  ·  "
        } else {
            "Quick view  ·  "
        };
        unsafe {
            SelectObject(dc, frame.strong);
        }
        let measure = |s: &str| {
            let value = ui::wide(s);
            let mut size = SIZE::default();
            unsafe {
                GetTextExtentPoint32W(dc, value.as_ptr(), value.len() as i32 - 1, &mut size);
            }
            size.cx
        };
        let name = theme::shortened(
            &frame.title,
            width - 2 * pad - measure(prefix),
            false,
            measure,
        );
        format!("{prefix}{name}")
    };
    text(
        &title,
        frame.strong,
        ink,
        rect(0, edge),
        DT_SINGLELINE | DT_VCENTER,
    );
    let area = rect(edge, height - edge);
    if area.bottom > area.top {
        match &frame.content {
            Content::Picture(bitmap) => draw_image(dc, bitmap, area),
            Content::Notice(message) => text(message, frame.font, muted, area, DT_WORDBREAK),
            Content::Text { .. } => {}
        }
    }
    if height >= 2 * edge {
        let status = frame.content.status();
        let line = if status.is_empty() {
            "Esc to close".into()
        } else if width < px(400) {
            status
        } else {
            format!("{status}  ·  Esc to close")
        };
        text(
            &line,
            frame.font,
            muted,
            rect(height - edge, height),
            DT_SINGLELINE | DT_VCENTER,
        );
    }
    unsafe {
        RestoreDC(dc, saved);
    }
}

fn draw_image(dc: HDC, pic: &Picture, area: RECT) {
    let (w, h) = (pic.width as i32, pic.height as i32);
    let factor = ((area.right - area.left) as f32 / w as f32)
        .min((area.bottom - area.top) as f32 / h as f32)
        .min(1.0);
    let (dw, dh) = (
        ((w as f32 * factor).round() as i32).max(1),
        ((h as f32 * factor).round() as i32).max(1),
    );
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        SetStretchBltMode(dc, HALFTONE);
        SetBrushOrgEx(dc, 0, 0, null_mut());
        StretchDIBits(
            dc,
            (area.left + area.right - dw) / 2,
            (area.top + area.bottom - dh) / 2,
            dw,
            dh,
            0,
            0,
            w,
            h,
            pic.bgra.as_ptr().cast(),
            &info,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}
