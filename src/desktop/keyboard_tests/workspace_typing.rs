use super::*;

fn character(app: &mut App, source: HWND, unit: u16, modifiers: &[u16]) -> bool {
    let mut keys = [0; 256];
    for &modifier in modifiers {
        keys[usize::from(modifier)] = 0x80;
    }
    assert_ne!(unsafe { SetKeyboardState(keys.as_ptr()) }, 0);
    app.route_message(&MSG {
        hwnd: source,
        message: WM_CHAR,
        wParam: usize::from(unit),
        lParam: 1,
        ..Default::default()
    })
}

#[test]
fn workspace_typing_respects_native_actions_and_queued_characters() {
    let mut app = test_workspace();
    let list = app.panes[1].list;
    let button = app.panes[0].up;
    for source in [button, list] {
        ui::focus(source);
        for modifiers in [&[][..], &[VK_CONTROL][..]] {
            assert!(!character(&mut app, source, VK_SPACE, modifiers));
            assert_eq!(unsafe { GetFocus() }, source);
        }
    }
    ui::focus(button);
    assert!(character(&mut app, button, 0x20ac, &[VK_CONTROL, VK_MENU]));
    assert_eq!(unsafe { GetFocus() }, app.command_edit);
    assert_eq!(ui::value(app.command_edit), OsStr::new("€"));

    // Both halves of a supplementary character can already target the old list.
    ui::focus(list);
    for unit in "🌲".encode_utf16() {
        assert!(character(&mut app, list, unit, &[]));
    }
    assert_eq!(ui::value(app.command_edit), OsStr::new("€🌲"));

    // A translated character still addressed to the list must respect a
    // subsequent navigation shortcut that placed the user in the path editor.
    let path = app.panes[1].path_edit;
    ui::focus(path);
    assert!(!character(&mut app, list, b'x'.into(), &[]));
    assert_eq!(unsafe { GetFocus() }, path);
    assert_eq!(ui::value(app.command_edit), OsStr::new("€🌲"));
    close_test_workspace(app);
}
