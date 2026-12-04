use super::*;

// The confirmation belongs to the worker thread. Keep dispatching on its
// owner's thread, as the workspace message loop does during a real deletion.
fn pump_messages() {
    let mut msg = MSG::default();
    unsafe {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[test]
fn shift_delete_requires_an_explicit_choice_for_the_focused_selection() {
    let _apartment = shell::initialize().unwrap();
    let root = temp_root("permanent-delete");
    let left = root.join("left");
    let right = root.join("right");
    let folder = right.join("Build");
    for pane in [&left, &right] {
        fs::create_dir_all(pane.join("Build").join("nested")).unwrap();
        fs::write(pane.join("Build").join("nested").join("output"), b"result").unwrap();
    }
    let mut app = test_workspace();
    app.open_folder(0, left.clone(), false, None);
    app.open_folder(1, right, false, None);
    finish_scans(&mut app);
    for key in [Some(VK_RETURN), Some(VK_ESCAPE), None] {
        let list = app.panes[1].list;
        ui::focus(list);
        ui::select(list, 1);
        assert!(press_with(&mut app, VK_DELETE, &[VK_SHIFT], false));
        let owner = app.deletion.as_ref().expect("delete job").window.hwnd;
        let start = Instant::now();
        let dialog = loop {
            pump_messages();
            let popup = unsafe { GetWindow(owner, GW_ENABLEDPOPUP) };
            if !popup.is_null() && popup != owner && unsafe { IsWindowVisible(popup) } != 0 {
                break popup;
            }
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "missing confirmation"
            );
            thread::sleep(Duration::from_millis(2));
        };
        let cancel = unsafe { GetDlgItem(dialog, 101) };
        let remove = unsafe { GetDlgItem(dialog, 102) };
        assert_eq!(ui::value(cancel), "Cancel");
        assert_eq!(ui::value(remove), "Permanently delete");
        assert_eq!(ui::send(dialog, DM_GETDEFID, 0, 0) as u16, 101);
        let body = ui::value(unsafe { GetDlgItem(dialog, 202) });
        let body = body.to_string_lossy();
        assert!(body.contains(folder.to_str().unwrap()));
        assert!(body.contains("Recycle Bin"));
        assert!(!body.contains(left.to_str().unwrap()));
        assert_eq!(fs::read(folder.join("nested/output")).unwrap(), b"result");
        unsafe {
            if let Some(key) = key {
                PostMessageW(cancel, WM_KEYDOWN, usize::from(key), 1);
            } else {
                PostMessageW(remove, BM_CLICK, 0, 0);
            }
        }
        while app.deletion.is_some() {
            pump_messages();
            app.poll_deletion();
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "delete job timed out"
            );
            thread::sleep(Duration::from_millis(2));
        }
        finish_scans(&mut app);
        assert_eq!(folder.exists(), key.is_some());
    }
    assert_eq!(
        fs::read(left.join("Build/nested/output")).unwrap(),
        b"result"
    );
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
