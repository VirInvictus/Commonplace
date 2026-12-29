//! Golden tests for the write path and the tag/link layer against a
//! real scratch folder: the behaviors that span modules (rename
//! rewriting inbound links, backlink indexes under rename, conflict
//! admission, the Title: override at load, transclusion cycles).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::SystemTime;

use commonplace_core::links::{LinkTarget, LinkTargets};
use commonplace_core::store::{LoadWarning, load_folder};

/// A scratch notes folder under the OS temp dir, removed on drop.
struct TempFolder {
    path: PathBuf,
}

impl TempFolder {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = format!(
            "commonplace-write-golden-{}-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        );
        let path = std::env::temp_dir().join(unique);
        fs::create_dir_all(&path).unwrap();
        TempFolder { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.path.join(name);
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// The recorded [CP] improvement (rows 25/65): renaming a note
/// rewrites the inbound [[links]] in every other note, and the links
/// stay durable on disk. Upstream's hook was an empty stub, so old
/// links only ever worked as searches for the old title.
#[test]
fn rename_rewrites_inbound_links_on_disk_and_in_the_store() {
    let folder = TempFolder::new("rename-links");
    folder.write("target.md", "Target Note\nthe note everything points at");
    folder.write(
        "Linking Note.md",
        "Linking Note\nsee [[Target Note]] and also [[Target Note]] twice",
    );
    folder.write("Bystander.md", "Bystander\n[[Unrelated]] stays put");
    let outcome = load_folder(folder.path()).unwrap();
    let mut store = outcome.store;

    let target = store
        .find_by_path(&folder.path().join("target.md"))
        .unwrap()
        .path
        .clone();
    let renamed = store.rename_note(&target, "Renamed Subject").unwrap();
    assert_eq!(renamed.title.as_str(), "Renamed Subject");

    // The linker's FILE was rewritten: both links now name the new
    // title, the bystander is untouched.
    let linker_text = fs::read_to_string(folder.path().join("Linking Note.md")).unwrap();
    assert_eq!(
        linker_text,
        "Linking Note\nsee [[Renamed Subject]] and also [[Renamed Subject]] twice"
    );
    let bystander_text = fs::read_to_string(folder.path().join("Bystander.md")).unwrap();
    assert!(bystander_text.contains("[[Unrelated]]"));

    // The store sees the rewritten bodies too.
    let linker = store
        .find_by_path(&folder.path().join("Linking Note.md"))
        .unwrap();
    assert!(linker.body.as_str().contains("[[Renamed Subject]]"));

    // And a fresh load agrees (the rewrite is durable, not just
    // in-memory).
    let reloaded = load_folder(folder.path()).unwrap();
    let reloaded_linker = &reloaded.store.notes()[1];
    assert!(
        reloaded_linker
            .body
            .as_str()
            .contains("[[Renamed Subject]]")
    );
}

/// Backlink correctness under rename: the derived index follows the
/// title before and after.
#[test]
fn backlinks_follow_the_rename() {
    let folder = TempFolder::new("backlinks");
    folder.write("target.md", "Hub Note\nthe hub");
    folder.write("a.md", "A\nlinks to [[Hub Note]]");
    folder.write("b.md", "B\n[[Somewhere Else]]");
    let outcome = load_folder(folder.path()).unwrap();
    let mut store = outcome.store;

    let index = store.link_index();
    assert_eq!(index.backlinks_to("Hub Note"), [0]);

    let target = store
        .find_by_path(&folder.path().join("target.md"))
        .unwrap()
        .path
        .clone();
    store.rename_note(&target, "Renamed Hub").unwrap();
    // The rename rewrote the inbound link, so the index rebuilt over
    // the new bodies maps the NEW title.
    let index = store.link_index();
    assert_eq!(index.backlinks_to("Renamed Hub"), [1]);
    assert_eq!(index.backlinks_to("Hub Note"), &[] as &[usize]);
}

#[test]
fn rename_leaves_folded_ambiguous_links_and_other_note_bytes_alone() {
    let folder = TempFolder::new("rename-ambiguous");
    let target = folder.write("One.md", "Café\nfirst note");
    let other = folder.write("Two.md", "CAFE\nsecond note");
    let referrer = folder.write("Links.md", "Links\r\n[[Cafe]] [[One]] [[Missing]]\r\n");
    let mut store = load_folder(folder.path()).unwrap().store;

    let index = store.link_index();
    assert!(index.backlinks_to("Cafe").is_empty());
    let position = |path: &Path| {
        store
            .notes()
            .iter()
            .position(|note| note.path == path)
            .unwrap()
    };
    let from = position(&referrer);
    assert_eq!(index.backlinks_for(position(&target)).definite, [from]);
    assert_eq!(index.backlinks_for(position(&target)).candidates, [from]);
    assert!(index.backlinks_for(position(&other)).definite.is_empty());
    assert_eq!(index.backlinks_for(position(&other)).candidates, [from]);
    store.rename_note(&target, "Renamed").unwrap();
    assert_eq!(fs::read_to_string(other).unwrap(), "CAFE\nsecond note");
    assert_eq!(
        fs::read_to_string(referrer).unwrap(),
        "Links\r\n[[Cafe]] [[Renamed]] [[Missing]]\r\n"
    );
}

#[test]
fn exact_link_candidates_count_paths_and_not_matching_fields() {
    let first = TempFolder::new("links-first-folder");
    let second = TempFolder::new("links-second-folder");
    first.write("Café.md", "Café\nfirst note");
    second.write("CAFE.md", "CAFE\nsecond note");
    let first_store = load_folder(first.path()).unwrap().store;
    let second_store = load_folder(second.path()).unwrap().store;

    assert_eq!(
        LinkTargets::build(first_store.notes()).resolve("cafe"),
        LinkTarget::Unique(0)
    );
    let notes = [
        first_store.notes()[0].clone(),
        second_store.notes()[0].clone(),
    ];
    let targets = LinkTargets::build(&notes);
    assert_eq!(targets.resolve("cafe"), LinkTarget::Ambiguous(&[0, 1]));
    assert_eq!(targets.resolve("caf"), LinkTarget::Missing);
}

#[test]
fn rename_never_rewrites_links_to_an_ambiguous_new_title() {
    let folder = TempFolder::new("rename-destination");
    let target = folder.write("Old.md", "Old\nmove me");
    let referrer = folder.write("Links.md", "Links\n[[Old]]");
    let mut store = load_folder(folder.path()).unwrap().store;
    // The destination arrived after the caller loaded the store.
    let occupied = folder.write("New.md", "New\nleave me alone");

    let renamed = store.rename_note(&target, "New").unwrap();
    assert_eq!(renamed.path, folder.path().join("New.1.md"));
    assert_eq!(fs::read_to_string(occupied).unwrap(), "New\nleave me alone");
    assert_eq!(fs::read_to_string(referrer).unwrap(), "Links\n[[Old]]");
}

#[test]
fn rename_refuses_a_source_edited_since_loading() {
    let folder = TempFolder::new("rename-stale-source");
    let target = folder.write("Old.md", "Old\nbefore");
    let referrer = folder.write("Links.md", "Links\n[[Old]]");
    let mut store = load_folder(folder.path()).unwrap().store;
    fs::write(&target, "Old\nafter!\r\n").unwrap();

    assert!(store.rename_note(&target, "New").is_err());
    assert_eq!(fs::read(target).unwrap(), b"Old\nafter!\r\n");
    assert_eq!(fs::read(referrer).unwrap(), b"Links\n[[Old]]");
    assert!(!folder.path().join("New.md").exists());
}

#[test]
fn editor_save_keeps_external_changes_even_after_reconcile() {
    let folder = TempFolder::new("editor-guard");
    let path = folder.write("Note.md", "Note\noriginal\n");
    let mut store = load_folder(folder.path()).unwrap().store;
    let snapshot = store.find_by_path(&path).unwrap().clone();
    fs::write(&path, "Note\nexternal edit\n").unwrap();
    store.reconcile(folder.path()).unwrap();
    assert!(
        store
            .save_note_if_unchanged(&snapshot, "Note\nlocal draft\n")
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), b"Note\nexternal edit\n");
    let fresh = store.find_by_path(&path).unwrap().clone();
    store
        .save_note_if_unchanged(&fresh, "Note\nresolved edit\n")
        .unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"Note\nresolved edit\n");
}

#[test]
fn rename_skips_edited_backlinks_and_checks_new_title_competitors() {
    let folder = TempFolder::new("rename-stale-links");
    let target = folder.write("Old Alias.md", "Old\nfirst note");
    let untouched = folder.write("Links.md", "Links\n[[Old]]");
    let edited = folder.write("Edited.md", "Edited\n[[Old]] [[Old Alias]]");
    let mut store = load_folder(folder.path()).unwrap().store;
    fs::write(&edited, "Edited\nexternal edit [[Old Alias]]\n").unwrap();
    let competitor = folder.write("Competitor.md", "Old\nnew title candidate");

    store.rename_note(&target, "New").unwrap();
    assert_eq!(fs::read(untouched).unwrap(), b"Links\n[[Old]]");
    assert_eq!(
        fs::read(edited).unwrap(),
        b"Edited\nexternal edit [[Old Alias]]\n"
    );
    assert_eq!(fs::read(competitor).unwrap(), b"Old\nnew title candidate");
}

#[test]
fn imported_notes_keep_their_text_dates_and_kind() {
    use commonplace_core::store::ImportedNote;
    let folder = TempFolder::new("import");
    folder.write("Garden.md", "Garden\nmine\n");
    let then = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_479_511_730);
    let note = |text: &str, extension: &str| ImportedNote {
        text: text.into(),
        extension: Some(extension.into()),
        modified: Some(then),
        ..ImportedNote::default()
    };
    let incoming = vec![
        note("Garden\ntheirs", "txt"),
        note("Garden\nmine\n", "md"),
        note("tags: a, b\n\n# One/Two\nx", "exe"),
        ImportedNote {
            name: Some("kept name".into()),
            ..note("Another title\n", "txt")
        },
    ];
    let mut store = load_folder(folder.path()).unwrap().store;
    let report = store.import_notes(incoming.clone());
    assert!(report.failed.is_empty(), "{:?}", report.failed);
    assert_eq!(report.held, 1);
    let names: Vec<_> = report
        .added
        .iter()
        .map(|path| path.file_name().unwrap().to_str().unwrap())
        .collect();
    assert_eq!(names, ["Garden.1.txt", "One-Two.md", "kept name.txt"]);
    assert_eq!(fs::read(&report.added[0]).unwrap(), b"Garden\ntheirs");
    assert_eq!(
        fs::metadata(&report.added[1]).unwrap().modified().unwrap(),
        then
    );
    // The store holds what a fresh look at the folder finds, and a
    // second import adds nothing.
    assert_eq!(
        store.notes(),
        load_folder(folder.path()).unwrap().store.notes()
    );
    let again = store.import_notes(incoming);
    assert_eq!((again.added.len(), again.held), (0, 4));
}

