//! Commonplace GTK4 app library half: the window shell, the note
//! list, the file watcher, and (Phase 11) the search-field state
//! machine. The engine stays GUI-free and dependency-free in
//! `commonplace-core`; this crate owns the whole GTK stack plus the
//! watching dependencies (spec rows 71-72).

mod about;
mod archive;
mod bookmarks;
mod collections;
pub mod discard;
mod draft_review;
mod editor;
pub mod field;
mod files;
pub mod fonts;
mod import;
mod keys;
#[cfg(test)]
mod large;
mod linked;
pub mod lists;
mod markdown;
mod page;
mod pictures;
mod prefs;
mod present;
mod preview;
mod preview_model;
mod route;
mod shelf;
mod styles;
mod tagline;
mod template;
mod theme;
pub mod watch;
pub mod window;

/// Whether this is the Flatpak, where other programs and the Trash
/// are reached through the desktop's portals.
fn sandboxed() -> bool {
    std::path::Path::new("/.flatpak-info").exists()
}
