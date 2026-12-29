//! The tag line under the page: the tags of the open note, or of
//! every selected note, and a field to add more. A tag that only some
//! of the selected notes carry is faint, and a click gives it to all.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use commonplace_core::fold::fold;
use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

use crate::shelf::Ask;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chip {
    pub name: String,
    pub notes: usize,
}

/// The tags over a selection, each with how many of its notes carry
/// it, in first-seen order.
pub fn chips(notes: &[Vec<String>]) -> Vec<Chip> {
    let mut chips: Vec<Chip> = Vec::new();
    for name in notes.iter().flatten() {
        match chips.iter_mut().find(|chip| fold(&chip.name) == fold(name)) {
            Some(chip) => chip.notes += 1,
            None => chips.push(Chip {
                name: name.clone(),
                notes: 1,
            }),
        }
    }
    chips
}

const SUGGESTIONS: usize = 6;

/// Known tags for what is typed so far: the ones it begins, then the
/// ones it appears in.
fn suggestions<'a>(typed: &str, known: &'a [String]) -> Vec<&'a str> {
    let wanted = fold(typed.trim().trim_start_matches('#'));
    if wanted.is_empty() {
        return Vec::new();
    }
    let begins = |tag: &&String| fold(tag).starts_with(&wanted);
    let holds = |tag: &&String| !begins(tag) && fold(tag).contains(&wanted);
    known
        .iter()
        .filter(begins)
        .chain(known.iter().filter(holds))
        .map(String::as_str)
        .take(SUGGESTIONS)
        .collect()
}

pub struct TagLine {
    pub root: gtk4::Box,
    pub entry: gtk4::Entry,
    chips: gtk4::Box,
    shown: RefCell<(Vec<Chip>, usize)>,
    selection: RefCell<Vec<PathBuf>>,
    known: Rc<RefCell<Vec<String>>>,
    ask: Rc<dyn Fn(Ask)>,
}

impl TagLine {
    pub fn new(ask: Rc<dyn Fn(Ask)>) -> Self {
        let chips = gtk4::Box::new(gtk4::Orientation::Horizontal, 2);
        let entry = gtk4::Entry::builder()
            .placeholder_text("Add a tag")
            .width_chars(12)
            .max_width_chars(12)
            .has_frame(false)
            .tooltip_text("Tags, separated by commas (Ctrl+Shift+T)")
            .build();
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        line.append(&chips);
        line.append(&entry);
        // A note with many tags scrolls sideways instead of widening
        // the page.
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&line)
            .hscrollbar_policy(gtk4::PolicyType::External)
            .vscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_width(true)
            .hexpand(true)
            .build();
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("cp-tags");
        root.append(&scroll);
        let known: Rc<RefCell<Vec<String>>> = Rc::default();
        wire_entry(&entry, known.clone(), ask.clone());
        Self {
            root,
            entry,
            chips,
            shown: RefCell::default(),
            selection: RefCell::default(),
            known,
            ask,
        }
    }

    pub fn know(&self, tags: Vec<String>) {
        *self.known.borrow_mut() = tags;
    }

    /// Show the tags of `total` notes; none hides the line.
    pub fn show(&self, chips: Vec<Chip>, paths: Vec<PathBuf>) {
        let total = paths.len();
        if *self.selection.borrow() != paths {
            *self.selection.borrow_mut() = paths;
            self.entry.set_text("");
        }
        self.root.set_visible(total > 0);
        let wanted = (chips, total);
        if *self.shown.borrow() == wanted {
            return;
        }
        while let Some(old) = self.chips.first_child() {
            self.chips.remove(&old);
        }
        for chip in &wanted.0 {
            self.chips.append(&self.chip(chip, total));
        }
        *self.shown.borrow_mut() = wanted;
    }

    fn chip(&self, chip: &Chip, total: usize) -> gtk4::Box {
        let everywhere = chip.notes == total;
        let name = gtk4::Button::with_label(&format!("#{}", chip.name));
        let drop = gtk4::Button::from_icon_name("window-close-symbolic");
        drop.add_css_class("cp-drop");
        drop.set_tooltip_text(Some(&format!("Remove #{}", chip.name)));
        let root = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        root.add_css_class("cp-chip");
        root.append(&name);
        root.append(&drop);
        let tag = chip.name.clone();
        let wanted = if everywhere {
            name.set_tooltip_text(Some("Show every note with this tag"));
            Ask::ShowTag(tag.clone(), false)
        } else {
            root.add_css_class("partial");
            name.set_tooltip_text(Some(&format!(
                "On {} of {total} notes. Click to add it to all.",
                chip.notes
            )));
            Ask::AddTags(vec![tag.clone()])
        };
        let ask = self.ask.clone();
        name.connect_clicked(move |_| ask(wanted.clone()));
        let ask = self.ask.clone();
        drop.connect_clicked(move |_| ask(Ask::RemoveTag(tag.clone())));
        root
    }
}

/// The known tags offered above the field. Tab takes the first, the
/// arrows choose another, and Return keeps what was typed.
struct Offer {
    popover: gtk4::Popover,
    list: gtk4::ListBox,
}

