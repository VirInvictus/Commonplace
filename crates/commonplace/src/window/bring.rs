//! Files brought in: Simplenote archives, text, and saved pages as
//! notes, and what is dropped or pasted onto the page.

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use commonplace_core::store::{ImportedNote, load_collection};
use gtk4::prelude::*;
use gtk4::*;

use super::watch::reconcile_and_populate;
use super::{Shared, flush_editor};
use crate::bookmarks::Bookmark;
use crate::{archive, import, pictures};

/// Larger text is not a note anyone wrote.
const FILE_LIMIT: u64 = 16 * 1024 * 1024;

pub(super) fn choose(state: &Shared, parent: &ApplicationWindow) {
    let notes = FileFilter::new();
    notes.set_name(Some("Text, web pages, and Simplenote exports"));
    for end in [
        "txt", "md", "markdown", "text", "html", "htm", "zip", "json",
    ] {
        notes.add_suffix(end);
    }
    let all = FileFilter::new();
    all.set_name(Some("All files"));
    all.add_pattern("*");
    let filters = gio::ListStore::new::<FileFilter>();
    filters.append(&notes);
    filters.append(&all);
    let weak = Rc::downgrade(state);
    FileDialog::builder()
        .title("Import notes")
        .accept_label("Import")
        .filters(&filters)
        .build()
        .open_multiple(Some(parent), gio::Cancellable::NONE, move |files| {
            if let (Some(state), Ok(files)) = (weak.upgrade(), files) {
                let files = files.iter::<gio::File>().flatten();
                bring(&state, files.filter_map(|file| file.path()).collect());
            }
        });
}

/// What a batch of files turned into.
#[derive(Default)]
struct Batch {
    notes: Vec<ImportedNote>,
    /// Which of them were pinned.
    pinned: Vec<bool>,
    trashed: usize,
    refused: Vec<String>,
}

impl Batch {
    fn read(paths: &[PathBuf]) -> Self {
        let mut batch = Self::default();
        for path in paths {
            if let Err(error) = batch.take(path) {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                batch.refused.push(format!("{name}: {error}"));
            }
        }
        batch
    }

    fn take(&mut self, path: &Path) -> Result<(), String> {
        let end = path.extension().unwrap_or_default().to_string_lossy();
        let end = end.to_lowercase();
        if matches!(end.as_str(), "zip" | "json") {
            let archive = archive::read(path)?;
            self.trashed += archive.trashed;
            for entry in archive.notes {
                let extension = if entry.markdown { "md" } else { "txt" };
                self.pinned.push(entry.pinned);
                self.notes.push(ImportedNote {
                    text: entry.text,
                    name: None,
                    extension: Some(extension.into()),
                    modified: entry.modified.and_then(|seconds| {
                        let age = std::time::Duration::from_secs(seconds.try_into().ok()?);
                        SystemTime::UNIX_EPOCH.checked_add(age)
                    }),
                });
            }
            return Ok(());
        }
        if path.is_dir() {
            return Err("add a folder from the menu at the left of the bar".into());
        }
        let (bytes, about) =
            crate::files::read_regular(path, FILE_LIMIT).map_err(|error| error.to_string())?;
        if bytes.contains(&0) {
            return Err("it is not text".into());
        }
        let text = import::decode(&bytes, None);
        let stem = path.file_stem().map(|stem| stem.to_string_lossy().into());
        let (text, name) = if matches!(end.as_str(), "html" | "htm") {
            let page = import::from_html(&text, None, false)?;
            let title = Some(page.title).filter(|title| !title.is_empty());
            let title: String = title.or(stem).unwrap_or_default();
            (format!("{title}\n\n{}", page.body), None)
        } else {
            (text, stem)
        };
        self.pinned.push(false);
        self.notes.push(ImportedNote {
            text,
            name,
            extension: Some(end),
            modified: about.modified().ok(),
        });
        Ok(())
    }
}

