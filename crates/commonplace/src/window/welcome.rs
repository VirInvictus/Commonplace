//! The window when there is no folder to show: the first run, or a
//! folder that has gone.

use std::path::{Path, PathBuf};

use commonplace_core::config::Config;
use gtk4::prelude::*;
use gtk4::*;

use crate::collections::Collections;
use crate::prefs::Prefs;
use crate::theme::Look;

/// What the window says and offers.
#[derive(Debug, PartialEq, Eq)]
struct Words {
    title: String,
    text: String,
    /// The first button, and whether it makes the folder.
    first: (String, bool),
    second: &'static str,
}

fn words(folder: &Path, home: &Path, chosen: bool, reason: &str) -> Words {
    let name = match folder.strip_prefix(home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => folder.display().to_string(),
    };
    if chosen || folder.exists() {
        // Never offered as new: a missing folder may be a drive that is
        // not connected, and this would put an empty one in its place.
        return Words {
            title: "The notes are not there".into(),
            text: format!(
                "{name} did not open: {reason}. If it is on another drive, connect it and try again."
            ),
            first: ("Try again".into(), false),
            second: "Choose another folder…",
        };
    }
    Words {
        title: "Commonplace".into(),
        text: "Your notes are plain text files in a folder that belongs to you. \
               Start a new one, or choose a folder you already write in."
            .into(),
        first: (format!("Start in {name}"), true),
        second: "Choose a folder…",
    }
}

pub(super) fn show(app: &Application, folder: &Path, reason: &str) -> ApplicationWindow {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Commonplace")
        .default_width(720)
        .default_height(520)
        .build();
    window.add_css_class("commonplace");
    let (config, unread) = match Config::load(&Config::xdg_path()) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(super::unread_settings(&error))),
    };
    let prefs = Prefs::read(&config);
    Look::choose(&prefs).0.install(&prefs);
    // The desktop may say light or dark only after the window is up.
    let dressed = prefs.clone();
    vir_gtk::portal::connect_dark_changed(&window, move |_| {
        Look::choose(&dressed).0.install(&dressed);
    });
    let words = match unread {
        Some(unread) => Words {
            title: "The settings did not open".into(),
            text: unread,
            first: ("Try again".into(), false),
            second: "Choose a folder…",
        },
        None => words(
            folder,
            &glib::home_dir(),
            config.notes_dir.is_some(),
            reason,
        ),
    };

    let line = |text: &str, class: &str| {
        let label = Label::builder()
            .label(text)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .max_width_chars(46)
            .justify(Justification::Center)
            .build();
        label.add_css_class(class);
        label
    };
    let logo = crate::about::logo(104);
    let title = line(&words.title, "cp-about-name");
    let text = line(&words.text, "cp-about-text");
    let first = Button::with_label(&words.first.0);
    first.add_css_class("suggested-action");
    let second = Button::with_label(words.second);
    let buttons = Box::new(Orientation::Horizontal, 10);
    buttons.set_halign(Align::Center);
    buttons.set_margin_top(16);
    buttons.append(&first);
    buttons.append(&second);
    let trouble = line("", "cp-blank-text");

    let column = Box::new(Orientation::Vertical, 10);
    column.add_css_class("cp-about");
    column.set_valign(Align::Center);
    column.set_halign(Align::Center);
    column.append(&logo);
    column.append(&title);
    column.append(&text);
    column.append(&buttons);
    column.append(&trouble);
    window.set_child(Some(&column));

    let make = words.first.1;
    let place = folder.to_owned();
    let (here, app_ref, said) = (window.downgrade(), app.downgrade(), trouble.clone());
    first.connect_clicked(move |_| {
        let (Some(here), Some(app)) = (here.upgrade(), app_ref.upgrade()) else {
            return;
        };
        if make && let Err(error) = std::fs::create_dir_all(&place) {
            said.set_text(&format!("Could not make the folder. {error}"));
            return;
        }
        // The settings may have been repaired, or name another folder.
        let place = match Config::load(&Config::xdg_path()) {
            Ok(config) => config.notes_dir(),
            Err(error) => return said.set_text(&super::unread_settings(&error)),
        };
        if let Err(error) = std::fs::read_dir(&place) {
            said.set_text(&format!("Still not there: {}.", super::reason(&error)));
            return;
        }
        open(&app, &here, place);
    });

    let (here, app_ref, said) = (window.downgrade(), app.downgrade(), trouble);
    second.connect_clicked(move |_| {
        let Some(parent) = here.upgrade() else { return };
        let (here, app_ref, said) = (here.clone(), app_ref.clone(), said.clone());
        FileDialog::builder()
            .title("Choose a notes folder")
            .build()
            .select_folder(Some(&parent), gio::Cancellable::NONE, move |result| {
                let (Ok(folder), Some(here), Some(app)) =
                    (result, here.upgrade(), app_ref.upgrade())
                else {
                    return;
                };
                let Some(path) = folder.path() else { return };
                match remember(&path) {
                    Ok(()) => open(&app, &here, path),
                    Err(error) => said.set_text(&error),
                }
            });
    });

    window.present();
    first.grab_focus();
    window
}

fn remember(folder: &Path) -> Result<(), String> {
    let path = Config::xdg_path();
    let mut config = Config::load(&path).map_err(|error| super::unread_settings(&error))?;
    let before = config.clone();
    config.notes_dir = Some(folder.to_string_lossy().into_owned());
    let mut collections = Collections::from_config(&config);
    collections.move_home(folder);
    collections.active = 0;
    collections.write(&mut config);
    config
        .save_changes(&before, &path)
        .map(drop)
        .map_err(|error| error.to_string())
}

/// Swap this window for the real one.
fn open(app: &Application, here: &ApplicationWindow, folder: PathBuf) {
    super::build(app, folder).present();
    here.close();
}

#[cfg(test)]
mod tests {
    use super::words;
    use std::path::Path;

    #[test]
    fn only_a_first_run_offers_to_make_the_folder() {
        let home = Path::new("/home/none-such");
        let folder = home.join("Documents/Notes");
        let first = words(&folder, home, false, "gone");
        assert_eq!(first.first, ("Start in ~/Documents/Notes".into(), true));

        let gone = words(Path::new("/mnt/none-such"), home, true, "gone");
        assert_eq!(gone.first, ("Try again".into(), false));
        assert!(gone.text.starts_with("/mnt/none-such did not open: gone."));

        // The default folder is there and cannot be read.
        let shut = words(&std::env::temp_dir(), home, false, "permission denied");
        assert!(!shut.first.1);
    }
}
