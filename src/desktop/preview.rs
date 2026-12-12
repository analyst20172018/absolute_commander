//! Ctrl+Q overlays the opposite listing. It never navigates the pane or changes
//! the target of an operation. Only the UI thread touches controls and GDI.
use super::*;
use std::io::Read;
use std::rc::Rc;
use std::sync::{OnceLock, mpsc};
use std::time::SystemTime;
use windows::Win32::System::SystemServices::SS_NOTIFY;
use windows_sys::Win32::Storage::FileSystem::{
    FILE_GENERIC_READ, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
};
use windows_sys::Win32::UI::Shell::RemoveWindowSubclass;

mod media;
mod paint;
mod text;
use paint::panel_proc;

const TEXT_LIMIT: usize = 64 * 1024;
const MEDIA_LIMIT: usize = 16 * 1024 * 1024;

struct Picture {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
    oriented: (u32, u32),
    page: Option<(u32, u32)>,
}

enum Content {
    Notice(String),
    Text {
        body: String,
        markdown: bool,
        truncated: bool,
    },
    Picture(Picture),
}

impl Content {
    fn notice(s: &str) -> Self {
        Self::Notice(s.into())
    }

    fn status(&self) -> String {
        match self {
            Self::Picture(pic) => {
                if let Some((index, total)) = pic.page {
                    format!("Page {} of {total}  ·  Ctrl+PgUp / PgDn", index + 1)
                } else {
                    format!("{} × {} px", pic.oriented.0, pic.oriented.1)
                }
            }
            Self::Text {
                truncated,
                markdown,
                ..
            } => {
                let kind = if *truncated {
                    "First 64 KiB"
                } else if *markdown {
                    "Markdown"
                } else {
                    "Text"
                };
                format!("{kind}  ·  Ctrl+PgUp / PgDn")
            }
            Self::Notice(_) => String::new(),
        }
    }
}

fn read(path: &Path, page: u32) -> Result<Content, String> {
    // Guard the parent chain through the open, including on browse-only drives.
    let parent = path.parent().ok_or("Select a local file.")?;
    let guards = catalog::FolderCursor::new(parent)?;
    let file = crate::transfer::storage::open_entry(
        path,
        FILE_GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
    )
    .map_err(|e| e.to_string())?;
    drop(guards);
    let extension = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let pdf = extension == "pdf";
    let image = matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "tif" | "tiff" | "webp" | "heic" | "ico"
    );
    let limit = if pdf || image {
        MEDIA_LIMIT
    } else {
        TEXT_LIMIT
    };
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() {
        return Err("Select a file to preview it.".into());
    }
    if (pdf || image) && meta.len() > MEDIA_LIMIT as u64 {
        return Err("File exceeds the 16 MiB image and PDF preview limit.".into());
    }
    let mut bytes = Vec::with_capacity(meta.len().min(limit as u64) as usize);
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.is_empty() {
        return Ok(Content::notice("Empty file."));
    }
    let truncated = bytes.len() > limit;
    if pdf || image {
        if truncated {
            return Err("File grew beyond the preview limit.".into());
        }
        return media::decode(&bytes, pdf.then_some(page)).map_err(|_| {
            if pdf {
                "Windows could not preview this PDF. It may be damaged or password protected."
                    .into()
            } else {
                "Windows could not decode this image.".into()
            }
        });
    }
    bytes.truncate(limit);
    let body =
        shell::preview_text(&bytes, truncated).ok_or("No text preview for this file type.")?;
    Ok(Content::Text {
        body,
        markdown: matches!(extension.as_str(), "md" | "markdown" | "mdown"),
        truncated,
    })
}

struct Request {
    path: PathBuf,
    page: u32,
    reply: mpsc::Sender<Content>,
}

// Bound both concurrency and memory even when quick view is toggled rapidly.
// The UI retries a full queue with the *current* cursor on the next timer tick.
fn worker() -> Option<&'static mpsc::SyncSender<Request>> {
    static WORKER: OnceLock<Option<mpsc::SyncSender<Request>>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (send, requests) = mpsc::sync_channel::<Request>(1);
            std::thread::Builder::new()
                .name("quick-view".into())
                .spawn(move || {
                    for req in requests {
                        let content = read(&req.path, req.page).unwrap_or_else(Content::Notice);
                        let _ = req.reply.send(content);
                    }
                })
                .ok()?;
            Some(send)
        })
        .as_ref()
}

#[derive(PartialEq)]
struct Source {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}
pub(super) struct Preview {
    source_pane: usize,
    source: Option<Source>,
    pending: Option<u32>,
    response: Option<mpsc::Receiver<Content>>,
    window: HWND,
    edit: HWND,
    frame: Rc<RefCell<Frame>>,
}