/// Import files as notes, away from the main loop: an archive can hold
/// thousands, and each is written and synced on its own.
pub(super) fn bring(state: &Shared, paths: Vec<PathBuf>) {
    if paths.is_empty() || !flush_editor(state) {
        return;
    }
    let (folder, options) = {
        let borrowed = state.borrow();
        borrowed.editor.notice("Importing…", false);
        (borrowed.folder.clone(), borrowed.store.options().clone())
    };
    let weak = Rc::downgrade(state);
    let target = folder.clone();
    glib::spawn_future_local(async move {
        let work = gio::spawn_blocking(move || {
            let batch = Batch::read(&paths);
            let mut store = load_collection(&folder, options)
                .map_err(|error| error.to_string())?
                .store;
            // Pins follow their notes by text, since some are left out.
            let pinned: Vec<String> = batch
                .notes
                .iter()
                .zip(&batch.pinned)
                .filter(|(_, pinned)| **pinned)
                .map(|(note, _)| note.text.clone())
                .collect();
            let report = store.import_notes(batch.notes);
            let pinned: Vec<PathBuf> = report
                .added
                .iter()
                .filter(|path| {
                    let note = store.find_by_path(path);
                    note.is_some_and(|note| pinned.iter().any(|text| text == note.body.as_str()))
                })
                .cloned()
                .collect();
            Ok::<_, String>((report, pinned, batch.trashed, batch.refused))
        });
        let done = work.await;
        let Some(state) = weak.upgrade() else { return };
        let (report, pinned, trashed, mut refused) = match done {
            Ok(Ok(done)) => done,
            Ok(Err(error)) => {
                let message = format!("Nothing was imported. {error}");
                return state.borrow().editor.message(&message);
            }
            Err(_) => return state.borrow().editor.message("Nothing was imported."),
        };
        refused.extend(report.failed.iter().map(ToString::to_string));
        let here = state.borrow().folder == target;
        if here {
            reconcile_and_populate(&state);
        }
        if !pinned.is_empty() {
            let bookmarks = pinned.into_iter().map(|path| Bookmark {
                path,
                query: String::new(),
            });
            state.borrow_mut().bookmarks.0.extend(bookmarks);
            super::notes::save_config(&state);
        }
        if here && let [only] = &report.added[..] {
            super::notes::open_note(&state, only, "");
        }
        let message = summary(report.added.len(), report.held, trashed, &refused);
        let borrowed = state.borrow();
        if refused.is_empty() {
            borrowed.editor.notice(&message, false);
        } else {
            borrowed.editor.message(&message);
        }
    });
}

fn summary(added: usize, held: usize, trashed: usize, refused: &[String]) -> String {
    let notes = |count: usize| match count {
        1 => "1 note".to_owned(),
        count => format!("{count} notes"),
    };
    let mut text = format!("Imported {}.", notes(added));
    if held > 0 {
        text.push_str(&format!(" {} already here.", notes(held)));
    }
    if trashed > 0 {
        text.push_str(&format!(" Left {} in Simplenote's trash.", notes(trashed)));
    }
    match refused {
        [] => {}
        [one] => text.push_str(&format!(" Not imported: {one}.")),
        [one, rest @ ..] => {
            text.push_str(&format!(" Not imported: {one}, and {} more.", rest.len()));
        }
    }
    text
}

/// Files dropped on the list become notes.
pub(super) fn drop_on_list(state: &Shared, list: &impl IsA<Widget>) {
    let drop = DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    let weak = Rc::downgrade(state);
    drop.connect_drop(move |_, files, _, _| {
        let (Some(state), Ok(files)) = (weak.upgrade(), files.get::<gdk::FileList>()) else {
            return false;
        };
        let paths = files.files().into_iter().filter_map(|file| file.path());
        bring(&state, paths.collect());
        true
    });
    list.add_controller(drop);
}

