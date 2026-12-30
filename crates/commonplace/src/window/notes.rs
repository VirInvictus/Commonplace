//! What can be done to notes from the window: open one from a link or
//! a bookmark, rename it, tag it, move it to the trash. Each command
//! works on the selection, saves open drafts first, and goes through
//! the store's guarded writes.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use commonplace_core::fold::fold;
use commonplace_core::links::{LinkIndex, LinkTarget, LinkTargets};
use commonplace_core::query::{creation, tag_query, toggle_tag};
use commonplace_core::store::{RenamePreview, WriteError};
use commonplace_core::tags::note_tags;
use gtk4::prelude::*;
use gtk4::*;

use super::folders::switch_collection;
use super::watch::{reconcile_and_populate, save_settings};
use super::{
    Shared, apply_actions, apply_selection, describe, flush_editor, populate, position_of,
    select_by_path, selected_path, selected_paths,
};
use crate::discard::Discarded;
use crate::lists::Edited;
use crate::shelf::{Ask, Item};
use crate::tagline::chips;

pub(super) fn ask(state: &Shared, ask: Ask) {
    match ask {
        Ask::OpenBookmark(index) => open_bookmark(state, index),
        Ask::DropBookmark(index) => {
            let mut borrowed = state.borrow_mut();
            if index < borrowed.bookmarks.0.len() {
                borrowed.bookmarks.0.remove(index);
            }
            drop(borrowed);
            save_config(state);
        }
        Ask::RunSearch(slot) => run_search(state, &slot),
        Ask::DropSearch(slot) => {
            let mut borrowed = state.borrow_mut();
            borrowed.config.saved_searches.retain(|(s, _)| *s != slot);
            drop(borrowed);
            save_config(state);
        }
        Ask::SaveSearch => save_search(state),
        Ask::ShowTag(tag, adding) => {
            let query = shown_tag(state.borrow().field.query(), &tag, adding);
            search_for(state, &query);
        }
        Ask::AddTags(tags) => edit_tags(state, &selected(state), &tags, &[]),
        Ask::RemoveTag(tag) => edit_tags(state, &selected(state), &[], &[tag]),
        Ask::OpenNote(path) => {
            if flush_editor(state) {
                open_note(state, &path, "");
            }
        }
        Ask::Search(query) => search_for(state, &query),
        Ask::Leave => {
            let borrowed = state.borrow();
            if borrowed.editor.has_note() {
                borrowed.editor.view.grab_focus();
            } else {
                borrowed.list.grab_focus();
            }
        }
    }
}

fn selected(state: &Shared) -> Vec<PathBuf> {
    selected_paths(&state.borrow().selection)
}

/// The query after a click on a tag. A plain click shows that tag
/// alone, or everything when it already did. With Ctrl held the tag
/// joins or leaves the search.
fn shown_tag(query: &str, tag: &str, adding: bool) -> String {
    let wanted = tag_query(tag);
    if !adding {
        return if fold(query.trim()) == fold(&wanted) {
            String::new()
        } else {
            wanted + " "
        };
    }
    toggle_tag(query, tag)
}

pub(super) fn search_for(state: &Shared, query: &str) {
    let actions = state.borrow_mut().field.open(query, None);
    apply_actions(state, actions);
}

/// Open one note, with the search it was found by when that search
/// still finds it.
pub(super) fn open_note(state: &Shared, path: &Path, query: &str) {
    let name = path.display().to_string();
    let actions = state.borrow_mut().field.open(query, Some(name.clone()));
    apply_actions(state, actions);
    if selected_path(&state.borrow().selection).as_deref() != Some(path) {
        let actions = state.borrow_mut().field.show("", Some(name));
        apply_actions(state, actions);
    }
}

/// Follow a `[[link]]`. The note it names opens; a name no note has
/// goes to the field, where Return creates it, so a link never makes
/// a second note with a title that exists.
pub(super) fn follow_link(state: &Shared, target: &str) {
    if !flush_editor(state) {
        return;
    }
    let found = {
        let borrowed = state.borrow();
        let notes = borrowed.store.notes();
        match LinkTargets::build(notes).resolve(target) {
            LinkTarget::Unique(index) => {
                let note = &notes[index];
                Some((note.path.clone(), note.display_title().to_owned()))
            }
            _ => None,
        }
    };
    match found {
        Some((path, title)) => open_note(state, &path, &title),
        None => search_for(state, target),
    }
}

