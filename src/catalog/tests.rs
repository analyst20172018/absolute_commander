use super::*;
use std::fs;
use std::sync::atomic::AtomicUsize;
use std::time::{Duration, Instant};

struct Fixture(PathBuf);

impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "absolute-catalog-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        Self(root)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait(catalog: &mut Catalog) {
    let start = Instant::now();
    while catalog.loading() {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "catalog timed out"
        );
        catalog.poll();
        thread::sleep(Duration::from_millis(2));
    }
}

fn get_row(catalog: &mut Catalog, index: usize) -> Entry {
    let start = Instant::now();
    loop {
        catalog.poll();
        if let Some(row) = catalog.row(index) {
            return row.clone();
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "page {index} timed out"
        );
        thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn prefix_wraps_in_sort_order_and_masks_use_literal_brackets() {
    let fixture = Fixture::new();
    fs::create_dir(fixture.0.join("folder.pdf")).unwrap();
    for file in ["A[1].pdf", "A[2].PDF", "Beta.txt"] {
        fs::write(fixture.0.join(file), b"abc").unwrap();
    }
    let mut db = Catalog::new().unwrap();
    db.start(fixture.0.clone(), None, SortKey::Name, false);
    wait(&mut db);
    let find = |prefix, start, back| db.find_prefix(prefix, start, back).recv().unwrap().unwrap();
    assert_eq!(find("a[", 0, false), Some(1));
    assert_eq!(find("A[", 2, false), Some(2));
    assert_eq!(find("a[", 3, false), Some(1));
    assert_eq!(find("a[", 0, true), Some(2));
    assert_eq!(find("?", 0, true), None);
    assert_eq!(db.matching_files("*.PDF").unwrap(), [1, 2]);
    assert_eq!(db.matching_files("a[?].pdf").unwrap(), [1, 2]);
    assert_eq!(db.matching_files("A[1]*").unwrap(), [1]);
    assert_eq!(
        db.selected_totals(vec![(0, 1), (3, 3)])
            .recv()
            .unwrap()
            .unwrap(),
        (6, 1)
    );
}

#[test]
fn hidden_folders_are_listed_browsable_and_searched() {
    use crate::winui::wide;
    use windows::Win32::Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, SetFileAttributesW};
    use windows::core::PCWSTR;

    let fixture = Fixture::new();
    let folder = fixture.0.join("AppData");
    fs::create_dir(&folder).unwrap();
    let child = folder.join("settings.txt");
    fs::write(&child, []).unwrap();
    unsafe {
        SetFileAttributesW(PCWSTR(wide(&folder).as_ptr()), FILE_ATTRIBUTE_HIDDEN).unwrap();
    }

    let mut catalog = Catalog::new().unwrap();
    catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    wait(&mut catalog);
    assert_eq!(catalog.len(), 1, "{:?}", catalog.error());
    let row = catalog.entry_for_action(0).unwrap().unwrap();
    assert_eq!(row.path, folder);
    assert!(row.is_dir);
    assert!(!row.is_reparse);

    for (root, query) in [
        (row.path, None),
        (fixture.0.clone(), Some("settings".into())),
    ] {
        catalog.start(root, query, SortKey::Name, false);
        wait(&mut catalog);
        assert_eq!(catalog.len(), 1, "{:?}", catalog.error());
        assert_eq!(get_row(&mut catalog, 0).path, child);
    }
}

#[test]
fn metadata_sort_and_frozen_path_identity() {
    let fixture = Fixture::new();
    let root = &fixture.0;
    fs::create_dir(root.join("folder")).unwrap();
    fs::write(root.join("Beta.bin"), b"B").unwrap();
    fs::write(root.join("alpha.txt"), b"three").unwrap();
    let known = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
    fs::OpenOptions::new()
        .write(true)
        .open(root.join("alpha.txt"))
        .unwrap()
        .set_modified(known)
        .unwrap();
    let mut catalog = Catalog::new().unwrap();
    for (sort, descending, expected) in [
        (SortKey::Name, false, "alpha.txt"),
        (SortKey::Name, true, "Beta.bin"),
        (SortKey::Size, false, "Beta.bin"),
        (SortKey::Size, true, "alpha.txt"),
        (SortKey::Modified, false, "alpha.txt"),
    ] {
        catalog.start(root.clone(), None, sort, descending);
        wait(&mut catalog);
        assert_eq!(catalog.error(), None);
        assert_eq!(catalog.len(), 3);
        assert!(get_row(&mut catalog, 0).is_dir);
        assert_eq!(get_row(&mut catalog, 1).name, expected);
        let index = catalog.index_of(&root.join("alpha.txt")).unwrap();
        let alpha = get_row(&mut catalog, index);
        assert_eq!(alpha.modified, Some(known));
        assert_eq!(alpha.size, 5);
        assert!(!alpha.is_reparse);
        assert!(catalog.row(3).is_none());
    }
}

#[test]
fn discontiguous_selection_can_include_uncached_pages() {
    let fixture = Fixture::new();
    for n in 0..340 {
        fs::write(fixture.0.join(format!("{n:04}.pdf")), []).unwrap();
    }
    let mut catalog = Catalog::new().unwrap();
    catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    wait(&mut catalog);
    assert_eq!(catalog.len(), 340, "{:?}", catalog.error());
    for index in [339, 127, 128, 255, 256] {
        assert_eq!(
            get_row(&mut catalog, index).name,
            OsString::from(format!("{index:04}.pdf"))
        );
    }
    let paths = catalog
        .paths_for_ranges(&[
            (330, usize::MAX),
            (126, 128),
            (125, 127),
            (400, 402),
            (10, 9),
        ])
        .unwrap();
    assert_eq!(paths.len(), 14);
    assert_eq!(paths[0], fixture.0.join("0125.pdf"));
    assert_eq!(paths[13], fixture.0.join("0339.pdf"));
    assert_eq!(
        catalog.paths_for_ranges(&[(0, usize::MAX)]).unwrap().len(),
        340
    );
}

#[test]
fn opening_a_row_resolves_its_final_entry_before_the_page_is_painted() {
    let fixture = Fixture::new();
    for n in 0..=PAGE {
        fs::create_dir(fixture.0.join(format!("{n:04}"))).unwrap();
    }
    let mut catalog = Catalog::new().unwrap();
    catalog.start(fixture.0.clone(), None, SortKey::Name, true);
    assert!(catalog.entry_for_action(0).unwrap().is_none());
    wait(&mut catalog);
    assert_eq!(catalog.len(), PAGE + 1);
    assert!(catalog.row(PAGE).is_none());
    let entry = catalog.entry_for_action(PAGE).unwrap().unwrap();
    assert_eq!(entry.path, fixture.0.join("0000"));
    assert!(entry.is_dir);
    assert!(catalog.entry_for_action(PAGE + 1).unwrap().is_none());
}

#[test]
fn recursive_search_preserves_duplicate_names_and_discards_stale_results() {
    let fixture = Fixture::new();
    for dirname in ["Atlas", "Orion"] {
        let dir = fixture.0.join(dirname);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("Signed.PDF"), b"dummy").unwrap();
    }
    let mut catalog = Catalog::new().unwrap();
    for _ in 0..15 {
        catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    }
    catalog.start(
        fixture.0.clone(),
        Some("SiGNed".into()),
        SortKey::Name,
        false,
    );
    wait(&mut catalog);
    assert_eq!(catalog.len(), 2, "{:?}", catalog.error());
    let paths = catalog.paths_for_ranges(&[(0, 1)]).unwrap();
    assert_ne!(paths[0].parent(), paths[1].parent());
    for (i, p) in paths.iter().enumerate() {
        assert_eq!(catalog.index_of(p), Some(i));
    }
    catalog.start(fixture.0.join("missing"), None, SortKey::Name, false);
    wait(&mut catalog);
    assert!(catalog.is_empty());
    assert!(catalog.error().unwrap().contains("missing"));
}

