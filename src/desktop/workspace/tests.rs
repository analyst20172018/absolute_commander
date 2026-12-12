use super::super::keyboard_tests::{close_test_workspace, finish_scans, temp_root, test_workspace};
use super::*;
use std::fs;

#[test]
fn modified_buttons_perform_the_advertised_command() {
    assert_eq!(key_action(0, 5), (TRANSFER_MOVE, "F6 Move"));
    assert_eq!(key_action(1, 5), (RENAME, "F6 Rename"));
    assert_eq!(key_action(2, 0), (CHOOSE_LEFT_DRIVE, "F1 Left drive"));
    assert_eq!(key_action(2, 1), (CHOOSE_RIGHT_DRIVE, "F2 Right drive"));
    assert_eq!(key_action(3, 5), (CYCLE, "F6 Transfers"));
}

// Each test uses a real SQLite file in its own fixture, never the Windows profile.
fn save_sample(root: &Path) -> [PathBuf; 2] {
    let left = root.join("Átadás");
    let right = root.join("Source");
    for folder in [&left, &right] {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("rajz ő.txt"), b"one").unwrap();
    }

    let mut app = test_workspace();
    app.preferences.db = Some(root.join("workspace.sqlite3"));
    app.start_workspace([right.clone(), left.clone()].into_iter());
    finish_scans(&mut app);
    for pane in &app.panes {
        ui::select(pane.list, 1);
    }
    // Saving a swapped workspace must use visual sides, including the active side.
    app.activate(1);
    app.handle(Input::Command(SWAP_PANES, 0));
    app.set_split(65);
    app.panes[1].sort = SortKey::Size;
    app.panes[1].descending = true;
    app.panes[1].columns = 2;
    app.panes[0].sort = SortKey::Modified;
    app.panes[0].columns = 1;
    app.commander = false;
    let prefs = &mut app.preferences;
    prefs.dark = true;
    prefs.blue = true;
    prefs.compact = false;
    prefs.mono = true;
    prefs.hide_bar = true;
    prefs.text = 18;
    app.save_workspace();
    close_test_workspace(app);
    [left, right]
}

fn reopen(root: &Path) -> App {
    let mut app = test_workspace();
    let path = root.join("workspace.sqlite3");
    assert!(path.is_file());
    app.load_workspace(&open_store(&path).unwrap()).unwrap();
    app.preferences.db = Some(path);
    app
}

#[test]
fn ordinary_launch_restores_visual_sides_options_and_cursors_by_path() {
    let root = temp_root("workspace-restore");
    let folders = save_sample(&root);
    // A larger file now sorts ahead of the saved left cursor.
    fs::write(folders[0].join("new.txt"), b"larger").unwrap();
    let mut app = reopen(&root);
    app.start_workspace(std::iter::empty());
    finish_scans(&mut app);
    assert_eq!(app.pair(), folders);
    assert_eq!(app.active, 1);
    assert_eq!(app.split, 65);
    assert!(!app.commander);
    let prefs = &app.preferences;
    assert!(prefs.remember && prefs.dark && prefs.blue && prefs.mono && prefs.hide_bar);
    assert!(!prefs.compact);
    assert_eq!(prefs.text, 18);
    assert_eq!(
        prefs.pairs,
        [Pair {
            paths: folders,
            pinned: false,
            uses: 1
        }]
    );
    let [left, right] = &app.panes;
    assert_eq!(
        (left.sort, left.descending, left.columns),
        (SortKey::Size, true, 2)
    );
    assert_eq!(
        (right.sort, right.descending, right.columns),
        (SortKey::Modified, false, 1)
    );
    assert_eq!(ui::focused_row(left.list), Some(2));
    assert_eq!(ui::focused_row(right.list), Some(1));
    assert!(app.paths(0).unwrap().is_empty() && app.paths(1).unwrap().is_empty());
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn explicit_startup_paths_override_saved_locations_and_cursors() {
    let root = temp_root("workspace-args");
    let [left, right] = save_sample(&root);
    for args in [vec![left.clone()], vec![right, left]] {
        let mut app = reopen(&root);
        let expected = [args[0].clone(), args.last().unwrap().clone()];
        app.start_workspace(args.into_iter());
        finish_scans(&mut app);
        assert_eq!(app.pair(), expected);
        assert_eq!(app.active, 0);
        assert_eq!(app.split, 65);
        for pane in &app.panes {
            assert_eq!(ui::focused_row(pane.list), Some(0));
            assert_eq!(pane.sort, SortKey::Name);
        }
        close_test_workspace(app);
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn disabling_restore_forgets_locations_cursors_and_unpinned_pairs_on_save() {
    let root = temp_root("workspace-forget");
    let [left, right] = save_sample(&root);
    let pinned = Pair {
        paths: [right, left],
        pinned: true,
        uses: 2,
    };
    let mut app = reopen(&root);
    app.start_workspace(std::iter::empty());
    finish_scans(&mut app);
    app.preferences.pairs.push(pinned.clone());
    assert!(app.workspace_command(REMEMBER, 0));
    app.save_workspace();
    close_test_workspace(app);

    let app = reopen(&root);
    let prefs = &app.preferences;
    assert!(!prefs.remember);
    assert_eq!(prefs.pairs, [pinned]);
    assert!(prefs.dark && prefs.mono && prefs.hide_bar);
    for saved in &prefs.last {
        assert!(saved.path.as_os_str().is_empty());
        assert!(saved.cursor.is_none());
    }
    close_test_workspace(app);
    fs::remove_dir_all(root).unwrap();
}
