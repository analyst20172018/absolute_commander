use super::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

struct Fixture {
    root: PathBuf,
}
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("absolute-transfer-test-{}", unique()));
        for dir in ["source", "Atlas/Delivery", "Orion/Delivery", "records"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        Self { root }
    }
    fn engine(&self) -> Engine {
        Engine::with_store(Some(self.root.join("records")))
    }
    fn src(&self, name: &str) -> PathBuf {
        self.root.join("source").join(name)
    }
    fn dst(&self) -> PathBuf {
        self.root.join("Atlas/Delivery")
    }
    fn write(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.src(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
fn settled(
    e: &Engine,
    job: u64,
    desired: impl Fn(&Summary) -> bool,
) -> (Summary, BTreeMap<u64, ItemRecord>) {
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut last = None;
    let mut records = BTreeMap::new();
    loop {
        for event in e.drain() {
            match event {
                Event::Item(i) if i.job == job => {
                    records.insert(i.id, i);
                }
                Event::Summary(s) if s.job == job => last = Some(s),
                _ => {}
            }
        }
        if last.as_ref().is_some_and(&desired) {
            return (last.unwrap(), records);
        }
        assert!(
            Instant::now() < deadline,
            "timed out: {last:?}, {records:?}"
        );
        thread::sleep(Duration::from_millis(5));
    }
}
#[test]
fn keep_both_preview_is_advisory_and_actual_name_is_reported() {
    let f = Fixture::new();
    let e = f.engine();
    let source = f.write("west.rev.pdf", b"new revision");
    fs::write(f.dst().join("west.rev.pdf"), b"signed").unwrap();
    fs::write(f.dst().join("west.rev (2).pdf"), b"older").unwrap();
    let job = e.start(Action::Copy, vec![source], f.dst());
    let (_, items) = settled(&e, job, |s| s.conflicts == 1);
    let Some(Decision::NameConflict(conflict)) = &items[&1].decision else {
        panic!("no comparison");
    };
    let reserved_by_another_user = f.dst().join("west.rev (3).pdf");
    assert_eq!(conflict.suggested.as_ref(), Some(&reserved_by_another_user));
    fs::write(&reserved_by_another_user, b"concurrent").unwrap();
    e.resolve(job, 1, Choice::KeepBoth);
    let (_, rows) = settled(&e, job, |s| s.completed == 1);
    let actual = f.dst().join("west.rev (4).pdf");
    assert_eq!(rows[&1].destination, actual);
    assert_eq!(fs::read(actual).unwrap(), b"new revision");
    assert_eq!(fs::read(reserved_by_another_user).unwrap(), b"concurrent");
    assert_eq!(fs::read(f.dst().join("west.rev.pdf")).unwrap(), b"signed");
}

#[test]
fn final_receipt_follows_all_row_pages_without_blocking_other_jobs() {
    let outbox = Outbox::default();
    for id in 1..=513 {
        outbox.post(Event::Item(ItemRecord {
            job: 1,
            id,
            revision: 1,
            source: "source".into(),
            destination: "arrival".into(),
            state: State::Copied,
            detail: String::new(),
            decision: None,
        }));
    }
    for job in 1..=2 {
        outbox.post(Event::Summary(Summary {
            job,
            action: Action::Copy,
            destination: "folder".into(),
            total: 513,
            queued: 0,
            working: 0,
            completed: 513,
            conflicts: 0,
            skipped: 0,
            unfinished: 0,
            original_remains: 0,
            inspection: 0,
            file_progress: None,
        }));
    }
    let first = outbox.drain();
    assert_eq!(first.len(), 513);
    assert!(matches!(first.last(), Some(Event::Summary(s)) if s.job == 2));
    let last = outbox.drain();
    assert!(
        matches!(last.as_slice(), [Event::Item(item), Event::Summary(s)] if item.id == 513 && s.job == 1)
    );
}

#[test]
fn atlas_preserves_signed_file_and_other_delivery() {
    let f = Fixture::new();
    let e = f.engine();
    let names: Vec<_> = (1..=12).map(|i| format!("A{i:02}.pdf")).collect();
    let sources = names.iter().map(|n| f.write(n, n.as_bytes())).collect();
    fs::write(f.dst().join("A12.pdf"), b"signed").unwrap();
    let decoy = f.root.join("Orion/Delivery/A12.pdf");
    fs::write(&decoy, b"other project").unwrap();
    // Sharing violations make precisely the last three files unavailable without requiring
    // an operator to physically disconnect a drive. This exercises the real retry scheduler.
    use std::os::windows::fs::OpenOptionsExt;
    let locks: Vec<_> = names[9..]
        .iter()
        .map(|n| {
            fs::OpenOptions::new()
                .write(true)
                .share_mode(FILE_SHARE_READ)
                .open(f.src(n))
                .unwrap()
        })
        .collect();
    let j = e.start(Action::Copy, sources, f.dst());
    settled(&e, j, |s| s.completed == 9 && s.unfinished == 3);
    drop(locks);
    e.retry(j);
    let (_, items) = settled(&e, j, |s| s.completed == 11 && s.conflicts == 1);
    let c = items
        .values()
        .find(|r| r.state == State::NeedsDecision)
        .unwrap();
    e.resolve_at(j, c.id, c.revision, Choice::KeepBoth);
    settled(&e, j, |s| s.completed == 12);
    assert_eq!(fs::read_dir(f.dst()).unwrap().count(), 13);
    for n in names {
        assert_eq!(fs::read(f.src(&n)).unwrap(), n.as_bytes());
    }
    assert_eq!(fs::read(f.dst().join("A12.pdf")).unwrap(), b"signed");
    let names: Vec<_> = fs::read_dir(f.dst())
        .unwrap()
        .map(|f| f.unwrap().file_name())
        .collect();
    assert!(
        f.dst().join("A12 (2).pdf").exists(),
        "published names: {names:?}"
    );
    assert_eq!(fs::read(f.dst().join("A12 (2).pdf")).unwrap(), b"A12.pdf");
    assert_eq!(fs::read(decoy).unwrap(), b"other project");
}
#[test]
fn interrupted_replacement_survives_restart_and_a_new_occupant() {
    let f = Fixture::new();
    let target = f.dst().join("signed.pdf");
    fs::write(&target, b"previous").unwrap();
    fs::write(f.dst().join("signed.pdf:Zone.Identifier"), b"zone=4").unwrap();
    let saved = f.dst().join(".absolute-original-test");
    let receipts = Receipts::open(&f.root.join("records")).unwrap();
    let p = pin_parent(&target).unwrap();
    let original = guarded_target(&target).unwrap();
    let r = Receipt {
        id: "restart-fixture".into(),
        original: target.clone(),
        saved: saved.clone(),
        parent: p.id.key(),
        volume: p.volume.clone(),
        expected: identity(&original).unwrap().key(),
        publication: None,
        digest: fingerprint(&target, &original, true, &AtomicBool::new(false)).unwrap(),
    };
    receipts.write(&r).unwrap();
    rename(&original, &saved).unwrap();
    drop(original);
    drop(receipts);
    fs::write(&target, b"third party").unwrap();
    let e = f.engine();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if e.drain()
            .iter()
            .any(|e| matches!(e,Event::Recovery(r) if r.pending&&r.saved==saved))
        {
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    e.restore(&r.id);
    loop {
        if e.drain()
            .iter()
            .any(|e| matches!(e,Event::Recovery(r) if !r.pending))
        {
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(fs::read(&target).unwrap(), b"third party");
    assert_eq!(
        fs::read(f.dst().join("signed (2).pdf")).unwrap(),
        b"previous"
    );
    assert_eq!(
        fs::read(f.dst().join("signed (2).pdf:Zone.Identifier")).unwrap(),
        b"zone=4"
    );
    assert!(!saved.exists());
}
#[test]
fn conflicting_folder_skip_and_retry_do_not_merge_or_repeat() {
    let f = Fixture::new();
    let e = f.engine();
    fs::create_dir(f.src("trees")).unwrap();
    f.write("trees/oak", b"new");
    fs::create_dir(f.dst().join("trees")).unwrap();
    fs::write(f.dst().join("trees/oak"), b"old").unwrap();
    let j = e.start(Action::Move, vec![f.src("trees")], f.dst());
    let (_, items) = settled(&e, j, |s| s.conflicts == 1);
    assert!(
        matches!(&items[&1].decision, Some(Decision::NameConflict(c)) if !c.choices.contains(&Choice::Replace))
    );
    e.stop(j);
    settled(&e, j, |s| s.unfinished == 1);
    e.retry(j);
    settled(&e, j, |s| s.conflicts == 1);
    e.resolve(j, 1, Choice::Skip);
    settled(&e, j, |s| s.skipped == 1);
    assert_eq!(fs::read(f.src("trees/oak")).unwrap(), b"new");
    assert_eq!(fs::read(f.dst().join("trees/oak")).unwrap(), b"old");
}
#[test]
fn replace_rechecks_reviewed_bytes_and_records_completion() {
    let f = Fixture::new();
    check_reviewed_replacement(&f, &f.dst());
}

fn check_reviewed_replacement(f: &Fixture, destination: &Path) {
    let e = f.engine();
    let source = f.write("same", b"incoming");
    let d = destination.join("same");
    fs::write(&d, b"previous-1").unwrap();
    let j = e.start(Action::Copy, vec![source.clone()], destination.into());
    let (_, items) = settled(&e, j, |s| s.conflicts == 1);
    let old = items.get(&1).unwrap();
    assert!(
        matches!(&old.decision, Some(Decision::NameConflict(c)) if c.choices.contains(&Choice::Replace))
    );
    fs::write(&d, b"previous-2").unwrap();
    let destination_id = snapshot(&d).unwrap().id;
    e.resolve_at(j, 1, old.revision, Choice::Replace);
    let (_, items) = settled(&e, j, |s| s.conflicts == 1);
    let new = items.get(&1).unwrap();
    assert!(new.revision > old.revision);
    assert_eq!(fs::read(&d).unwrap(), b"previous-2");
    e.resolve_at(j, 1, new.revision, Choice::Replace);
    let (summary, rows) = settled(&e, j, |s| s.working + s.queued == 0);
    assert_eq!(summary.completed, 1, "{rows:?}");
    if !pin_dir(destination).unwrap().ntfs {
        assert_eq!(snapshot(&d).unwrap().id, destination_id);
    }
    assert_eq!(fs::read(source).unwrap(), b"incoming");
    assert_eq!(fs::read(d).unwrap(), b"incoming");
    assert_eq!(fs::read_dir(destination).unwrap().count(), 1);
    assert!(
        Receipts::open(&f.root.join("records"))
            .unwrap()
            .all()
            .unwrap()
            .is_empty()
    );
}
#[test]
fn recursive_move_and_alias_are_safe() {
    let f = Fixture::new();
    let e = f.engine();
    fs::create_dir_all(f.src("tree/inner")).unwrap();
    let item = f.write("tree/inner/readme", b"deep");
    let j = e.start(Action::Move, vec![f.src("tree"), item], f.dst());
    settled(&e, j, |s| {
        s.queued == 0 && s.working == 0 && s.completed > 0 && !f.src("tree").exists()
    });
    assert_eq!(
        fs::read(f.dst().join("tree/inner/readme")).unwrap(),
        b"deep"
    );
    let p = f.write("same", b"stay");
    fs::hard_link(&p, f.dst().join("same")).unwrap();
    let j = e.start(Action::Move, vec![p.clone()], f.dst());
    settled(&e, j, |s| s.skipped == 1 && s.completed == 0);
    assert!(p.exists());
    assert!(f.dst().join("same").exists());
}
#[test]
fn skipped_entries_and_named_streams_survive() {
    let f = Fixture::new();
    let e = f.engine();
    let p = f.write("a", b"new");
    fs::write(f.dst().join("a"), b"keep").unwrap();
    let s = f.write("with-stream", b"public");
    let ads = s.with_file_name("with-stream:Zone.Identifier");
    fs::write(&ads, b"retain").unwrap();
    let j = e.start(Action::Copy, vec![p.clone(), s.clone()], f.dst());
    let (_, items) = settled(&e, j, |s| s.conflicts == 1 && s.completed == 1);
    let c = items
        .values()
        .find(|r| r.state == State::NeedsDecision)
        .unwrap();
    e.resolve(j, c.id, Choice::Skip);
    settled(&e, j, |s| s.skipped == 1);
    assert_eq!(fs::read(f.dst().join("a")).unwrap(), b"keep");
    assert_eq!(fs::read(ads).unwrap(), b"retain");
    assert_eq!(fs::read(f.dst().join("with-stream")).unwrap(), b"public");
    assert_eq!(
        fs::read(f.dst().join("with-stream:Zone.Identifier")).unwrap(),
        b"retain"
    );
    let handle = guarded_read(&s).unwrap();
    let input = Streams::read(&s, &handle, true).unwrap();
    assert!(
        input
            .create(&f.dst().join("unrepresentable"), false)
            .is_err()
    );
    assert!(!f.dst().join("unrepresentable").exists());
}

#[test]
fn replace_rechecks_named_stream_changes_and_copies_incoming_streams() {
    let f = Fixture::new();
    let e = f.engine();
    let source = f.write("doc.pdf", b"new document");
    let target = f.dst().join("doc.pdf");
    fs::write(&target, b"signed document").unwrap();
    fs::write(f.src("doc.pdf:Zone.Identifier"), b"zone=3").unwrap();
    let mark = f.dst().join("doc.pdf:Zone.Identifier");
    fs::write(&mark, b"zone=1").unwrap();
    let j = e.start(Action::Copy, vec![source], f.dst());
    let (_, first) = settled(&e, j, |s| s.conflicts == 1);
    let first = first[&1].revision;
    let timestamp = target.metadata().unwrap().modified().unwrap();
    fs::write(&mark, b"zone=2").unwrap();
    fs::OpenOptions::new()
        .write(true)
        .open(&target)
        .unwrap()
        .set_modified(timestamp)
        .unwrap();
    e.resolve_at(j, 1, first, Choice::Replace);
    let (_, second) = settled(&e, j, |s| s.conflicts == 1);
    assert!(second[&1].revision > first);
    assert_eq!(fs::read(&mark).unwrap(), b"zone=2");
    e.resolve_at(j, 1, second[&1].revision, Choice::Replace);
    settled(&e, j, |s| s.completed == 1);
    assert_eq!(fs::read(target).unwrap(), b"new document");
    assert_eq!(fs::read(mark).unwrap(), b"zone=3");
}
#[test]
fn finish_move_requires_a_current_receipt_and_matching_streams() {
    use std::os::windows::fs::OpenOptionsExt;
    let f = Fixture::new();
    let e = f.engine();
    let src = f.write("brief.pdf", b"revision");
    let mark = f.dst().join("brief.pdf:Zone.Identifier");
    fs::write(f.src("brief.pdf:Zone.Identifier"), b"zone=3").unwrap();
    fs::write(f.dst().join("brief.pdf"), b"signed").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&src)
        .unwrap();
    let j = e.start(Action::Move, vec![src.clone()], f.dst());
    let (_, decision) = settled(&e, j, |s| s.conflicts == 1);
    e.resolve_at(j, 1, decision[&1].revision, Choice::Replace);
    let (_, retained) = settled(&e, j, |s| s.original_remains == 1);
    let revision = retained[&1].revision;
    drop(lock);
    e.retry(j);
    assert!(src.exists());
    fs::write(&mark, b"zone=2").unwrap();
    e.finish_move(j, 1, revision);
    let (_, changed) = settled(&e, j, |s| s.original_remains == 1);
    assert!(src.exists());
    assert!(changed[&1].detail.contains("changed"));
    e.finish_move(j, 1, revision); // A second click on the previous row cannot remove the source.
    fs::write(&mark, b"zone=3").unwrap();
    e.finish_move(j, 1, changed[&1].revision);
    settled(&e, j, |s| s.completed == 1);
    assert!(!src.exists());
}
#[test]
fn staged_progress_counts_payload_and_named_streams_during_copy_and_verification() {
    let f = Fixture::new();
    let payload = vec![0x5a; 768 * 1024];
    let source = f.write("document", &payload);
    let zone = b"zone=4";
    fs::write(f.src("document:Zone.Identifier"), zone).unwrap();
    let input = guarded_read(&source).unwrap();
    let stop = AtomicBool::new(false);
    let mut copied = Vec::new();
    let stage = Stage::create(
        &source,
        &input,
        &f.dst().join("document"),
        StageStreams {
            inputs: Streams::read(&source, &input, true).unwrap(),
            source_ntfs: true,
            dest_ntfs: true,
            omit_download_mark: None,
        },
        None,
        &stop,
        |done, total| copied.push((done, total)),
    )
    .unwrap();
    let mut verified = Vec::new();
    stage
        .verify(true, &stop, |done, total| verified.push((done, total)))
        .unwrap();

    let total = (payload.len() + zone.len()) as u64;
    for samples in [copied, verified] {
        assert_eq!(samples.first(), Some(&(0, total)));
        assert_eq!(samples.last(), Some(&(total, total)));
        assert!(
            samples
                .iter()
                .all(|&(_, reported_total)| reported_total == total)
        );
        assert!(
            samples
                .iter()
                .any(|&(done, _)| 0 < done && done < payload.len() as u64)
        );
        assert!(samples.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}

#[test]
fn staged_download_mark_omission_requires_a_matching_mark_and_preserves_other_streams() {
    let f = Fixture::new();
    let source = f.write("report.csv", b"a,b\r\n1,2\r\n");
    let mark_path = f.src("report.csv:Zone.Identifier");
    fs::write(&mark_path, b"[ZoneTransfer]\r\nZoneId=3\r\n").unwrap();
    let target = f.dst().join("report.csv");
    let stop = AtomicBool::new(false);
    let stage_copy = |approved: Option<&[u8]>| {
        let file = guarded_read(&source)?;
        let inputs = Streams::read(&source, &file, true)?;
        Stage::create(
            &source,
            &file,
            &target,
            StageStreams {
                inputs,
                source_ntfs: true,
                dest_ntfs: false,
                omit_download_mark: approved,
            },
            None,
            &stop,
            |_, _| {},
        )
    };
    let read_mark = || {
        let file = guarded_read(&source).unwrap();
        Streams::read(&source, &file, true)
            .unwrap()
            .download_mark(&stop)
            .unwrap()
    };
    let reviewed = read_mark().unwrap();
    assert!(stage_copy(None).is_err());
    fs::write(&mark_path, b"[ZoneTransfer]\r\nZoneId=4\r\n").unwrap();
    assert!(stage_copy(Some(&reviewed)).is_err());
    assert_eq!(fs::read_dir(f.dst()).unwrap().count(), 0);

    let reviewed = read_mark().unwrap();
    let mut stage = stage_copy(Some(&reviewed)).unwrap();
    stage.verify(false, &stop, |_, _| {}).unwrap();
    let original = guarded_read(&source).unwrap();
    assert_eq!(
        stage.source_digest,
        fingerprint(&source, &original, true, &stop).unwrap()
    );
    drop(original);
    assert_ne!(stage.source_digest, stage.digest);
    stage.publish(&target).unwrap();
    drop(stage);
    assert_eq!(fs::read(&target).unwrap(), fs::read(&source).unwrap());
    assert!(
        !f.dst()
            .join("report.csv:Zone.Identifier")
            .try_exists()
            .unwrap()
    );
    assert_eq!(
        fs::read(&mark_path).unwrap(),
        b"[ZoneTransfer]\r\nZoneId=4\r\n"
    );

    let other = f.src("report.csv:accounting");
    fs::write(&other, b"preserve").unwrap();
    assert!(stage_copy(Some(&reviewed)).is_err());
    assert_eq!(fs::read(&other).unwrap(), b"preserve");
    assert_eq!(fs::read_dir(f.dst()).unwrap().count(), 1);
}

#[test]
fn shell_mutation_excludes_a_running_transfer() {
    let f = Fixture::new();
    let e = f.engine();
    let source = f.write("pending.txt", b"pending");
    let shell_work = mutation_guard().unwrap();
    assert!(try_mutation_guard().is_none());
    let j = e.start(Action::Copy, vec![source], f.dst());
    settled(&e, j, |s| s.working == 1);
    assert!(!f.dst().join("pending.txt").exists());
    drop(shell_work);
    settled(&e, j, |s| s.completed == 1);
    assert_eq!(fs::read(f.dst().join("pending.txt")).unwrap(), b"pending");
}

#[test]
#[ignore = "Set AC_TEST_MOUNTED_FOLDER to a writable folder on a separate mounted drive."]
fn mounted_drive_rename_copy_and_move() {
    let parent = PathBuf::from(
        std::env::var_os("AC_TEST_MOUNTED_FOLDER").expect("set AC_TEST_MOUNTED_FOLDER"),
    );
    let local = Fixture::new();
    assert_ne!(
        pin_dir(&local.root).unwrap().volume,
        pin_dir(&parent).unwrap().volume,
        "Use a different volume to exercise cross-drive transfers."
    );
    let name = format!("absolute-commander-test-{}", unique());
    let mounted = Fixture {
        root: crate::shell::create_folder(&parent, name.as_ref()).unwrap(),
    };
    let subfolder = crate::shell::create_folder(&mounted.root, "delivery".as_ref()).unwrap();
    let engine = local.engine();
    let payload = b"mounted-drive round trip";
    let source = local.write("sample.txt", payload);
    let run = |action, source: &Path, destination: &Path| {
        let job = engine.start(action, vec![source.into()], destination.into());
        let (summary, rows) = settled(&engine, job, |s| s.working + s.queued == 0);
        assert_eq!(summary.completed, 1, "{rows:?}");
    };

    run(Action::Copy, &source, &mounted.root);
    assert_eq!(fs::read(&source).unwrap(), payload);
    let copy = mounted.root.join("sample.txt");
    assert_eq!(fs::read(&copy).unwrap(), payload);

    let job = engine.start(Action::Copy, vec![source], mounted.root.clone());
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    engine.resolve_at(job, 1, rows[&1].revision, Choice::KeepBoth);
    let (summary, rows) = settled(&engine, job, |s| s.conflicts + s.working + s.queued == 0);
    assert_eq!(summary.completed, 1, "{rows:?}");
    assert_eq!(
        fs::read(mounted.root.join("sample (2).txt")).unwrap(),
        payload
    );

    let renamed = crate::shell::rename(&copy, "renamed.txt".as_ref()).unwrap();
    assert!(!copy.try_exists().unwrap());
    run(Action::Move, &renamed, &subfolder);
    assert!(!renamed.try_exists().unwrap());
    let moved = subfolder.join("renamed.txt");
    run(Action::Copy, &moved, &local.root);
    assert_eq!(fs::read(local.root.join("renamed.txt")).unwrap(), payload);
    run(Action::Move, &moved, &local.dst());
    assert!(!moved.try_exists().unwrap());
    let returned = local.dst().join("renamed.txt");
    assert_eq!(fs::read(&returned).unwrap(), payload);
    run(Action::Move, &returned, &mounted.root);
    assert!(!returned.try_exists().unwrap());
    assert_eq!(fs::read(&renamed).unwrap(), payload);

    let tree = local.src("folder");
    fs::create_dir_all(tree.join("nested")).unwrap();
    fs::write(tree.join("nested/document.txt"), payload).unwrap();
    run(Action::Copy, &tree, &mounted.root);
    let mounted_tree = mounted.root.join("folder");
    assert_eq!(
        fs::read(mounted_tree.join("nested/document.txt")).unwrap(),
        payload
    );
    run(Action::Move, &mounted_tree, &local.dst());
    assert!(!mounted_tree.try_exists().unwrap());
    assert_eq!(
        fs::read(local.dst().join("folder/nested/document.txt")).unwrap(),
        payload
    );
}

fn google_drive_fixture() -> Fixture {
    let parent = PathBuf::from(
        std::env::var_os("AC_TEST_MOUNTED_FOLDER").expect("set AC_TEST_MOUNTED_FOLDER"),
    );
    assert!(!pin_dir(&parent).unwrap().ntfs, "Use a Google Drive mount.");
    let name = format!("absolute-commander-test-{}", unique());
    Fixture {
        root: crate::shell::create_folder(&parent, name.as_ref()).unwrap(),
    }
}

#[test]
#[ignore = "Set AC_TEST_MOUNTED_FOLDER to a writable Google Drive for desktop folder."]
fn mounted_drive_replacement_keeps_file_identity() {
    let local = Fixture::new();
    let mounted = google_drive_fixture();
    check_reviewed_replacement(&local, &mounted.root);

    let target = mounted.root.join("same");
    let original = snapshot(&target).unwrap();
    let empty = local.write("same", b"");
    let engine = local.engine();
    let job = engine.start(Action::Move, vec![empty.clone()], mounted.root.clone());
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    engine.resolve_at(job, 1, rows[&1].revision, Choice::Replace);
    let (summary, rows) = settled(&engine, job, |s| s.working + s.queued == 0);
    assert_eq!(summary.completed, 1, "{rows:?}");
    assert_eq!(rows[&1].state, State::Moved);
    assert!(!empty.try_exists().unwrap());
    assert_eq!(snapshot(&target).unwrap().id, original.id);
    assert!(fs::read(target).unwrap().is_empty());
}

#[test]
#[ignore = "Set AC_TEST_MOUNTED_FOLDER to a writable Google Drive for desktop folder."]
fn mounted_drive_replacement_requires_download_mark_approval() {
    let local = Fixture::new();
    let mounted = google_drive_fixture();
    let source = local.write("marked.yaml", b"incoming");
    let mark = local.src("marked.yaml:Zone.Identifier");
    fs::write(&mark, b"zone=3").unwrap();
    let target = mounted.root.join("marked.yaml");
    fs::write(&target, b"previous").unwrap();
    let engine = local.engine();
    let job = engine.start(Action::Copy, vec![source.clone()], mounted.root.clone());
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    let collision = &rows[&1];
    assert!(
        matches!(&collision.decision, Some(Decision::NameConflict(c))
        if c.choices.contains(&Choice::Replace))
    );
    engine.resolve_at(job, 1, collision.revision, Choice::Replace);
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    let decision = &rows[&1];
    assert!(matches!(decision.decision, Some(Decision::DownloadMark(_))));
    assert_eq!(fs::read(&target).unwrap(), b"previous");
    engine.resolve_at(job, 1, decision.revision, Choice::OmitDownloadMark);
    let (summary, rows) = settled(&engine, job, |s| s.working + s.queued == 0);
    assert_eq!(summary.completed, 1, "{rows:?}");
    assert_eq!(fs::read(target).unwrap(), b"incoming");
    assert_eq!(fs::read(source).unwrap(), b"incoming");
    assert_eq!(fs::read(mark).unwrap(), b"zone=3");
}

#[test]
fn drive_replacement_rolls_back_after_writing_unreviewed_bytes() {
    let f = Fixture::new();
    let records = f.root.join("records");
    let db = Receipts::open(&records).unwrap();
    let initial_record_files = fs::read_dir(&records).unwrap().count();
    let incoming = b"longer incoming contents";
    let old = b"original";
    let source = f.write("master.yaml", incoming);
    let target = f.dst().join("master.yaml");
    fs::write(&target, old).unwrap();
    let mut job = Job {
        id: 1,
        action: Action::Move,
        dest: f.dst(),
        bound: Ok(ParentRef::get(&f.dst()).unwrap()),
        items: vec![],
        stop: Arc::new(AtomicBool::new(false)),
        ready_queue: VecDeque::new(),
        counts: [0; 9],
    };
    job.add(
        source.clone(),
        Ok(snapshot(&source).unwrap()),
        target.clone(),
        None,
    );
    let original = snapshot(&target).unwrap();
    let file = guarded_update(&target).unwrap();
    let digest = Streams::default().content(&file, None, &job.stop).unwrap();
    // At review the incoming file matched the original. Its current bytes differ.
    job.items[0].review = Some(Review {
        existing: original.clone(),
        source_hash: Some(digest.clone()),
        existing_hash: Some(digest.clone()),
    });
    let destination = ReviewedFile {
        file,
        snapshot: original.clone(),
        digest,
        streams: Streams::default(),
    };
    let events = Outbox::default();
    let error = drive::replace(
        &mut job,
        0,
        &events,
        &db,
        drive::Incoming {
            file: &guarded_target(&source).unwrap(),
            streams: &Streams::default(),
            parent: &pin_parent(&source).unwrap(),
            omitted_mark: None,
        },
        &destination,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("previous contents were restored"),
        "{error}"
    );
    assert!(events.drain().iter().any(|e| matches!(e, Event::Summary(s)
        if s.file_progress.as_ref().is_some_and(|p| !p.verifying && p.bytes_done == incoming.len() as u64))));
    drop(destination);
    assert_eq!(fs::read(&target).unwrap(), old);
    assert_eq!(snapshot(&target).unwrap().id, original.id);
    assert_eq!(fs::read(&source).unwrap(), incoming);
    assert!(db.all().unwrap().is_empty());
    assert_eq!(fs::read_dir(records).unwrap().count(), initial_record_files);
}

#[test]
#[ignore = "Set AC_TEST_MOUNTED_FOLDER to a writable folder on a separate drive without named streams."]
fn mounted_drive_download_mark_decisions_and_finish_move() {
    use std::os::windows::fs::OpenOptionsExt;
    let parent = PathBuf::from(
        std::env::var_os("AC_TEST_MOUNTED_FOLDER").expect("set AC_TEST_MOUNTED_FOLDER"),
    );
    let volume = pin_dir(&parent).unwrap();
    assert!(!volume.ntfs, "Use a mounted drive without named streams.");
    let local = Fixture::new();
    assert_ne!(volume.volume, pin_dir(&local.root).unwrap().volume);
    let name = format!("absolute-commander-test-{}", unique());
    let mounted = Fixture {
        root: crate::shell::create_folder(&parent, name.as_ref()).unwrap(),
    };
    let engine = local.engine();
    let payload = b"example,fixture\r\n";
    let source = local.write("report.csv", payload);
    let mark_path = local.src("report.csv:Zone.Identifier");
    let zone3 = b"[ZoneTransfer]\r\nZoneId=3\r\n";
    let zone4 = b"[ZoneTransfer]\r\nZoneId=4\r\n";
    fs::write(&mark_path, zone3).unwrap();
    let skipped = local.write("skip.csv", payload);
    let skipped_mark = local.src("skip.csv:Zone.Identifier");
    fs::write(&skipped_mark, zone3).unwrap();
    let timestamp = source.metadata().unwrap().modified().unwrap();
    let change_mark = |bytes: &[u8]| {
        fs::write(&mark_path, bytes).unwrap();
        fs::OpenOptions::new()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(timestamp)
            .unwrap();
    };
    let job = engine.start(
        Action::Copy,
        vec![source.clone(), skipped.clone()],
        mounted.root.clone(),
    );
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 2);
    assert!(rows.values().all(|i| i.state == State::NeedsDecision
        && matches!(i.decision, Some(Decision::DownloadMark(_)))));
    assert_eq!(fs::read_dir(&mounted.root).unwrap().count(), 0);
    let first = rows.values().find(|i| i.source == source).unwrap();
    let second = rows.values().find(|i| i.source == skipped).unwrap();
    change_mark(zone4);
    engine.resolve_at(job, first.id, first.revision, Choice::OmitDownloadMark);
    let (_, refreshed) = settled(&engine, job, |s| s.conflicts == 2);
    let revision = refreshed[&first.id].revision;
    assert!(revision > first.revision);
    engine.resolve_at(job, first.id, first.revision, Choice::OmitDownloadMark);
    let (_, stale) = settled(&engine, job, |s| s.conflicts == 2);
    assert_eq!(stale[&first.id].revision, revision);
    assert_eq!(fs::read_dir(&mounted.root).unwrap().count(), 0);
    engine.resolve_at(job, first.id, revision, Choice::OmitDownloadMark);
    settled(&engine, job, |s| s.completed == 1 && s.conflicts == 1);
    let published = mounted.root.join("report.csv");
    assert_eq!(fs::read(&published).unwrap(), payload);
    assert_eq!(fs::read(&mark_path).unwrap(), zone4);
    engine.resolve_at(job, second.id, second.revision, Choice::Skip);
    settled(&engine, job, |s| s.completed == 1 && s.skipped == 1);
    assert_eq!(fs::read_dir(&mounted.root).unwrap().count(), 1);
    assert_eq!(fs::read(&skipped_mark).unwrap(), zone3);

    fs::write(&published, b"existing").unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&source)
        .unwrap();
    let job = engine.start(Action::Move, vec![source.clone()], mounted.root.clone());
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    let collision = &rows[&1];
    assert!(matches!(
        collision.decision,
        Some(Decision::NameConflict(_))
    ));
    engine.resolve_at(job, 1, collision.revision, Choice::KeepBoth);
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    let mark = &rows[&1];
    assert!(matches!(mark.decision, Some(Decision::DownloadMark(_))));
    engine.resolve_at(job, 1, mark.revision, Choice::OmitDownloadMark);
    let (_, retained) = settled(&engine, job, |s| s.original_remains == 1);
    let moved = mounted.root.join("report (2).csv");
    assert_eq!(fs::read(&moved).unwrap(), payload);
    assert_eq!(fs::read(&published).unwrap(), b"existing");
    drop(lock);

    change_mark(zone3);
    engine.finish_move(job, 1, retained[&1].revision);
    let (_, changed) = settled(&engine, job, |s| s.original_remains == 1);
    assert!(source.try_exists().unwrap());
    change_mark(zone4);
    engine.finish_move(job, 1, changed[&1].revision);
    settled(&engine, job, |s| s.completed == 1);
    assert!(!source.try_exists().unwrap());
    assert_eq!(fs::read(&moved).unwrap(), payload);

    let job = engine.start(Action::Move, vec![skipped.clone()], mounted.root.clone());
    let (_, rows) = settled(&engine, job, |s| s.conflicts == 1);
    assert!(matches!(rows[&1].decision, Some(Decision::DownloadMark(_))));
    engine.resolve_at(job, 1, rows[&1].revision, Choice::OmitDownloadMark);
    let (_, rows) = settled(&engine, job, |s| s.completed == 1);
    assert_eq!(rows[&1].state, State::Moved);
    assert!(!skipped.try_exists().unwrap());
    assert_eq!(fs::read(mounted.root.join("skip.csv")).unwrap(), payload);
}

#[test]
#[ignore = "Creates and verifies 1,024 real NTFS files to measure transfer submission and delivery."]
fn profile_wide_batch() {
    let f = Fixture::new();
    let e = f.engine();
    let payload = [0x5a; 1024];
    let sources: Vec<_> = (0..1024)
        .map(|i| f.write(&format!("sheet-{i:04}.bin"), &payload))
        .collect();
    let started = Instant::now();
    let job = e.start(Action::Copy, sources, f.dst());
    let submit = started.elapsed();
    let mut peak = 0;
    let mut ticks = 0;
    loop {
        let changes = e.drain();
        peak = peak.max(changes.len());
        ticks += 1;
        if changes
            .iter()
            .any(|e| matches!(e,Event::Summary(s) if s.job==job && s.completed==1024))
        {
            break;
        }
        assert!(started.elapsed() < Duration::from_secs(120));
        thread::sleep(Duration::from_millis(10));
    }
    let elapsed = started.elapsed();
    for i in 0..1024 {
        assert_eq!(
            fs::read(f.dst().join(format!("sheet-{i:04}.bin"))).unwrap(),
            payload
        );
    }
    println!(
        "1,024 x 1 KiB NTFS copy: submit {submit:?}, elapsed {elapsed:?}, {ticks} polls, peak {peak} events per poll"
    );
}
