use super::*;
use std::{fs, thread};

mod command_line;
mod commander;
mod permanent_delete;
mod workspace_typing;

fn press(app: &mut App, key: u16) -> bool {
    press_with(app, key, &[], false)
}

pub(super) fn press_with(app: &mut App, key: u16, modifiers: &[u16], repeat: bool) -> bool {
    press_scan_code(app, key, 0, modifiers, repeat)
}

fn press_scan_code(app: &mut App, key: u16, scan: u8, modifiers: &[u16], repeat: bool) -> bool {
    // Set the test thread's input state independently of the physical keyboard.
    let mut keys = [0; 256];
    keys[usize::from(key)] = 0x80;
    for &modifier in modifiers {
        keys[usize::from(modifier)] = 0x80;
    }
    assert_ne!(unsafe { SetKeyboardState(keys.as_ptr()) }, 0);
    let message = MSG {
        hwnd: unsafe { GetFocus() },
        message: if modifiers.contains(&VK_MENU) {
            WM_SYSKEYDOWN
        } else {
            WM_KEYDOWN
        },
        wParam: usize::from(key),
        lParam: 1 | (isize::from(scan) << 16) | (isize::from(repeat) << 30),
        ..Default::default()
    };
    let handled = app.route_message(&message);
    if !handled {
        // Arrows go through the native list's own keyboard and selection handling.
        unsafe { DispatchMessageW(&message) };
    }
    handled
}

pub(super) fn finish_scans(app: &mut App) {
    let start = Instant::now();
    while app.panes.iter().any(|pane| pane.listing) {
        assert!(start.elapsed() < Duration::from_secs(10), "scan timed out");
        app.handle(Input::Tick);
        thread::sleep(Duration::from_millis(2));
    }
}

pub(super) fn temp_root(label: &str) -> PathBuf {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("absolute-{label}-{unique}"))
}