#[test]
fn paths_require_local_absolute_names_and_guard_missing_ancestors() {
    let fixture = Fixture::new();
    assert!(validate_local(&fixture.0.join("new").join("future.txt")).is_ok());
    assert!(roots().iter().any(|root| fixture.0.starts_with(root)));
    fs::write(fixture.0.join("ordinary"), []).unwrap();
    assert!(validate_local(&fixture.0.join("ordinary").join("child")).is_err());
    for path in [
        r"relative.txt",
        r"C:relative.txt",
        r"\\server\share\folder",
        r"\\?\UNC\server\share",
        r"\\.\PhysicalDrive0",
        r"C:\A\..\B",
        r"C:\A\nul.pdf",
        r"C:\A\doc:stream",
    ] {
        assert!(validate_local(Path::new(path)).is_err(), "{path}");
    }
}

#[test]
fn recursive_search_skips_directory_junctions() {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let fixture = Fixture::new();
    let root = fixture.0.join("root");
    let outside = fixture.0.join("outside");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("needle-secret.txt"), b"external").unwrap();
    let junction = root.join("needle-junction");
    // PowerShell's native junction operation needs no symlink privilege; pass paths as data.
    let created = Command::new("powershell.exe").args(["-NoProfile","-NonInteractive","-Command",
        "$ErrorActionPreference='Stop'; New-Item -ItemType Junction -Path $env:AC_CATALOG_LINK -Target $env:AC_CATALOG_TARGET | Out-Null"])
        .env("AC_CATALOG_LINK",&junction).env("AC_CATALOG_TARGET",&outside).creation_flags(0x08000000).output().unwrap();
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    assert!(validate_local(&junction.join("needle-secret.txt")).is_err());
    let mut catalog = Catalog::new().unwrap();
    catalog.start(root, Some("needle".into()), SortKey::Name, false);
    wait(&mut catalog);
    assert_eq!(catalog.error(), None);
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog.omitted(), 1);
    let row = get_row(&mut catalog, 0);
    assert_eq!(row.path, junction);
    assert!(row.is_reparse);
    fs::remove_dir(junction).unwrap();
}

