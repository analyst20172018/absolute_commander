use super::*;

fn type_text(app: &mut App, text: &str) {
    assert_ne!(unsafe { SetKeyboardState([0; 256].as_ptr()) }, 0);
    for unit in text.encode_utf16() {
        let message = MSG {
            hwnd: unsafe { GetFocus() },
            message: WM_CHAR,
            wParam: usize::from(unit),
            lParam: 1,
            ..Default::default()
        };
        if !app.route_message(&message) {
            unsafe { DispatchMessageW(&message) };
        }
    }
}

#[test]
fn typing_from_either_list_enters_the_command_at_the_caret() {
    let mut app = test_workspace();
    for (p, typed) in [(0, "Get-Date"), (1, "$árvíz")] {
        ui::text(app.command_edit, "echo OLD!");
        ui::send(app.command_edit, EM_SETSEL, 5, 8);
        ui::focus(app.panes[p].list);
        type_text(&mut app, typed);
        assert_eq!(unsafe { GetFocus() }, app.command_edit);
        assert_eq!(app.active, p);
        assert_eq!(
            ui::value(app.command_edit),
            OsString::from(format!("echo {typed}!"))
        );
    }

    let draft = ui::value(app.command_edit);
    for edit in [app.panes[0].path_edit, app.panes[1].query_edit] {
        ui::focus(edit);
        ui::text(edit, "");
        type_text(&mut app, "drawing");
        assert_eq!(unsafe { GetFocus() }, edit);
        assert_eq!(ui::value(edit), OsStr::new("drawing"));
        assert_eq!(ui::value(app.command_edit), draft);
    }
    close_test_workspace(app);
}

#[test]
fn matching_command_history_can_be_chosen_edited_or_dismissed() {
    let mut app = test_workspace();
    ui::place(app.hwnd, 0, 0, 1120, 600);
    app.handle(Input::Size);
    for command in ["Get-Date -Format d", "Get-Location", "Get-Date -Format o"] {
        app.command_history.record(OsStr::new(command)).unwrap();
    }
    let list = app.history_list;
    let shown = || unsafe { GetWindowLongW(list, GWL_STYLE) as u32 & WS_VISIBLE != 0 };
    let change = |app: &mut App, text: &str| {
        ui::text(app.command_edit, text);
        // The hidden STATIC test parent does not forward EN_CHANGE.
        app.handle(Input::Command(COMMAND_EDIT, EN_CHANGE as u16));
    };
    ui::focus(app.command_edit);
    change(&mut app, "get-d");
    assert!(shown());
    assert_eq!(ui::send(list, LB_GETCOUNT, 0, 0), 2);
    assert_eq!(ui::send(list, LB_GETCURSEL, 0, 0), -1);
    assert!(press(&mut app, VK_DOWN));
    assert_eq!(ui::send(list, LB_GETCURSEL, 0, 0), 0);
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    assert_eq!(ui::value(app.command_edit), OsStr::new("get-d"));
    assert!(press(&mut app, VK_RETURN));
    app.handle(Input::Command(COMMAND_EDIT, EN_CHANGE as u16));
    assert_eq!(
        ui::value(app.command_edit),
        OsStr::new("Get-Date -Format o")
    );
    assert!(!shown());
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    type_text(&mut app, " | Out-Host");
    assert_eq!(
        ui::value(app.command_edit),
        OsStr::new("Get-Date -Format o | Out-Host")
    );

    change(&mut app, "Get-Date");
    assert!(press(&mut app, VK_DOWN));
    assert!(press(&mut app, VK_DOWN));
    assert_eq!(ui::send(list, LB_GETCURSEL, 0, 0), 1);
    assert!(press(&mut app, VK_ESCAPE));
    assert!(!shown());
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    assert_eq!(ui::value(app.command_edit), OsStr::new("Get-Date"));
    assert!(press(&mut app, VK_ESCAPE));
    assert_eq!(unsafe { GetFocus() }, app.panes[app.active].list);

    ui::focus(app.command_edit);
    for unmatched in ["Get-Unknown", ""] {
        change(&mut app, "Get-");
        assert!(shown());
        change(&mut app, unmatched);
        assert!(!shown());
    }
    change(&mut app, "get-d");
    ui::focus(list);
    app.handle(Input::Command(COMMAND_EDIT, EN_KILLFOCUS as u16));
    ui::send(list, LB_SETCURSEL, 1, 0);
    app.handle(Input::Command(COMMAND_HISTORY_LIST, LBN_SELCHANGE as u16));
    assert_eq!(
        ui::value(app.command_edit),
        OsStr::new("Get-Date -Format d")
    );
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    assert!(!shown());
    close_test_workspace(app);
}

