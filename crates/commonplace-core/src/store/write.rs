//! The store's write side: filename derivation with upstream's exact
//! rules (spec row 4, `NotationFileManager.m:412-456`), atomic
//! create/save (row 5: fsynced temp file, then publish), rename
//! without destination replacement, the delete boundary (row 7), reconciliation
//! (row 63), and the two-handle write coalescer (row 62).

use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use super::Store;
use crate::links::{LinkTarget, LinkTargets, rewrite_matching_links, wiki_links};
use crate::note::{Note, NoteBody, NoteTitle};

/// The default extension for new notes: upstream's PlainTextFormat
/// default (`NotationPrefs.m:252-262`, `md` force-inserted at index 0
/// by 3.0.1's `ensureMarkdownPathExtension`).
pub const DEFAULT_EXTENSION: &str = "md";

/// Save temporaries are dot-prefixed inside the collection folder:
/// `rename(2)` needs the same directory for atomicity, and the row-1
/// admission skips dot-files, so a crash mid-write can never leave a
/// half-written note that the next scan admits (row 4's divergence
/// note; upstream relied on extension-less random names).
pub const TEMP_PREFIX: &str = ".commonplace-tmp-";

/// The filename cap in bytes, upstream's 255 units over HFS now
/// measured the way Linux measures name limits (row 4).
pub const FILENAME_CAP_BYTES: usize = 255;

/// A write-path failure. Rename checks the source and publishes to
/// an unoccupied destination before removing the old path.
#[derive(Debug)]
pub enum WriteError {
    /// No note is loaded under this path.
    NoteNotFound { path: PathBuf },
    /// A rename to an empty (or whitespace-only) title: upstream
    /// rejects it in `_setTitleString:` (`NoteObject.m:793-795`).
    EmptyTitle,
    /// The links a rename was going to change are not the ones the
    /// caller was shown.
    LinksChanged(Box<RenamePreview>),
    /// The underlying filesystem refused.
    Io { path: PathBuf, source: io::Error },
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::NoteNotFound { path } => {
                write!(f, "no note loaded at {}", path.display())
            }
            WriteError::EmptyTitle => write!(f, "a note title cannot be empty"),
            WriteError::LinksChanged(_) => {
                write!(f, "the links to this note changed before the rename")
            }
            WriteError::Io { path, source } => {
                write!(f, "{}: {}", path.display(), source)
            }
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WriteError::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// What a rename does to the notes that link to the renamed one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenamePreview {
    /// Notes whose links will be rewritten to the new title.
    pub follow: Vec<PathBuf>,
    /// Notes with a link that could mean this note or another one.
    /// Those links stay as written.
    pub unsure: Vec<PathBuf>,
    /// Notes whose link reaches this note now and will not after the
    /// rename, because the new title is ambiguous or cannot be linked.
    pub lost: Vec<PathBuf>,
}

impl RenamePreview {
    pub fn is_empty(&self) -> bool {
        self.follow.is_empty() && self.unsure.is_empty() && self.lost.is_empty()
    }
}

struct RenamePlan {
    index: usize,
    renamed: Note,
    /// Every note whose links follow, with its new body.
    inbound: Vec<(PathBuf, String)>,
    preview: RenamePreview,
}

/// Truncate a title stem to the byte cap minus the reserve, at a char
/// boundary. Upstream: `filenameExpectingAdditionalCharCount:`
/// (`NSString_NV.m:223-229`) with the reserve `3 + ext + 2`
/// (`NotationFileManager.m:431`), counted in UTF-16 units over HFS;
/// here bytes over Linux (row 4).
fn truncate_to_cap(stem: &str, reserve: usize) -> String {
    let budget = FILENAME_CAP_BYTES.saturating_sub(reserve);
    if stem.len() <= budget {
        return stem.to_owned();
    }
    let mut cut = budget;
    while !stem.is_char_boundary(cut) {
        cut -= 1;
    }
    stem[..cut].to_owned()
}

/// Derive the filename for a title, under the row-4 rules:
/// `:` becomes `-`, a leading `.` becomes `_`, the title is truncated
/// to the byte cap minus a reserve of `3 + extension.len() + 2`, and
/// collisions are resolved by `.N` suffixes. `taken` answers whether
/// a candidate stem collides; the caller supplies the store's stems
/// (case-folded: upstream compared case-insensitively,
/// `NotationFileManager.m:444`) plus any disk existence check, and
/// excludes the note itself on rename (`note != aNote`, m:443).
pub fn derive_filename(
    title: &str,
    extension: &str,
    mut taken: impl FnMut(&str) -> bool,
) -> String {
    let mut stem = title.replace(|ch: char| ch == ':' || ch == '/' || ch.is_control(), "-");
    if stem.starts_with('.') {
        stem.replace_range(0..1, "_");
    }
    let reserve = 3 + extension.len() + 2;
    let stem = truncate_to_cap(&stem, reserve);

    let mut candidate = stem.clone();
    let mut iteration = 0u32;
    while taken(&candidate) {
        iteration += 1;
        candidate = format!("{stem}.{iteration}");
    }
    format!("{candidate}.{extension}")
}

impl Store {
    /// Rename a note, keeping its admitted extension and updating its
    /// stored title. Refuse a stale source or a destination taken
    /// during the write. Inbound links follow only when both their
    /// old labels and the new label uniquely identify the same note.
    pub fn rename_note(&mut self, path: &Path, new_title: &str) -> Result<Note, WriteError> {
        let plan = self.plan_rename(path, new_title)?;
        self.apply_rename(plan).map(|(note, _)| note)
    }

    /// Show what [`Self::rename_note`] would do to links, against the
    /// files as they are now.
    pub fn preview_rename(
        &self,
        path: &Path,
        new_title: &str,
    ) -> Result<RenamePreview, WriteError> {
        Ok(self.plan_rename(path, new_title)?.preview)
    }

    /// Rename only if the links are still the ones `seen` lists. Also
    /// returns the notes whose links could not be updated.
    pub fn rename_note_as_seen(
        &mut self,
        path: &Path,
        new_title: &str,
        seen: &RenamePreview,
    ) -> Result<(Note, Vec<PathBuf>), WriteError> {
        let plan = self.plan_rename(path, new_title)?;
        if plan.preview != *seen {
            return Err(WriteError::LinksChanged(Box::new(plan.preview)));
        }
        self.apply_rename(plan)
    }

