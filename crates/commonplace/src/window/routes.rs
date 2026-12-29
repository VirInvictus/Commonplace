//! What comes in from outside: links to the app, files handed to it,
//! web pages, and themes.

use std::path::Path;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::*;

use super::{Shared, confirm, flush_editor, populate};
use crate::import::{self, FetchSource, Imported};
use crate::route::{self, Body, Route};
use crate::theme;

/// Theme files are small. Anything larger is something else.
const THEME_LIMIT: u64 = 1024 * 1024;

pub(super) fn go(state: &Shared, link: &str) {
    if let Some(path) = gio::File::for_uri(link).path() {
        return open_file(state, &path);
    }
    match Route::parse(link) {
        None => say(state, &format!("Commonplace does not know the link {link}")),
        Some(Route::Find(words)) if words.trim().is_empty() => {}
        Some(Route::Find(words)) => super::notes::follow_link(state, words.trim()),
        Some(Route::Make { title, body, tags }) => make(state, title, body, &tags),
        Some(Route::Page {
            url,
            title,
            tags,
            reader,
        }) => confirm_page(state, &url, title, tags, reader),
        Some(Route::Theme(source)) => ask_theme(state, source),
    }
}

fn say(state: &Shared, message: &str) {
    state.borrow().editor.message(message);
}

fn open_file(state: &Shared, path: &Path) {
    let known = {
        let borrowed = state.borrow();
        let real = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        [path, &real]
            .into_iter()
            .find_map(|path| borrowed.store.find_by_path(path))
            .map(|note| note.path.clone())
    };
    match known {
        Some(path) => super::notes::open_note(state, &path, ""),
        None if matches!(
            path.extension().and_then(|end| end.to_str()),
            Some("theme" | "css")
        ) =>
        {
            ask_theme(state, path.display().to_string());
        }
        None => say(
            state,
            &format!("{} is not in this folder of notes.", path.display()),
        ),
    }
}

fn make(state: &Shared, mut title: String, body: Body, tags: &[String]) {
    let text = match body {
        Body::Text(text) => text,
        Body::Html(html) => match import::from_html(&html, None, false) {
            Ok(note) => {
                if title.is_empty() {
                    title = note.title;
                }
                note.body
            }
            Err(error) => return say(state, &error),
        },
    };
    title = route::note_title(&title);
    let mut text = text.trim_end();
    if title.trim().is_empty() {
        // Like a paste in nvALT, the first line names the note.
        let (first, rest) = text.trim_start().split_once('\n').unwrap_or((text, ""));
        title = import::clean_title(first);
        text = rest;
    }
    if title.trim().is_empty() {
        return say(state, "The link has no text for a note.");
    }
    add_note(state, &title, text, tags);
}

fn add_note(state: &Shared, title: &str, text: &str, tags: &[String]) {
    if !flush_editor(state) {
        return;
    }
    let text = text.trim_matches('\n');
    let body = if text.is_empty() {
        String::new()
    } else {
        format!("\n{text}\n")
    };
    let made = {
        let mut borrowed = state.borrow_mut();
        let made = borrowed.store.create_note(title.trim(), &body);
        if let Ok(note) = &made
            && !tags.is_empty()
            && let Err(error) = borrowed.store.edit_tags(&note.path, tags, &[])
        {
            borrowed
                .editor
                .message(&format!("Could not tag the note. {error}"));
        }
        made
    };
    match made {
        Ok(note) => {
            populate(state);
            super::notes::open_note(state, &note.path, "");
            let name = note.display_title().to_owned();
            state
                .borrow()
                .editor
                .notice(&format!("Added “{name}”."), false);
        }
        Err(error) => say(state, &format!("Could not add the note. {error}")),
    }
}

fn confirm_page(state: &Shared, url: &str, title: String, tags: Vec<String>, reader: Option<bool>) {
    let Some(uri) = import::web_address(url) else {
        return say(state, "Only http and https pages can be saved.");
    };
    let Some(parent) = state.borrow().chrome.window.upgrade() else {
        return;
    };
    let content = link_prompt("Save this web page?", &uri.to_str());
    let weak = Rc::downgrade(state);
    confirm(&parent, &content, "Save", move || {
        if let Some(state) = weak.upgrade() {
            fetch_page(&state, uri, title, tags, reader, FetchSource::ExternalLink);
        }
    });
}

fn fetch_page(
    state: &Shared,
    uri: glib::Uri,
    title: String,
    tags: Vec<String>,
    reader: Option<bool>,
    source: FetchSource,
) {
    let reader = reader.unwrap_or_else(|| state.borrow().prefs.borrow().import_reader);
    let host = uri.host().unwrap_or_default();
    state
        .borrow()
        .editor
        .notice(&format!("Fetching the page from {host}…"), false);
    let weak = Rc::downgrade(state);
    import::page(uri, reader, source, move |page| {
        let Some(state) = weak.upgrade() else { return };
        match page {
            Ok(Imported { title: own, body }) => {
                let title = [import::clean_title(&title), own, host.into()]
                    .into_iter()
                    .find(|title| !title.is_empty())
                    .unwrap_or_default();
                add_note(&state, &title, &body, &tags);
            }
            Err(error) => say(&state, &format!("Could not save the page. {error}")),
        }
    });
}