/// Writers that each reload and retry never lose a line that a save
/// reported as written, however closely they collide (invariant 4).
#[test]
fn guarded_saves_never_overwrite_each_other() {
    const WRITERS: usize = 4;
    const LINES: usize = 60;
    let folder = TempFolder::new("contention");
    let path = folder.write("Log.md", "Log\n");
    std::thread::scope(|scope| {
        for writer in 0..WRITERS {
            let (folder, path) = (folder.path(), &path);
            scope.spawn(move || {
                let mut store = load_folder(folder).unwrap().store;
                for line in 0..LINES {
                    loop {
                        let seen = store.find_by_path(path).unwrap().clone();
                        let body = format!("{}w{writer} l{line}\n", seen.body.as_str());
                        if store.save_note_if_unchanged(&seen, &body).is_ok() {
                            break;
                        }
                        store.reconcile(folder).unwrap();
                    }
                }
            });
        }
    });
    let text = fs::read_to_string(&path).unwrap();
    for writer in 0..WRITERS {
        for line in 0..LINES {
            let wanted = format!("w{writer} l{line}");
            assert_eq!(text.lines().filter(|l| *l == wanted).count(), 1, "{wanted}");
        }
    }
    let names: Vec<_> = fs::read_dir(folder.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["Log.md"], "nothing else is left behind");
}