    fn plan_rename(&self, path: &Path, new_title: &str) -> Result<RenamePlan, WriteError> {
        if new_title.trim().is_empty() {
            return Err(WriteError::EmptyTitle);
        }
        let index = self
            .index_of(path)
            .ok_or_else(|| WriteError::NoteNotFound {
                path: path.to_owned(),
            })?;
        let original = &self.notes[index];
        if new_title == original.display_title() {
            return Ok(RenamePlan {
                index,
                renamed: original.clone(),
                inbound: Vec::new(),
                preview: RenamePreview::default(),
            });
        }
        let source_error = |source| WriteError::Io {
            path: path.to_owned(),
            source,
        };

        // A competing title or destination might have appeared since
        // the caller loaded the store. Keep its snapshot for comparing
        // the still-loaded referrers and use the disk scan for resolution.
        let mut current = super::load_collection(&self.folder, self.options.clone())
            .map_err(|super::StoreError::FolderUnreadable { source, .. }| source_error(source))?
            .store;
        let current_index = current.index_of(path).ok_or_else(|| {
            source_error(io::Error::new(
                io::ErrorKind::NotFound,
                "rename source is no longer a note",
            ))
        })?;
        let before = LinkTargets::build(current.notes());
        let loaded = LinkTargets::build(self.notes());

        self.check_collection_parent(path).map_err(source_error)?;
        let parent = path.parent().unwrap_or(&self.folder);
        let extension = path
            .extension()
            .filter(|extension| self.options.admits(extension))
            .and_then(|extension| extension.to_str())
            .unwrap_or(self.options.default_extension());
        let stems = current.taken_stems(parent, Some(path));
        let filename = derive_filename(new_title, extension, |candidate| {
            let destination = parent.join(format!("{candidate}.{extension}"));
            stems.contains(&candidate.to_lowercase())
                || (destination != path && destination.symlink_metadata().is_ok())
        });
        let mut renamed = original.clone();
        renamed.path = parent.join(filename);
        let content = rewrite_title_in_content(original.body.as_str(), new_title);
        update_note_body(&mut renamed, &content);

        current.notes[current_index] = renamed.clone();
        let after = LinkTargets::build(current.notes());
        let label = renamed.display_title();
        let sample = format!("[[{label}]]");
        let label_is_valid = wiki_links(&sample)
            .first()
            .is_some_and(|link| link.text == label);
        let mut inbound = Vec::new();
        if label_is_valid && after.resolve(label) == LinkTarget::Unique(current_index) {
            let follows_source = |old_label: &str| {
                loaded.resolve(old_label) == LinkTarget::Unique(index)
                    && before.resolve(old_label) == LinkTarget::Unique(current_index)
            };
            for (referrer_index, referrer) in self.notes.iter().enumerate() {
                if referrer_index == index {
                    continue;
                }
                if let Some(body) =
                    rewrite_matching_links(referrer.body.as_str(), label, follows_source)
                {
                    inbound.push((referrer.path.clone(), body));
                }
            }
            if let Some(body) = rewrite_matching_links(renamed.body.as_str(), label, follows_source)
            {
                update_note_body(&mut renamed, &body);
            }
        }

        let links = self.link_index();
        let backlinks = links.backlinks_for(index);
        let paths = |sources: &[usize]| {
            sources
                .iter()
                .filter(|&&source| source != index)
                .map(|&source| self.notes[source].path.clone())
                .collect::<Vec<_>>()
        };
        let follow: Vec<PathBuf> = inbound.iter().map(|(path, _)| path.clone()).collect();
        let mut lost = paths(backlinks.definite);
        lost.retain(|path| !follow.contains(path));
        let preview = RenamePreview {
            unsure: paths(backlinks.candidates),
            follow,
            lost,
        };
        Ok(RenamePlan {
            index,
            renamed,
            inbound,
            preview,
        })
    }

    fn apply_rename(&mut self, plan: RenamePlan) -> Result<(Note, Vec<PathBuf>), WriteError> {
        let RenamePlan {
            index,
            mut renamed,
            inbound,
            ..
        } = plan;
        if renamed == self.notes[index] {
            return Ok((renamed, Vec::new()));
        }
        write_renamed_note(&self.notes[index], &renamed)?;
        if let Ok(meta) = fs::metadata(&renamed.path) {
            renamed.mtime = meta.modified().unwrap_or(renamed.mtime);
            renamed.created = meta.created().unwrap_or(renamed.created);
            renamed.size = meta.len();
        }
        self.notes[index] = renamed.clone();
        self.reindex();

        // Referrer updates are best effort. In particular, an edit
        // made outside this store takes precedence over a link rewrite.
        let mut missed = Vec::new();
        for (path, body) in inbound {
            let saved = self
                .find_by_path(&path)
                .cloned()
                .is_some_and(|note| self.save_note_if_unchanged(&note, &body).is_ok());
            if !saved {
                missed.push(path);
            }
        }
        Ok((renamed, missed))
    }

    /// Add and remove tags on one note (see [`crate::tags::edit_tags`]),
    /// unless its file changed since it was loaded.
    pub fn edit_tags(
        &mut self,
        path: &Path,
        add: &[String],
        remove: &[String],
    ) -> Result<Note, WriteError> {
        let Some(note) = self.find_by_path(path).cloned() else {
            return Err(WriteError::NoteNotFound {
                path: path.to_owned(),
            });
        };
        let body = crate::tags::edit_tags(note.body.as_str(), add, remove);
        if body == note.body.as_str() {
            return Ok(note);
        }
        self.save_note_if_unchanged(&note, &body)
    }

    /// Delete a note through the injected removal sink: the engine
    /// never links a trash dependency (row 7), so the caller decides
    /// freedesktop-trash (the app crate wires the `trash` crate at
    /// Phase 10+) or plain unlink (the CLI may). A sink failure
    /// leaves the note loaded; a success removes it from the arena.
    pub fn delete_note(
        &mut self,
        path: &Path,
        remove: impl FnOnce(&Path) -> io::Result<()>,
    ) -> Result<(), WriteError> {
        let index = match self.index_of(path) {
            Some(index) => index,
            None => {
                return Err(WriteError::NoteNotFound {
                    path: path.to_owned(),
                });
            }
        };
        let disk_path = self.notes[index].path.clone();
        remove(&disk_path).map_err(|source| WriteError::Io {
            path: disk_path,
            source,
        })?;
        self.notes.remove(index);
        self.reindex();
        Ok(())
    }

    /// Create a note: the file's content is the title as the first
    /// line followed by the body, so a reload re-derives the same
    /// display title (row 55's content-derived rule). The filename
    /// comes from [`derive_filename`] against the store's stems and
    /// the folder's disk state; the write is atomic (row 5).
    pub fn create_note(&mut self, title: &str, body: &str) -> Result<Note, WriteError> {
        if title.trim().is_empty() {
            return Err(WriteError::EmptyTitle);
        }
        let (directory, title) = self.creation_target(title)?;
        let mut stems = self.taken_stems(&directory, None);
        let content = format!("{title}\n{body}");
        let extension = self.options.default_extension();
        let path = write_new_note(&directory, title, extension, &content, None, &mut stems)?;

        let note = build_note(
            path.clone(),
            &NoteBody::from_utf8(content.as_bytes()).unwrap(),
        );
        self.notes.push(note.clone());
        self.reindex();
        Ok(note)
    }