#[test]
fn insert_the_focused_search_match_into_an_existing_command() {
    let root = temp_root("command-name");
    let folder = root.join("nested");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("O'Brien’s $notes.txt"), b"").unwrap();

    let mut app = test_workspace();
    app.open_folder(1, root.clone(), false, None);
    ui::text(app.panes[1].query_edit, "notes");
    app.handle(Input::Command(pid(1, FIND), 0));
    finish_scans(&mut app);
    let list = app.panes[1].list;
    assert_eq!(ui::focused_row(list), Some(0));
    assert_eq!(ui::chosen(list), None);
    ui::focus(list);
    assert!(press_with(&mut app, b'P'.into(), &[VK_MENU], false));
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    ui::text(app.command_edit, "Get-Item OLD | Out-Host");
    ui::send(app.command_edit, EM_SETSEL, 9, 12);
    assert!(press(&mut app, VK_ESCAPE));
    assert_eq!(unsafe { GetFocus() }, list);
    assert!(press_with(&mut app, VK_RETURN, &[VK_CONTROL], false));
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    let expected = OsStr::new(r"Get-Item 'nested\O''Brien’’s $notes.txt' | Out-Host");
    assert_eq!(ui::value(app.command_edit), expected);
    assert!(press_with(&mut app, VK_RETURN, &[VK_CONTROL], true));
    assert_eq!(ui::value(app.command_edit), expected);
    assert_eq!(app.panes[1].root, root);
    assert_eq!(app.panes[1].query.as_deref(), Some("notes"));

    // Text editing and clipboard shortcuts belong to the native edit control.
    assert!(press_with(&mut app, b'A'.into(), &[VK_CONTROL], false));
    for &key in b"CXV" {
        assert!(!press_with(&mut app, key.into(), &[VK_CONTROL], false));
    }
    assert!(!press_with(&mut app, VK_DELETE, &[VK_SHIFT], false));
    assert!(app.deletion.is_none() && app.transfers.is_empty());

    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn folder_shortcuts_follow_the_visual_sides_and_the_active_pane() {
    let root = temp_root("command-folders");
    let east = root.join("east");
    fs::create_dir_all(&east).unwrap();
    let mut app = test_workspace();
    app.open_folder(0, root.clone(), false, None);
    app.open_folder(1, east.clone(), false, None);
    finish_scans(&mut app);
    ui::focus(app.panes[1].list);
    assert!(press_with(&mut app, b'U'.into(), &[VK_CONTROL], false));
    assert_eq!((app.left_pane, app.active), (1, 0));

    for (scan, modifiers, expected) in [
        (0x1a, &[VK_CONTROL][..], &east),
        (0x1b, &[VK_CONTROL][..], &root),
        (0x1a, &[VK_CONTROL, VK_SHIFT][..], &root),
        (0x1b, &[VK_CONTROL, VK_SHIFT][..], &east),
    ] {
        ui::text(app.command_edit, "");
        assert!(press_scan_code(&mut app, VK_OEM_1, scan, modifiers, false));
        assert_eq!(unsafe { GetFocus() }, app.command_edit);
        assert_eq!(
            ui::value(app.command_edit),
            OsString::from(format!("'{}'", expected.display()))
        );
    }
    ui::text(app.command_edit, "   ");
    app.handle(Input::Command(COMMAND_EDIT, EN_CHANGE as u16));
    assert_eq!(unsafe { IsWindowEnabled(app.run_command) }, 0);
    assert!(press(&mut app, VK_RETURN));
    assert_eq!(ui::value(app.command_edit), OsStr::new("   "));

    ui::text(app.command_edit, "Get-Location");
    app.handle(Input::Command(COMMAND_EDIT, EN_CHANGE as u16));
    assert_ne!(unsafe { IsWindowEnabled(app.run_command) }, 0);
    assert!(press_with(&mut app, VK_RETURN, &[], true));
    assert_eq!(ui::value(app.command_edit), OsStr::new("Get-Location"));
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
