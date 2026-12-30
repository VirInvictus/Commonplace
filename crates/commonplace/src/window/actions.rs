//! Window menus, commands, and their shortcuts.

use std::rc::Rc;

use commonplace_core::search::{SortColumn, SortOptions};
use gtk4::prelude::*;
use gtk4::{gio, glib, *};

use super::folders::{add_folder, show_collection_settings, switch_collection};
use super::watch::save_settings;
use super::{
    Shared, album, apply_actions, bring, describe, flush_editor, notes, populate, routes,
    schedule_preview, settings,
};
use crate::{about, editor, keys, preview_model};

/// The config key that keeps the shelf open between runs.
const SHELF_KEY: &str = "shelf";

pub(super) fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let show = gio::Menu::new();
    show.append(Some("Live preview"), Some("win.preview"));
    show.append(Some("Tags and bookmarks"), Some("win.shelf"));
    show.append(Some("Word count"), Some("win.word-count"));
    menu.append_section(None, &show);
    menu.append_section(None, &note_menu());
    let note = gio::Menu::new();
    note.append(Some("Save as HTML…"), Some("win.save-html"));
    note.append(Some("Save a web page…"), Some("win.add-page"));
    note.append(Some("Import notes…"), Some("win.import"));
    menu.append_section(None, &note);
    let app = gio::Menu::new();
    app.append(Some("Back"), Some("win.back"));
    app.append(Some("Preferences"), Some("win.preferences"));
    app.append(Some("Keyboard shortcuts"), Some("win.keys"));
    app.append(Some("About Commonplace"), Some("win.about"));
    app.append(Some("Close"), Some("win.close"));
    menu.append_section(None, &app);
    menu
}

/// What can be done to the selected notes.
pub(super) fn note_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Rename"), Some("win.rename"));
    menu.append(Some("Add tags"), Some("win.tags"));
    menu.append(Some("Bookmark"), Some("win.bookmark"));
    menu.append(Some("Copy link"), Some("win.copy-link"));
    menu.append(Some("Open in another editor"), Some("win.external"));
    menu.append(Some("Move to trash"), Some("win.trash"));
    menu
}

pub(super) fn sort_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let columns = gio::Menu::new();
    columns.append(Some("Date modified"), Some("win.sort::modified"));
    columns.append(Some("Date created"), Some("win.sort::created"));
    columns.append(Some("Title"), Some("win.sort::title"));
    menu.append_section(None, &columns);
    let order = gio::Menu::new();
    order.append(Some("Descending"), Some("win.descending"));
    menu.append_section(None, &order);
    menu
}

/// Applies a new action state, or refuses it by returning false.
type Change = std::boxed::Box<dyn Fn(&Shared, &glib::Variant) -> bool>;

