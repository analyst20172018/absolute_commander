use super::recovery::Receipts;
use super::storage::{Parents, canceled, dispose, err, identity, snapshot};
use super::streams::{Streams, digest_with_download_mark};
use super::{Event, Job, Outbox, ReviewedFile, State, complete_file};
use std::fs::File;
use std::io::{self, Seek};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

pub(super) struct Incoming<'a> {
    pub file: &'a File,
    pub streams: &'a Streams,
    pub parent: &'a Parents,
    pub omitted_mark: Option<&'a [u8]>,
}

// Keep the Drive object (and its sharing) by writing through its held handle.
// The caller either has a durable original or is restoring from that original.
fn write_verified(
    from: &File,
    mut to: &File,
    expected: &[u8],
    modified: Option<SystemTime>,
    stop: &AtomicBool,
    progress: impl FnMut(u64, u64),
    verify_progress: impl FnMut(u64, u64),
) -> io::Result<()> {
    let plain = Streams::default();
    to.rewind()?;
    let copied = plain.content_with_progress(from, Some((to, &plain)), stop, progress)?;
    if copied != expected {
        return Err(err("The file contents changed during the replacement."));
    }
    to.set_len(from.metadata()?.len())?;
    if let Some(time) = modified {
        to.set_modified(time)?;
    }
    to.sync_all()?;
    if plain.content_with_progress(to, None, stop, verify_progress)? != expected {
        return Err(err("Could not verify the written file contents."));
    }
    Ok(())
}

pub(super) fn replace(
    j: &mut Job,
    ix: usize,
    events: &Outbox,
    db: &Receipts,
    incoming: Incoming<'_>,
    destination: &ReviewedFile,
) -> io::Result<()> {
    let original = &destination.file;
    let reviewed = &destination.snapshot;
    let old_digest = &destination.digest;
    let source = j.items[ix].record.source.clone();
    let target = &reviewed.info.path;
    let source_digest = j.items[ix]
        .review
        .as_ref()
        .and_then(|r| r.source_hash.as_ref())
        .ok_or_else(|| err("Review the incoming file again."))?
        .clone();
    let expected = if let Some(mark) = incoming.omitted_mark {
        let main = Streams::default().content(incoming.file, None, &j.stop)?;
        if digest_with_download_mark(&main, mark) != source_digest {
            return Err(err(
                "The incoming file changed after the download mark was reviewed.",
            ));
        }
        main
    } else if incoming.streams.is_empty() {
        source_digest.clone()
    } else {
        return Err(err(
            "The destination filesystem cannot store this file's named data streams.",
        ));
    };
    let modified = incoming.file.metadata()?.modified().ok();
    let backup = db.backup_drive_file(original, reviewed, old_digest, &expected, &j.stop)?;
    let cleanup = || {
        if let Err(e) = db.finish_drive_backup(&backup) {
            events.post(Event::Recovery(backup.receipt.event(e.to_string(), true)));
        }
    };
    // A canceled or stale review before the first write leaves the target untouched.
    if let Err(e) = canceled(&j.stop).and_then(|_| {
        if reviewed.matches(&snapshot(target)?) {
            Ok(())
        } else {
            Err(err("The reviewed destination changed before replacement."))
        }
    }) {
        cleanup();
        return Err(e);
    }
    let same_target = || -> io::Result<()> {
        let current = snapshot(target)?;
        if current.volume != reviewed.volume
            || current.parent != reviewed.parent
            || current.id != reviewed.id
            || identity(original)? != reviewed.id
        {
            return Err(err(
                "Could not confirm the reviewed destination's identity.",
            ));
        }
        Ok(())
    };
    let publish = write_verified(
        incoming.file,
        original,
        &expected,
        modified,
        &j.stop,
        j.report_file_progress(ix, events, false),
        j.report_file_progress(ix, events, true),
    )
    .and_then(|_| same_target());
    if let Err(write_error) = publish {
        // Stop cancels publication. Restoration must run to completion even after Stop.
        let restored = same_target()
            .and_then(|_| {
                write_verified(
                    &backup.file,
                    original,
                    old_digest,
                    reviewed.info.modified,
                    &AtomicBool::new(false),
                    |_, _| {},
                    |_, _| {},
                )
            })
            .and_then(|_| same_target());
        match restored {
            Ok(()) => {
                cleanup();
                return Err(err(format!(
                    "The previous contents were restored. {write_error}"
                )));
            }
            Err(restore_error) => {
                let detail = format!(
                    "Could not confirm restoration. The previous contents are saved locally. {restore_error}"
                );
                events.post(Event::Recovery(backup.receipt.event(&detail, true)));
                j.status(
                    ix,
                    State::NeedsInspection,
                    format!("{write_error}. {detail}"),
                );
                return Ok(());
            }
        }
    }
    cleanup();
    complete_file(j, ix, original, &source_digest, &expected, true, || {
        incoming
            .streams
            .check(&source, incoming.file, incoming.parent.ntfs)?;
        dispose(incoming.file)
    });
    Ok(())
}
