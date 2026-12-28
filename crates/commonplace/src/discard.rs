//! The removal sink behind "Move to trash" (spec row 7): the
//! freedesktop Trash, with enough memory to take the last move back.

use std::collections::HashSet;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use gtk4::prelude::*;
use gtk4::{gio, glib};
use trash::TrashItem;
use trash::os_limited::restore_all;

/// The Trash folders a file may go to: the home one, and the one at
/// the top of the drive the file is on. The crate's own listing looks
/// at every mounted drive, which is slow, and hangs on a dead one.
fn trash_folders(path: &Path) -> Vec<PathBuf> {
    let set = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    // In a Flatpak the plain name is the app's own data folder.
    let data = if crate::sandboxed() {
        "HOST_XDG_DATA_HOME"
    } else {
        "XDG_DATA_HOME"
    };
    let home = set(data)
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

/// Whether a receipt is for this file. The Trash may rename what it
/// takes, and its receipt holds the old path: whole in the home Trash,
/// and from the top of the drive in the others.
fn names(receipt: &Path, path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(receipt) else {
        return false;
    };
    let old = text.lines().find_map(|line| line.strip_prefix("Path="));
    let Some(old) = old.and_then(|old| glib::Uri::unescape_string(old, None)) else {
        return false;
    };
    let real = path.canonicalize();
    let parent = path.parent().and_then(|parent| parent.canonicalize().ok());
    let real = real.ok().or_else(|| Some(parent?.join(path.file_name()?)));
    let old = Path::new(old.as_str());
    [Some(path), real.as_deref()]
        .into_iter()
        .flatten()
        .any(|path| path == old || (old.is_relative() && path.ends_with(old)))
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
        if crate::sandboxed() {
            // The desktop does it, so the file is in the Trash that
            // other programs show.
            gio::File::for_path(path)
                .trash(gio::Cancellable::NONE)
                .map_err(io::Error::other)?;
        } else {
            // The crate's own message is its debug form.
            trash::delete(path).map_err(|error| match error {
                trash::Error::FileSystem { source, .. } => source,
                other => io::Error::other(other),
            })?;
        }
        self.paths.push(path.to_owned());
        // Another program may trash something at the same moment.
        let mut new = receipts(&folders)
            .into_iter()
            .filter(|receipt| !before.contains(receipt) && names(receipt, path));
        if let (Some(receipt), None) = (new.next(), new.next()) {
            self.items.push(TrashItem {
                id: receipt.into(),
                name: path.file_name().unwrap_or_default().to_owned(),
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

#[cfg(test)]
mod tests {
    use super::names;
    use std::fs;

    #[test]
    fn a_receipt_is_known_by_the_path_in_it() {
        let root = std::env::temp_dir().join(format!("commonplace-receipt-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let receipt = root.join("My note.0.md.trashinfo");
        let gone = root.join("My note.md");
        let says = |old: &str| {
            fs::write(
                &receipt,
                format!("[Trash Info]\nPath={old}\nDeletionDate=x\n"),
            )
            .unwrap();
            names(&receipt, &gone)
        };
        let folder = root.canonicalize().unwrap();
        let folder = folder.display();
        assert!(says(&format!("{folder}/My%20note.md")));
        assert!(says(&format!("{folder}/My note.md")));
        let last = root.file_name().unwrap().to_str().unwrap();
        assert!(says(&format!("{last}/My%20note.md")));
        assert!(!says(&format!("{folder}/My note 2.md")));
        assert!(!says("elsewhere/My%20note.md"));
        fs::remove_dir_all(root).unwrap();
    }
}