pub(super) fn ask_page(state: &Shared, parent: &ApplicationWindow) {
    ask_address(state, parent, "Save a web page", "Save", |state, url| {
        let Some(uri) = import::web_address(url) else {
            return say(state, "Only http and https pages can be saved.");
        };
        fetch_page(
            state,
            uri,
            String::new(),
            Vec::new(),
            None,
            FetchSource::EnteredAddress,
        );
    });
}

/// Ask for the address of a theme or a preview stylesheet.
pub(super) fn ask_theme_address(state: &Shared, parent: &impl IsA<Window>) {
    ask_address(state, parent, "Add a theme or CSS file", "Add", add_theme);
}

/// Ask for a web address, with one from the clipboard filled in.
fn ask_address(
    state: &Shared,
    parent: &impl IsA<Window>,
    title: &str,
    accept: &str,
    run: fn(&Shared, &str),
) {
    let content = Box::new(Orientation::Vertical, 10);
    let title = Label::new(Some(title));
    title.set_xalign(0.0);
    title.add_css_class("cp-dialog-title");
    let address = Entry::builder()
        .placeholder_text("https://")
        .width_chars(44)
        .activates_default(true)
        .build();
    content.append(&title);
    content.append(&address);
    let field = address.downgrade();
    parent
        .as_ref()
        .clipboard()
        .read_text_async(gio::Cancellable::NONE, move |text| {
            if let (Some(field), Ok(Some(text))) = (field.upgrade(), text)
                && field.text().is_empty()
                && import::web_address(&text).is_some()
            {
                field.set_text(text.trim());
                field.select_region(0, -1);
            }
        });
    let weak = Rc::downgrade(state);
    let field = address.clone();
    confirm(parent, &content, accept, move || {
        if let Some(state) = weak.upgrade() {
            let mut url = field.text().trim().to_owned();
            if !url.is_empty() && !url.contains("://") {
                url.insert_str(0, "https://");
            }
            run(&state, &url);
        }
    });
    address.grab_focus();
}

pub(super) fn copy_link(state: &Shared, parent: &ApplicationWindow) {
    let borrowed = state.borrow();
    let note = borrowed
        .editor
        .active_path()
        .and_then(|path| borrowed.store.find_by_path(path));
    if let Some(note) = note {
        parent
            .clipboard()
            .set_text(&route::link_to(note.display_title()));
        borrowed.editor.notice("Link copied.", false);
    }
}

/// A link may come from any web page, so a theme is named and agreed
/// to before it changes anything.
fn ask_theme(state: &Shared, source: String) {
    let Some(parent) = state.borrow().chrome.window.upgrade() else {
        return;
    };
    let content = link_prompt("Add this theme?", &source);
    let weak = Rc::downgrade(state);
    confirm(&parent, &content, "Add", move || {
        if let Some(state) = weak.upgrade() {
            add_theme(&state, &source);
        }
    });
}

fn link_prompt(question: &str, address: &str) -> Box {
    let content = Box::new(Orientation::Vertical, 10);
    for (text, class) in [(question, "cp-dialog-title"), (address, "cp-dialog-text")] {
        let label = Label::new(Some(text));
        label.set_xalign(0.0);
        label.set_wrap(true);
        label.set_wrap_mode(pango::WrapMode::WordChar);
        label.set_max_width_chars(48);
        label.add_css_class(class);
        content.append(&label);
    }
    content
}

fn add_theme(state: &Shared, source: &str) {
    let Some(uri) = import::web_address(source) else {
        let path = gio::File::for_commandline_arg(source).path();
        let added = path
            .ok_or_else(|| "It is not a file or a web address.".to_owned())
            .and_then(|path| add_theme_file(state, &path));
        return report(state, added);
    };
    let path = uri.path().to_string();
    let name = path.rsplit('/').next().unwrap_or_default().to_owned();
    let name = glib::Uri::unescape_string(&name, None).map_or(name, Into::into);
    let weak = Rc::downgrade(state);
    import::fetch(uri, FetchSource::EnteredAddress, move |fetched| {
        if let Some(state) = weak.upgrade() {
            let added = fetched.and_then(|file| add_theme_text(&state, &name, &file.text));
            report(&state, added);
        }
    });
}

fn report(state: &Shared, added: Result<String, String>) {
    match added {
        Ok(done) => state.borrow().editor.notice(&done, false),
        Err(error) => say(state, &format!("The theme was not added. {error}")),
    }
}

pub(super) fn add_theme_file(state: &Shared, path: &Path) -> Result<String, String> {
    let size = std::fs::metadata(path).map_err(|error| error.to_string())?;
    if size.len() > THEME_LIMIT {
        return Err("It is larger than 1 MiB.".into());
    }
    let text = std::fs::read_to_string(path).map_err(|error| error.to_string())?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    add_theme_text(state, &name, &text)
}

/// JSON colors the app, and a stylesheet dresses the preview.
fn add_theme_text(state: &Shared, name: &str, text: &str) -> Result<String, String> {
    if text.len() as u64 > THEME_LIMIT {
        return Err("It is larger than 1 MiB.".into());
    }
    if name.to_lowercase().ends_with(".css") {
        let preview = state.borrow().preview.clone();
        preview.use_css(text)?;
        return Ok(format!("The preview now uses {name}."));
    }
    let mut prefs = state.borrow().prefs.borrow().clone();
    theme::add(name, text, &mut prefs)?;
    super::apply_prefs(state, prefs);
    let name = name.strip_suffix(".theme").unwrap_or(name);
    Ok(format!("Added the theme “{name}”."))
}