#[test]
fn derived_note_filenames_contain_no_control_characters() {
    use commonplace_core::store::derive_filename;

    assert_eq!(
        derive_filename("One\nTwo\tThree\0", "md", |_| false),
        "One-Two-Three-.md"
    );
}

#[cfg(unix)]
#[test]
fn saves_keep_permissions_and_write_through_links() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let folder = TempFolder::new("modes");
    let elsewhere = TempFolder::new("modes-target");
    let private = folder.write("Private.md", "Private\n");
    fs::set_permissions(&private, fs::Permissions::from_mode(0o600)).unwrap();
    let real = elsewhere.write("Real.md", "Real\n");
    let link = folder.path().join("Linked.md");
    symlink(&real, &link).unwrap();
    let mut store = load_folder(folder.path()).unwrap().store;

    let seen = store.find_by_path(&private).unwrap().clone();
    store
        .save_note_if_unchanged(&seen, "Private\nmore\n")
        .unwrap();
    let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&private), 0o600);
    store.rename_note(&private, "Secret").unwrap();
    assert_eq!(mode(&folder.path().join("Secret.md")), 0o600);

    let seen = store.find_by_path(&link).unwrap().clone();
    store.save_note_if_unchanged(&seen, "Real\nmore\n").unwrap();
    store.save_note(&link, "Real\nmore still\n").unwrap();
    assert!(link.symlink_metadata().unwrap().is_symlink());
    assert_eq!(fs::read(&real).unwrap(), b"Real\nmore still\n");
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 1);
}