pub(super) fn test_workspace() -> App {
    let classes = INITCOMMONCONTROLSEX {
        dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
        dwICC: ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES | ICC_PROGRESS_CLASS,
    };
    assert_ne!(unsafe { InitCommonControlsEx(&classes) }, 0);
    // A hidden top-level window gives Windows a focus scope for these controls.
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOACTIVATE,
            ui::wide("STATIC").as_ptr(),
            null(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    assert!(!window.is_null());
    DISPLAY.with(|d| {
        *d.borrow_mut() = Some(Display {
            listings: [FolderListing::new().unwrap(), FolderListing::new().unwrap()],
            folder_icon: 0,
            file_icon: 0,
        })
    });
    App::new(window, 0, Vec::new())
}

pub(super) fn close_test_workspace(app: App) {
    let window = app.hwnd;
    drop(app);
    DISPLAY.with(|d| d.borrow_mut().take());
    unsafe { DestroyWindow(window) };
}

#[test]
fn pane_footers_keep_their_counts_and_follow_the_transfer_direction() {
    let root = temp_root("footers");
    let left = root.join("west");
    let right = root.join("east");
    for path in [left.join("first"), left.join("second"), right.join("match")] {
        fs::create_dir_all(path).unwrap();
    }

    let mut app = test_workspace();
    ui::place(app.hwnd, 0, 0, 1600, 800);
    app.open_folder(0, left, false, None);
    app.open_folder(1, right, false, None);
    finish_scans(&mut app);

    let bounds = |window| {
        let mut rect = RECT::default();
        assert_ne!(unsafe { GetWindowRect(window, &mut rect) }, 0);
        rect
    };
    // IsWindowVisible also considers the hidden test parent.
    let shown = |window| unsafe { GetWindowLongW(window, GWL_STYLE) as u32 & WS_VISIBLE != 0 };
    let caption = |window| ui::value(window).to_string_lossy().into_owned();
    for pane in &app.panes {
        assert!(!caption(pane.summary).contains("Destination"));
        let footer = bounds(pane.summary);
        let edit = bounds(app.command_edit);
        assert!(footer.bottom <= edit.top && edit.top - footer.bottom < edit.bottom - edit.top);
    }

    // Selecting every visible row includes "..", which must not count as a file.
    for pane in &app.panes {
        ui::set_state(pane.list, -1, LVIS_SELECTED, LVIS_SELECTED);
    }
    app.handle(Input::Selection(0));
    app.say("Folder refreshed.");
    for (width, height) in [(1600, 800), (400, 400)] {
        ui::place(app.hwnd, 0, 0, width, height);
        app.handle(Input::Size);
        let workspace = bounds(app.hwnd);
        for (active, target) in [(0, "east"), (1, "west")] {
            app.handle(Input::Focus(active));
            let destination = &app.panes[1 - active];
            assert!(caption(destination.header).contains("Destination"));
            assert!(caption(destination.path_edit).ends_with(target));
            assert!(!caption(app.panes[active].summary).contains("Destination"));
            let notice = bounds(app.status);
            assert!(shown(app.status));
            for control in [app.command_edit, app.run_command] {
                let area = bounds(control);
                assert!(shown(control) && area.top >= notice.bottom);
                assert!(area.left >= workspace.left && area.right <= workspace.right);
                assert!(area.bottom <= workspace.bottom);
            }
            let edit = bounds(app.command_edit);
            let run = bounds(app.run_command);
            assert_eq!(bounds(app.prompt).left, bounds(app.panes[0].list).left);
            assert_eq!(edit.left, bounds(app.prompt).right);
            assert!(caption(app.prompt).starts_with(" PS "));
            assert!(edit.right - edit.left >= 140 && edit.right < run.left);
            assert!(edit.top >= run.top && edit.bottom <= run.bottom);
            assert!(edit.top - notice.bottom < edit.bottom - edit.top);
            for (p, selected) in app.panes.iter().zip(["2 marked", "1 marked"]) {
                assert!(caption(p.summary).contains(selected));
                let path = bounds(p.header);
                assert!(shown(p.header) && !shown(p.query_edit));
                assert!(bounds(app.delete_btn).top >= edit.bottom);
                let list = bounds(p.list);
                assert!(path.bottom <= list.top);
                assert!(list.bottom - list.top >= 60);
                // One logical pixel separates the list from its cursor line.
                assert_eq!(bounds(p.detail).top - list.bottom, app.px(1));
                let summary = bounds(p.summary);
                assert!(list.bottom <= summary.top);
                assert!(list.left <= summary.left && summary.right <= list.right);
                assert!(summary.bottom <= notice.top && shown(p.summary));
            }
        }
    }

    ui::text(app.panes[1].path_edit, "unopened folder");
    app.handle(Input::Focus(0));
    assert!(caption(app.panes[1].header).ends_with(&app.panes[1].root.display().to_string()));

    ui::text(app.panes[1].query_edit, "match");
    app.handle(Input::Command(pid(1, FIND), 0));
    finish_scans(&mut app);
    app.handle(Input::Focus(0));
    assert!(caption(app.panes[0].summary).contains("2 marked"));
    assert!(caption(app.panes[1].summary).contains("1 match"));
    assert!(!caption(app.panes[1].summary).contains("Destination"));
    assert_eq!(unsafe { IsWindowEnabled(app.copy) }, 0);

    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn keyboard_focus_follows_folder_navigation_and_stays_where_the_user_tabs() {
    let root = temp_root("keyboard");
    let child = root.join("child");
    let grandchild = child.join("nested");
    fs::create_dir_all(&grandchild).unwrap();
    let mut app = test_workspace();
    let left = app.panes[0].list;
    let right = app.panes[1].list;
    app.open_folder(0, root.clone(), false, None);
    app.open_folder(1, root.clone(), false, None);
    app.panes[0].focus_list();
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, left);
    assert_eq!(ui::focused_row(left), Some(0));
    assert_eq!(ui::chosen(left), None);

    press(&mut app, VK_DOWN);
    assert_eq!(ui::focused_row(left), Some(1));
    press(&mut app, VK_RETURN);
    assert_eq!(app.panes[0].root, child);
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, left);
    assert_eq!(ui::focused_row(left), Some(0));

    // Leave the left pane while its parent folder is still loading.
    press(&mut app, VK_RETURN);
    assert_eq!(app.panes[0].root, root);
    assert!(app.panes[0].listing);
    press(&mut app, VK_TAB);
    assert_eq!(unsafe { GetDlgCtrlID(GetFocus()) }, i32::from(pid(1, LIST)));
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, right);
    press(&mut app, VK_TAB);
    assert_eq!(unsafe { GetFocus() }, left);
    assert_eq!(ui::focused_row(left), Some(1));
    assert_eq!(ui::chosen(left), None);
    press(&mut app, VK_UP);
    assert_eq!(ui::focused_row(left), Some(0));

    // Tabbing into a loading pane leaves its path available for typing.
    app.open_folder(1, child.clone(), false, None);
    press(&mut app, VK_TAB);
    assert_eq!(unsafe { GetFocus() }, app.panes[1].path_edit);
    finish_scans(&mut app);
    assert_eq!(unsafe { GetFocus() }, app.panes[1].path_edit);

    // Text fields keep Backspace for editing. In the list it opens the parent
    // even when an ordinary folder is focused and there is no browsing history.
    for edit in [app.panes[1].path_edit, app.panes[1].query_edit] {
        ui::focus(edit);
        assert!(!press(&mut app, VK_BACK));
        assert_eq!(app.panes[1].root, child);
    }
    ui::focus(right);
    press(&mut app, VK_DOWN);
    assert_eq!(ui::focused_row(right), Some(1));
    assert!(press(&mut app, VK_BACK));
    finish_scans(&mut app);
    assert_eq!(app.panes[1].root, root);
    assert_eq!(app.panes[0].root, root);
    assert_eq!(unsafe { GetFocus() }, right);
    assert_eq!(ui::focused_row(right), Some(1));
    assert_eq!(ui::chosen(right), None);

    close_test_workspace(app);
    fs::remove_dir(grandchild).unwrap();
    fs::remove_dir(child).unwrap();
    fs::remove_dir(root).unwrap();
}

