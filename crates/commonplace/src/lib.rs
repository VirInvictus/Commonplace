//! Commonplace GTK4 app library half: the window shell, the note
//! list, the file watcher, and (Phase 11) the search-field state
//! machine. The engine stays GUI-free and dependency-free in
//! `commonplace-core`; this crate owns the whole GTK stack plus the
//! watching dependencies (spec rows 71-72).

mod bookmarks;
mod collections;
pub mod discard;
mod editor;
pub mod field;
pub mod fonts;
mod import;
mod keys;
mod linked;
pub mod lists;
mod markdown;
mod page;
mod prefs;
mod present;
mod preview;
mod preview_model;
mod route;
mod shelf;
mod styles;
mod tagline;
mod theme;
pub mod watch;
pub mod window;