/// Files dropped on the page are linked where they land: a note by its
/// title, a picture as one, and anything else by its place on disk.
pub(super) fn drop_on_page(state: &Shared, view: &sourceview5::View) {
    let drop = DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
    // Before the view's own handling, which would insert bare paths.
    drop.set_propagation_phase(PropagationPhase::Capture);
    let weak = Rc::downgrade(state);
    drop.connect_drop(move |target, files, x, y| {
        let view = target.widget().and_downcast::<sourceview5::View>();
        let (Some(state), Some(view)) = (weak.upgrade(), view) else {
            return false;
        };
        let Ok(files) = files.get::<gdk::FileList>() else {
            return false;
        };
        if !state.borrow().editor.has_note() {
            return false;
        }
        let paths: Vec<PathBuf> = files
            .files()
            .iter()
            .filter_map(|file| file.path())
            .collect();
        match links(&state, &paths) {
            Ok(text) => {
                let (x, y) =
                    view.window_to_buffer_coords(TextWindowType::Widget, x as i32, y as i32);
                let buffer = view.buffer();
                if let Some(at) = view.iter_at_location(x, y) {
                    buffer.place_cursor(&at);
                }
                buffer.begin_user_action();
                buffer.insert_at_cursor(&text);
                buffer.end_user_action();
                view.grab_focus();
            }
            Err(error) => state.borrow().editor.message(&error),
        }
        true
    });
    view.add_controller(drop);
}

fn links(state: &Shared, paths: &[PathBuf]) -> Result<String, String> {
    let borrowed = state.borrow();
    let beside = borrowed.editor.active_path().and_then(Path::parent);
    let beside = beside.unwrap_or(&borrowed.folder);
    let mut lines = Vec::new();
    for path in paths {
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        lines.push(if let Some(note) = borrowed.store.find_by_path(path) {
            format!("[[{}]]", note.display_title())
        } else if pictures::kind(path).is_some() {
            let link = picture_link(path, beside, &borrowed.folder)
                .map_err(|error| format!("Could not copy the picture. {error}"))?;
            format!("![{name}]({link})")
        } else {
            format!("[{name}]({})", gio::File::for_path(path).uri())
        });
    }
    Ok(lines.join("\n"))
}

/// A link to a picture from a note in `beside`. A picture from outside
/// the collection is copied next to the note first, so it stays with
/// it.
fn picture_link(path: &Path, beside: &Path, top: &Path) -> std::io::Result<String> {
    let kept = if path.starts_with(top) {
        path.to_owned()
    } else {
        copy_beside(path, beside)?
    };
    let link = kept
        .strip_prefix(beside)
        .or_else(|_| kept.strip_prefix(top))
        .unwrap_or(&kept);
    let link = link.to_string_lossy();
    Ok(glib::Uri::escape_string(&link, Some("/"), true).into())
}

fn copy_beside(path: &Path, folder: &Path) -> std::io::Result<PathBuf> {
    let (bytes, _) = crate::files::read_regular(path, crate::pictures::LIMIT)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let end = path.extension().unwrap_or_default().to_string_lossy();
    for count in 1.. {
        let name = match count {
            1 => format!("{stem}.{end}"),
            count => format!("{stem} {count}.{end}"),
        };
        let place = folder.join(name.trim_start_matches('.'));
        match std::fs::File::create_new(&place) {
            Ok(mut file) => {
                std::io::Write::write_all(&mut file, &bytes)?;
                return Ok(place);
            }
            // The same picture dropped twice needs one copy.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                if crate::files::read_regular(&place, crate::pictures::LIMIT)
                    .is_ok_and(|(held, _)| held == bytes)
                {
                    return Ok(place);
                }
            }
            Err(error) => return Err(error),
        }
    }
    unreachable!("a free name is found first")
}