    /// Bring in notes written elsewhere, their text as it is. A note
    /// whose text the folder already holds is left out, so importing
    /// twice adds nothing. One failure does not stop the rest.
    pub fn import_notes(&mut self, notes: Vec<ImportedNote>) -> ImportReport {
        let mut report = ImportReport::default();
        let directory = self.folder.clone();
        let mut stems = self.taken_stems(&directory, None);
        let mut held: std::collections::HashSet<String> = self
            .notes
            .iter()
            .map(|note| note.body.as_str().to_owned())
            .collect();
        for incoming in notes {
            let text =
                NoteBody::from_utf8(incoming.text.as_bytes()).expect("imported text is UTF-8");
            if held.contains(text.as_str()) {
                report.held += 1;
                continue;
            }
            let title = incoming
                .name
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| {
                    let (title, title_override, _) =
                        super::title_fields(text.as_str(), Path::new(""));
                    title_override.unwrap_or_else(|| title.as_str().to_owned())
                });
            let extension = incoming
                .extension
                .filter(|extension| self.options.admits(std::ffi::OsStr::new(extension)))
                .unwrap_or_else(|| self.options.default_extension().to_owned());
            let written = write_new_note(
                &directory,
                &title,
                &extension,
                text.as_str(),
                incoming.modified,
                &mut stems,
            );
            match written {
                Ok(path) => {
                    held.insert(text.as_str().to_owned());
                    self.notes.push(build_note(path.clone(), &text));
                    report.added.push(path);
                }
                Err(error) => report.failed.push(error),
            }
        }
        self.reindex();
        report
    }

    fn check_collection_parent(&self, path: &Path) -> io::Result<()> {
        if !self.options.recursive {
            return Ok(());
        }
        let Some(relative) = path
            .parent()
            .and_then(|parent| parent.strip_prefix(&self.folder).ok())
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Path is outside the collection",
            ));
        };
        let mut directory = self.folder.clone();
        for part in relative.components() {
            let std::path::Component::Normal(part) = part else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Invalid collection path",
                ));
            };
            directory.push(part);
            if !directory.symlink_metadata()?.is_dir() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Collection path no longer names a directory",
                ));
            }
        }
        Ok(())
    }

    fn creation_target<'a>(&self, title: &'a str) -> Result<(PathBuf, &'a str), WriteError> {
        if !self.options.recursive || !title.contains('/') {
            return Ok((self.folder.clone(), title));
        }
        let invalid = |path: PathBuf| WriteError::Io {
            path,
            source: io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use a relative path inside the collection",
            ),
        };
        let parts: Vec<_> = title.split('/').map(str::trim).collect();
        if parts
            .iter()
            .any(|part| part.is_empty() || part.starts_with('.') || part.contains('\0'))
        {
            return Err(invalid(self.folder.join(title)));
        }
        let (name, parents) = parts.split_last().expect("split has at least one part");
        let mut directory = self.folder.clone();
        for folder in parents {
            directory.push(folder);
            match directory.symlink_metadata() {
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => return Err(invalid(directory)),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    fs::create_dir(&directory).map_err(|source| WriteError::Io {
                        path: directory.clone(),
                        source,
                    })?;
                }
                Err(source) => {
                    return Err(WriteError::Io {
                        path: directory,
                        source,
                    });
                }
            }
        }
        Ok((directory, name))
    }

    /// Save a new body over an existing note: temp file, fsync,
    /// `rename(2)` replace (row 5), then the in-memory note updates
    /// from a re-stat. The display title re-derives from the new
    /// body's first line (row 55's invariant: the list always shows
    /// the content's first line) while the FILENAME stays put:
    /// upstream applied the first-line title at creation/import/sync
    /// only and never renamed on body edits (map section 4). Callers
    /// that also re-tag or re-link must re-run their indexes; a
    /// structural consumer (the Phase 3 filter state) must be reset.
    pub fn save_note(&mut self, path: &Path, new_body: &str) -> Result<Note, WriteError> {
        self.save_note_inner(path, new_body, None)
    }

    /// Save against the note the editor loaded, even if the store has
    /// since reconciled. A changed or missing file leaves the draft
    /// in the caller's hands.
    pub fn save_note_if_unchanged(
        &mut self,
        original: &Note,
        new_body: &str,
    ) -> Result<Note, WriteError> {
        self.save_note_inner(&original.path, new_body, Some(original))
    }

    fn save_note_inner(
        &mut self,
        path: &Path,
        new_body: &str,
        original: Option<&Note>,
    ) -> Result<Note, WriteError> {
        let index = match self.index_of(path) {
            Some(index) => index,
            None => {
                return Err(WriteError::NoteNotFound {
                    path: path.to_owned(),
                });
            }
        };
        let write = || {
            self.check_collection_parent(path)?;
            // A linked note is saved where it lives.
            let target = fs::canonicalize(path)?;
            let dir = target.parent().unwrap_or(Path::new("."));
            let staged = StagedNote::new(dir, new_body.as_bytes())?;
            staged.keep_mode(&target)?;
            let _turn = take_turn(dir);
            self.check_collection_parent(path)?;
            match original {
                Some(original) => replace_note(&staged.path, &target, original),
                None => fs::rename(&staged.path, &target),
            }
        };
        write().map_err(|source| WriteError::Io {
            path: path.to_owned(),
            source,
        })?;
        let meta = fs::metadata(path).map_err(|source| WriteError::Io {
            path: path.to_owned(),
            source,
        })?;
        self.revision = super::next_revision();
        let note = &mut self.notes[index];
        update_note_body(note, new_body);
        note.created = meta
            .created()
            .unwrap_or(meta.modified().unwrap_or(SystemTime::UNIX_EPOCH));
        note.mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
        note.size = meta.len();
        Ok(note.clone())
    }
}

fn update_note_body(note: &mut Note, body: &str) {
    note.body = NoteBody::of(body);
    (note.title, note.title_override, note.folded_title) = super::title_fields(body, &note.path);
}

/// Take turns with other Commonplace saves in this folder, through an
/// advisory lock on the directory itself, so there is no lock file. A
/// filesystem without locks, or a holder that will not let go, does
/// not stop a save: the snapshot check still stands.
pub(crate) fn take_turn(folder: &Path) -> Option<fs::File> {
    lock_directory(folder, fs::File::try_lock)
}

pub(super) fn take_read_turn(folder: &Path) -> Option<fs::File> {
    lock_directory(folder, fs::File::try_lock_shared)
}

fn lock_directory(
    folder: &Path,
    try_lock: fn(&fs::File) -> Result<(), fs::TryLockError>,
) -> Option<fs::File> {
    let folder = fs::File::open(folder).ok()?;
    let started = std::time::Instant::now();
    loop {
        match try_lock(&folder) {
            Ok(()) => return Some(folder),
            Err(fs::TryLockError::WouldBlock) if started.elapsed() < TURN_WAIT => {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(_) => return None,
        }
    }
}

const TURN_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// Write a file for a note that does not exist yet, under a name no
/// other entry has.
fn write_new_note(
    directory: &Path,
    title: &str,
    extension: &str,
    content: &str,
    modified: Option<SystemTime>,
    stems: &mut Vec<String>,
) -> Result<PathBuf, WriteError> {
    let staging_error = |source| WriteError::Io {
        path: directory.to_owned(),
        source,
    };
    let staged = StagedNote::new(directory, content.as_bytes()).map_err(staging_error)?;
    if let Some(modified) = modified {
        fs::File::options()
            .write(true)
            .open(&staged.path)
            .and_then(|file| file.set_modified(modified))
            .map_err(staging_error)?;
    }
    publish_named(&staged, directory, title, extension, stems)
        .map_err(|(path, source)| WriteError::Io { path, source })
}

/// Put a staged file in the folder under the first name for `title`
/// that nothing has.
fn publish_named(
    staged: &StagedNote,
    directory: &Path,
    title: &str,
    extension: &str,
    stems: &mut Vec<String>,
) -> Result<PathBuf, (PathBuf, io::Error)> {
    loop {
        let filename = derive_filename(title, extension, |candidate| {
            stems.contains(&candidate.to_lowercase())
        });
        let path = directory.join(&filename);
        let published = publish_new_note(&staged.path, &path);
        // A collision is remembered too, even if the other entry
        // vanishes before the next attempt.
        let stem = path.file_stem().expect("derived filename has a stem");
        stems.push(stem.to_string_lossy().to_lowercase());
        match published {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err((path, error)),
        }
    }
}

/// Write one exported file under a free name. Exports can be made
/// again, so they do not wait for the disk.
pub(crate) fn write_export(
    directory: &Path,
    title: &str,
    extension: &str,
    content: &str,
    stems: &mut Vec<String>,
) -> io::Result<PathBuf> {
    let staged = StagedNote::write(directory, content.as_bytes(), false)?;
    publish_named(&staged, directory, title, extension, stems).map_err(|(_, error)| error)
}

/// The names taken in a folder by files of one kind.
pub(crate) fn stems_of(directory: &Path, extension: &str) -> Vec<String> {
    let entries = fs::read_dir(directory).into_iter().flatten().flatten();
    entries
        .map(|entry| PathBuf::from(entry.file_name()))
        .filter(|name| {
            name.extension()
                .is_some_and(|end| end.eq_ignore_ascii_case(extension))
        })
        .filter_map(|name| Some(name.file_stem()?.to_string_lossy().to_lowercase()))
        .collect()
}

pub(crate) fn parent_folder(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// Replace a file that is not a note in one step, where it really
/// lives. A folder that takes no new file, or a file that is a mount
/// of its own, gets a plain write.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let replaced = StagedNote::new(parent_folder(&target), bytes).and_then(|staged| {
        if target.exists() {
            staged.keep_mode(&target)?;
        }
        fs::rename(&staged.path, &target)
    });
    replaced.or_else(|error| match error.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ResourceBusy => fs::write(&target, bytes),
        _ => Err(error),
    })
}