/// Every command that is not a keystroke in the field or on the page.
pub(super) fn install_actions(
    app: &Application,
    window: &ApplicationWindow,
    state: &Shared,
    panes: &Paned,
    document_panes: &Paned,
) {
    let plain = |name: &str, run: fn(&Shared, &ApplicationWindow)| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(state);
        let parent = window.downgrade();
        action.connect_activate(move |_, _| {
            if let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) {
                run(&state, &parent);
            }
        });
        window.add_action(&action);
    };
    plain("close", |_, window| window.close());
    plain("keys", |_, window| keys::show(window));
    plain("about", |_, window| about::show(window));
    plain("folder-settings", show_collection_settings);
    plain("add-folder", add_folder);
    plain("rename", |state, _| notes::edit_row(state));
    plain("tags", |state, _| notes::focus_tags(state));
    plain("trash", |state, _| notes::discard(state));
    plain("back", |state, _| notes::go_back(state));
    plain("save-search", |state, _| notes::save_search(state));
    plain("deselect", |state, _| {
        let actions = state.borrow_mut().field.on_deselect();
        apply_actions(state, actions);
        let search = state.borrow().search.clone();
        search.grab_focus();
    });
    plain("external", open_external);
    plain("review-draft", review_draft);
    plain("save-html", save_html);
    plain("preferences", settings::show);
    plain("add-page", routes::ask_page);
    plain("copy-link", routes::copy_link);
    plain("import", bring::choose);
    plain("paste-markdown", bring::paste);
    {
        let borrowed = state.borrow();
        bring::drop_on_list(state, &borrowed.list);
        bring::drop_on_page(state, &borrowed.editor.view);
    }
    let link = gio::SimpleAction::new("open-link", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(state);
    link.connect_activate(move |_, link| {
        if let (Some(state), Some(link)) = (weak.upgrade(), link.and_then(|link| link.str())) {
            routes::go(&state, link);
        }
    });
    window.add_action(&link);

    // A stateful action whose change handler may refuse the change.
    let stateful =
        |name: &str, parameter: Option<&glib::VariantTy>, initial: glib::Variant, apply: Change| {
            let action = gio::SimpleAction::new_stateful(name, parameter, &initial);
            let weak = Rc::downgrade(state);
            action.connect_change_state(move |action, value| {
                if let (Some(state), Some(value)) = (weak.upgrade(), value)
                    && apply(&state, value)
                {
                    action.set_state(value);
                }
            });
            window.add_action(&action);
            action
        };
    let (list_panes, document_panes) = (panes.clone(), document_panes.clone());
    let previous = std::cell::Cell::new(None);
    let preview = stateful(
        "preview",
        None,
        false.to_variant(),
        std::boxed::Box::new(move |state, value| {
            let visible = value.get().unwrap_or(false);
            if visible {
                previous.set(Some(list_panes.position()));
                let list_width = list_panes.position().min(290);
                list_panes.set_position(list_width);
                document_panes.set_position((list_panes.width() - list_width) / 2);
            } else if let Some(width) = previous.take() {
                list_panes.set_position(width);
            }
            let pane = state.borrow().preview.clone();
            pane.set_visible(visible);
            schedule_preview(state);
            true
        }),
    );
    let show = gio::SimpleAction::new("show-preview", None);
    show.connect_activate(move |_, _| {
        if preview.state().and_then(|state| state.get()) == Some(false) {
            preview.change_state(&true.to_variant());
        }
    });
    window.add_action(&show);
    let word_count = state.borrow().config.extra("word_count") != Some("false");
    state.borrow().editor.show_word_count(word_count);
    stateful(
        "word-count",
        None,
        word_count.to_variant(),
        std::boxed::Box::new(|state, value| {
            let shown: bool = value.get().unwrap_or(true);
            state.borrow().editor.show_word_count(shown);
            remember(state, "word_count", (!shown).then(|| shown.to_string()));
            true
        }),
    );
    let descending = stateful(
        "descending",
        None,
        state.borrow().sort.reverse.to_variant(),
        std::boxed::Box::new(|state, value| {
            let descending: bool = value.get().unwrap_or(true);
            let usual = {
                let mut borrowed = state.borrow_mut();
                borrowed.sort.reverse = descending;
                borrowed.sort.column != SortColumn::Title
            };
            remember(
                state,
                "descending",
                (descending != usual).then(|| descending.to_string()),
            );
            populate(state);
            true
        }),
    );
    stateful(
        "sort",
        Some(glib::VariantTy::STRING),
        match state.borrow().sort.column {
            SortColumn::DateCreated => "created",
            SortColumn::Title => "title",
            _ => "modified",
        }
        .to_variant(),
        std::boxed::Box::new(move |state, value| {
            let column = match value.str() {
                Some("created") => SortColumn::DateCreated,
                Some("title") => SortColumn::Title,
                _ => SortColumn::DateModified,
            };
            // Each column starts in the order people read it: newest
            // first for dates, A to Z for titles.
            let newest_first = column != SortColumn::Title;
            {
                let mut borrowed = state.borrow_mut();
                borrowed.sort = SortOptions {
                    column,
                    reverse: newest_first,
                };
                borrowed.config.set_extra("descending", None);
            }
            descending.set_state(&newest_first.to_variant());
            remember(
                state,
                "sort",
                (column != SortColumn::DateModified)
                    .then(|| value.str().unwrap_or_default().to_owned()),
            );
            populate(state);
            true
        }),
    );
    // Its state is the open note's, set as notes come and go.
    let bookmark = gio::SimpleAction::new_stateful("bookmark", None, &false.to_variant());
    let weak = Rc::downgrade(state);
    bookmark.connect_activate(move |_, _| {
        if let Some(state) = weak.upgrade() {
            notes::toggle_bookmark(&state);
        }
    });
    window.add_action(&bookmark);
    let shelf = state.borrow().config.extra(SHELF_KEY) == Some("true");
    state.borrow().shelf.root.set_visible(shelf);
    stateful(
        "shelf",
        None,
        shelf.to_variant(),
        std::boxed::Box::new(|state, value| {
            let shown: bool = value.get().unwrap_or(false);
            let shelf = state.borrow().shelf.root.clone();
            shelf.set_visible(shown);
            remember(state, SHELF_KEY, shown.then(|| shown.to_string()));
            describe(state);
            true
        }),
    );
    let active = state.borrow().collections.active as i32;
    stateful(
        "collection",
        Some(glib::VariantTy::INT32),
        active.to_variant(),
        std::boxed::Box::new(|state, value| {
            value
                .get::<i32>()
                .is_some_and(|index| switch_collection(state, index as usize))
        }),
    );

    app.set_accels_for_action("win.shelf", &["F9", "<Control>0"]);
    app.set_accels_for_action("win.rename", &["<Control>r", "F2"]);
    for (action, keys) in [
        ("win.tags", "<Control><Shift>t"),
        ("win.bookmark", "<Control><Shift>d"),
        ("win.trash", "<Control><Shift>BackSpace"),
        ("win.back", "<Alt>Left"),
        ("win.deselect", "<Control>d"),
        ("win.preview", "<Control><Alt>p"),
        ("win.word-count", "<Control><Shift>k"),
        ("win.external", "<Control><Shift>e"),
        ("win.keys", "<Control>question"),
        ("win.preferences", "<Control>comma"),
        ("win.add-page", "<Control><Shift>u"),
        ("win.import", "<Control><Shift>i"),
        ("win.paste-markdown", "<Control><Shift>v"),
        ("win.close", "<Control>q"),
    ] {
        app.set_accels_for_action(action, &[keys]);
    }
}