/// Paste formatted text as Markdown, and anything else as it is.
pub(super) fn paste(state: &Shared, _: &ApplicationWindow) {
    let borrowed = state.borrow();
    if !borrowed.editor.has_note() {
        return;
    }
    let view = borrowed.editor.view.clone();
    let clipboard = view.clipboard();
    if !clipboard.formats().contain_mime_type("text/html") {
        view.buffer().paste_clipboard(&clipboard, None, true);
        return;
    }
    let weak = Rc::downgrade(state);
    glib::spawn_future_local(async move {
        let read = async {
            let (stream, _) = clipboard
                .read_future(&["text/html"], glib::Priority::DEFAULT)
                .await?;
            let sink = gio::MemoryOutputStream::new_resizable();
            let flags = gio::OutputStreamSpliceFlags::CLOSE_SOURCE
                | gio::OutputStreamSpliceFlags::CLOSE_TARGET;
            sink.splice_future(&stream, flags, glib::Priority::DEFAULT)
                .await?;
            Ok::<_, glib::Error>(sink.steal_as_bytes())
        };
        let html = read.await.map_err(|error| error.to_string());
        let text = html.and_then(|html| {
            import::from_html(&import::decode(&html, None), None, false).map(|page| page.body)
        });
        let Some(state) = weak.upgrade() else { return };
        match text {
            Ok(text) => {
                let buffer = view.buffer();
                buffer.begin_user_action();
                buffer.delete_selection(true, true);
                buffer.insert_at_cursor(text.trim_end());
                buffer.end_user_action();
                view.scroll_mark_onscreen(&buffer.get_insert());
            }
            Err(error) => state
                .borrow()
                .editor
                .message(&format!("Could not paste. {error}")),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{Batch, picture_link, summary};
    use std::fs;
    use std::path::PathBuf;

    #[test]
    fn files_turn_into_notes_or_say_why_not() {
        let root = std::env::temp_dir().join(format!("commonplace-bring-{}", std::process::id()));
        fs::create_dir_all(root.join("dir")).unwrap();
        fs::write(root.join("My note.TXT"), b"caf\xe9").unwrap();
        fs::write(
            root.join("page.html"),
            "<title>A page</title><p>Some <i>text</i>",
        )
        .unwrap();
        fs::write(root.join("tool.bin"), b"\0\x01").unwrap();
        fs::write(root.join("other.json"), "{}").unwrap();
        fs::write(
            root.join("simple.json"),
            r#"{"activeNotes": [{"content": "S", "pinned": true, "lastModified": 5}], "trashedNotes": [{}]}"#,
        )
        .unwrap();
        let names = [
            "My note.TXT",
            "page.html",
            "tool.bin",
            "dir",
            "other.json",
            "simple.json",
        ];
        let batch = Batch::read(&names.map(|name| root.join(name)));
        let texts: Vec<&str> = batch.notes.iter().map(|note| note.text.as_str()).collect();
        assert_eq!(texts, ["café", "A page\n\nSome *text*\n", "S"]);
        assert_eq!(batch.notes[0].name.as_deref(), Some("My note"));
        assert_eq!(batch.pinned, [false, false, true]);
        assert_eq!(
            (batch.trashed, batch.refused.len()),
            (1, 3),
            "{:?}",
            batch.refused
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn dropped_pictures_stay_with_the_note() {
        let root = std::env::temp_dir().join(format!("commonplace-drop-{}", std::process::id()));
        let (top, beside) = (root.join("notes"), root.join("notes/Trips"));
        fs::create_dir_all(&beside).unwrap();
        fs::write(root.join("a b.png"), "one").unwrap();
        fs::write(top.join("top.png"), "top").unwrap();
        let link = |path: PathBuf| picture_link(&path, &beside, &top).unwrap();
        assert_eq!(link(root.join("a b.png")), "a%20b.png");
        assert_eq!(
            link(root.join("a b.png")),
            "a%20b.png",
            "one copy is enough"
        );
        fs::write(root.join("a b.png"), "two").unwrap();
        assert_eq!(link(root.join("a b.png")), "a%20b%202.png");
        assert_eq!(fs::read(beside.join("a b.png")).unwrap(), b"one");
        assert_eq!(link(top.join("top.png")), "top.png");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_summary_counts_everything() {
        assert_eq!(summary(1, 0, 0, &[]), "Imported 1 note.");
        assert_eq!(
            summary(0, 2, 1, &["a: b".into(), "c: d".into()]),
            "Imported 0 notes. 2 notes already here. Left 1 note in Simplenote's trash. \
             Not imported: a: b, and 1 more."
        );
    }
}

#[cfg(test)]
mod bounded_input_tests {
    use super::copy_beside;

    #[test]
    fn a_picture_past_the_copy_limit_is_refused_before_writing() {
        let folder =
            std::env::temp_dir().join(format!("commonplace-image-copy-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let source = folder.join("picture.png");
        std::fs::File::create(&source)
            .unwrap()
            .set_len(crate::pictures::LIMIT + 1)
            .unwrap();
        let destination = folder.join("notes");
        std::fs::create_dir(&destination).unwrap();
        let error = copy_beside(&source, &destination).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(std::fs::read_dir(&destination).unwrap().count(), 0);
        std::fs::remove_file(source).unwrap();
        std::fs::remove_dir(destination).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }
}
