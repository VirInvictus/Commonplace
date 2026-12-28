//! Commonplace GTK4 app library half: the window shell, the note
//! list, the file watcher, and (Phase 11) the search-field state
//! machine. The engine stays GUI-free and dependency-free in
//! `commonplace-core`; this crate owns the whole GTK stack plus the
//! watching dependencies (spec rows 71-72).

mod collections;
mod editor;
pub mod field;
pub mod fonts;
mod keys;
pub mod lists;
mod markdown;
mod page;
mod present;
mod preview;
mod preview_model;
mod styles;
mod theme;
pub mod watch;
pub mod window;