/// Row 61: conflict files are ordinary notes, and a create colliding
/// with one takes the row-4 suffix rather than disturbing it.
#[test]
fn syncthing_conflict_files_are_ordinary_notes() {
    let folder = TempFolder::new("conflict");
    folder.write(
        "Agenda.sync-conflict-20261117-123456.md",
        "Agenda\nthe conflicted twin",
    );
    let outcome = load_folder(folder.path()).unwrap();
    assert_eq!(outcome.store.len(), 1);
    assert_eq!(outcome.store.notes()[0].title.as_str(), "Agenda");
    assert_eq!(outcome.warnings, vec![]);

    // A create whose stem differs from the conflict file's stem
    // coexists with it (the row-4 collision compares stems, and
    // "Agenda" != "Agenda.sync-conflict-..."); the suffix applies
    // only on a true stem collision, covered by the create tests.
    let mut store = outcome.store;
    let created = store.create_note("Agenda", "the fresh one").unwrap();
    assert_eq!(
        created.path.file_name().unwrap().to_str().unwrap(),
        "Agenda.md"
    );
    assert_eq!(store.len(), 2);
    // The conflict note is untouched, still loaded, still itself.
    let conflict_name = store
        .notes()
        .iter()
        .find(|n| n.path.to_string_lossy().contains("sync-conflict"))
        .map(|n| n.title.as_str().to_owned())
        .unwrap_or_default();
    assert_eq!(conflict_name, "Agenda");
}

/// Row 53 at load: the Title: override wins the display title and the
/// folded search key; the raw first line stays the filename source.
/// Saving new metadata updates the override.
#[test]
fn title_metadata_overrides_and_survives_saves() {
    let folder = TempFolder::new("title-override");
    folder.write("real-file.md", "Title: Real Display Name\n\nbody text");
    let outcome = load_folder(folder.path()).unwrap();
    let note = &outcome.store.notes()[0];
    assert_eq!(note.display_title(), "Real Display Name");
    // The derived title reads the text under the block (row 55).
    assert_eq!(note.title.as_str(), "body text");
    assert_eq!(note.title_override.as_deref(), Some("Real Display Name"));
    // Search keys fold the display title.
    assert_eq!(note.folded_title.as_ref(), "real display name");

    let mut store = outcome.store;
    let path = store.notes()[0].path.clone();
    let saved = store
        .save_note(&path, "Title: Better Name\n\nbody text")
        .unwrap();
    assert_eq!(saved.display_title(), "Better Name");

    // A save WITHOUT metadata drops the override: the first line
    // rules again.
    let saved = store.save_note(&path, "Plain First Line\nbody").unwrap();
    assert_eq!(saved.title_override, None);
    assert_eq!(saved.display_title(), "Plain First Line");
}