/// Put the staged file in the note's place, unless the note changed
/// since `original` was read. The two swap in one step, so the file
/// that was replaced can be looked at after the fact: a writer that got
/// in between the check and the swap is put back.
fn replace_note(staged: &Path, target: &Path, original: &Note) -> io::Result<()> {
    check_snapshot_at(target, original)?;
    match rename_with(staged, target, RENAME_EXCHANGE) {
        Ok(()) => {}
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            return fs::rename(staged, target);
        }
        Err(error) => return Err(error),
    }
    if let Err(changed) = check_snapshot_at(staged, original) {
        rename_with(staged, target, RENAME_EXCHANGE)?;
        return Err(changed);
    }
    Ok(())
}

fn check_note_snapshot(note: &Note) -> io::Result<()> {
    check_snapshot_at(&note.path, note)
}

/// Whether the file at `path` is still the one `note` was read from.
fn check_snapshot_at(path: &Path, note: &Note) -> io::Result<()> {
    let bytes = fs::read(path)?;
    let metadata = fs::metadata(path)?;
    let unchanged = metadata.len() == note.size
        && metadata.modified().unwrap_or(note.mtime) == note.mtime
        && metadata.created().unwrap_or(note.created) == note.created
        && NoteBody::from_utf8(&bytes).as_ref() == Ok(&note.body);
    if unchanged {
        Ok(())
    } else {
        Err(io::Error::other("note changed since it was loaded"))
    }
}

fn write_renamed_note(original: &Note, renamed: &Note) -> Result<(), WriteError> {
    let source_error = |source| WriteError::Io {
        path: original.path.clone(),
        source,
    };
    let destination_error = |source| WriteError::Io {
        path: renamed.path.clone(),
        source,
    };
    let body = renamed.body.as_str().as_bytes();
    let folder = renamed.path.parent().unwrap_or(Path::new("."));
    let staged = StagedNote::new(folder, body).map_err(destination_error)?;
    staged.keep_mode(&original.path).map_err(source_error)?;
    let _turn = take_turn(folder);
    let source_entry = original.path.symlink_metadata().map_err(source_error)?;
    check_note_snapshot(original).map_err(source_error)?;
    if original.path == renamed.path {
        return replace_note(&staged.path, &renamed.path, original).map_err(destination_error);
    }

    // Publish complete bytes without replacing another file. Keep
    // the old file until publication succeeds and it is rechecked.
    let staged_entry = staged.path.symlink_metadata().map_err(destination_error)?;
    publish_new_note(&staged.path, &renamed.path).map_err(destination_error)?;
    finish_rename(original, renamed, &source_entry, &staged_entry).map_err(source_error)
}

/// Remove the source after publication, or roll back our published destination.
fn finish_rename(
    original: &Note,
    renamed: &Note,
    source_entry: &fs::Metadata,
    staged_entry: &fs::Metadata,
) -> io::Result<()> {
    let remove_source = || {
        check_note_snapshot(original)?;
        if !same_file(source_entry, &original.path.symlink_metadata()?) {
            return Err(io::Error::other("rename source was replaced"));
        }
        fs::remove_file(&original.path)
    };
    if let Err(source) = remove_source() {
        if renamed
            .path
            .symlink_metadata()
            .is_ok_and(|entry| same_file(staged_entry, &entry))
            && fs::read(&renamed.path).is_ok_and(|bytes| bytes == renamed.body.as_str().as_bytes())
        {
            let _ = fs::remove_file(&renamed.path);
        }
        return Err(source);
    }
    Ok(())
}

#[cfg(unix)]
fn same_file(first: &fs::Metadata, second: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    first.dev() == second.dev() && first.ino() == second.ino()
}

#[cfg(not(unix))]
fn same_file(first: &fs::Metadata, second: &fs::Metadata) -> bool {
    first
        .created()
        .is_ok_and(|created| second.created().ok() == Some(created))
        && first.len() == second.len()
        && first.modified().ok() == second.modified().ok()
}

/// Give a note's content a new title: through its `Title:` key when it
/// has one, else in the title line, keeping heading marks. A first
/// line that says more than its title does (a whole paragraph, or text
/// after a tab) is content, so the new title goes above it.
fn rewrite_title_in_content(content: &str, new_title: &str) -> String {
    let start = crate::metadata::text_offset(content);
    let (block, rest) = content.split_at(start);
    if crate::metadata::parse_metadata(block)
        .metadata
        .title()
        .is_none()
    {
        let text = rest.trim_start();
        let above = &rest[..rest.len() - text.len()];
        if text.is_empty() {
            return if start == 0 {
                format!("{new_title}{content}")
            } else {
                insert_title_key(block, new_title) + rest
            };
        }
        let line = text.lines().next().unwrap_or_default();
        let marks = crate::note::heading_marks(line);
        let words = &line[marks..];
        return if NoteTitle::from_body(words).as_str() == words {
            let tail = &text[line.len()..];
            format!("{block}{above}{}{new_title}{tail}", &line[..marks])
        } else {
            let newline = if text[line.len()..].starts_with("\r\n") {
                "\r\n"
            } else {
                "\n"
            };
            format!("{block}{above}{new_title}{newline}{newline}{text}")
        };
    }
    let mut rebuilt = String::with_capacity(content.len() + new_title.len());
    // Replace the existing Title line's value in place.
    for line in block.split_inclusive('\n') {
        if crate::metadata::is_fence(line.trim_end_matches(['\r', '\n'])) || line.trim().is_empty()
        {
            rebuilt.push_str(line);
            continue;
        }
        if let Some((key, _)) = crate::metadata::meta_line(line.trim_end_matches(['\r', '\n']))
            && crate::metadata::normalize_key(key) == "title"
        {
            // Keep the line's own terminator: CRLF stays CRLF.
            let terminator = if line.ends_with("\r\n") {
                "\r\n"
            } else if line.ends_with('\n') {
                "\n"
            } else {
                ""
            };
            rebuilt.push_str(&format!("{key}: {new_title}{terminator}"));
            continue;
        }
        rebuilt.push_str(line);
    }
    rebuilt + rest
}

