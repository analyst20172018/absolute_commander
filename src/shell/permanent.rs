//! Confirm the selected roots once, then dispose their contents in one walk.
use super::directory::Children;
use super::*;
use crate::transfer::storage::{is_walkable_directory, open_delete_child, unlink};
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicBool, Ordering};

struct Entry {
    path: PathBuf,
    file: File,
    directory: bool,
    readonly: bool,
}

impl Entry {
    fn open(parent: &File, path: PathBuf, directory: bool, readonly: bool) -> io::Result<Self> {
        let name = path
            .file_name()
            .ok_or_else(|| invalid("Missing filename."))?;
        let mut access = FILE_READ_ATTRIBUTES.0 | DELETE.0;
        if directory {
            access |= FILE_LIST_DIRECTORY.0;
        }
        if readonly {
            access |= FILE_WRITE_ATTRIBUTES.0;
        }
        let file = open_delete_child(parent, name, access, FILE_SHARE_READ.0)?;
        let metadata = file.metadata()?;
        // Only ordinary directories may be listed. Check the actual opened
        // entry in case its attributes changed since selection or enumeration.
        if is_walkable_directory(metadata.file_attributes()) != directory {
            return Err(io::Error::other(
                "The directory entry changed. It was retained.",
            ));
        }
        Ok(Self {
            path,
            file,
            directory,
            readonly: metadata.permissions().readonly(),
        })
    }
}

struct Walk<'a, F> {
    stop: &'a AtomicBool,
    progress: F,
    outcome: DeleteOutcome,
}

impl<F: FnMut(DeleteProgress)> Walk<'_, F> {
    fn report(&mut self, phase: DeletePhase, path: &Path) {
        (self.progress)(DeleteProgress {
            phase,
            current: path.to_owned(),
            processed: self.outcome.deleted + self.outcome.issues.len(),
            total: None,
            deleted: self.outcome.deleted,
            failed: self.outcome.issues.len(),
        });
    }

    fn stopped(&mut self) -> bool {
        self.outcome.stopped = self.stop.load(Ordering::Relaxed);
        self.outcome.stopped
    }

    fn visit(&mut self, entry: Entry, folders: &mut Vec<(Entry, Children)>) {
        if entry.directory {
            folders.push((entry, Children::new()));
        } else {
            self.remove(entry);
        }
    }

    fn remove(&mut self, entry: Entry) {
        if self.stopped() {
            return;
        }
        match unlink(&entry.file, entry.readonly) {
            Ok(()) => self.outcome.deleted += 1,
            Err(error) => self.outcome.issues.push((entry.path, error)),
        }
    }

    fn tree(&mut self, root: BoundEntry) -> io::Result<()> {
        // Keep ancestors and each directory being enumerated stable. A path
        // cannot be redirected through a renamed folder or an inserted junction.
        let parents = root.pin_delete_parent()?;
        let entry = Entry::open(
            parents.directory(),
            root.path.clone(),
            root.is_walkable_directory(),
            root.is_readonly(),
        )?;
        root.same_entry(&entry.file)?;
        drop(root);

        let mut folders = Vec::new();
        self.visit(entry, &mut folders);
        while let Some((folder, children)) = folders.last_mut() {
            if self.stopped() {
                break;
            }
            match children.next(&folder.file) {
                Ok(Some((name, attributes))) => {
                    let path = folder.path.join(&name);
                    self.report(DeletePhase::PermanentlyDeleting, &path);
                    if self.stopped() {
                        break;
                    }
                    let opened = Entry::open(
                        &folder.file,
                        path.clone(),
                        is_walkable_directory(attributes),
                        attributes & FILE_ATTRIBUTE_READONLY.0 != 0,
                    );
                    match opened {
                        Ok(entry) => self.visit(entry, &mut folders),
                        Err(error) => self.outcome.issues.push((path, error)),
                    }
                }
                Err(error) => {
                    self.outcome.issues.push((folder.path.clone(), error));
                    folders.pop();
                }
                Ok(None) => {
                    let (folder, children) = folders.pop().unwrap();
                    drop(children);
                    self.report(DeletePhase::PermanentlyDeleting, &folder.path);
                    // Disposition of a nonempty directory fails even if an
                    // unenumerated child arrives just before this call.
                    self.remove(folder);
                }
            }
        }
        Ok(())
    }
}

pub fn delete_permanently(
    paths: &[PathBuf],
    stop: &AtomicBool,
    confirm: impl FnOnce(&[&Path]) -> bool,
    progress: impl FnMut(DeleteProgress),
) -> DeleteOutcome {
    let mut walk = Walk {
        stop,
        progress,
        outcome: DeleteOutcome {
            deleted: 0,
            issues: Vec::new(),
            stopped: false,
            unprocessed: None,
        },
    };
    // Component ordering places a selected folder immediately before its
    // selected descendants (e.g. matches in a recursive search).
    let mut sorted: Vec<_> = paths.iter().map(PathBuf::as_path).collect();
    sorted.sort_unstable();
    let mut previous = None;
    let mut roots = Vec::new();
    for path in sorted {
        if walk.stopped() {
            return walk.outcome;
        }
        if previous.is_some_and(|root: &Path| path.starts_with(root)) {
            continue;
        }
        previous = Some(path);
        match BoundEntry::capture_for_delete(path) {
            Ok(entry) => roots.push(entry),
            Err(error) => walk.outcome.issues.push((path.to_owned(), error)),
        }
    }
    let Some(first) = roots.first() else {
        return walk.outcome;
    };
    walk.report(DeletePhase::ConfirmingPermanent, &first.path);
    let names: Vec<_> = roots.iter().map(|entry| entry.path.as_path()).collect();
    if walk.stopped() || !confirm(&names) {
        walk.outcome.stopped = true;
        return walk.outcome;
    }
    for root in roots {
        let path = root.path.clone();
        walk.report(DeletePhase::PermanentlyDeleting, &path);
        if walk.stopped() {
            break;
        }
        let result = crate::transfer::wait_for_mutation_slot(stop).and_then(|guard| {
            if let Some(_guard) = guard {
                walk.tree(root)
            } else {
                walk.outcome.stopped = true;
                Ok(())
            }
        });
        if let Err(error) = result {
            walk.outcome.issues.push((path, error));
        }
    }
    walk.outcome
}