/// Row 65: a metadata-titled note renames through its Title: key;
/// every other key and the fences survive.
#[test]
fn renaming_a_metadata_note_updates_its_title_key() {
    let folder = TempFolder::new("rename-meta");
    folder.write(
        "old-name.md",
        "---\nTitle: Old Display\nAuthor: Someone\n---\n\nthe body",
    );
    let outcome = load_folder(folder.path()).unwrap();
    let mut store = outcome.store;
    let note = &store.notes()[0];
    assert_eq!(note.display_title(), "Old Display");
    let path = note.path.clone();

    let renamed = store.rename_note(&path, "New Display").unwrap();
    assert_eq!(renamed.display_title(), "New Display");
    // Upstream's sanitizer only replaces ':' and a leading '.';
    // spaces stay in filenames.
    assert_eq!(
        renamed.path.file_name().unwrap().to_str().unwrap(),
        "New Display.md"
    );
    let on_disk = fs::read_to_string(&renamed.path).unwrap();
    // The fences, the other key, and the body all survive; only the
    // Title line's value changed.
    assert_eq!(
        on_disk,
        "---\nTitle: New Display\nAuthor: Someone\n---\n\nthe body"
    );

    // A block WITHOUT a Title key gains one when no text could carry
    // the title.
    folder.write("tagged.md", "tags: inbox\n");
    let outcome = load_folder(folder.path()).unwrap();
    let path = folder.path().join("tagged.md");
    let mut store = outcome.store;
    let renamed = store.rename_note(&path, "Tagged Now").unwrap();
    assert_eq!(renamed.display_title(), "Tagged Now");
    let on_disk = fs::read_to_string(&renamed.path).unwrap();
    assert_eq!(on_disk, "Title: Tagged Now\ntags: inbox\n");
}

/// Row 55: one title for the list, the links, and a rename.
#[test]
fn titles_drop_heading_marks_and_skip_metadata() {
    for (text, wanted) in [
        ("Plain\nbody", "Plain"),
        ("## Marked\nbody", "Marked"),
        ("#tagged first\n", "#tagged first"),
        ("# \nbody", "# "),
        ("Tags: a, b\n\n# Under it\n", "Under it"),
        ("Tags: a, b\n", "file"),
        ("---\nmood: calm\n---\n\nFenced\n", "Fenced"),
        ("Book: Dune\nread it again\n", "Book: Dune"),
        ("Meeting: budget\n\nnotes", "Meeting: budget"),
        ("Title: Given\nTags: a\n\nOther\n", "Given"),
    ] {
        let folder = TempFolder::new("titles");
        folder.write("file.md", text);
        let store = load_folder(folder.path()).unwrap().store;
        assert_eq!(store.notes()[0].display_title(), wanted, "{text:?}");
    }
}

/// Row 55: a rename changes the title and nothing else.
#[test]
fn a_rename_keeps_everything_that_is_not_the_title() {
    let long = "A first line that is a whole paragraph, well past sixty characters long.";
    for (before, after) in [
        ("Old\nbody", "New\nbody"),
        ("Old", "New"),
        ("Old\r\nbody", "New\r\nbody"),
        ("## Old\nbody", "## New\nbody"),
        ("\n\nOld\nbody", "\n\nNew\nbody"),
        ("Tags: a\n\n# Old\nbody", "Tags: a\n\n# New\nbody"),
        ("Book: Dune\nbody", "New\nbody"),
        ("Old\tmore\nbody", "New\n\nOld\tmore\nbody"),
        (long, &format!("New\n\n{long}")),
        ("", "New"),
    ] {
        let folder = TempFolder::new("rename-content");
        let path = folder.write("file.md", before);
        let mut store = load_folder(folder.path()).unwrap().store;
        let renamed = store.rename_note(&path, "New").unwrap();
        assert_eq!(fs::read_to_string(&renamed.path).unwrap(), after);
        assert_eq!(renamed.display_title(), "New", "{before:?}");
    }
}

/// Row 25: a heading title is linked by its words, and a link from
/// before the marks were dropped still finds it.
#[test]
fn links_reach_a_note_whose_title_is_a_heading() {
    let folder = TempFolder::new("heading-links");
    let target = folder.write("a.md", "# Garden\nbody");
    folder.write("b.md", "B\nsee [[Garden]] and [[# Garden]]");
    let mut store = load_folder(folder.path()).unwrap().store;
    assert_eq!(store.link_index().backlinks_to("Garden").len(), 1);
    store.rename_note(&target, "Orchard").unwrap();
    let b = fs::read_to_string(folder.path().join("b.md")).unwrap();
    assert_eq!(b, "B\nsee [[Orchard]] and [[Orchard]]");
}

