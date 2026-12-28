//! The line under the page naming the notes that link to it.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::pango::EllipsizeMode;
use gtk4::prelude::*;

use crate::shelf::Ask;

/// As many as fit the line. The rest are a search away.
const NAMED: usize = 3;

pub type Source = (String, PathBuf);

pub struct LinkedLine {
    pub root: gtk4::Box,
    notes: gtk4::Box,
    shown: RefCell<(String, Vec<Source>)>,
    ask: Rc<dyn Fn(Ask)>,
}

impl LinkedLine {
    pub fn new(ask: Rc<dyn Fn(Ask)>) -> Self {
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
        root.add_css_class("cp-linked");
        root.append(&gtk4::Label::new(Some("Linked from")));
        let notes = gtk4::Box::new(gtk4::Orientation::Horizontal, 14);
        root.append(&notes);
        root.set_visible(false);
        Self {
            root,
            notes,
            shown: RefCell::default(),
            ask,
        }
    }

    /// Show what links to the note with this title.
    pub fn show(&self, title: &str, sources: Vec<Source>) {
        self.root.set_visible(!sources.is_empty());
        let wanted = (title.to_owned(), sources);
        if *self.shown.borrow() == wanted {
            return;
        }
        while let Some(old) = self.notes.first_child() {
            self.notes.remove(&old);
        }
        let (title, sources) = &wanted;
        for (name, path) in sources.iter().take(NAMED) {
            self.button(name, "Open this note", Ask::OpenNote(path.clone()));
        }
        if let Some(more) = sources.len().checked_sub(NAMED).filter(|more| *more > 0) {
            let search = Ask::Search(format!("\"[[{title}\""));
            self.button(&format!("and {more} more"), "Show them all", search);
        }
        *self.shown.borrow_mut() = wanted;
    }

    fn button(&self, name: &str, what: &str, wanted: Ask) {
        let label = gtk4::Label::new(Some(name));
        label.set_ellipsize(EllipsizeMode::End);
        label.set_max_width_chars(34);
        let button = gtk4::Button::builder()
            .child(&label)
            .tooltip_text(what)
            .build();
        let ask = self.ask.clone();
        button.connect_clicked(move |_| ask(wanted.clone()));
        self.notes.append(&button);
    }
}