/// Add a `Title:` line at a block's top: right after an opening fence,
/// else at the very start.
fn insert_title_key(block: &str, new_title: &str) -> String {
    let fence = block.split_inclusive('\n').next().unwrap_or_default();
    let at = if crate::metadata::is_fence(fence.trim_end_matches(['\r', '\n'])) {
        fence.len()
    } else {
        0
    };
    let ending = if fence.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    format!("{}Title: {new_title}{ending}{}", &block[..at], &block[at..])
}

struct StagedNote {
    path: PathBuf,
}

impl StagedNote {
    fn new(dir: &Path, bytes: &[u8]) -> io::Result<Self> {
        Self::write(dir, bytes, true)
    }

    fn write(dir: &Path, bytes: &[u8], durable: bool) -> io::Result<Self> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let count = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let unique = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = dir.join(format!(
            "{TEMP_PREFIX}{}-{unique}-{count}.tmp",
            std::process::id()
        ));
        let mut file = fs::File::create_new(&path)?;
        let staged = Self { path };
        let written = file.write_all(bytes).and_then(|()| match durable {
            true => file.sync_all(),
            false => Ok(()),
        });
        drop(file);
        written?;
        Ok(staged)
    }

    /// Take over the permissions of the note this will replace.
    fn keep_mode(&self, note: &Path) -> io::Result<()> {
        let permissions = fs::metadata(note)?.permissions();
        fs::set_permissions(&self.path, permissions)
    }
}

impl Drop for StagedNote {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

const RENAME_NOREPLACE: u32 = 1;
const RENAME_EXCHANGE: u32 = 2;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn rename_with(from: &Path, to: &Path, flags: u32) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint};
    use std::os::unix::ffi::OsStrExt;

    const AT_FDCWD: c_int = -100;

    unsafe extern "C" {
        fn renameat2(
            olddirfd: c_int,
            oldpath: *const c_char,
            newdirfd: c_int,
            newpath: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }

    let old = CString::new(from.as_os_str().as_bytes())?;
    let new = CString::new(to.as_os_str().as_bytes())?;
    // SAFETY: Both pointers are valid, NUL-terminated pathnames for
    // the duration of the call. AT_FDCWD permits relative paths.
    let result = unsafe { renameat2(AT_FDCWD, old.as_ptr(), AT_FDCWD, new.as_ptr(), flags) };
    if result == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn rename_with(_: &Path, _: &Path, _: u32) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Linux's no-replace rename also works on filesystems like FAT,
/// where hard-link publication alone would reject note creation.
fn publish_new_note(temp: &Path, path: &Path) -> io::Result<()> {
    match rename_with(temp, path, RENAME_NOREPLACE) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            fs::hard_link(temp, path)
        }
        result => result,
    }
}

/// Build an in-memory `Note` from a file on disk: the shared tail of
/// load and create.
fn build_note(path: PathBuf, body: &NoteBody) -> Note {
    let (title, title_override, folded_title) = super::title_fields(body.as_str(), &path);
    let meta = fs::metadata(&path).ok();
    let now = SystemTime::UNIX_EPOCH;
    Note {
        path,
        title_override,
        folded_title,
        title,
        body: body.clone(),
        created: meta.as_ref().and_then(|m| m.created().ok()).unwrap_or(now),
        mtime: meta.as_ref().and_then(|m| m.modified().ok()).unwrap_or(now),
        size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
    }
}

/// A note from outside the folder, for [`Store::import_notes`].
#[derive(Debug, Default, Clone)]
pub struct ImportedNote {
    pub text: String,
    /// The file name to take. The title gives one otherwise.
    pub name: Option<String>,
    /// Used if the folder admits it.
    pub extension: Option<String>,
    pub modified: Option<SystemTime>,
}

#[derive(Debug, Default)]
pub struct ImportReport {
    pub added: Vec<PathBuf>,
    /// Notes whose text the folder already had.
    pub held: usize,
    pub failed: Vec<WriteError>,
}

/// What one reconciliation pass changed (row 63). Paths are the
/// collection-folder paths as loaded.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ReconcileReport {
    pub added: Vec<PathBuf>,
    pub removed: Vec<PathBuf>,
    /// Paths whose `(mtime, size)` changed on disk: the note was
    /// re-read and replaced.
    pub updated: Vec<PathBuf>,
    /// Load warnings from the freshly scanned entries.
    pub warnings: Vec<crate::store::LoadWarning>,
}

impl Store {
    /// Reconcile the store against the folder (row 63): one fresh
    /// admission-controlled scan, diffed by path. New paths join,
    /// vanished paths leave, and a path whose `(mtime, size)` moved is
    /// re-read from disk - upstream's change triple
    /// (`NotationDirectoryManager.m:358-360`) minus the attribute-mod
    /// leg, which has no Linux analog. `rename(2)`-based external
    /// saves arrive here as remove+add; `statx` btime survives, so
    /// `created` stays stable across such renames. The inotify layer
    /// (Phase 10) calls this as its fallback truth.
    pub fn reconcile(&mut self, folder: &Path) -> Result<ReconcileReport, super::StoreError> {
        let mut outcome = crate::store::load_collection(folder, self.options.clone())?;
        if folder == self.folder {
            // An external atomic replacement can leave a live path out of
            // a directory walk. Check previously admitted files by name.
            let mut recovered = Vec::new();
            for note in &self.notes {
                let path = &note.path;
                if outcome.store.find_by_path(path).is_some()
                    || self.check_collection_parent(path).is_err()
                    || !path.symlink_metadata().is_ok_and(|meta| {
                        meta.is_file() || (!self.options.recursive && meta.is_symlink())
                    })
                {
                    continue;
                }
                if let Some(note) = super::load_entry(
                    path.file_name().unwrap_or_default(),
                    path,
                    &self.options,
                    &mut outcome.warnings,
                ) {
                    recovered.push(note);
                }
            }
            if !recovered.is_empty() {
                outcome.store.notes.extend(recovered);
                outcome.store.reindex();
            }
            outcome
                .warnings
                .sort_by(|a, b| super::warning_path(a).cmp(super::warning_path(b)));
        }
        let mut report = ReconcileReport {
            warnings: outcome.warnings,
            ..ReconcileReport::default()
        };

        // Diff by path: what the fresh scan sees vs what we hold.
        for fresh in outcome.store.notes() {
            match self.index_of(&fresh.path) {
                None => report.added.push(fresh.path.clone()),
                Some(i) => {
                    let current = &self.notes[i];
                    if current.mtime != fresh.mtime || current.size != fresh.size {
                        report.updated.push(fresh.path.clone());
                    }
                }
            }
        }
        for current in self.notes() {
            if outcome.store.find_by_path(&current.path).is_none() {
                report.removed.push(current.path.clone());
            }
        }

        // An event with nothing behind it leaves the revision alone,
        // so searches keep their running state.
        if self.notes == outcome.store.notes {
            return Ok(report);
        }

        // The fresh store is the truth; adopt its arena and folder.
        self.revision = outcome.store.revision;
        self.notes = outcome.store.notes;
        self.by_path = outcome.store.by_path;
        self.folder = outcome.store.folder;
        Ok(report)
    }
}

/// The two-handle write coalescer (row 62), the port of upstream's
/// asymmetry (`NotationController.m:1082-1100`): an edit
/// cancel-and-rearms the 2.7 s write debounce but NEVER the 15 s
/// cadence timer ("next user change always invalidates queued write
/// from performSelector, but not queued write from timer", the
/// source comment at m:1086), so typing coalesces yet every change
/// is due to flush within 15 s of the first unsaved one. The Windows port
/// plans to use this scheduler over injected `Instant`s. The Linux desktop
/// uses a 350 ms GLib debounce and flushes on note switch, close, and external
/// editor launch. The CLI writes synchronously.
#[derive(Debug, Default, Clone)]
pub struct WriteCoalescer {
    edit_deadline: Option<std::time::Instant>,
    cadence_deadline: Option<std::time::Instant>,
}