struct Frame {
    title: String,
    content: Content,
    font: HFONT,
    strong: HFONT,
    scale: f32,
    colors: (COLORREF, COLORREF, COLORREF),
}

impl Drop for Preview {
    fn drop(&mut self) {
        unsafe {
            if IsWindow(self.window) != 0 {
                RemoveWindowSubclass(self.window, Some(panel_proc), 1);
                DestroyWindow(self.window);
            }
        }
    }
}

impl App {
    pub(super) fn preview_target(&self) -> Option<usize> {
        self.preview.as_ref().map(|view| 1 - view.source_pane)
    }

    pub(super) fn toggle_preview(&mut self) {
        if self.preview.take().is_none() {
            let window = ui::child(
                self.hwnd,
                0,
                "STATIC",
                "Quick view",
                WS_CLIPCHILDREN | WS_CLIPSIBLINGS | SS_NOTIFY.0,
                0,
            );
            if window.is_null() {
                self.say("Cannot open quick view.");
                return;
            }
            let view = Preview {
                source_pane: self.active,
                source: None,
                pending: None,
                response: None,
                window,
                edit: text::create(window),
                frame: Rc::new(RefCell::new(Frame {
                    title: String::new(),
                    content: Content::notice("Choose a file in the active pane."),
                    font: self.font,
                    strong: self.strong,
                    scale: self.scale,
                    colors: theme::preview_colors(),
                })),
            };
            // The frame's allocation lives until this subclass is removed in Drop.
            if unsafe {
                SetWindowSubclass(
                    window,
                    Some(panel_proc),
                    1,
                    Rc::as_ptr(&view.frame) as usize,
                )
            } == 0
            {
                self.say("Cannot display quick view.");
                return;
            }
            let target = self.panes[1 - self.active].list;
            unsafe {
                SetWindowLongW(
                    target,
                    GWL_STYLE,
                    GetWindowLongW(target, GWL_STYLE) | WS_CLIPSIBLINGS as i32,
                );
            }
            self.preview = Some(view);
            self.sync_preview();
        }
        self.check_options();
        self.layout();
        self.panes[self.active].focus_list();
    }

    pub(super) fn layout_preview(&mut self, x: i32, y: i32, w: i32, h: i32) {
        let Some(view) = self.preview.as_ref() else {
            return;
        };
        let colors = theme::preview_colors();
        let mut frame = view.frame.borrow_mut();
        let changed =
            frame.font != self.font || frame.colors != colors || frame.scale != self.scale;
        frame.font = self.font;
        frame.strong = self.strong;
        frame.scale = self.scale;
        frame.colors = colors;
        drop(frame);
        unsafe {
            SetWindowPos(
                view.window,
                HWND_TOP,
                x,
                y,
                w.max(1),
                h.max(1),
                SWP_NOACTIVATE,
            );
        }
        let pad = self.px(12);
        let vertical = self.px(34);
        ui::place(view.edit, pad, vertical, w - pad * 2, h - vertical * 2);
        if changed {
            view.refresh()
        }
        ui::invalidate(view.window);
    }

    pub(super) fn sync_preview(&mut self) {
        let Some(view) = self.preview.as_mut() else {
            return;
        };
        let p = self.active;
        if view.source_pane != p {
            self.preview = None;
            return;
        }
        let entry = ui::focused_row(self.panes[p].list)
            .filter(|_| !self.panes[p].listing)
            .and_then(|row| display(|d| d.listings[p].entry(row).cloned()));
        let source = entry.as_ref().map(|f| Source {
            path: f.path.clone(),
            size: f.size,
            modified: f.modified,
        });
        if view.source != source {
            view.source = source;
            view.pending = None;
            view.response = None;
            let mut frame = view.frame.borrow_mut();
            frame.title = entry
                .as_ref()
                .map(|f| f.name.to_string_lossy().into_owned())
                .unwrap_or_default();
            frame.content = match entry {
                None => Content::notice("Choose a file in the active pane."),
                Some(e) if e.is_reparse => {
                    Content::notice("Quick view skips links and offline files.")
                }
                Some(e) if e.is_dir => Content::notice(&format!("Folder\n{}", e.path.display())),
                Some(_) => {
                    view.pending = Some(0);
                    Content::notice("Loading…")
                }
            };
            drop(frame);
            view.refresh();
        }
        view.poll();
    }