pub(super) fn go_back(state: &Shared) {
    let actions = state.borrow_mut().field.snapback_button();
    apply_actions(state, actions);
}

// -- bookmarks and saved searches ------------------------------------------------

pub(super) fn open_bookmark(state: &Shared, index: usize) {
    let Some(mark) = state.borrow().bookmarks.0.get(index).cloned() else {
        return;
    };
    let home = {
        let borrowed = state.borrow();
        // The deepest folder that holds the note, for nested ones.
        (0..borrowed.collections.entries.len())
            .filter(|&at| {
                mark.path
                    .starts_with(&borrowed.collections.entries[at].folder)
            })
            .max_by_key(|&at| {
                let entry = &borrowed.collections.entries[at];
                (
                    entry.folder.components().count(),
                    at == borrowed.collections.active,
                )
            })
    };
    if let Some(home) = home
        && !switch_collection(state, home)
    {
        return;
    }
    if state.borrow().store.find_by_path(&mark.path).is_none() {
        state
            .borrow()
            .editor
            .message(&format!("{} is not there any more.", mark.path.display()));
        return;
    }
    open_note(state, &mark.path, &mark.query);
}

/// The bookmark in a key's slot, counting only the ones on the shelf.
pub(super) fn open_bookmark_slot(state: &Shared, slot: usize) {
    let index = visible_bookmarks(state).get(slot).copied();
    if let Some(index) = index {
        open_bookmark(state, index);
    }
}

fn visible_bookmarks(state: &Shared) -> Vec<usize> {
    let borrowed = state.borrow();
    let marks = borrowed.bookmarks.0.iter().enumerate();
    marks
        .filter(|(_, mark)| borrowed.store.find_by_path(&mark.path).is_some() || mark.path.exists())
        .map(|(index, _)| index)
        .collect()
}

pub(super) fn toggle_bookmark(state: &Shared) {
    let Some(path) = selected_path(&state.borrow().selection) else {
        return;
    };
    {
        let mut borrowed = state.borrow_mut();
        let query = borrowed.field.query().trim().to_owned();
        borrowed.bookmarks.toggle(&path, &query);
    }
    save_config(state);
    let borrowed = state.borrow();
    if borrowed.bookmarks.holds(&path) {
        drop(borrowed);
        let slot = visible_bookmarks(state).len();
        let key = if slot <= 9 {
            format!(" Ctrl+{slot} opens it.")
        } else {
            String::new()
        };
        state
            .borrow()
            .editor
            .notice(&format!("Bookmarked.{key}"), false);
    } else {
        borrowed.editor.notice("Bookmark removed.", false);
    }
}

pub(super) fn run_search(state: &Shared, slot: &str) {
    let query = state.borrow().config.saved_query(slot).map(str::to_owned);
    if let Some(query) = query {
        search_for(state, &query);
    }
}

/// Slots in keyboard order.
const SLOTS: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"];

fn free_slot(searches: &[(String, String)]) -> Option<&'static str> {
    SLOTS
        .into_iter()
        .find(|slot| searches.iter().all(|(used, _)| used != slot))
}

pub(super) fn save_search(state: &Shared) {
    {
        let mut borrowed = state.borrow_mut();
        let query = borrowed.field.query().trim().to_owned();
        let searches = &mut borrowed.config.saved_searches;
        if query.is_empty() || searches.iter().any(|(_, saved)| *saved == query) {
            return;
        }
        let Some(slot) = free_slot(searches) else {
            borrowed
                .editor
                .message("All ten saved searches are in use. Take one off the shelf first.");
            return;
        };
        searches.push((slot.to_owned(), query));
        borrowed
            .editor
            .notice(&format!("Saved. Ctrl+Shift+{slot} runs it."), false);
    }
    save_config(state);
}

/// Write the settings this window owns, then show them.
pub(super) fn save_config(state: &Shared) {
    {
        let mut borrowed = state.borrow_mut();
        let super::State {
            config, bookmarks, ..
        } = &mut *borrowed;
        bookmarks.write(config);
    }
    if let Err(error) = save_settings(state) {
        let borrowed = state.borrow();
        borrowed
            .editor
            .message(&format!("Could not save the settings. {error}"));
    }
    describe(state);
}

