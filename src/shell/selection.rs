use super::directory::Children;
use super::*;
use crate::transfer::storage::{
    self, Parents, is_walkable_directory, open_delete_child, pin_delete_parent,
};
use std::collections::HashSet;

pub(super) const SHARE: u32 = FILE_SHARE_READ.0 | FILE_SHARE_WRITE.0 | FILE_SHARE_DELETE.0;
pub(super) struct BoundEntry {
    pub path: PathBuf,
    handle: File,
    volume: String,
    parent: storage::Identity,
    original: Identity,
}

impl BoundEntry {
    fn capture(path: &Path) -> io::Result<Self> {
        local(path)?;
        let parents = pin_parent(path)?;
        let handle = open_entry(path, FILE_READ_ATTRIBUTES.0, SHARE)?;
        Self::from_handle(path, parents, handle)
    }

    pub(super) fn capture_for_delete(path: &Path) -> io::Result<Self> {
        let parents = pin_delete_parent(path)?;
        let leaf = path
            .file_name()
            .ok_or_else(|| invalid("Select an item inside a folder."))?;
        let handle = open_delete_child(parents.directory(), leaf, FILE_READ_ATTRIBUTES.0, SHARE)?;
        Self::from_handle(path, parents, handle)
    }

    fn from_handle(path: &Path, parents: Parents, handle: File) -> io::Result<Self> {
        let original = identity(&handle)?;
        if original.index == 0 {
            return Err(invalid("Windows cannot bind this entry's identity."));
        }
        Ok(Self {
            path: path.into(),
            handle,
            volume: parents.volume,
            parent: parents.id,
            original,
        })
    }

    // Two mounted Drive accounts can return the same serial and file index.
    // Bind delayed Shell operations to the same mounted volume as the selection.
    pub(super) fn pin_original_parent(&self) -> io::Result<Parents> {
        let parents = pin_parent(&self.path)?;
        self.verify_parent(&parents)?;
        Ok(parents)
    }

    pub(super) fn is_walkable_directory(&self) -> bool {
        is_walkable_directory(self.original.attributes)
    }

    pub(super) fn is_readonly(&self) -> bool {
        self.original.attributes & FILE_ATTRIBUTE_READONLY.0 != 0
    }

    fn list_access(&self) -> u32 {
        if self.is_walkable_directory() {
            FILE_LIST_DIRECTORY.0
        } else {
            0
        }
    }

    pub(super) fn pin_delete_parent(&self) -> io::Result<Parents> {
        let parents = pin_delete_parent(&self.path)?;
        self.verify_parent(&parents)?;
        Ok(parents)
    }

    pub(super) fn open_for_delete(
        &self,
        parents: &Parents,
        access: u32,
        share: u32,
    ) -> io::Result<File> {
        let leaf = self
            .path
            .file_name()
            .ok_or_else(|| invalid("Missing filename."))?;
        open_delete_child(
            parents.directory(),
            leaf,
            access | self.list_access(),
            share,
        )
    }

    pub(super) fn verify_parent(&self, parents: &Parents) -> io::Result<()> {
        if parents.volume != self.volume || parents.id != self.parent {
            return Err(io::Error::other(
                "The drive or folder containing the selected item changed.",
            ));
        }
        Ok(())
    }

    pub(super) fn same_entry(&self, file: &File) -> io::Result<()> {
        let now = identity(file)?;
        if now.volume != self.original.volume
            || now.index != self.original.index
            || identity(&self.handle)? != now
            || is_walkable_directory(now.attributes) != self.is_walkable_directory()
            || (!self.is_walkable_directory() && now != self.original)
        {
            return Err(io::Error::other(
                "The selected entry changed. It was retained.",
            ));
        }
        Ok(())
    }

    pub(super) fn verify(&self, file: &File) -> io::Result<()> {
        self.same_entry(file)?;
        if self.is_walkable_directory() && Children::new().next(file)?.is_some() {
            return Err(io::Error::other(
                "The folder still contains an unfinished, skipped, or newly added entry.",
            ));
        }
        Ok(())
    }

    pub(super) fn remove(&self) -> io::Result<()> {
        let _slot = mutation_slot()?;
        let _parents = self.pin_original_parent()?;
        let file = open_entry(
            &self.path,
            FILE_READ_ATTRIBUTES.0 | DELETE.0 | self.list_access(),
            FILE_SHARE_READ.0,
        )?;
        self.verify(&file)?;
        // The kernel also enforces empty-only removal if a child arrives after verification.
        dispose(&file)
    }

