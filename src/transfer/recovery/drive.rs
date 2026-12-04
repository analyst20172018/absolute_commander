use super::{DriveBackup, Receipt, Receipts};
use crate::transfer::storage::{
    Snapshot, dispose, err, guarded_read, guarded_target, identity, pin_dir, pin_parent, unique,
};
use crate::transfer::streams::{Streams, fingerprint};
use rusqlite::{OptionalExtension, params};
use std::fs::File;
use std::io;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::FromRawHandle;
use std::path::Path;
use std::ptr::null_mut;
use std::sync::atomic::AtomicBool;
use windows_sys::Win32::Foundation::{
    GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::{
    CREATE_NEW, CreateFileW, DELETE, FILE_ATTRIBUTE_NORMAL,
};

pub(super) struct BackupProof {
    pub(super) volume: String,
    pub(super) parent: String,
    pub(super) identity: String,
    pub(super) incoming: Vec<u8>,
    pub(super) state: String,
}

// Limit access to the owner and SYSTEM from the moment the local file is created.
fn create_private_file(path: &Path) -> io::Result<File> {
    let sddl: Vec<_> = "D:P(A;;FA;;;OW)(A;;FA;;;SY)"
        .encode_utf16()
        .chain([0])
        .collect();
    let mut descriptor = null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let handle = unsafe {
        CreateFileW(
            name.as_ptr(),
            GENERIC_READ | GENERIC_WRITE | DELETE,
            0,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        )
    };
    let result = if handle == INVALID_HANDLE_VALUE {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_handle(handle) })
    };
    unsafe {
        LocalFree(descriptor);
    }
    result
}

impl Receipts {
    pub(in crate::transfer) fn backup_drive_file(
        &self,
        original: &File,
        reviewed: &Snapshot,
        original_digest: &[u8],
        incoming_digest: &[u8],
        stop: &AtomicBool,
    ) -> io::Result<DriveBackup> {
        let parent = pin_dir(&self.1)?;
        if !parent.ntfs {
            return Err(err(
                "A private NTFS recovery folder is required for this replacement.",
            ));
        }
        let id = unique();
        let receipt = Receipt {
            saved: self.1.join(format!("drive-original-{id}")),
            original: reviewed.info.path.clone(),
            id,
            parent: reviewed.parent.key(),
            volume: reviewed.volume.clone(),
            expected: reviewed.id.key(),
            digest: original_digest.to_vec(),
            publication: None,
        };
        let file = create_private_file(&receipt.saved)?;
        let prepare = || -> io::Result<()> {
            let proof = BackupProof {
                volume: parent.volume.clone(),
                parent: parent.id.key(),
                identity: identity(&file)?.key(),
                incoming: incoming_digest.to_vec(),
                state: "preparing".into(),
            };
            // Journal before writing any private payload. A crash while copying the
            // backup must not be mistaken for an interrupted write to the Drive file.
            self.write_receipt(&receipt, Some(&proof))?;
            let streams = Streams::default();
            if streams.content(original, Some((&file, &streams)), stop)? != original_digest {
                return Err(err(
                    "The reviewed file changed while preserving the original.",
                ));
            }
            if let Some(t) = reviewed.info.modified {
                file.set_modified(t)?;
            }
            file.sync_all()?;
            if streams.content(&file, None, stop)? != original_digest {
                return Err(err("The preserved original failed verification."));
            }
            self.set_drive_state(&receipt.id, "ready")
        };
        if let Err(e) = prepare() {
            if dispose(&file).is_ok() {
                let _ = self.clear(&receipt.id);
            }
            return Err(e);
        }
        Ok(DriveBackup { receipt, file })
    }

    fn set_drive_state(&self, id: &str, state: &str) -> io::Result<()> {
        let updated = self
            .0
            .execute(
                "UPDATE drive_backups SET state=?2 WHERE id=?1",
                params![id, state],
            )
            .map_err(|e| err(e.to_string()))?;
        if updated != 1 {
            return Err(err("The replacement recovery record is missing."));
        }
        Ok(())
    }

    pub(in crate::transfer) fn finish_drive_backup(&self, backup: &DriveBackup) -> io::Result<()> {
        self.remove_drive_backup(&backup.receipt, &backup.file)
    }

    fn remove_drive_backup(&self, r: &Receipt, file: &File) -> io::Result<()> {
        // A crash between disposal and clearing the receipt leaves a recoverable
        // cleanup-only record, even if the Drive file is edited afterwards.
        self.set_drive_state(&r.id, "settled")?;
        dispose(file)?;
        self.clear(&r.id)
    }

    pub(super) fn drive_proof(&self, id: &str) -> io::Result<Option<BackupProof>> {
        self.0
            .query_row(
                "SELECT volume,parent,identity,incoming,state FROM drive_backups WHERE id=?1",
                [id],
                |r| {
                    Ok(BackupProof {
                        volume: r.get(0)?,
                        parent: r.get(1)?,
                        identity: r.get(2)?,
                        incoming: r.get(3)?,
                        state: r.get(4)?,
                    })
                },
            )
            .optional()
            .map_err(|e| err(e.to_string()))
    }