#[test]
fn lossless_windows_name_roundtrip() {
    use std::os::windows::ffi::OsStringExt;
    let name = OsString::from_wide(&[0x41, 0xD800, 0x42, 0xDFFF]);
    assert_eq!(local::decode(&local::encode(&name)), name);
}

#[test]
fn access_belongs_to_the_current_successful_scan() {
    let fixture = Fixture::new();
    let expected = browse_access(&fixture.0).unwrap();
    let mut catalog = Catalog::new().unwrap();
    assert_eq!(catalog.access(), None);
    catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    wait(&mut catalog);
    assert_eq!(catalog.access(), Some(expected));

    catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    catalog.start(fixture.0.join("absent"), None, SortKey::Name, false);
    assert_eq!(catalog.access(), None);
    wait(&mut catalog);
    assert!(catalog.error().is_some());
    assert_eq!(catalog.access(), None);
}

#[test]
#[ignore = "set AC_TEST_FAT32_FOLDER to a small existing directory on ordinary FAT32 media"]
fn mounted_fat32_root_lists_and_existing_folder_searches_without_writes() {
    check_mounted_folder("AC_TEST_FAT32_FOLDER", BrowseAccess::BrowseOnly);
}

#[test]
#[ignore = "set AC_TEST_PROVIDER_FOLDER to a small existing folder on a mounted Drive for desktop volume"]
fn mounted_provider_root_and_search_offer_file_operations() {
    check_mounted_folder("AC_TEST_PROVIDER_FOLDER", BrowseAccess::FileOperations);
}

fn check_mounted_folder(variable: &str, expected: BrowseAccess) {
    let path = PathBuf::from(std::env::var_os(variable).expect(variable));
    let root = path.ancestors().last().unwrap();
    assert_ne!(
        root, path,
        "choose a small folder rather than searching an entire drive"
    );
    assert_eq!(browse_access(root).ok(), Some(expected));
    assert!(roots().iter().any(|r| r == root));
    let mut catalog = Catalog::new().unwrap();
    catalog.start(root.to_owned(), None, SortKey::Name, false);
    wait(&mut catalog);
    assert!(catalog.error().is_none());
    assert_eq!(catalog.access(), Some(expected));
    catalog.start(
        path,
        Some("ac-read-only-probe".into()),
        SortKey::Name,
        false,
    );
    wait(&mut catalog);
    assert!(catalog.error().is_none());
    assert_eq!(catalog.access(), Some(expected));
}

#[test]
fn refresh_restores_surviving_selected_paths_as_distinct_sorted_ranks() {
    let fixture = Fixture::new();
    for name in ["Alpha", "Beta", "Delta", "Gamma"] {
        fs::write(fixture.0.join(name), []).unwrap();
    }
    let mut catalog = Catalog::new().unwrap();
    catalog.start(fixture.0.clone(), None, SortKey::Name, false);
    wait(&mut catalog);
    // Alpha, Delta and Gamma are selected. Beta is not.
    let mut selected = catalog.paths_for_ranges(&[(0, 0), (2, 3)]).unwrap();
    selected.push(fixture.0.join("Delta"));
    fs::remove_file(fixture.0.join("Gamma")).unwrap();
    fs::write(fixture.0.join("Zeta"), []).unwrap();
    catalog.start(fixture.0.clone(), None, SortKey::Name, true);
    assert!(catalog.indices_for_paths(selected.clone()).is_empty());
    wait(&mut catalog);
    // New descending order: Zeta, Delta, Beta, Alpha.
    assert_eq!(catalog.indices_for_paths(selected), vec![1, 3]);
}

#[test]
fn early_rows_are_a_bounded_preview_and_final_rows_follow_the_requested_order() {
    let fixture = Fixture::new();
    for n in 0..(PAGE + 12) {
        fs::write(fixture.0.join(format!("{n:04}.txt")), []).unwrap();
    }
    let mut snapshot = Snapshot::new().unwrap();
    let samples = std::cell::RefCell::new(Vec::new());
    let (count, _) = snapshot
        .scan(
            local::FolderCursor::new(&fixture.0).unwrap(),
            None,
            SortKey::Name,
            true,
            || false,
            |rows| samples.borrow_mut().push(rows.len()),
        )
        .unwrap();
    assert_eq!(&*samples.borrow(), &[1, PAGE]);
    assert_eq!(count, PAGE + 12);
    assert_eq!(snapshot.page(0, 1).unwrap()[0].name, "0139.txt");
}