/// What the shelf holds right now.
pub(super) fn shelf_items(state: &Shared) -> Vec<Item> {
    let marks = visible_bookmarks(state);
    count_tags(state);
    let borrowed = state.borrow();
    let query = borrowed.field.query().trim();
    let open = borrowed.editor.active_path();
    let mut items = vec![Item::Heading("Bookmarks")];
    if marks.is_empty() {
        items.push(Item::Hint("Ctrl+Shift+D keeps the open note here."));
    }
    for (slot, &index) in marks.iter().enumerate() {
        let mark = &borrowed.bookmarks.0[index];
        let label = borrowed.store.find_by_path(&mark.path).map_or_else(
            || {
                let stem = mark.path.file_stem().unwrap_or_default();
                stem.to_string_lossy().into_owned()
            },
            |note| note.display_title().to_owned(),
        );
        items.push(Item::Row {
            label,
            aside: slot_key(slot),
            on: open == Some(mark.path.as_path()),
            ask: Ask::OpenBookmark(index),
            drop: Some(Ask::DropBookmark(index)),
        });
    }
    items.push(Item::Heading("Searches"));
    let mut searches = borrowed.config.saved_searches.clone();
    searches.sort_by_key(|(slot, _)| SLOTS.iter().position(|s| s == slot));
    let saved = searches.iter().any(|(_, saved)| saved == query);
    for (slot, saved) in &searches {
        items.push(Item::Row {
            label: saved.clone(),
            aside: format!("⇧{slot}"),
            on: saved == query,
            ask: Ask::RunSearch(slot.clone()),
            drop: Some(Ask::DropSearch(slot.clone())),
        });
    }
    if !query.is_empty() && !saved && borrowed.query_error.is_none() && searches.len() < 10 {
        items.push(Item::Row {
            label: format!("Save “{query}”"),
            aside: "+".into(),
            on: false,
            ask: Ask::SaveSearch,
            drop: None,
        });
    } else if searches.is_empty() {
        items.push(Item::Hint("Search for something to keep it here."));
    }
    items.push(Item::Heading("Tags"));
    if borrowed.tag_counts.1.is_empty() {
        items.push(Item::Hint("Write #tags in a note, or add them below it."));
    }
    let shown: Vec<String> = creation(query).1.iter().map(|tag| fold(tag)).collect();
    for (tag, count) in &borrowed.tag_counts.1 {
        items.push(Item::Row {
            label: tag.clone(),
            aside: count.to_string(),
            on: shown.contains(&fold(tag)),
            ask: Ask::ShowTag(tag.clone(), false),
            drop: None,
        });
    }
    items
}

fn slot_key(slot: usize) -> String {
    if slot < 9 {
        (slot + 1).to_string()
    } else {
        String::new()
    }
}

/// Count the tags again if the notes changed since last time.
fn count_tags(state: &Shared) {
    let mut borrowed = state.borrow_mut();
    let revision = borrowed.store.revision();
    if borrowed.tag_counts.0 == Some(revision) {
        return;
    }
    let counts = borrowed
        .store
        .tag_index()
        .counts()
        .into_iter()
        .map(|(tag, count)| (tag.to_owned(), count))
        .collect();
    borrowed.tag_counts = (Some(revision), counts);
}

// -- tags --------------------------------------------------------------------------

/// Show the tags of the selection under the page.
pub(super) fn show_tags(state: &Shared) {
    let borrowed = state.borrow();
    let (paths, tags): (Vec<_>, Vec<_>) = selected_paths(&borrowed.selection)
        .into_iter()
        .filter_map(|path| {
            borrowed
                .store
                .find_by_path(&path)
                .map(|note| (path, note_tags(note)))
        })
        .unzip();
    borrowed.editor.tags.show(chips(&tags), paths);
}

/// Show what links to the open note.
pub(super) fn show_links(state: &Shared) {
    let mut borrowed = state.borrow_mut();
    let super::State {
        store,
        links,
        editor,
        ..
    } = &mut *borrowed;
    let notes = store.notes();
    let open = editor
        .active_path()
        .and_then(|path| notes.iter().position(|note| note.path == path));
    let Some(open) = open else {
        editor.linked.show("", Vec::new());
        return;
    };
    let revision = store.revision();
    if links.0 != Some(revision) {
        *links = (Some(revision), LinkIndex::build(notes));
    }
    let mut sources: Vec<_> = links.1.backlinks_for(open).definite.to_vec();
    sources.retain(|source| *source != open);
    sources.sort_by_key(|source| std::cmp::Reverse(notes[*source].mtime));
    let named = |source: &usize| {
        let note = &notes[*source];
        (note.display_title().to_owned(), note.path.clone())
    };
    let title = notes[open].display_title();
    editor
        .linked
        .show(title, sources.iter().map(named).collect());
}