    pub(super) fn remove_for_delete(&self) -> io::Result<()> {
        let _slot = mutation_slot()?;
        let parents = self.pin_delete_parent()?;
        let access = FILE_READ_ATTRIBUTES.0
            | DELETE.0
            | if self.is_readonly() {
                FILE_WRITE_ATTRIBUTES.0
            } else {
                0
            };
        let file = self.open_for_delete(&parents, access, FILE_SHARE_READ.0)?;
        self.verify(&file)?;
        storage::unlink(&file, self.is_readonly())
    }

    pub(super) fn is_in_recycle_bin(&self) -> bool {
        // A successful Shell batch alone cannot distinguish this entry from a
        // new occupant of its former name. Verify the pinned object's location.
        let mut path = vec![0u16; 512];
        loop {
            let length = unsafe {
                GetFinalPathNameByHandleW(raw(&self.handle), &mut path, FILE_NAME_NORMALIZED)
            } as usize;
            if length == 0 {
                return false;
            }
            if length >= path.len() {
                path.resize(length + 1, 0);
                continue;
            }
            let final_path = PathBuf::from(OsString::from_wide(&path[..length]));
            return final_path
                .components()
                .nth(2)
                .is_some_and(|part| part.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"));
        }
    }
}

/// Bind identities before any mutation or delayed clipboard acknowledgement.
/// Descendants precede parents and hard-linked names keep their own entries.
pub(super) fn capture_clipboard_tree(
    paths: &[PathBuf],
) -> (Vec<BoundEntry>, Vec<(PathBuf, io::Error)>) {
    capture_tree_using(paths, BoundEntry::capture, || false, |_, _, _| {})
}

pub(super) fn capture_delete_tree(
    paths: &[PathBuf],
    stopped: impl Fn() -> bool,
    checking: impl FnMut(&Path, usize, usize),
) -> (Vec<BoundEntry>, Vec<(PathBuf, io::Error)>) {
    capture_tree_using(paths, BoundEntry::capture_for_delete, stopped, checking)
}

fn capture_tree_using(
    paths: &[PathBuf],
    capture: fn(&Path) -> io::Result<BoundEntry>,
    stopped: impl Fn() -> bool,
    mut checking: impl FnMut(&Path, usize, usize),
) -> (Vec<BoundEntry>, Vec<(PathBuf, io::Error)>) {
    let mut stack = paths.to_vec();
    let mut seen = HashSet::new();
    let mut entries = Vec::new();
    let mut issues = Vec::new();
    while let Some(path) = stack.pop() {
        if stopped() {
            break;
        }
        if !seen.insert(path.clone()) {
            continue;
        }
        checking(&path, entries.len() + issues.len(), issues.len());
        let result = (|| {
            let entry = capture(&path)?;
            if entry.is_walkable_directory() {
                let parents = entry.pin_delete_parent()?;
                let guard =
                    entry.open_for_delete(&parents, FILE_READ_ATTRIBUTES.0, FILE_SHARE_READ.0)?;
                entry.same_entry(&guard)?;
                let mut children = Children::new();
                while !stopped() {
                    let Some((name, _)) = children.next(&guard)? else {
                        break;
                    };
                    stack.push(path.join(name));
                }
            }
            Ok(entry)
        })();
        match result {
            Ok(entry) => entries.push(entry),
            Err(error) => issues.push((path, error)),
        }
    }
    if !stopped() {
        entries.sort_by_cached_key(|entry| std::cmp::Reverse(entry.path.components().count()));
    }
    (entries, issues)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "Set AC_TEST_EXFAT_ENTRY to an existing entry directly under an exFAT drive root."]
    fn deletion_can_revalidate_an_entry_at_the_exfat_root() {
        let path = PathBuf::from(std::env::var_os("AC_TEST_EXFAT_ENTRY").unwrap());
        assert!(path.parent().unwrap().parent().is_none());
        let entry = BoundEntry::capture_for_delete(&path).unwrap();
        let parents = entry.pin_delete_parent().unwrap();
        let reopened = entry
            .open_for_delete(&parents, FILE_READ_ATTRIBUTES.0, SHARE)
            .unwrap();
        entry.same_entry(&reopened).unwrap();
    }

    #[test]
    fn delayed_shell_action_rejects_another_mount_with_the_same_entry_identity() {
        let fixture = crate::shell::tests::Fixture::new();
        let path = fixture.write("selected.txt");
        let mut entry = BoundEntry::capture(&path).unwrap();
        entry.pin_original_parent().unwrap();
        entry.volume = r"\\?\Volume{00000000-0000-0000-0000-000000000000}\".into();
        assert!(entry.pin_original_parent().is_err());
    }
}