/// Row 22: a rename shows the links it will change, and refuses when
/// they are no longer the ones shown.
#[test]
fn a_rename_preview_is_binding() {
    let folder = TempFolder::new("rename-preview");
    let paper = folder.write("one.md", "Paper\nbody");
    folder.write("Fern.md", "Plants\nbody");
    folder.write("a.md", "A\n[[Paper]]");
    folder.write("b.md", "B\n[[Plants]] and [[Fern]]");
    folder.write("c.md", "Fern\nanother note by that name");
    let mut store = load_folder(folder.path()).unwrap().store;
    let at = |name: &str| folder.path().join(name);

    let seen = store.preview_rename(&paper, "Rag Paper").unwrap();
    assert_eq!(seen.follow, [at("a.md")]);
    assert!(seen.unsure.is_empty() && seen.lost.is_empty());

    // "Fern" is a stem of one note and the title of another.
    let fern = store.preview_rename(&at("Fern.md"), "Trees").unwrap();
    assert_eq!(
        (fern.follow, fern.unsure),
        (vec![at("b.md")], vec![at("b.md")])
    );
    // A title that is already taken would leave the link behind.
    let taken = store.preview_rename(&paper, "Plants").unwrap();
    assert_eq!((taken.follow.len(), taken.lost), (0, vec![at("a.md")]));

    // Another link appears while the preview is on screen.
    let extra = folder.write("d.md", "D\n[[Paper]]");
    store.reconcile(folder.path()).unwrap();
    let Err(commonplace_core::store::WriteError::LinksChanged(now)) =
        store.rename_note_as_seen(&paper, "Rag Paper", &seen)
    else {
        panic!("a stale preview was applied");
    };
    assert_eq!(now.follow, [at("a.md"), extra.clone()]);
    assert!(paper.exists());
    let (note, missed) = store
        .rename_note_as_seen(&paper, "Rag Paper", &now)
        .unwrap();
    assert_eq!(note.display_title(), "Rag Paper");
    assert!(missed.is_empty());
    assert_eq!(fs::read_to_string(extra).unwrap(), "D\n[[Rag Paper]]");
}

/// Row 22: tags save through the guarded path.
#[test]
fn editing_tags_refuses_a_file_that_changed() {
    let folder = TempFolder::new("edit-tags");
    let path = folder.write("a.md", "Title\nbody");
    let mut store = load_folder(folder.path()).unwrap().store;
    let note = store.edit_tags(&path, &["art".into()], &[]).unwrap();
    assert_eq!(note.display_title(), "Title");
    assert_eq!(store.tag_index().counts(), [("art", 1)]);
    fs::write(&path, "changed elsewhere").unwrap();
    assert!(store.edit_tags(&path, &["b".into()], &[]).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), "changed elsewhere");
}

/// Row 65: transclusion cycles are detected, acyclic graphs are not.
#[test]
fn transclusion_cycles_are_detected() {
    let folder = TempFolder::new("transclude");
    folder.write("a.md", "Note A\n{{Note B}}");
    folder.write("b.md", "Note B\n{{Note A}}");
    folder.write("c.md", "Note C\nstraight");
    folder.write("d.md", "Note D\n{{Note C}}");
    let outcome = load_folder(folder.path()).unwrap();
    let store = outcome.store;

    let a = folder.path().join("a.md");
    let d = folder.path().join("d.md");

    // A -> B -> A: a cycle.
    let cycle = store.transclusion_cycle_from(&a).unwrap();
    assert_eq!(cycle.len(), 3); // a, b, and the repeated a
    assert_eq!(cycle[0], a);

    // D -> C: acyclic.
    assert_eq!(store.transclusion_cycle_from(&d), None);
}

#[test]
fn ambiguous_transclusion_branch_cannot_invent_or_hide_a_cycle() {
    let folder = TempFolder::new("transclude-ambiguous-cycle");
    let root = folder.write("Root.md", "Root\n{{Paper}}");
    folder.write("Title Match.md", "Paper\n{{Root}}");
    folder.write("Paper.md", "Stem Match\nno cycle");
    let store = load_folder(folder.path()).unwrap().store;
    assert_eq!(store.transclusion_cycle_from(&root), None);

    fs::write(&root, "Root\n{{Paper}} {{Certain}}").unwrap();
    let certain = folder.write("Certain.md", "Certain\n{{Root}}");
    let store = load_folder(folder.path()).unwrap().store;
    assert_eq!(
        store.transclusion_cycle_from(&root),
        Some(vec![root.clone(), certain, root])
    );
}

/// Row 56 stays true through the write paths: warnings flow out of
/// reconcile too (a Latin-1 file appearing between reconciles).
#[test]
fn reconcile_surfaces_new_arrivals_warnings() {
    let folder = TempFolder::new("reconcile-warn-golden");
    let outcome = load_folder(folder.path()).unwrap();
    let mut store = outcome.store;
    fs::write(folder.path().join("legacy.md"), b"caf\xE9 latin-1").unwrap();
    let report = store.reconcile(folder.path()).unwrap();
    assert_eq!(
        report.warnings,
        vec![LoadWarning::InvalidUtf8 {
            path: folder.path().join("legacy.md"),
        }]
    );
    assert_eq!(report.added, vec![folder.path().join("legacy.md")]);
}

