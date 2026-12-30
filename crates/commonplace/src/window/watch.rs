//! Folder and theme monitoring and window settings persistence.

use std::rc::Rc;
use std::time::Duration;

use gtk4::prelude::*;
use gtk4::{gio, glib};

use super::{Shared, State, flush_editor, notes, populate};
use crate::editor::Debounce;
use crate::prefs::Prefs;
use crate::theme::Look;

const SETTINGS_DELAY: Duration = Duration::from_millis(500);

/// Refresh the store after an external event and repopulate the window.
pub(super) fn reconcile_and_populate(state: &Shared) {
    {
        let mut borrowed = state.borrow_mut();
        if borrowed.editor.is_composing() {
            borrowed.deferred_reconcile = true;
            return;
        }
        let folder = borrowed.folder.clone();
        if let Err(e) = borrowed.store.reconcile(&folder) {
            borrowed
                .editor
                .message(&format!("Could not read the folder again. {e}"));
            return;
        }
    }
    populate(state);
}

/// Start the process-lifetime watcher: the worker thread owns the
/// watch handle and forwards every coalesced batch to the main loop,
/// where one reconcile-then-repopulate runs (row 72).
pub(super) fn start_watching(state: &Shared) {
    let (tx, rx) = async_channel::unbounded::<crate::watch::FolderMoved>();
    let folder = state.borrow().folder.clone();
    match crate::watch::spawn(&folder, std::time::Duration::from_millis(300), move |_| {
        let _ = tx.try_send(crate::watch::FolderMoved);
    }) {
        Ok(handle) => state.borrow_mut().watch = Some(handle),
        Err(error) => state.borrow().editor.message(&format!(
            "Changes made outside Commonplace will not show up. {error}"
        )),
    }
    let weak = Rc::downgrade(state);
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            let Some(state) = weak.upgrade() else {
                break;
            };
            if state.borrow().folder != folder {
                break;
            }
            if let Some(watch) = &mut state.borrow_mut().watch {
                watch.follow();
            }
            reconcile_and_populate(&state);
        }
    });
}

/// Persist the newest launch-restore state once the search settles.
pub(super) fn schedule_restore_save(state: &Shared, query: String, path: Option<String>) {
    let mut borrowed = state.borrow_mut();
    borrowed.pending_restore = Some((query, path));
    let weak = Rc::downgrade(state);
    borrowed.restore_wait.schedule(SETTINGS_DELAY, move || {
        if let Some(state) = weak.upgrade() {
            flush_restore(&state);
        }
    });
}

pub(super) fn flush_restore(state: &Shared) {
    state.borrow().restore_wait.cancel();
    let Some((query, path)) = state.borrow_mut().pending_restore.take() else {
        return;
    };
    let mut borrowed = state.borrow_mut();
    borrowed.config.last_query = Some(query);
    borrowed.config.last_note = path;
    drop(borrowed);
    if let Err(error) = save_settings(state) {
        eprintln!("commonplace: restore save failed: {error}");
    }
}

/// Finish saving the active collection and its launch position on close.
pub(super) fn close(state: &Shared) -> glib::Propagation {
    if !flush_editor(state) {
        return glib::Propagation::Stop;
    }
    {
        let mut borrowed = state.borrow_mut();
        let State { editor, config, .. } = &mut *borrowed;
        editor.write_positions(config);
        let selected = config.last_note.clone();
        let query = config.last_query.clone().unwrap_or_default();
        borrowed.watch.take();
        borrowed.config_wait.cancel();
        if borrowed.pending_restore.is_none() {
            borrowed.pending_restore = Some((query, selected));
        }
    }
    flush_restore(state);
    glib::Propagation::Proceed
}

/// Write what this window changed, and take in what others did.
pub(super) fn save_settings(state: &Shared) -> Result<(), String> {
    let mut borrowed = state.borrow_mut();
    let now = borrowed
        .config
        .save_changes(&borrowed.saved, &borrowed.config_path)
        .map_err(|error| error.to_string())?;
    borrowed.saved.clone_from(&now);
    borrowed.config = now;
    Ok(())
}

/// Take new settings: show them, then write them once they settle.
pub(super) fn apply_prefs(state: &Shared, prefs: Prefs) {
    let before = state.borrow().prefs.replace(prefs.clone());
    if before == prefs {
        return;
    }
    {
        let mut borrowed = state.borrow_mut();
        let State {
            config,
            field,
            filter,
            ..
        } = &mut *borrowed;
        prefs.write(config);
        field.complete_titles(prefs.complete_titles);
        if before.strict_tags != prefs.strict_tags {
            *filter = None;
        }
    }
    if before.look() != prefs.look() {
        redress(state);
    }
    if before.strict_tags != prefs.strict_tags || before.mark_found != prefs.mark_found {
        populate(state);
    }
    let weak = Rc::downgrade(state);
    let borrowed = state.borrow();
    borrowed.config_wait.schedule(SETTINGS_DELAY, move || {
        if let Some(state) = weak.upgrade() {
            notes::save_config(&state);
        }
    });
}

/// Follow edits to the theme files, so a theme can be written with the
/// page beside it.
pub(super) fn watch_themes(state: &Shared) {
    let folder = gio::File::for_path(crate::theme::theme_folder());
    let watched =
        folder.monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE);
    let Ok(monitor) = watched else { return };
    let weak = Rc::downgrade(state);
    let wait = Debounce::default();
    monitor.connect_changed(move |_, _, _, _| {
        let weak = weak.clone();
        wait.schedule(std::time::Duration::from_millis(200), move || {
            if let Some(state) = weak.upgrade() {
                redress(&state);
            }
        });
    });
    state.borrow_mut().themes = Some(monitor);
}

/// Dress the window again, for new settings or a new desktop scheme.
pub(super) fn redress(state: &Shared) {
    let mut borrowed = state.borrow_mut();
    let prefs = borrowed.prefs.borrow().clone();
    let (look, trouble) = Look::choose(&prefs);
    look.install(&prefs);
    borrowed.editor.dress(&look, &prefs);
    borrowed.preview.dress(look.preview_css(&prefs));
    if let Some(trouble) = trouble {
        borrowed.editor.message(&trouble);
    }
    borrowed.look = look;
}