/// Which handle a [`WriteCoalescer::tick`] fired. Either means "flush
/// the pending writes now"; both handles clear with the fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoalesceFire {
    /// The edit debounce ran out: the user stopped typing for 2.7 s.
    EditDebounce,
    /// The cadence ran out: 15 s elapsed since the first unsaved
    /// edit, regardless of ongoing typing.
    Cadence,
}

impl WriteCoalescer {
    /// Upstream: `performSelector ... afterDelay:2.7`
    /// (NotationController.m:1100).
    pub const EDIT_DEBOUNCE: std::time::Duration = std::time::Duration::from_millis(2700);
    /// Upstream: the `changeWritingTimer` at 15.0 s
    /// (NotationController.m:1082-1084).
    pub const CADENCE: std::time::Duration = std::time::Duration::from_secs(15);

    /// A user edit: rearm the debounce (cancelling any queued
    /// debounce write), and start the cadence if it is not already
    /// running (an edit never postpones a running cadence).
    pub fn note_edited(&mut self, now: std::time::Instant) {
        self.edit_deadline = Some(now + Self::EDIT_DEBOUNCE);
        if self.cadence_deadline.is_none() {
            self.cadence_deadline = Some(now + Self::CADENCE);
        }
    }

    /// Advance the clock: `Some(fire)` when a handle is due (flush
    /// now; both handles clear), `None` while both wait.
    pub fn tick(&mut self, now: std::time::Instant) -> Option<CoalesceFire> {
        let edit_due = self.edit_deadline.map(|d| d <= now);
        let cadence_due = self.cadence_deadline.map(|d| d <= now);
        let fire = match (edit_due, cadence_due) {
            (Some(true), Some(true)) => {
                let cadence_first = self.cadence_deadline.unwrap() < self.edit_deadline.unwrap();
                if cadence_first {
                    CoalesceFire::Cadence
                } else {
                    CoalesceFire::EditDebounce
                }
            }
            (Some(true), _) => CoalesceFire::EditDebounce,
            (_, Some(true)) => CoalesceFire::Cadence,
            _ => return None,
        };
        self.clear();
        Some(fire)
    }

    /// A completed flush (the caller wrote everything through): both
    /// handles clear, matching upstream's post-write timer
    /// invalidation.
    pub fn flushed(&mut self) {
        self.clear();
    }