#[test]
fn drive_root_shortcut_uses_the_focused_pane_and_preserves_its_back_history() {
    let root = temp_root("drive-root");
    let nested = root.join("child");
    fs::create_dir_all(&nested).unwrap();
    let drive = nested.ancestors().last().unwrap().to_owned();

    let mut app = test_workspace();
    app.open_folder(0, root.clone(), false, None);
    app.open_folder(1, nested.clone(), false, None);
    finish_scans(&mut app);
    for edit in [app.panes[1].path_edit, app.panes[1].query_edit] {
        ui::focus(edit);
        assert!(!press_with(&mut app, VK_HOME, &[VK_MENU], false));
        for modifiers in [&[VK_CONTROL][..], &[VK_CONTROL, VK_SHIFT][..]] {
            assert!(!press_with(&mut app, VK_OEM_5, modifiers, false));
            assert_eq!(app.panes[0].root, root);
            assert_eq!(app.panes[1].root, nested);
        }
    }

    let list = app.panes[1].list;
    ui::focus(list);
    // The physical key at scan code 0x2B can have another OEM virtual key.
    assert!(press_scan_code(
        &mut app,
        VK_OEM_2,
        0x2b,
        &[VK_CONTROL],
        false
    ));
    finish_scans(&mut app);
    assert_eq!(app.panes[0].root, root);
    assert_eq!(app.panes[1].root, drive);
    assert_eq!(unsafe { GetFocus() }, list);
    ui::select(list, 0);
    assert!(press_with(&mut app, VK_OEM_5, &[VK_CONTROL], false));
    assert!(!app.panes[1].listing);
    assert_eq!(ui::chosen(list), Some(0));
    assert!(press_with(&mut app, VK_LEFT, &[VK_MENU], false));
    finish_scans(&mut app);
    assert_eq!(app.panes[1].root, nested);

    assert!(press_with(&mut app, VK_HOME, &[VK_MENU], false));
    finish_scans(&mut app);
    assert_eq!(app.panes[0].root, root);
    assert_eq!(app.panes[1].root, drive);
    assert_eq!(unsafe { GetFocus() }, list);

    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn matching_folders_opens_the_search_base_in_the_opposite_pane_and_keeps_source_focus() {
    let root = temp_root("matching-folders");
    let locations = [root.join("left"), root.join("right")];
    let mut app = test_workspace();
    for (p, location) in locations.iter().enumerate() {
        fs::create_dir_all(location.join("match")).unwrap();
        app.open_folder(p, location.clone(), false, None);
    }
    finish_scans(&mut app);

    for source in [0, 1] {
        let target = 1 - source;
        for p in [source, target] {
            ui::text(app.panes[p].query_edit, "match");
            app.handle(Input::Command(pid(p, FIND), 0));
        }
        finish_scans(&mut app);
        let list = app.panes[source].list;
        ui::focus(list);
        ui::select(list, 0);
        let modifiers = &[VK_CONTROL, VK_SHIFT];
        assert!(press_scan_code(
            &mut app, VK_OEM_102, 0x56, modifiers, false
        ));
        finish_scans(&mut app);
        assert_eq!(app.panes[target].root, locations[source]);
        assert!(app.panes[target].query.is_none());
        assert_eq!(app.panes[source].query.as_deref(), Some("match"));
        assert_eq!(app.active, source);
        assert_eq!(unsafe { GetFocus() }, list);
        assert_eq!(ui::chosen(list), Some(0));

        let other_list = app.panes[target].list;
        ui::select(other_list, 1);
        assert!(press_with(&mut app, VK_OEM_5, modifiers, false));
        assert!(!app.panes[target].listing);
        assert_eq!(ui::chosen(other_list), Some(1));
        assert!(press(&mut app, VK_TAB));
        assert!(press_with(&mut app, VK_LEFT, &[VK_MENU], false));
        finish_scans(&mut app);
        assert_eq!(app.panes[target].root, locations[target]);
        assert_eq!(app.panes[source].root, locations[source]);
    }

    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ctrl_u_swaps_folder_views_and_keeps_focus_on_the_same_side() {
    let root = temp_root("swap-folders");
    let locations = [root.join("west"), root.join("east")];
    let mut app = test_workspace();
    ui::place(app.hwnd, 0, 0, 1120, 600);
    for (p, location) in locations.iter().enumerate() {
        fs::create_dir_all(location.join("match")).unwrap();
        app.open_folder(p, location.clone(), false, None);
    }
    finish_scans(&mut app);

    let x_position = |window| {
        let mut rect = RECT::default();
        assert_ne!(unsafe { GetWindowRect(window, &mut rect) }, 0);
        rect.left
    };
    let lists = app.panes.each_ref().map(|pane| pane.list);
    let columns = lists.map(x_position);
    assert!(columns[0] < columns[1]);
    let key = u16::from(b'U');
    let ctrl = &[VK_CONTROL];
    for edit in [app.panes[0].path_edit, app.panes[0].query_edit] {
        ui::focus(edit);
        assert!(!press_with(&mut app, key, ctrl, false));
    }
    ui::focus(lists[0]);
    for modifiers in [&[VK_CONTROL, VK_SHIFT][..], &[VK_CONTROL, VK_MENU][..]] {
        assert!(!press_with(&mut app, key, modifiers, false));
    }
    assert_eq!(lists.map(x_position), columns);

    ui::select(lists[0], 1);
    ui::text(app.panes[1].query_edit, "match");
    app.handle(Input::Command(pid(1, FIND), 0));
    assert!(app.panes[1].listing);
    // Swap during the other pane's search and let it finish on its new side.
    ui::focus(lists[0]);
    assert!(press_with(&mut app, key, ctrl, false));
    finish_scans(&mut app);
    assert_eq!(lists.map(x_position), [columns[1], columns[0]]);
    assert_eq!(unsafe { GetFocus() }, lists[1]);
    assert_eq!(app.active, 1);
    assert_eq!(ui::chosen(lists[0]), Some(1));
    assert_eq!(app.panes[1].query.as_deref(), Some("match"));
    for (p, pane) in app.panes.iter().enumerate() {
        assert_eq!(ui::value(pane.path_edit), locations[p].as_os_str());
        assert_eq!(x_position(pane.path_edit), columns[1 - p]);
        assert_eq!(x_position(pane.summary), columns[1 - p]);
    }
    assert!(press_with(&mut app, key, ctrl, true));
    assert_eq!(lists.map(x_position), [columns[1], columns[0]]);

    // Swap back from the right list and keep keyboard focus on the right.
    assert!(press(&mut app, VK_TAB));
    assert_eq!(unsafe { GetFocus() }, lists[0]);
    assert!(press_with(&mut app, key, ctrl, false));
    assert_eq!(lists.map(x_position), columns);
    assert_eq!(unsafe { GetFocus() }, lists[1]);
    assert_eq!(app.active, 1);
    assert_eq!(ui::chosen(lists[0]), Some(1));

    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn function_keys_transfer_from_each_pane_and_close_the_completed_progress_window() {
    let root = temp_root("progress");
    let left = root.join("left");
    let right = root.join("right");
    fs::create_dir_all(&left).unwrap();
    fs::create_dir(&right).unwrap();
    fs::write(left.join("b-copy.txt"), b"copy").unwrap();
    fs::write(right.join("a-move.txt"), b"move").unwrap();

    let mut app = test_workspace();
    app.open_folder(0, left.clone(), false, None);
    app.open_folder(1, right.clone(), false, None);
    finish_scans(&mut app);
    for (pane, key) in [(0, VK_F5), (1, VK_F6)] {
        let list = app.panes[pane].list;
        ui::focus(list);
        ui::select(list, 1);
        assert!(press(&mut app, key));
        assert_eq!(app.transfers.len(), 1);
        let progress = app.transfers.values().next().unwrap().window.hwnd;
        assert_ne!(unsafe { IsWindow(progress) }, 0);

        // A message queued for progress still belongs to that dialog if focus
        // has since returned to the file list.
        app.route_message(&MSG {
            hwnd: progress,
            message: WM_KEYDOWN,
            wParam: usize::from(key),
            lParam: 1,
            ..Default::default()
        });
        assert_eq!(app.transfers.len(), 1);

        let start = Instant::now();
        while !app.transfers.is_empty() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "transfer timed out"
            );
            app.handle(Input::Tick);
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(unsafe { IsWindow(progress) }, 0);
    }

    assert_eq!(fs::read(right.join("b-copy.txt")).unwrap(), b"copy");
    assert_eq!(fs::read(left.join("b-copy.txt")).unwrap(), b"copy");
    assert_eq!(fs::read(left.join("a-move.txt")).unwrap(), b"move");
    assert!(!right.join("a-move.txt").exists());
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn file_shortcuts_require_a_list_selection_and_ignore_key_repeat() {
    let root = temp_root("file-shortcuts");
    let destination = root.join("destination");
    fs::create_dir_all(&destination).unwrap();
    let path = root.join("selected.txt");
    fs::write(&path, b"selected").unwrap();

    let mut app = test_workspace();
    app.open_folder(0, root.clone(), false, None);
    app.open_folder(1, destination.clone(), false, None);
    finish_scans(&mut app);
    let list = app.panes[0].list;
    ui::focus(list);
    ui::select(list, 0); // The parent row is never a transfer source.
    for key in [VK_F5, VK_F6, VK_F8] {
        press(&mut app, key);
        assert!(app.transfers.is_empty() && app.deletion.is_none());
    }
    assert!(press_with(&mut app, VK_DELETE, &[VK_SHIFT], false));
    assert!(app.deletion.is_none());

    ui::set_state(list, -1, LVIS_SELECTED, 0);
    ui::select(list, 2);
    for edit in [app.panes[0].path_edit, app.panes[0].query_edit] {
        ui::focus(edit);
        for key in [VK_F5, VK_F6, VK_F8] {
            press(&mut app, key);
            assert!(app.transfers.is_empty() && app.deletion.is_none());
            assert_eq!(unsafe { GetFocus() }, edit);
        }
        assert!(!press_with(&mut app, VK_DELETE, &[VK_SHIFT], false));
        assert!(app.deletion.is_none());
    }
    ui::focus(list);
    for key in [VK_F5, VK_F6, VK_F8] {
        press_with(&mut app, key, &[], true);
        assert!(app.transfers.is_empty() && app.deletion.is_none());
    }
    for modifiers in [&[VK_SHIFT][..], &[]] {
        assert!(press_with(&mut app, VK_DELETE, modifiers, true));
        assert!(app.deletion.is_none());
    }
    for modifier in [VK_CONTROL, VK_SHIFT, VK_MENU] {
        press_with(&mut app, VK_F5, &[modifier], false);
        assert!(app.transfers.is_empty());
    }

    ui::text(app.panes[1].query_edit, "selected");
    app.handle(Input::Command(pid(1, FIND), 0));
    finish_scans(&mut app);
    ui::focus(list);
    for key in [VK_F5, VK_F6] {
        press(&mut app, key);
        assert!(app.transfers.is_empty());
    }

    assert!(press_with(&mut app, u16::from(b'R'), &[VK_CONTROL], false));
    assert!(app.panes[0].listing);
    finish_scans(&mut app);
    assert_eq!(fs::read(path).unwrap(), b"selected");
    assert_eq!(fs::read_dir(destination).unwrap().count(), 0);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