    pub(super) fn restore_drive(&self, r: &Receipt, proof: &BackupProof) -> io::Result<String> {
        let local = pin_dir(&self.1)?;
        if r.saved != self.1.join(format!("drive-original-{}", r.id))
            || r.saved.parent() != Some(self.1.as_path())
            || local.volume != proof.volume
            || local.id.key() != proof.parent
        {
            return Err(err(
                "The private recovery folder changed. Inspect the preserved file.",
            ));
        }
        let backup = match guarded_target(&r.saved) {
            Ok(f) if identity(&f)?.key() == proof.identity => f,
            Ok(_) => {
                return Err(err(
                    "The local recovery file was replaced. Inspect it before proceeding.",
                ));
            }
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && matches!(proof.state.as_str(), "preparing" | "settled") =>
            {
                self.clear(&r.id)?;
                return Ok("Replacement cleanup is complete.".into());
            }
            Err(e) => return Err(e),
        };
        if proof.state == "preparing" {
            // The write to the original can start only after 'ready' commits.
            dispose(&backup)?;
            self.clear(&r.id)?;
            return Ok(
                "Backup preparation was interrupted before the destination was changed.".into(),
            );
        }
        let stop = AtomicBool::new(false);
        if fingerprint(&r.saved, &backup, local.ntfs, &stop)? != r.digest {
            return Err(err(
                "The local recovery file changed. Inspect it before proceeding.",
            ));
        }
        if proof.state == "settled" {
            self.remove_drive_backup(r, &backup)?;
            return Ok("Replacement cleanup is complete.".into());
        }
        if proof.state != "ready" {
            return Err(err(
                "The replacement state is unknown. Inspect the preserved file.",
            ));
        }
        let destination = pin_parent(&r.original)?;
        if destination.volume != r.volume || destination.id.key() != r.parent {
            return Err(err(
                "Reconnect the reviewed drive and folder to check this replacement.",
            ));
        }
        let current = match guarded_read(&r.original) {
            Ok(f) => Some(f),
            Err(e) if e.kind() == io::ErrorKind::NotFound => None,
            Err(e) => return Err(e),
        };
        if let Some(target) = current.as_ref()
            && identity(target)?.key() == r.expected
        {
            let digest = fingerprint(&r.original, target, destination.ntfs, &stop)?;
            if digest == r.digest || digest == proof.incoming {
                self.remove_drive_backup(r, &backup)?;
                return Ok(if digest == r.digest {
                    "The reviewed original is in its original location."
                } else {
                    "The replacement was verified in its original location."
                }
                .into());
            }
        }
        // Unknown/partial bytes could also be a later edit. Leave the protected
        // local backup with the user, instead of exposing it to Drive folder ACLs.
        self.clear(&r.id)?;
        Ok(format!(
            "The destination changed. The recovered original is kept at {}.",
            r.saved.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::storage::snapshot;
    use sha2::{Digest, Sha256};
    use std::{fs, path::PathBuf};

    struct Folder(PathBuf);
    impl Folder {
        fn create(parent: &Path) -> Self {
            let path = parent.join(format!("absolute-drive-recovery-test-{}", unique()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn recovery_after_restart(parent: &Path) {
        let destination = Folder::create(parent);
        let local = Folder::create(&std::env::temp_dir());
        let target = destination.0.join("master.yaml");
        let incoming = Sha256::digest(b"replacement");
        let old = Sha256::digest(b"old");
        for later_edit in [true, false] {
            fs::write(&target, b"old").unwrap();
            let saved = {
                let db = Receipts::open(&local.0).unwrap();
                let reviewed = snapshot(&target).unwrap();
                let f = guarded_read(&target).unwrap();
                db.backup_drive_file(&f, &reviewed, &old, &incoming, &AtomicBool::new(false))
                    .unwrap()
                    .receipt
                    .saved
            };
            fs::write(
                &target,
                if later_edit {
                    b"newer edits".as_slice()
                } else {
                    b"replacement"
                },
            )
            .unwrap();
            let db = Receipts::open(&local.0).unwrap();
            let records = db.all().unwrap();
            assert_eq!(records.len(), 1);
            if later_edit {
                fs::write(&saved, b"bad").unwrap();
                assert!(db.restore(&records[0]).is_err());
                assert_eq!(db.all().unwrap().len(), 1);
                fs::write(&saved, b"old").unwrap();
            }
            let message = db.restore(&records[0]).unwrap();
            assert!(db.all().unwrap().is_empty());
            if later_edit {
                assert_eq!(fs::read(&target).unwrap(), b"newer edits");
                assert!(message.contains(saved.to_str().unwrap()));
                assert_eq!(fs::read(&saved).unwrap(), b"old");
            } else {
                assert_eq!(fs::read(&target).unwrap(), b"replacement");
                assert!(!saved.exists());
            }
        }
    }
    #[test]
    fn in_place_recovery_validates_the_backup_and_preserves_later_edits() {
        recovery_after_restart(&std::env::temp_dir());
    }
    #[test]
    #[ignore = "Set AC_TEST_MOUNTED_FOLDER to a writable Google Drive for desktop folder."]
    fn mounted_drive_recovery_after_restart() {
        let parent = PathBuf::from(std::env::var_os("AC_TEST_MOUNTED_FOLDER").unwrap());
        assert!(!pin_dir(&parent).unwrap().ntfs);
        recovery_after_restart(&parent);
    }
}
