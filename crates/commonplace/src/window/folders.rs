//! Collection loading, switching, and folder settings.

use std::rc::Rc;

use commonplace_core::store::{CollectionOptions, load_collection};
use gtk4::prelude::*;
use gtk4::{gio, *};

use super::watch::{flush_restore, save_settings, start_watching};
use super::{Shared, State, apply_selection, flush_editor, populate};
use crate::field::FieldModel;

pub(super) fn switch_collection(state: &Shared, index: usize) -> bool {
    state.borrow().collections.active == index || load_folder(state, index)
}

/// Read a folder and show it. The one before it stays if this fails.
pub(super) fn load_folder(state: &Shared, index: usize) -> bool {
    let borrowed = state.borrow();
    let Some(collection) = borrowed.collections.entries.get(index) else {
        return false;
    };
    let folder = collection.folder.clone();
    let options = collection.options.clone();
    drop(borrowed);
    if !flush_editor(state) {
        return false;
    }
    let outcome = match load_collection(&folder, options) {
        Ok(outcome) => outcome,
        Err(error) => {
            state.borrow().editor.message(&error.to_string());
            return false;
        }
    };
    let search = {
        let mut borrowed = state.borrow_mut();
        borrowed.watch.take();
        let switched = borrowed.folder != folder;
        if switched {
            borrowed.restyle.cancel();
            borrowed.discarded = None;
            borrowed.deferred_reconcile = false;
        }
        borrowed.folder = folder;
        borrowed.store = outcome.store;
        borrowed.tag_counts = Default::default();
        borrowed.links = Default::default();
        borrowed.collections.active = index;
        let State {
            editor,
            config,
            collections,
            ..
        } = &mut *borrowed;
        if switched {
            editor.release_documents(config);
        } else {
            editor.write_positions(config);
        }
        collections.write(config);
        borrowed.field = FieldModel::new(None);
        let complete = borrowed.prefs.borrow().complete_titles;
        borrowed.field.complete_titles(complete);
        borrowed.filter = None;
        borrowed.pending_restore = Some((String::new(), None));
        borrowed.applying_text = true;
        borrowed.search.clone()
    };
    search.set_text("");
    state.borrow_mut().applying_text = false;
    apply_selection(state, None);
    populate(state);
    flush_restore(state);
    start_watching(state);
    true
}

pub(super) fn show_collection_settings(state: &Shared, parent: &ApplicationWindow) {
    let borrowed = state.borrow();
    let active = borrowed.collections.active;
    let collection = borrowed.collections.current();
    let extensions = Entry::builder()
        .text(collection.options.extensions().join(", "))
        .build();
    let default_extension = Entry::builder()
        .text(collection.options.default_extension())
        .build();
    let title = format!("Settings for {}", collection.name);
    drop(borrowed);
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(title)
        .default_width(360)
        .build();
    let row = Box::new(Orientation::Vertical, 8);
    row.set_margin_top(12);
    row.set_margin_bottom(12);
    row.set_margin_start(12);
    row.set_margin_end(12);
    let allowed = Label::new(Some("Allowed extensions (comma separated)"));
    allowed.set_xalign(0.0);
    allowed.set_mnemonic_widget(Some(&extensions));
    let default_label = Label::new(Some("Default extension"));
    default_label.set_xalign(0.0);
    default_label.set_mnemonic_widget(Some(&default_extension));
    let error_label = Label::new(None);
    error_label.set_wrap(true);
    error_label.add_css_class("error");
    let save = Button::with_label("Save");
    save.add_css_class("suggested-action");
    row.append(&allowed);
    row.append(&extensions);
    row.append(&default_label);
    row.append(&default_extension);
    row.append(&error_label);
    row.append(&save);
    dialog.set_child(Some(&row));
    let weak = Rc::downgrade(state);
    let close = dialog.downgrade();
    save.connect_clicked(move |_| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        if !flush_editor(&state) {
            error_label.set_text("Save the open drafts before changing collection settings.");
            return;
        }
        let options = match CollectionOptions::recursive(
            extensions.text().split(','),
            &default_extension.text(),
        ) {
            Ok(options) => options,
            Err(error) => {
                error_label.set_text(error);
                return;
            }
        };
        let mut borrowed = state.borrow_mut();
        let Ok(outcome) = load_collection(&borrowed.folder, options.clone()) else {
            error_label.set_text("Could not reload the collection.");
            return;
        };
        borrowed.store = outcome.store;
        borrowed.filter = None;
        borrowed.tag_counts = Default::default();
        borrowed.links = Default::default();
        borrowed.collections.entries[active].options = options;
        let State {
            config,
            collections,
            ..
        } = &mut *borrowed;
        collections.write(config);
        drop(borrowed);
        if let Err(error) = save_settings(&state) {
            error_label.set_text(&error);
            return;
        }
        populate(&state);
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
    });
    dialog.present();
}

/// Rebuild the folder menu after a collection was added.
pub(super) fn name_collections(state: &Shared) {
    let borrowed = state.borrow();
    let folders = gio::Menu::new();
    for (index, collection) in borrowed.collections.entries.iter().enumerate() {
        let item = gio::MenuItem::new(Some(&collection.name), None);
        item.set_action_and_target_value(
            Some("win.collection"),
            Some(&(index as i32).to_variant()),
        );
        folders.append_item(&item);
    }
    let edit = gio::Menu::new();
    edit.append(Some("Add a folder…"), Some("win.add-folder"));
    edit.append(Some("Folder settings…"), Some("win.folder-settings"));
    let menu = gio::Menu::new();
    menu.append_section(None, &folders);
    menu.append_section(None, &edit);
    borrowed.chrome.collection.set_menu_model(Some(&menu));
}

pub(super) fn add_folder(state: &Shared, parent: &ApplicationWindow) {
    let weak = Rc::downgrade(state);
    let window = parent.downgrade();
    gtk4::FileDialog::builder()
        .title("Choose a notes folder")
        .build()
        .select_folder(Some(parent), gio::Cancellable::NONE, move |result| {
            let (Some(state), Some(window)) = (weak.upgrade(), window.upgrade()) else {
                return;
            };
            let Some(path) = result.ok().and_then(|folder| folder.path()) else {
                return;
            };
            let index = state.borrow_mut().collections.add(path);
            name_collections(&state);
            gio::prelude::ActionGroupExt::change_action_state(
                &window,
                "collection",
                &(index as i32).to_variant(),
            );
        });
}