impl Offer {
    fn new(entry: &gtk4::Entry) -> Self {
        let list = gtk4::ListBox::new();
        list.set_can_focus(false);
        let popover = gtk4::Popover::builder()
            .child(&list)
            .autohide(false)
            .has_arrow(false)
            .position(gtk4::PositionType::Top)
            .halign(gtk4::Align::Start)
            .can_focus(false)
            .build();
        popover.add_css_class("cp-offer");
        popover.set_parent(entry);
        let gone = popover.clone();
        entry.connect_destroy(move |_| gone.unparent());
        Self { popover, list }
    }

    fn show(&self, tags: &[&str]) {
        self.list.remove_all();
        for tag in tags {
            let label = gtk4::Label::new(Some(tag));
            label.set_xalign(0.0);
            self.list.append(&label);
        }
        self.list.unselect_all();
        if tags.is_empty() {
            self.popover.popdown();
        } else {
            self.popover.popup();
        }
    }

    fn text_at(&self, index: i32) -> Option<String> {
        let row = self.list.row_at_index(index)?;
        let label = row.child().and_downcast::<gtk4::Label>()?;
        Some(label.text().into())
    }

    fn chosen(&self) -> Option<String> {
        self.text_at(self.list.selected_row()?.index())
    }

    fn step(&self, down: bool) {
        let at = self.list.selected_row().map_or(-1, |row| row.index());
        // The list sits above the field, so Up from nothing starts at
        // the nearest row, the last one.
        let last = (0..).take_while(|&row| self.list.row_at_index(row).is_some());
        let last = last.last().unwrap_or(-1);
        let next = match (at, down) {
            (-1, true) => 0,
            (-1, false) => last,
            (at, true) => (at + 1).min(last),
            (at, false) => (at - 1).max(0),
        };
        self.list.select_row(self.list.row_at_index(next).as_ref());
    }
}

fn split(text: &str) -> Vec<String> {
    text.split(',').map(str::to_owned).collect()
}

fn wire_entry(entry: &gtk4::Entry, known: Rc<RefCell<Vec<String>>>, ask: Rc<dyn Fn(Ask)>) {
    let offer = Rc::new(Offer::new(entry));
    {
        let (ask, offer) = (ask.clone(), offer.clone());
        entry.connect_changed(move |entry| {
            let text = entry.text();
            if !text.contains(',') {
                offer.show(&suggestions(&text, &known.borrow()));
                return;
            }
            offer.show(&[]);
            // The entry cannot change inside its own signal. At high
            // priority this runs before the next keystroke arrives.
            let (entry, ask) = (entry.clone(), ask.clone());
            glib::idle_add_local_full(glib::Priority::HIGH, move || {
                let text = entry.text().to_string();
                if let Some((tags, rest)) = text.rsplit_once(',') {
                    entry.set_text(rest.trim_start());
                    entry.set_position(-1);
                    ask(Ask::AddTags(split(tags)));
                }
                glib::ControlFlow::Break
            });
        });
    }
    {
        let (field, ask) = (entry.downgrade(), ask.clone());
        offer.list.connect_row_activated(move |_, row| {
            let label = row.child().and_downcast::<gtk4::Label>();
            if let (Some(entry), Some(label)) = (field.upgrade(), label) {
                entry.set_text("");
                ask(Ask::AddTags(vec![label.text().into()]));
            }
        });
    }
    {
        let offer = offer.clone();
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(move |_| offer.show(&[]));
        entry.add_controller(focus);
    }
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let field = entry.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let Some(entry) = field.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let text = entry.text().to_string();
        let take = |tags: Vec<String>| {
            entry.set_text("");
            ask(Ask::AddTags(tags));
        };
        match key {
            gdk::Key::Escape => {
                entry.set_text("");
                ask(Ask::Leave);
            }
            gdk::Key::Up | gdk::Key::Down if offer.popover.is_visible() => {
                offer.step(key == gdk::Key::Down);
            }
            gdk::Key::Tab if offer.popover.is_visible() => {
                take(
                    offer
                        .chosen()
                        .or_else(|| offer.text_at(0))
                        .into_iter()
                        .collect(),
                );
            }
            gdk::Key::Return | gdk::Key::KP_Enter => match offer.chosen() {
                Some(tag) if offer.popover.is_visible() => take(vec![tag]),
                _ if text.trim().is_empty() => ask(Ask::Leave),
                _ => take(split(&text)),
            },
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    entry.add_controller(keys);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_selection_counts_each_tag_once_per_note() {
        let own = |tags: &[&str]| tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>();
        let found = chips(&[own(&["Art", "garden"]), own(&["art"]), own(&[])]);
        let found: Vec<_> = found.iter().map(|c| (c.name.as_str(), c.notes)).collect();
        assert_eq!(found, [("Art", 2), ("garden", 1)]);
    }

    #[test]
    fn known_tags_are_offered_beginnings_first() {
        let known = ["Écriture", "garden", "red", "wired"].map(str::to_owned);
        assert_eq!(suggestions("#ec", &known), ["Écriture"]);
        assert_eq!(suggestions("re", &known), ["red", "Écriture", "wired"]);
        assert!(suggestions(" ", &known).is_empty());
    }
}