pub(super) fn focus_tags(state: &Shared) {
    if selected(state).is_empty() {
        return;
    }
    count_tags(state);
    let borrowed = state.borrow();
    let known = borrowed.tag_counts.1.iter().map(|(tag, _)| tag.clone());
    borrowed.editor.tags.know(known.collect());
    let entry = borrowed.editor.tags.entry.clone();
    drop(borrowed);
    entry.grab_focus();
}

fn edit_tags(state: &Shared, paths: &[PathBuf], add: &[String], remove: &[String]) {
    if !flush_editor(state) {
        return;
    }
    let mut failed = None;
    for path in paths {
        if let Err(error) = state.borrow_mut().store.edit_tags(path, add, remove) {
            failed = Some(format!("Could not change the tags. {error}"));
        }
    }
    populate(state);
    if let Some(message) = failed {
        state.borrow().editor.message(&message);
    }
}

// -- renaming ----------------------------------------------------------------------

/// Edit the selected note's title and tags in its row.
pub(super) fn edit_row(state: &Shared) {
    if !flush_editor(state) {
        return;
    }
    let borrowed = state.borrow();
    let Some(note) =
        selected_path(&borrowed.selection).and_then(|path| borrowed.store.find_by_path(&path))
    else {
        return;
    };
    let (path, title, tags) = (
        note.path.clone(),
        note.display_title().to_owned(),
        note_tags(note),
    );
    let position = position_of(&borrowed.list_store, &path);
    let list = borrowed.list.clone();
    let before = list.root().and_then(|root| root.focus());
    drop(borrowed);
    super::scroll_to(&list, position);
    let weak = Rc::downgrade(state);
    // The row may only exist after the list has scrolled to it.
    glib::timeout_add_local_once(std::time::Duration::from_millis(30), move || {
        let Some(state) = weak.upgrade() else { return };
        let rows = state.borrow().rows.clone();
        let old_tags = tags.clone();
        let old_title = title.clone();
        rows.edit(&path, &title, &tags, move |edited| {
            if let Some(before) = &before {
                before.grab_focus();
            }
            let (Some(state), Some(edited)) = (weak.upgrade(), edited) else {
                return;
            };
            keep_row(&state, edited, &old_title, &old_tags);
        });
    });
}

fn keep_row(state: &Shared, edited: Edited, old_title: &str, old_tags: &[String]) {
    let has = |tags: &[String], tag: &str| {
        let tag = fold(tag.trim().trim_start_matches('#'));
        tags.iter()
            .any(|other| fold(other.trim().trim_start_matches('#')) == tag)
    };
    let add: Vec<String> = edited
        .tags
        .iter()
        .filter(|tag| !tag.trim().is_empty() && !has(old_tags, tag))
        .cloned()
        .collect();
    let remove: Vec<String> = old_tags
        .iter()
        .filter(|tag| !has(&edited.tags, tag))
        .cloned()
        .collect();
    if !add.is_empty() || !remove.is_empty() {
        edit_tags(state, std::slice::from_ref(&edited.path), &add, &remove);
    }
    if !edited.title.is_empty() && edited.title != old_title {
        rename(state, &edited.path, &edited.title);
    }
}

fn rename(state: &Shared, path: &Path, title: &str) {
    let preview = state.borrow().store.preview_rename(path, title);
    match preview {
        Err(error) => {
            let borrowed = state.borrow();
            borrowed
                .editor
                .message(&format!("Could not rename the note. {error}"));
        }
        Ok(preview) if preview.is_empty() => {
            if let Some(changed) = apply_rename(state, path, title, &preview) {
                confirm_rename(state, path, title, changed, true);
            }
        }
        Ok(preview) => confirm_rename(state, path, title, preview, false),
    }
}

