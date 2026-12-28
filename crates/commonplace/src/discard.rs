//! The removal sink behind "Move to trash" (spec row 7): the
//! freedesktop Trash, with enough memory to take the last move back.

use std::collections::HashSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use trash::TrashItem;
use trash::os_limited::restore_all;

/// The Trash folders a file may go to: the home one, and the one at
/// the top of the drive the file is on. The crate's own listing looks
/// at every mounted drive, which is slow, and hangs on a dead one.
fn trash_folders(path: &Path) -> Vec<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    let home = set("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|home| Path::new(&home).join(".local/share")));
    let mut folders: Vec<PathBuf> = home.map(|data| data.join("Trash")).into_iter().collect();
    if let Ok(user) = std::fs::metadata("/proc/self").map(|own| own.uid()) {
        let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        for top in real.ancestors().skip(1) {
            folders.push(top.join(format!(".Trash-{user}")));
            folders.push(top.join(format!(".Trash/{user}")));
        }
    }
    folders
}

/// The receipts in those folders. One stands for each trashed file.
fn receipts(folders: &[PathBuf]) -> HashSet<PathBuf> {
    folders
        .iter()
        .filter_map(|folder| std::fs::read_dir(folder.join("info")).ok())
        .flatten()
        .filter_map(|entry| Some(entry.ok()?.path()))
        .collect()
}

/// Files moved to the Trash together.
#[derive(Default)]
pub struct Discarded {
    items: Vec<TrashItem>,
    pub paths: Vec<PathBuf>,
}

impl Discarded {
    /// Move one file to the Trash.
    pub fn take(&mut self, path: &Path) -> io::Result<()> {
        let folders = trash_folders(path);
        let before = receipts(&folders);
        trash::delete(path).map_err(io::Error::other)?;
        self.paths.push(path.to_owned());
        let name = path.file_name().unwrap_or_default().to_owned();
        // Another program may trash something at the same moment.
        let mut new = receipts(&folders).into_iter().filter(|receipt| {
            let own = receipt.file_name().unwrap_or_default().as_encoded_bytes();
            !before.contains(receipt) && own.starts_with(name.as_encoded_bytes())
        });
        if let (Some(receipt), None) = (new.next(), new.next()) {
            self.items.push(TrashItem {
                id: receipt.into(),
                name,
                original_parent: path.parent().unwrap_or(Path::new("/")).to_owned(),
                time_deleted: -1,
            });
        }
        Ok(())
    }

    /// Every file can be put back.
    pub fn can_restore(&self) -> bool {
        !self.items.is_empty() && self.items.len() == self.paths.len()
    }

    /// Put the files back where they were. A file that has taken the
    /// old place meanwhile is never overwritten.
    pub fn restore(self) -> io::Result<Vec<PathBuf>> {
        restore_all(self.items).map_err(io::Error::other)?;
        Ok(self.paths)
    }
}