    pub(super) fn preview_key(&mut self, m: &MSG) -> bool {
        let key = m.wParam as u16;
        let focus = unsafe { GetFocus() };
        let editing = self.preview.as_ref().is_some_and(|v| focus == v.edit);
        if (!editing && focus != self.panes[self.active].list)
            || key_down(VK_SHIFT)
            || key_down(VK_MENU)
        {
            return false;
        }
        let ctrl = key_down(VK_CONTROL);
        if (ctrl && key == b'Q' as u16) || (!ctrl && key == VK_ESCAPE && self.preview.is_some()) {
            if !key_repeated(m) {
                self.toggle_preview()
            }
            return true;
        }
        let Some(view) = self.preview.as_mut() else {
            return false;
        };
        if editing && key == VK_TAB {
            self.panes[self.active].focus_list();
            return true;
        }
        if !ctrl || !matches!(key, VK_PRIOR | VK_NEXT) {
            return false;
        }
        let next = key == VK_NEXT;
        let frame = view.frame.borrow();
        match &frame.content {
            Content::Picture(Picture {
                page: Some((page, count)),
                ..
            }) => {
                let target = if next {
                    (*page + 1).min(*count - 1)
                } else {
                    page.saturating_sub(1)
                };
                if target != *page {
                    view.pending = Some(target);
                    drop(frame);
                    view.frame.borrow_mut().content = Content::notice("Loading…");
                    view.refresh();
                    view.poll();
                }
            }
            Content::Text { .. } => {
                ui::send(
                    view.edit,
                    WM_VSCROLL,
                    if next { SB_PAGEDOWN } else { SB_PAGEUP } as usize,
                    0,
                );
            }
            _ => {}
        }
        true
    }
}

impl Preview {
    fn refresh(&self) {
        let frame = self.frame.borrow();
        let status = frame.content.status();
        let details = match &frame.content {
            Content::Notice(msg) => msg.as_str(),
            _ => &status,
        };
        ui::text(
            self.window,
            format!("Quick view · {} · {details}", frame.title),
        );
        if let Content::Text { body, markdown, .. } = &frame.content {
            text::populate(self.edit, body, *markdown, &frame);
            ui::visible(self.edit, true);
        } else {
            ui::visible(self.edit, false);
        }
        ui::invalidate(self.window);
    }

    fn poll(&mut self) {
        if let (Some(page), Some(source)) = (self.pending.take(), self.source.as_ref()) {
            let (reply, response) = mpsc::channel();
            if let Some(worker) = worker() {
                let job = Request {
                    path: source.path.clone(),
                    page,
                    reply,
                };
                match worker.try_send(job) {
                    Ok(()) => {
                        self.response = Some(response);
                        return;
                    }
                    Err(mpsc::TrySendError::Full(_)) => {
                        self.pending = Some(page);
                        return;
                    }
                    Err(mpsc::TrySendError::Disconnected(_)) => {}
                }
            }
            self.frame.borrow_mut().content = Content::notice("Quick view is unavailable.");
            self.refresh();
        }
        let Some(receiver) = &self.response else {
            return;
        };
        self.frame.borrow_mut().content = match receiver.try_recv() {
            Ok(content) => content,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Content::notice("Quick view stopped."),
        };
        self.response = None;
        self.refresh();
    }
}

#[cfg(test)]
#[test]
fn quick_view_tracks_cursor_and_preserves_both_panes() {
    use super::keyboard_tests::{
        close_test_workspace, finish_scans, press_with, temp_root, test_workspace,
    };
    use std::{fs, thread};
    let root = temp_root("quick-view");
    let left = root.join("left");
    let right = root.join("right");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir_all(&right).unwrap();
    fs::write(left.join("a.txt"), "wrong file").unwrap();
    fs::write(left.join("b.md"), "# Atlas\r\n**Final**").unwrap();
    fs::write(right.join("existing.txt"), "keep me").unwrap();
    let mut app = test_workspace();
    ui::place(app.hwnd, 0, 0, 1120, 750);
    app.open_folder(0, left, false, None);
    app.open_folder(1, right.clone(), false, None);
    finish_scans(&mut app);
    let source = app.panes[0].list;
    let target = app.panes[1].list;
    ui::focus(source);
    ui::select(source, 1);
    ui::select(target, 1);
    assert!(press_with(&mut app, b'Q' as u16, &[VK_CONTROL], false));
    assert_eq!(app.preview_target(), Some(1));
    ui::set_state(source, 2, LVIS_FOCUSED, LVIS_FOCUSED);
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        app.handle(Input::Tick);
        let view = app.preview.as_ref().unwrap();
        if ui::value(view.edit).to_string_lossy().contains("Final") {
            assert!(ui::value(view.window).to_string_lossy().contains("b.md"));
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{}",
            ui::value(view.window).display()
        );
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(unsafe { GetFocus() }, source);
    assert_eq!(ui::chosen(source), Some(1));
    assert!(press_with(&mut app, VK_ESCAPE, &[], false));
    assert_eq!(app.preview_target(), None);
    assert_eq!(ui::focused_row(source), Some(2));
    assert_eq!(ui::chosen(target), Some(1));
    assert_eq!(app.panes[1].root, right);
    app.toggle_preview();
    app.handle(Input::Focus(1));
    assert_eq!(app.preview_target(), None);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