/// Rename a note whose links the person has seen. Returns the links as
/// they are now when they are not the ones shown.
fn apply_rename(
    state: &Shared,
    path: &Path,
    title: &str,
    seen: &RenamePreview,
) -> Option<RenamePreview> {
    if !flush_editor(state) {
        return None;
    }
    let outcome = state
        .borrow_mut()
        .store
        .rename_note_as_seen(path, title, seen);
    let (note, missed) = match outcome {
        Ok(outcome) => outcome,
        Err(WriteError::LinksChanged(now)) => return Some(*now),
        Err(error) => {
            let borrowed = state.borrow();
            borrowed
                .editor
                .message(&format!("Could not rename the note. {error}"));
            return None;
        }
    };
    let (old, new) = (path.display().to_string(), note.path.display().to_string());
    {
        let mut borrowed = state.borrow_mut();
        let super::State {
            editor,
            bookmarks,
            field,
            config,
            ..
        } = &mut *borrowed;
        editor.renamed(path, &note.path, config);
        bookmarks.renamed(path, &note.path);
        field.renamed(&old, &new);
    }
    save_config(state);
    populate(state);
    select_by_path(state, &note.path);
    if selected_path(&state.borrow().selection).as_ref() != Some(&note.path) {
        // The search no longer finds it under its new title.
        let actions = state.borrow_mut().field.show("", Some(new));
        apply_actions(state, actions);
    }
    if !missed.is_empty() {
        let borrowed = state.borrow();
        let names: Vec<String> = missed
            .iter()
            .filter_map(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .collect();
        borrowed.editor.message(&format!(
            "Renamed, but the links in these notes could not be updated: {}",
            names.join(", ")
        ));
    }
    None
}

/// Show which links a rename changes, and which it leaves, before it
/// happens.
fn confirm_rename(state: &Shared, path: &Path, title: &str, links: RenamePreview, changed: bool) {
    let Some(parent) = state.borrow().chrome.window.upgrade() else {
        return;
    };
    let text = Box::new(Orientation::Vertical, 6);
    let line = |text: &str, class: &str| {
        let label = Label::new(Some(text));
        label.set_xalign(0.0);
        label.set_wrap(true);
        label.set_max_width_chars(46);
        label.add_css_class(class);
        label
    };
    let borrowed = state.borrow();
    let name = |path: &Path| {
        borrowed
            .store
            .find_by_path(path)
            .map_or_else(String::new, |note| note.display_title().to_owned())
    };
    text.append(&line(&format!("Rename to “{title}”"), "cp-dialog-title"));
    if changed {
        text.append(&line(
            "The links changed just now. Please look again.",
            "error",
        ));
    }
    let count = |paths: &[PathBuf], one: &str, many: &str| {
        if paths.len() == 1 {
            one.to_owned()
        } else {
            many.replace('#', &paths.len().to_string())
        }
    };
    for (paths, head) in [
        (
            &links.follow,
            count(
                &links.follow,
                "One note links here, and its link will follow.",
                "# notes link here, and their links will follow.",
            ),
        ),
        (
            &links.lost,
            count(
                &links.lost,
                "This link will stop working, because the new title cannot be told apart.",
                "These links will stop working, because the new title cannot be told apart.",
            ),
        ),
        (
            &links.unsure,
            count(
                &links.unsure,
                "This link could mean another note, so it stays as written.",
                "These links could mean another note, so they stay as written.",
            ),
        ),
    ] {
        if paths.is_empty() {
            continue;
        }
        let head = line(&head, "cp-dialog-text");
        head.set_margin_top(10);
        text.append(&head);
        for path in paths.iter().take(8) {
            text.append(&line(&name(path), "cp-dialog-note"));
        }
        if paths.len() > 8 {
            text.append(&line(
                &format!("and {} more", paths.len() - 8),
                "cp-dialog-text",
            ));
        }
    }
    drop(borrowed);
    let weak = Rc::downgrade(state);
    let (path, title) = (path.to_owned(), title.to_owned());
    super::confirm(&parent, &text, "Rename", move || {
        let Some(state) = weak.upgrade() else { return };
        if let Some(now) = apply_rename(&state, &path, &title, &links) {
            confirm_rename(&state, &path, &title, now, true);
        }
    });
}

// -- the trash ---------------------------------------------------------------------

pub(super) fn discard(state: &Shared) {
    let paths = selected(state);
    if paths.is_empty() || !flush_editor(state) {
        return;
    }
    let first = position_of(&state.borrow().list_store, &paths[0]);
    let mut gone = Discarded::default();
    let mut failed: Option<(usize, String)> = None;
    let mut name = String::new();
    for path in &paths {
        let mut borrowed = state.borrow_mut();
        let super::State {
            store,
            editor,
            config,
            ..
        } = &mut *borrowed;
        let title = store
            .find_by_path(path)
            .map(|note| note.display_title().to_owned());
        match store.delete_note(path, |path| gone.take(path)) {
            Ok(()) => {
                name = title.unwrap_or_default();
                editor.forget(path, config);
            }
            Err(error) => {
                let count = failed.map_or(0, |(count, _)| count);
                failed = Some((count + 1, error.to_string()));
            }
        }
    }
    populate(state);
    // The next note takes the place, so a list can be worked through.
    let left = state.borrow().list_store.n_items();
    if !gone.paths.is_empty() {
        let next = first
            .filter(|_| left > 0)
            .map(|first| (first as u32).min(left - 1));
        apply_selection(state, next);
        let actions = state
            .borrow_mut()
            .field
            .on_external_selection(next.map(|next| next as usize));
        apply_actions(state, actions);
    }
    let mut borrowed = state.borrow_mut();
    let said = trashed(&name, gone.paths.len(), failed.as_ref());
    if failed.is_some() {
        borrowed.editor.problem(&said, gone.can_restore());
    } else {
        borrowed.editor.notice(&said, gone.can_restore());
    }
    borrowed.discarded = (!gone.paths.is_empty()).then_some(gone);
}

/// What happened to the notes sent to the Trash. `name` is the last
/// one that got there.
fn trashed(name: &str, moved: usize, failed: Option<&(usize, String)>) -> String {
    let there = match moved {
        0 => String::new(),
        1 => format!("“{name}” is in the trash."),
        count => format!("{count} notes are in the trash."),
    };
    match failed {
        None => there,
        Some((count, error)) => {
            let left = match count {
                1 => "Could not move one note there".to_owned(),
                count => format!("Could not move {count} notes there"),
            };
            if moved == 0 {
                format!("{}. {error}", left.replace("there", "to the trash"))
            } else {
                format!("{there} {left}. {error}")
            }
        }
    }
}

pub(super) fn undo_discard(state: &Shared) {
    let Some(gone) = state.borrow_mut().discarded.take() else {
        return;
    };
    let report = gone.restore_available();
    let can_retry = report.remaining.can_restore();
    state.borrow_mut().discarded = can_retry.then_some(report.remaining);
    if let Some(path) = report.restored.first() {
        reconcile_and_populate(state);
        open_note(state, path, "");
    }
    let editor = state.borrow();
    if report.blocked.is_empty() {
        editor.editor.message("");
        return;
    }
    let mut message = String::new();
    if !report.restored.is_empty() {
        let returned = report
            .restored
            .iter()
            .map(|path| path.file_name().unwrap_or_default().to_string_lossy())
            .collect::<Vec<_>>()
            .join(", ");
        message.push_str(&format!("Restored {returned}. "));
    }
    for (path, reason) in report.blocked {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        message.push_str(&format!("Could not restore {name}. {reason} "));
    }
    editor.editor.problem(message.trim_end(), can_retry);
}

#[cfg(test)]
mod tests {
    use super::{SLOTS, free_slot, shown_tag, trashed};

    #[test]
    fn a_tag_click_shows_adds_or_clears() {
        for (query, tag, adding, wanted) in [
            ("anything", "art", false, "tag:art "),
            ("tag:Art ", "art", false, ""),
            ("", "black holes", false, "tag:\"black holes\" "),
            ("tag:art moon", "sky", true, "tag:art tag:sky moon"),
            ("tag:art tag:sky moon", "art", true, "tag:sky moon"),
            ("tag:art ", "Art", true, ""),
        ] {
            assert_eq!(shown_tag(query, tag, adding), wanted, "{query:?} {tag:?}");
        }
    }

    #[test]
    fn saved_searches_fill_the_first_free_key() {
        let used = |slots: &[&str]| -> Vec<(String, String)> {
            slots
                .iter()
                .map(|slot| ((*slot).to_owned(), String::new()))
                .collect()
        };
        assert_eq!(free_slot(&used(&[])), Some("1"));
        assert_eq!(free_slot(&used(&["1", "3"])), Some("2"));
        assert_eq!(free_slot(&used(&SLOTS[..9])), Some("0"));
        assert_eq!(free_slot(&used(&SLOTS)), None);
    }

    #[test]
    fn a_partial_move_says_both_halves() {
        let failed = |count| (count, "It is gone.".to_owned());
        for (moved, failed, said) in [
            (1, None, "“A” is in the trash."),
            (3, None, "3 notes are in the trash."),
            (
                1,
                Some(failed(1)),
                "“A” is in the trash. Could not move one note there. It is gone.",
            ),
            (
                0,
                Some(failed(2)),
                "Could not move 2 notes to the trash. It is gone.",
            ),
        ] {
            assert_eq!(trashed("A", moved, failed.as_ref()), said);
        }
    }
}
