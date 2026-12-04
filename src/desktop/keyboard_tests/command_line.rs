use super::*;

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