    fn clear(&mut self) {
        self.edit_deadline = None;
        self.cadence_deadline = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn taken_of<'a>(existing: &[&'a str]) -> impl FnMut(&str) -> bool + 'a {
        let owned: Vec<String> = existing.iter().map(|s| s.to_lowercase()).collect();
        move |candidate: &str| owned.iter().any(|stem| *stem == candidate.to_lowercase())
    }

    // Golden tables for the row-4 derivation.

    #[test]
    fn colon_becomes_hyphen() {
        assert_eq!(derive_filename("a:b:c", "md", taken_of(&[])), "a-b-c.md");
    }

    #[test]
    fn leading_dot_becomes_underscore() {
        assert_eq!(
            derive_filename(".hidden", "md", taken_of(&[])),
            "_hidden.md"
        );
    }

    #[test]
    fn first_collision_takes_dot_one() {
        assert_eq!(
            derive_filename("hello", "md", taken_of(&["hello"])),
            "hello.1.md"
        );
    }

    #[test]
    fn stacked_collisions_increment() {
        assert_eq!(
            derive_filename("hello", "md", taken_of(&["hello", "hello.1", "hello.2"])),
            "hello.3.md"
        );
    }

    #[test]
    fn collisions_are_case_insensitive() {
        assert_eq!(
            derive_filename("hello", "md", taken_of(&["HELLO"])),
            "hello.1.md"
        );
        assert_eq!(
            derive_filename("HELLO", "md", taken_of(&["hello"])),
            "HELLO.1.md"
        );
    }

    #[test]
    fn long_titles_truncate_to_the_byte_cap_minus_reserve() {
        // ASCII: cap 255, reserve 3 + 2 + 2 = 7, stem budget 248
        let long = "a".repeat(400);
        let name = derive_filename(&long, "md", taken_of(&[]));
        let stem = name.strip_suffix(".md").unwrap();
        assert_eq!(stem.len(), 248);
        assert_eq!(name.len(), 248 + 3);
    }

    #[test]
    fn truncation_never_splits_a_char() {
        // 130 two-byte chars: byte budget 248 lands mid-char; the cut
        // must back up to a boundary
        let long = "é".repeat(130);
        let name = derive_filename(&long, "md", taken_of(&[]));
        let stem = name.strip_suffix(".md").unwrap();
        assert!(stem.chars().all(|c| c == 'é'));
        assert!(stem.len() <= 248);
        assert!(stem.len() + 2 > 246);
    }

    #[test]
    fn unicode_survives_sanitization() {
        assert_eq!(
            derive_filename("café_notes", "md", taken_of(&[])),
            "café_notes.md"
        );
    }

    // Create and save, against a real scratch folder.

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "commonplace-write-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn cleanup(dir: &Path) {
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn create_writes_title_first_body_and_indexes_it() {
        let dir = scratch("create");
        let outcome = crate::store::load_folder(&dir).unwrap();
        let mut store = outcome.store;
        let note = store
            .create_note("My New Note", "the body text\nline two")
            .unwrap();
        assert_eq!(note.title.as_str(), "My New Note");
        let on_disk = fs::read_to_string(&note.path).unwrap();
        assert_eq!(on_disk, "My New Note\nthe body text\nline two");
        // Reloaded from disk, the note is identical: the file IS it.
        let reloaded = crate::store::load_folder(&dir).unwrap();
        assert_eq!(reloaded.store.len(), 1);
        assert_eq!(reloaded.store.notes()[0].title.as_str(), "My New Note");
        // And the store sees it without a reload.
        assert_eq!(store.find_by_path(&note.path).unwrap().path, note.path);
        assert_eq!(store.len(), 1);
        cleanup(&dir);
    }

    #[test]
    fn create_collides_with_loaded_and_disk_names() {
        let dir = scratch("collide");
        let outcome = crate::store::load_folder(&dir).unwrap();
        let mut store = outcome.store;
        let first = store.create_note("Agenda", "one").unwrap();
        let second = store.create_note("Agenda", "two").unwrap();
        assert_eq!(
            first.path.file_name().unwrap().to_str().unwrap(),
            "Agenda.md"
        );
        assert_eq!(
            second.path.file_name().unwrap().to_str().unwrap(),
            "Agenda.1.md"
        );
        // A store that has not loaded the folder still respects the
        // disk: a fresh store colliding with the file on disk.
        let fresh = crate::store::load_folder(&dir).unwrap();
        let mut fresh_store = fresh.store;
        let third = fresh_store.create_note("Agenda", "three").unwrap();
        assert_eq!(
            third.path.file_name().unwrap().to_str().unwrap(),
            "Agenda.2.md"
        );
        cleanup(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn create_preserves_an_occupied_path_absent_from_the_store() {
        let dir = scratch("occupied");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let occupied = dir.join("Agenda.md");
        let symlink_target = dir.join("missing");
        std::os::unix::fs::symlink(&symlink_target, &occupied).unwrap();
        let note = store.create_note("Agenda", "new agenda").unwrap();
        let target = fs::read_link(occupied);
        let body = fs::read_to_string(&note.path).unwrap();
        let paths = fs::read_dir(&dir).unwrap().count();
        cleanup(&dir);
        assert_eq!(note.path, dir.join("Agenda.1.md"));
        assert_eq!(target.unwrap(), symlink_target);
        assert_eq!(body, "Agenda\nnew agenda");
        assert_eq!(paths, 2);
    }

    #[test]
    fn create_rejects_empty_titles() {
        let dir = scratch("empty");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        assert!(matches!(
            store.create_note("   ", "body"),
            Err(WriteError::EmptyTitle)
        ));
        cleanup(&dir);
    }

    #[test]
    fn save_replaces_atomically_and_rederives_the_title() {
        let dir = scratch("save");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("First Title", "original body").unwrap();
        let saved = store
            .save_note(&note.path, "Second Title\nnew body")
            .unwrap();
        assert_eq!(saved.title.as_str(), "Second Title");
        assert_eq!(saved.body.as_str(), "Second Title\nnew body");
        // The file name did not move (map section 4: body edits never
        // rename), and the store's index still finds it.
        assert_eq!(
            note.path.file_name().unwrap().to_str().unwrap(),
            "First Title.md"
        );
        assert!(store.find_by_path(&note.path).is_some());
        // The disk holds exactly the new bytes.
        assert_eq!(
            fs::read_to_string(&note.path).unwrap(),
            "Second Title\nnew body"
        );
        // No dot-temp survives the write.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(TEMP_PREFIX))
            .collect();
        assert!(leftovers.is_empty());
        cleanup(&dir);
    }

    #[test]
    fn save_unknown_path_is_an_error_not_a_create() {
        let dir = scratch("save404");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        assert!(matches!(
            store.save_note(&dir.join("ghost.md"), "x"),
            Err(WriteError::NoteNotFound { .. })
        ));
        cleanup(&dir);
    }

    /// Crash simulation: leave a dot-prefixed temp behind (what a
    /// kill between write and rename produces) and prove the scan
    /// never admits it while the real note survives untouched.
    #[test]
    fn crash_mid_write_leaves_no_admissible_wreckage() {
        let dir = scratch("crash");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store
            .create_note("Stable", "content that survives")
            .unwrap();
        // The wreckage of a crash between write_all and rename:
        fs::write(
            dir.join(format!("{TEMP_PREFIX}orphan-1.tmp")),
            "half written garbage\u{EF}",
        )
        .unwrap();
        let reloaded = crate::store::load_folder(&dir).unwrap();
        assert_eq!(reloaded.store.len(), 1);
        // The real note's full file text survives byte for byte.
        assert_eq!(
            reloaded
                .store
                .find_by_path(&note.path)
                .unwrap()
                .body
                .as_str(),
            "Stable\ncontent that survives"
        );
        assert!(reloaded.warnings.is_empty());
        cleanup(&dir);
    }

    #[test]
    fn rename_moves_the_file_and_rewrites_the_first_line() {
        let dir = scratch("rename");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("First Title", "original body").unwrap();
        let renamed = store.rename_note(&note.path, "Renamed Title").unwrap();
        // Old path gone from disk and store; new path holds the new
        // first line over the untouched rest.
        assert!(!note.path.exists());
        assert_eq!(
            renamed.path.file_name().unwrap().to_str().unwrap(),
            "Renamed Title.md"
        );
        assert_eq!(
            fs::read_to_string(&renamed.path).unwrap(),
            "Renamed Title\noriginal body"
        );
        assert_eq!(renamed.title.as_str(), "Renamed Title");
        assert!(store.find_by_path(&note.path).is_none());
        assert_eq!(
            store.find_by_path(&renamed.path).unwrap().body.as_str(),
            "Renamed Title\noriginal body"
        );
        cleanup(&dir);
    }

    #[test]
    fn rename_keeps_an_admitted_extension() {
        let dir = scratch("rename-ext");
        fs::write(dir.join("Paper.txt"), "Paper Title\nthe text").unwrap();
        let outcome = crate::store::load_folder(&dir).unwrap();
        let mut store = outcome.store;
        let renamed = store
            .rename_note(&dir.join("Paper.txt"), "New Paper Name")
            .unwrap();
        assert_eq!(
            renamed.path.file_name().unwrap().to_str().unwrap(),
            "New Paper Name.txt"
        );
        cleanup(&dir);
    }

    #[test]
    fn rename_excludes_itself_from_collisions() {
        // A case-only rename ("Agenda" -> "AGENDA") must not collide
        // with itself; upstream excluded the note (m:443).
        let dir = scratch("rename-self");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("Agenda", "items").unwrap();
        let renamed = store.rename_note(&note.path, "AGENDA").unwrap();
        assert_eq!(
            renamed.path.file_name().unwrap().to_str().unwrap(),
            "AGENDA.md"
        );
        cleanup(&dir);
    }

    #[test]
    fn rename_rejects_an_empty_title() {
        let dir = scratch("rename-empty");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("Keep", "me").unwrap();
        assert!(matches!(
            store.rename_note(&note.path, "   "),
            Err(WriteError::EmptyTitle)
        ));
        // Nothing changed.
        assert!(note.path.exists());
        assert!(store.find_by_path(&note.path).is_some());
        cleanup(&dir);
    }

    #[test]
    fn a_failed_rename_reverts_by_construction() {
        let dir = scratch("rename-fail");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("Solid", "content").unwrap();
        // Deterministic failure injection: the collection folder
        // vanishes before rename can stage the note.
        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(
            store.rename_note(&note.path, "Moved Somewhere"),
            Err(WriteError::Io { .. })
        ));
        // The store's memory is untouched: the note is still loaded
        // under the old path with the old title.
        let still = store.find_by_path(&note.path).unwrap();
        assert_eq!(still.title.as_str(), "Solid");
        cleanup(&dir);
    }

    #[test]
    fn rename_publication_refuses_a_destination_taken_after_planning() {
        let dir = scratch("rename-race");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let source = store.create_note("Original", "source text").unwrap();
        let mut planned = source.clone();
        planned.path = dir.join("Destination.md");
        update_note_body(&mut planned, "Destination\nsource text");
        fs::write(&planned.path, b"Destination\nother writer\r\n").unwrap();

        let error = write_renamed_note(&source, &planned).unwrap_err();
        assert!(
            matches!(error, WriteError::Io { source, .. } if source.kind() == io::ErrorKind::AlreadyExists)
        );
        assert_eq!(fs::read(&source.path).unwrap(), b"Original\nsource text");
        assert_eq!(
            fs::read(&planned.path).unwrap(),
            b"Destination\nother writer\r\n"
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        cleanup(&dir);
    }

    #[test]
    fn rename_rolls_back_only_its_own_destination_when_the_source_changes() {
        for (changed_source, replaced_destination) in [(true, false), (false, false), (true, true)]
        {
            let dir = scratch("rename-rollback");
            let mut store = crate::store::load_folder(&dir).unwrap().store;
            let source = store.create_note("Original", "source text").unwrap();
            let mut planned = source.clone();
            planned.path = dir.join("Destination.md");
            update_note_body(&mut planned, "Destination\nsource text");

            let source_entry = source.path.symlink_metadata().unwrap();
            let staged = StagedNote::new(&dir, planned.body.as_str().as_bytes()).unwrap();
            let staged_entry = staged.path.symlink_metadata().unwrap();
            publish_new_note(&staged.path, &planned.path).unwrap();

            if changed_source {
                fs::write(&source.path, "Original\nexternal change").unwrap();
            } else {
                fs::remove_file(&source.path).unwrap();
            }
            if replaced_destination {
                let other = StagedNote::new(&dir, planned.body.as_str().as_bytes()).unwrap();
                fs::rename(&other.path, &planned.path).unwrap();
            }

            let error = finish_rename(&source, &planned, &source_entry, &staged_entry).unwrap_err();
            if changed_source {
                assert_eq!(error.to_string(), "note changed since it was loaded");
                assert_eq!(
                    fs::read_to_string(&source.path).unwrap(),
                    "Original\nexternal change"
                );
            } else {
                assert_eq!(error.kind(), io::ErrorKind::NotFound);
                assert!(!source.path.exists());
            }
            assert_eq!(planned.path.exists(), replaced_destination);
            cleanup(&dir);
        }
    }

    #[test]
    fn delete_goes_through_the_injected_sink() {
        let dir = scratch("delete");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let keep = store.create_note("Keeper", "stays").unwrap();
        let gone = store.create_note("Goner", "leaves").unwrap();
        let mut seen: Option<PathBuf> = None;
        store
            .delete_note(&gone.path, |p| {
                seen = Some(p.to_owned());
                fs::remove_file(p)
            })
            .unwrap();
        // The sink saw the note's disk path; the file is gone; the
        // store keeps only the survivor.
        assert_eq!(seen, Some(gone.path.clone()));
        assert!(!gone.path.exists());
        assert_eq!(store.len(), 1);
        assert!(store.find_by_path(&keep.path).is_some());
        cleanup(&dir);
    }

    #[test]
    fn reconcile_reports_added_removed_and_updated() {
        let dir = scratch("reconcile");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        fs::write(dir.join("a.md"), "alpha\noriginal").unwrap();
        fs::write(dir.join("b.md"), "bravo\ndoomed").unwrap();
        store.reconcile(&dir).unwrap();
        assert_eq!(store.len(), 2);

        // External edits: b.md vanishes, a.md grows, c.md appears.
        // Sleep long enough that statx mtime cannot tie with the
        // loaded state.
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(dir.join("a.md"), "alpha\noriginal\nnow longer").unwrap();
        fs::remove_file(dir.join("b.md")).unwrap();
        fs::write(dir.join("c.md"), "charlie\narrived").unwrap();
        let report = store.reconcile(&dir).unwrap();
        let names = |v: &[PathBuf]| {
            let mut v: Vec<String> = v
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        assert_eq!(names(&report.added), ["c.md"]);
        assert_eq!(names(&report.removed), ["b.md"]);
        assert_eq!(names(&report.updated), ["a.md"]);
        // The store is the folder's truth afterwards.
        assert_eq!(store.len(), 2);
        assert!(store.find_by_path(&dir.join("c.md")).is_some());
        assert!(store.find_by_path(&dir.join("b.md")).is_none());
        assert_eq!(
            store.find_by_path(&dir.join("a.md")).unwrap().body.as_str(),
            "alpha\noriginal\nnow longer"
        );
        cleanup(&dir);
    }

    #[test]
    fn reconcile_keeps_untouched_notes_and_reports_warnings() {
        let dir = scratch("reconcile-warn");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        fs::write(dir.join("ok.md"), "fine\nstays").unwrap();
        store.reconcile(&dir).unwrap();
        // An undecodable file arrives; the untouched note reports
        // nothing, the bad one warns.
        fs::write(dir.join("bad.md"), b"caf\xE9 latin-1 bytes").unwrap();
        let report = store.reconcile(&dir).unwrap();
        assert_eq!(report.updated, Vec::<PathBuf>::new());
        assert_eq!(report.added, vec![dir.join("bad.md")]);
        assert_eq!(
            report.warnings,
            vec![crate::store::LoadWarning::InvalidUtf8 {
                path: dir.join("bad.md"),
            }]
        );
        assert_eq!(
            store
                .find_by_path(&dir.join("ok.md"))
                .unwrap()
                .body
                .as_str(),
            "fine\nstays"
        );
        cleanup(&dir);
    }

    // The two-handle coalescing matrix (row 62, upstream
    // NotationController.m:1082-1100). All instants are offsets from
    // ONE captured base: no real clock reads inside the assertions.

    use std::time::{Duration, Instant};

    fn coalesce_tests() -> (Instant, impl Fn(u64) -> Instant) {
        let base = Instant::now();
        (base, move |secs: u64| base + Duration::from_secs(secs))
    }

    #[test]
    fn edits_rearm_the_debounce_and_never_the_cadence() {
        let (_t0, at) = coalesce_tests();
        let mut c = WriteCoalescer::default();
        c.note_edited(at(0));
        // Another edit 1 s later pushes the debounce out but cannot
        // postpone the cadence that started at t0.
        c.note_edited(at(1));
        // 2.7 s after the LAST edit is t0+3.7: not yet at t0+3.
        assert_eq!(c.tick(at(3)), None);
        // And the debounce (not the cadence at t0+15) is what fires.
        assert_eq!(c.tick(at(4)), Some(CoalesceFire::EditDebounce));
    }

    #[test]
    fn the_cadence_fires_despite_continuous_typing() {
        let (_t0, at) = coalesce_tests();
        let mut c = WriteCoalescer::default();
        // One edit every second for 14 s: the debounce keeps sliding
        // (last deadline t0+16.7), the cadence cannot move.
        for s in 0..14 {
            c.note_edited(at(s));
            assert_eq!(c.tick(at(s)), None);
        }
        // t0+15 is the cadence deadline itself: due, inclusive.
        assert_eq!(c.tick(at(15)), Some(CoalesceFire::Cadence));
        // The fire cleared both handles, so nothing more.
        assert_eq!(c.tick(at(16)), None);
    }

    #[test]
    fn a_fire_clears_both_handles() {
        let (_t0, at) = coalesce_tests();
        let mut c = WriteCoalescer::default();
        c.note_edited(at(0));
        assert_eq!(
            c.tick(at(3) + Duration::from_millis(1)),
            Some(CoalesceFire::EditDebounce)
        );
        // Both gone: nothing fires afterwards without a new edit.
        assert_eq!(c.tick(at(60)), None);
        // A fresh edit re-arms BOTH (the cadence had cleared). Here
        // both handles come due together at t0+75; the tie fires the
        // earlier deadline (the debounce) - the flush is identical.
        c.note_edited(at(60));
        assert_eq!(c.tick(at(75)), Some(CoalesceFire::EditDebounce));
    }

    #[test]
    fn flushed_clears_like_a_fire() {
        let (_t0, at) = coalesce_tests();
        let mut c = WriteCoalescer::default();
        c.note_edited(at(0));
        c.flushed();
        assert_eq!(c.tick(at(60)), None);
    }

    #[test]
    fn a_failing_sink_keeps_the_note_loaded() {
        let dir = scratch("delete-fail");
        let mut store = crate::store::load_folder(&dir).unwrap().store;
        let note = store.create_note("Stays Put", "content").unwrap();
        let sink_error = || -> io::Result<()> { Err(io::Error::other("trash refused")) };
        assert!(matches!(
            store.delete_note(&note.path, |_| sink_error()),
            Err(WriteError::Io { .. })
        ));
        assert!(store.find_by_path(&note.path).is_some());
        cleanup(&dir);
    }
}
