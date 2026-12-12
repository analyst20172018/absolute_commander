use super::*;

/// Keep these tests on a real owner-data list. The parent is hidden and does
/// not forward WM_COMMAND/EN_CHANGE, so send that notification explicitly.
fn fixture() -> (App, PathBuf) {
    let root = temp_root("marks");
    fs::create_dir_all(root.join("sub")).unwrap();
    for file in ["A1.pdf", "A2.pdf", "B.txt", "C.txt", "sub/match.pdf"] {
        fs::write(root.join(file), b"four").unwrap();
    }
    let mut app = test_workspace();
    ui::place(app.hwnd, 0, 0, 1120, 720);
    app.open_folder(0, root.clone(), false, None);
    app.open_folder(1, root.join("sub"), false, None);
    finish_scans(&mut app);
    app.panes[0].focus_list();
    (app, root)
}

fn until(app: &mut App, mut condition: impl FnMut(&App) -> bool) {
    let start = Instant::now();
    while !condition(app) {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "navigation timed out"
        );
        app.handle(Input::Tick);
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn arrows_and_insert_keep_a_separate_batch_and_cursor() {
    let (mut app, root) = fixture();
    let h = app.panes[0].list;
    assert_eq!(app.action_count(0), 0);
    assert!(app.action_paths(0).unwrap().is_empty());
    press(&mut app, VK_INSERT); // Never mark the parent.
    assert_eq!(ui::focused_row(h), Some(1));
    assert_eq!(ui::chosen(h), None);
    assert_eq!(app.action_paths(0).unwrap(), [root.join("sub")]);
    press(&mut app, VK_DOWN);
    press(&mut app, VK_INSERT);
    press(&mut app, VK_INSERT);
    assert_eq!(ui::focused_row(h), Some(4));
    assert_eq!(app.action_count(0), 2);
    let batch = [root.join("A1.pdf"), root.join("A2.pdf")];
    assert_eq!(app.action_paths(0).unwrap(), batch);
    until(&mut app, |app| app.mark_stats(0) == Some((8, 0)));

    press(&mut app, VK_TAB);
    press(&mut app, VK_DOWN);
    press(&mut app, VK_SPACE);
    press(&mut app, VK_TAB);
    assert_eq!(ui::focused_row(h), Some(4));
    assert_eq!(app.action_paths(0).unwrap(), batch);
    assert_eq!(app.paths(1).unwrap(), [root.join("sub/match.pdf")]);
    press(&mut app, VK_MULTIPLY);
    assert_eq!(app.action_count(0), 3);
    assert!(!ui::parent_selected(h, true));
    until(&mut app, |app| app.mark_stats(0) == Some((8, 1)));
    press(&mut app, VK_ESCAPE);
    assert_eq!(ui::chosen(h), None);
    assert_eq!(app.action_paths(0).unwrap(), [root.join("B.txt")]);
    press_with(&mut app, VK_DOWN, &[VK_SHIFT], false);
    assert_eq!(
        app.paths(0).unwrap(),
        [root.join("B.txt"), root.join("C.txt")]
    );
    press(&mut app, VK_HOME);
    assert_eq!(app.action_count(0), 2);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn pointer_navigation_keeps_marks_outside_the_cursor() {
    let (mut app, root) = fixture();
    let list = app.panes[0].list;
    let click = |row, modifier: Option<u16>| {
        let mut keys = [0; 256];
        if let Some(key) = modifier {
            keys[usize::from(key)] = 0x80;
        }
        assert_ne!(unsafe { SetKeyboardState(keys.as_ptr()) }, 0);
        let mut bounds = RECT::default();
        assert_ne!(
            ui::send(list, LVM_GETITEMRECT, row, &mut bounds as *mut _ as isize),
            0
        );
        let y = (bounds.top + bounds.bottom) / 2;
        let point = (y as isize) << 16 | 120;
        ui::send(list, WM_LBUTTONDOWN, 1, point);
        ui::send(list, WM_LBUTTONUP, 0, point);
    };
    click(2, Some(VK_CONTROL));
    click(4, None);
    assert_eq!(ui::focused_row(list), Some(4));
    assert_eq!(app.action_paths(0).unwrap(), [root.join("A1.pdf")]);
    click(5, Some(VK_SHIFT));
    assert_eq!(
        app.paths(0).unwrap(),
        [root.join("A1.pdf"), root.join("B.txt"), root.join("C.txt")]
    );
    click(0, Some(VK_CONTROL));
    assert!(!ui::parent_selected(list, true));
    assert_eq!(ui::focused_row(list), Some(0));
    assert_eq!(app.action_count(0), 3);
    click(1, None);
    assert!(press_with(&mut app, VK_RETURN, &[], true));
    assert_eq!(app.panes[0].root, root);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn cancel_empty_and_completed_search_refresh_sort_and_remove() {
    let (mut app, root) = fixture();
    let h = app.panes[0].list;
    for key in [VK_DOWN, VK_DOWN, VK_INSERT, VK_INSERT] {
        press(&mut app, key);
    }
    let batch = [root.join("A1.pdf"), root.join("A2.pdf")];
    for submitted in [false, true] {
        press_with(&mut app, b'F'.into(), &[VK_CONTROL], false);
        assert_eq!(unsafe { GetFocus() }, app.panes[0].query_edit);
        assert!(app.panes[0].search_open);
        if submitted {
            ui::text(app.panes[0].query_edit, "match");
            press(&mut app, VK_RETURN);
            finish_scans(&mut app);
            assert_eq!(app.action_paths(0).unwrap(), [root.join("sub/match.pdf")]);
        }
        press(&mut app, VK_ESCAPE);
        if !submitted {
            assert!(!app.panes[0].listing);
        }
        finish_scans(&mut app);
        assert_eq!(unsafe { GetFocus() }, h);
        assert!(!app.panes[0].search_open);
        assert_eq!(ui::focused_row(h), Some(4));
        assert_eq!(app.paths(0).unwrap(), batch);
    }
    press_with(&mut app, b'R'.into(), &[VK_CONTROL], false);
    assert_eq!(app.action_count(0), 0);
    assert!(app.action_paths(0).unwrap().is_empty());
    finish_scans(&mut app);
    assert_eq!(ui::focused_row(h), Some(4));
    assert_eq!(app.paths(0).unwrap(), batch);
    app.handle(Input::Command(REVERSE, 0));
    finish_scans(&mut app);
    assert_eq!(ui::focused_row(h), Some(3));
    assert_eq!(app.paths(0).unwrap(), [batch[1].clone(), batch[0].clone()]);
    fs::remove_file(root.join("B.txt")).unwrap();
    app.refresh_all();
    finish_scans(&mut app);
    assert_eq!(ui::focused_row(h), Some(3));
    press(&mut app, VK_ESCAPE);
    assert_eq!(app.action_paths(0).unwrap(), [root.join("A2.pdf")]);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn refresh_follows_the_next_neighbor_when_several_rows_disappear() {
    let (mut app, root) = fixture();
    let list = app.panes[0].list;
    for _ in 0..3 {
        press(&mut app, VK_DOWN);
    }
    assert_eq!(app.action_paths(0).unwrap(), [root.join("A2.pdf")]);
    fs::remove_file(root.join("A1.pdf")).unwrap();
    fs::remove_file(root.join("A2.pdf")).unwrap();
    app.refresh_all();
    finish_scans(&mut app);
    assert_eq!(ui::focused_row(list), Some(2));
    assert_eq!(app.action_paths(0).unwrap(), [root.join("B.txt")]);
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn fast_find_cycles_in_place_without_shell_input_or_changing_marks() {
    let (mut app, root) = fixture();
    let h = app.panes[0].list;
    press(&mut app, VK_DOWN);
    press(&mut app, VK_SPACE);
    ui::text(app.command_edit, "draft");
    let char_message = |ch: u8| MSG {
        hwnd: h,
        message: WM_SYSCHAR,
        wParam: ch.into(),
        lParam: 1,
        ..Default::default()
    };
    assert!(!app.route_message(&char_message(b'f'))); // File menu
    assert!(app.route_message(&char_message(b'a')));
    assert_eq!(ui::value(app.panes[0].query_edit), OsStr::new("a"));
    app.handle(Input::Command(pid(0, QUERY), EN_CHANGE as u16));
    until(&mut app, |_| ui::focused_row(h) == Some(2));
    press_with(&mut app, VK_RETURN, &[VK_CONTROL], false);
    until(&mut app, |_| ui::focused_row(h) == Some(3));
    press(&mut app, VK_ESCAPE);
    assert_eq!(ui::focused_row(h), Some(1));
    assert_eq!(ui::value(app.command_edit), OsStr::new("draft"));
    assert!(!app.panes[0].search_open);
    press_with(&mut app, b'F'.into(), &[VK_CONTROL, VK_SHIFT], false);
    assert!(app.panes[0].nav.fast_find);
    ui::text(app.panes[0].query_edit, "does not match");
    app.handle(Input::Command(pid(0, QUERY), EN_CHANGE as u16));
    until(&mut app, |app| app.panes[0].nav.no_match);
    ui::text(app.panes[0].query_edit, "A2");
    app.handle(Input::Command(pid(0, QUERY), EN_CHANGE as u16));
    press(&mut app, VK_RETURN); // Accept while the worker is still finding it.
    until(&mut app, |app| !app.panes[0].search_open);
    assert_eq!(ui::focused_row(h), Some(3));
    assert_eq!(app.paths(0).unwrap(), [root.join("sub")]);
    assert_eq!(unsafe { GetFocus() }, h);
    press_with(&mut app, b'F'.into(), &[VK_CONTROL, VK_SHIFT], false);
    ui::text(app.panes[0].query_edit, "C");
    app.handle(Input::Command(pid(0, QUERY), EN_CHANGE as u16));
    app.panes[1].focus_list();
    app.handle(Input::Command(pid(0, QUERY), EN_KILLFOCUS as u16));
    assert!(!app.panes[0].nav.fast_find);
    assert_eq!(unsafe { GetFocus() }, app.panes[1].list);
    assert_eq!(ui::focused_row(h), Some(3));
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn ctrl_left_right_resize_and_windows_selection_preference() {
    let (mut app, root) = fixture();
    let h = app.panes[0].list;
    for (key, split) in [
        (VK_LEFT, 45),
        (VK_RIGHT, 50),
        (VK_RIGHT, 55),
        (VK_NUMPAD5, 50),
    ] {
        assert!(press_with(&mut app, key, &[VK_CONTROL], false));
        assert_eq!(app.split, split);
    }
    app.commander = false;
    navigation::install(h, false);
    assert!(!press(&mut app, VK_DOWN));
    assert_eq!(ui::chosen(h), Some(1));
    assert!(!press(&mut app, VK_DOWN));
    assert_eq!(app.paths(0).unwrap(), [root.join("A1.pdf")]);
    ui::set_state(h, -1, LVIS_SELECTED, 0);
    assert_eq!(app.action_count(0), 0);
    assert!(app.action_paths(0).unwrap().is_empty());
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