#[test]
fn the_revision_follows_the_notes() {
    let dir = TempFolder::new("revision");
    fs::write(dir.path().join("a.md"), "Alpha\nbody").unwrap();
    let mut store = load_folder(dir.path()).unwrap().store;
    let loaded = store.revision();
    let report = store.reconcile(dir.path()).unwrap();
    assert_eq!((report, store.revision()), (Default::default(), loaded));
    fs::write(dir.path().join("b.md"), "Beta\n").unwrap();
    store.reconcile(dir.path()).unwrap();
    let grown = store.revision();
    assert_ne!(grown, loaded);
    let path = store.notes()[0].path.clone();
    store.save_note(&path, "Alpha\nchanged").unwrap();
    assert_ne!(store.revision(), grown);
    // A second store never shares a number with the first.
    assert_ne!(
        load_folder(dir.path()).unwrap().store.revision(),
        store.revision()
    );
}

#[test]
fn reconcile_keeps_an_atomically_replaced_note() {
    let folder = TempFolder::new("external-replacements");
    let path = folder.write("Log.md", "Initial note");
    let swap = folder.path().join(".new");
    let mut store = load_folder(folder.path()).unwrap().store;
    let start = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            for version in 0..600 {
                fs::write(&swap, format!("Revision {version}")).unwrap();
                fs::rename(&swap, &path).unwrap();
            }
        });
        start.wait();
        for _ in 0..600 {
            let report = store.reconcile(folder.path()).unwrap();
            assert!(report.removed.is_empty());
            assert!(store.find_by_path(&path).is_some());
        }
    });
    store.reconcile(folder.path()).unwrap();
    assert_eq!(
        store.find_by_path(&path).unwrap().body.as_str(),
        "Revision 599"
    );
}

#[test]
fn rename_keeps_a_crlf_metadata_block_inside_the_fence() {
    let folder = TempFolder::new("crlf-title");
    let path = folder.write("Old.md", "---\r\ntags: inbox\r\n---\r\n");
    let mut store = load_folder(folder.path()).unwrap().store;
    let note = store.rename_note(&path, "Renamed").unwrap();
    assert_eq!(
        fs::read_to_string(&note.path).unwrap(),
        "---\r\nTitle: Renamed\r\ntags: inbox\r\n---\r\n"
    );
    let loaded = load_folder(folder.path()).unwrap();
    assert_eq!(loaded.store.notes()[0].display_title(), "Renamed");
    assert_eq!(
        commonplace_core::tags::note_tags(&loaded.store.notes()[0]),
        ["inbox"]
    );
}

#[test]
fn note_creation_and_import_use_the_same_title_and_body_as_reload() {
    use commonplace_core::query::{Expr, matches_note};
    use commonplace_core::store::ImportedNote;
    let folder = TempFolder::new("matching-title");
    let mut store = load_folder(folder.path()).unwrap().store;
    let made = store
        .create_note("Title: Café Guide", "\nAn unrelated name\n\n#cafe")
        .unwrap();
    assert_eq!(made.display_title(), "Café Guide");
    let mut prepared = made.clone();
    prepared.body = commonplace_core::note::NoteBody::of("Unrelated note body");
    assert!(matches_note(&Expr::Term("guide".into()), &prepared));
    let report = store.import_notes(vec![ImportedNote {
        text: "\u{feff}Title: Imports\nTags: café\n\n#cafe".into(),
        name: Some("   ".into()),
        ..Default::default()
    }]);
    let [path] = report.added.as_slice() else {
        panic!("expected one imported note");
    };
    assert_eq!(path.file_name().unwrap(), "Imports.md");
    let imported = store.find_by_path(path).unwrap();
    assert_eq!(
        imported.body.as_str(),
        "Title: Imports\nTags: café\n\n#cafe"
    );
    assert_eq!(commonplace_core::tags::note_tags(imported), ["café"]);
    let reloaded = load_folder(folder.path()).unwrap().store;
    assert_eq!(&made, reloaded.find_by_path(&made.path).unwrap());
    assert_eq!(imported, reloaded.find_by_path(path).unwrap());
}
