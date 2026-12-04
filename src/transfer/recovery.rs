use super::{
    Recovery,
    storage::*,
    streams::{Streams, fingerprint},
};
use rusqlite::{Connection, params};
use std::fs::File;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

#[path = "recovery/drive.rs"]
mod drive;

pub(super) struct DriveBackup {
    pub(super) receipt: Receipt,
    pub(super) file: File,
}

fn blob(p: &Path) -> Vec<u8> {
    p.as_os_str()
        .encode_wide()
        .flat_map(u16::to_le_bytes)
        .collect()
}
fn decode(b: Vec<u8>) -> PathBuf {
    std::ffi::OsString::from_wide(
        &b.as_chunks::<2>()
            .0
            .iter()
            .copied()
            .map(u16::from_le_bytes)
            .collect::<Vec<_>>(),
    )
    .into()
}
pub(super) struct Receipt {
    pub id: String,
    pub original: PathBuf,
    pub saved: PathBuf,
    pub parent: String,
    pub volume: String,
    pub expected: String,
    pub digest: Vec<u8>,
    pub publication: Option<Publication>,
}
pub(super) struct Publication {
    pub stage: PathBuf,
    pub identity: String,
    pub digest: Vec<u8>,
}
impl Receipt {
    pub fn event(&self, detail: impl Into<String>, pending: bool) -> Recovery {
        Recovery {
            id: self.id.clone(),
            original: self.original.clone(),
            saved: self.saved.clone(),
            detail: detail.into(),
            pending,
        }
    }
}
pub(super) struct Receipts(Connection, PathBuf);
impl Receipts {
    pub fn open(dir: &Path) -> io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let _hold = pin_dir(dir)?;
        let c =
            Connection::open(dir.join("replacements.sqlite3")).map_err(|e| err(e.to_string()))?;
        c.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(|e| err(e.to_string()))?;
        c.execute_batch("PRAGMA synchronous=FULL;
            PRAGMA foreign_keys=ON;
            CREATE TABLE IF NOT EXISTS replacements(
                id TEXT PRIMARY KEY, original BLOB NOT NULL, saved BLOB NOT NULL,
                parent TEXT NOT NULL, volume TEXT NOT NULL, expected TEXT NOT NULL, digest BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS publications(
                id TEXT PRIMARY KEY REFERENCES replacements(id) ON DELETE CASCADE,
                stage BLOB NOT NULL, identity TEXT NOT NULL, digest BLOB NOT NULL
            );
            CREATE TABLE IF NOT EXISTS drive_backups(
                id TEXT PRIMARY KEY REFERENCES replacements(id) ON DELETE CASCADE,
                volume TEXT NOT NULL, parent TEXT NOT NULL, identity TEXT NOT NULL,
                incoming BLOB NOT NULL, state TEXT NOT NULL
            );").map_err(|e|err(e.to_string()))?;
        Ok(Self(c, dir.to_owned()))
    }
    pub fn write(&self, r: &Receipt) -> io::Result<()> {
        self.write_receipt(r, None)
    }
    fn write_receipt(&self, r: &Receipt, drive: Option<&drive::BackupProof>) -> io::Result<()> {
        let txn = self
            .0
            .unchecked_transaction()
            .map_err(|e| err(e.to_string()))?;
        txn.execute(
            "INSERT INTO replacements VALUES (?1,?2,?3,?4,?5,?6,?7)",
            params![
                r.id,
                blob(&r.original),
                blob(&r.saved),
                r.parent,
                r.volume,
                r.expected,
                r.digest
            ],
        )
        .map_err(|e| err(e.to_string()))?;
        if let Some(p) = &r.publication {
            txn.execute(
                "INSERT INTO publications VALUES (?1,?2,?3,?4)",
                params![r.id, blob(&p.stage), p.identity, p.digest],
            )
            .map_err(|e| err(e.to_string()))?;
        }
        if let Some(p) = drive {
            txn.execute(
                "INSERT INTO drive_backups VALUES (?1,?2,?3,?4,?5,?6)",
                params![r.id, p.volume, p.parent, p.identity, p.incoming, p.state],
            )
            .map_err(|e| err(e.to_string()))?;
        }
        txn.commit().map_err(|e| err(e.to_string()))
    }
    pub fn clear(&self, id: &str) -> io::Result<()> {
        self.0
            .execute("DELETE FROM replacements WHERE id=?1", [id])
            .map_err(|e| err(e.to_string()))?;
        Ok(())
    }
    pub fn all(&self) -> io::Result<Vec<Receipt>> {
        let mut stmt=self.0.prepare("SELECT r.id,r.original,r.saved,r.parent,r.volume,r.expected,r.digest,p.stage,p.identity,p.digest
            FROM replacements r LEFT JOIN publications p ON r.id=p.id ORDER BY r.rowid").map_err(|e|err(e.to_string()))?;
        let rows = stmt
            .query_map([], |r| {
                let publication = match r.get::<_, Option<Vec<u8>>>(7)? {
                    Some(stage) => Some(Publication {
                        stage: decode(stage),
                        identity: r.get(8)?,
                        digest: r.get(9)?,
                    }),
                    None => None,
                };
                Ok(Receipt {
                    id: r.get(0)?,
                    original: decode(r.get(1)?),
                    saved: decode(r.get(2)?),
                    parent: r.get(3)?,
                    volume: r.get(4)?,
                    expected: r.get(5)?,
                    digest: r.get(6)?,
                    publication,
                })
            })
            .map_err(|e| err(e.to_string()))?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| err(e.to_string()))
    }
    pub fn restore(&self, r: &Receipt) -> io::Result<String> {
        if let Some(proof) = self.drive_proof(&r.id)? {
            return self.restore_drive(r, &proof);
        }
        let p = pin_parent(&r.original)?;
        if p.volume != r.volume || p.id.key() != r.parent || r.original.parent() != r.saved.parent()
        {
            return Err(err(
                "Reconnect the original drive and folder to restore this file.",
            ));
        }
        let verified = |path: &Path| {
            let f = guarded_target(path)?;
            let streams = Streams::read(path, &f, p.ntfs)?;
            if identity(&f)?.key() != r.expected
                || streams.content(&f, None, &AtomicBool::new(false))? != r.digest
            {
                return Err(err(
                    "The preserved file changed. Inspect it before proceeding.",
                ));
            }
            streams.check(path, &f, p.ntfs)?;
            Ok((f, streams))
        };
        let preserved = match verified(&r.saved) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::NotFound && verified(&r.original).is_ok() => {
                self.clear(&r.id)?;
                return Ok("The reviewed original is already in its original location.".into());
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                if let Some(proof) = &r.publication
                    && let Ok(f) = guarded_read(&r.original)
                    && (identity(&f)?.object_key() == proof.identity
                        || identity(&f)?.key() == proof.identity)
                    && fingerprint(&r.original, &f, p.ntfs, &AtomicBool::new(false))?
                        == proof.digest
                {
                    self.clear(&r.id)?;
                    return Ok(
                        "The replacement was published and its recovery file was already removed."
                            .into(),
                    );
                }
                return Err(e);
            }
            Err(e) => return Err(e),
        };
        let mut target = r.original.clone();
        let mut n = 2;
        loop {
            match rename(&preserved.0, &target) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    target = numbered(&r.original, n, false);
                    n += 1;
                }
                Err(e) => return Err(e),
            }
        }
        self.clear(&r.id)?;
        Ok(format!("Restored to {}", target.display()))
    }
}
