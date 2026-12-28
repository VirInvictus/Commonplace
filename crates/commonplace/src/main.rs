//! Commonplace: search-becomes-creation notes for Linux, ported from
//! the Notational Velocity / nvALT line. The two-pane NV shell: the
//! search field above the note list, the editor right, the folder
//! watched live (spec rows 71-72). Styling is the house vir-gtk layer
//! with the Kanagawa palettes; the engine stays GUI-free and
//! dependency-free in `commonplace-core`.

use std::path::PathBuf;

use gtk4::gio::ApplicationFlags;
use gtk4::prelude::*;
use gtk4::{Application, ApplicationWindow};

use commonplace_app::fonts;
use commonplace_app::window::{self, app_id};

fn main() {
    if std::env::args()
        .nth(1)
        .is_some_and(|arg| arg == "--version" || arg == "-V")
    {
        println!("commonplace {}", commonplace_core::VERSION);
        return;
    }
    fonts::install();
    // GTK initializes before the styling layer touches settings APIs
    // (Application::run would init it, but only after this point).
    gtk4::init().expect("gtk init");
    // One-call styling: the portal listens, the base sheet resplices
    // with the palette (dragon for dark, lotus for light) on every
    // flip; `true` falls back dark until the portal answers.
    vir_gtk::theme::install_default(true);
    gtk4::Window::set_default_icon_name(app_id());

    let app = Application::builder()
        .application_id(app_id())
        .flags(ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_activate(|app| {
        show(app);
    });
    // Links and files, from the command line or the desktop. A second
    // launch hands its own over to the window that is already open.
    app.connect_open(|app, files, _| {
        let window = show(app);
        for file in files {
            let link = file.uri().to_variant();
            ActionGroupExt::activate_action(&window, "open-link", Some(&link));
        }
    });
    app.run();
}

/// Bring the window forward, making it the first time.
fn show(app: &Application) -> ApplicationWindow {
    let window = app
        .windows()
        .into_iter()
        .find_map(|window| window.downcast::<ApplicationWindow>().ok())
        .unwrap_or_else(|| window::build(app, notes_folder()));
    window.present();
    window
}

/// The notes folder from the shared config (spec §6): the same file
/// the CLI reads, so `commonplace-cli config --set notes_dir` aims
/// both halves. A missing config is defaults; a missing folder is the
/// window's degraded empty state, never a crash.
fn notes_folder() -> PathBuf {
    let config =
        commonplace_core::config::Config::load(&commonplace_core::config::Config::xdg_path())
            .unwrap_or_default();
    config.notes_dir()
}