/// Keep a choice about the window for the next run.
fn remember(state: &Shared, key: &str, value: Option<String>) {
    state.borrow_mut().config.set_extra(key, value);
    if let Err(error) = save_settings(state) {
        eprintln!("commonplace: settings: {error}");
    }
}

fn review_draft(state: &Shared, parent: &ApplicationWindow) {
    let review = state.borrow().editor.draft_for_review();
    if let Some((path, draft)) = review {
        crate::draft_review::show(parent, &path, draft);
    }
}

fn open_external(state: &Shared, parent: &ApplicationWindow) {
    if !flush_editor(state) {
        return;
    }
    let borrowed = state.borrow();
    if let Some(path) = borrowed.editor.active_path()
        && let Err(error) = editor::launch_external(parent, path, &borrowed.prefs.borrow().editor)
    {
        borrowed
            .editor
            .message(&format!("Could not open the external editor. {error}"));
    }
}

fn save_html(state: &Shared, parent: &ApplicationWindow) {
    let borrowed = state.borrow();
    let Some(note) = borrowed
        .editor
        .active_path()
        .and_then(|path| borrowed.store.find_by_path(path))
    else {
        return;
    };
    let draft = editor::buffer_text(&borrowed.editor.view.buffer());
    let title = note.display_title().to_owned();
    let rendered = preview_model::render(
        &draft,
        0,
        &title,
        borrowed.store.notes(),
        &borrowed.folder,
        true,
    );
    let report = Rc::downgrade(state);
    borrowed
        .preview
        .save_html(parent, &title, &rendered, &album(&borrowed), move |error| {
            if let Some(state) = report.upgrade() {
                state.borrow().editor.message(error);
            }
        });
}
