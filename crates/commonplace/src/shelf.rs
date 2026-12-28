//! The shelf: bookmarks, saved searches, and tags in one column. It
//! shows what the window hands it and reports what was asked.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::{gdk, pango};

/// What a click on the shelf or the tag line asks of the window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    OpenBookmark(usize),
    DropBookmark(usize),
    RunSearch(String),
    DropSearch(String),
    SaveSearch,
    /// Search a tag. `true` adds it to the search, or takes it out.
    ShowTag(String, bool),
    AddTags(Vec<String>),
    RemoveTag(String),
    OpenNote(PathBuf),
    Search(String),
    /// Put the keyboard back on the page or the list.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Heading(&'static str),
    /// A line saying what an empty section is for.
    Hint(&'static str),
    Row {
        label: String,
        /// A key or a count, at the right edge.
        aside: String,
        /// This row is what the window is showing.
        on: bool,
        ask: Ask,
        drop: Option<Ask>,
    },
}

pub struct Shelf {
    pub root: gtk4::ScrolledWindow,
    list: gtk4::ListBox,
    items: Rc<RefCell<Vec<Item>>>,
    ask: Rc<dyn Fn(Ask)>,
}

impl Shelf {
    pub fn new(ask: Rc<dyn Fn(Ask)>) -> Self {
        let list = gtk4::ListBox::new();
        list.set_selection_mode(gtk4::SelectionMode::None);
        let root = gtk4::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .width_request(196)
            .build();
        root.add_css_class("cp-shelf");
        let items: Rc<RefCell<Vec<Item>>> = Rc::default();
        {
            let (items, ask) = (items.clone(), ask.clone());
            list.connect_row_activated(move |list, row| {
                let item = items.borrow().get(row.index() as usize).cloned();
                let Some(Item::Row { ask: wanted, .. }) = item else {
                    return;
                };
                let adding = list
                    .display()
                    .default_seat()
                    .and_then(|seat| seat.keyboard())
                    .is_some_and(|keys| {
                        keys.modifier_state()
                            .contains(gdk::ModifierType::CONTROL_MASK)
                    });
                ask(match wanted {
                    Ask::ShowTag(tag, _) => Ask::ShowTag(tag, adding),
                    other => other,
                });
            });
        }
        Self {
            root,
            list,
            items,
            ask,
        }
    }

    /// Show these items, redrawing only the rows that changed.
    pub fn show(&self, items: Vec<Item>) {
        let old = self.items.replace(items);
        let new = self.items.borrow();
        // Only the rows between the shared start and end are made
        // again, so a long tag list stays put while someone types.
        let (start, end) = shared_ends(&old, &new);
        for _ in start..old.len() - end {
            if let Some(row) = self.list.row_at_index(start as i32) {
                self.list.remove(&row);
            }
        }
        for (index, item) in new.iter().enumerate().take(new.len() - end).skip(start) {
            self.list.insert(&self.row(item), index as i32);
        }
    }

    fn row(&self, item: &Item) -> gtk4::ListBoxRow {
        let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let label = |text: &str| {
            let label = gtk4::Label::new(Some(text));
            label.set_xalign(0.0);
            label
        };
        let row = gtk4::ListBoxRow::builder().child(&line).build();
        match item {
            Item::Heading(text) => {
                line.append(&label(text));
                row.add_css_class("cp-shelf-head");
                row.set_activatable(false);
                row.set_focusable(false);
            }
            Item::Hint(text) => {
                let text = label(text);
                text.set_wrap(true);
                line.append(&text);
                row.add_css_class("cp-shelf-hint");
                row.set_activatable(false);
                row.set_focusable(false);
            }
            Item::Row {
                label: text,
                aside,
                on,
                drop,
                ..
            } => {
                let text = label(text);
                text.set_hexpand(true);
                text.set_ellipsize(pango::EllipsizeMode::End);
                line.append(&text);
                if let Some(drop) = drop {
                    let button = gtk4::Button::from_icon_name("window-close-symbolic");
                    button.add_css_class("cp-drop");
                    button.set_tooltip_text(Some("Take off the shelf"));
                    let (ask, drop) = (self.ask.clone(), drop.clone());
                    button.connect_clicked(move |_| ask(drop.clone()));
                    line.append(&button);
                }
                let aside = label(aside);
                aside.add_css_class("cp-aside");
                line.append(&aside);
                if *on {
                    row.add_css_class("on");
                }
            }
        }
        row
    }
}

/// How many items two lists share at the start, and then at the end.
fn shared_ends<T: PartialEq>(old: &[T], new: &[T]) -> (usize, usize) {
    let start = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[start..], &new[start..]);
    let same = old.iter().rev().zip(new.iter().rev());
    (start, same.take_while(|(a, b)| a == b).count())
}

#[cfg(test)]
mod tests {
    use super::shared_ends;

    #[test]
    fn only_the_changed_middle_is_rebuilt() {
        assert_eq!(shared_ends(b"abc", b"abxc"), (2, 1));
        assert_eq!(shared_ends(b"abxc", b"abc"), (2, 1));
        assert_eq!(shared_ends(b"aaa", b"aa"), (2, 0));
        assert_eq!(shared_ends(b"abc", b"abc"), (3, 0));
        assert_eq!(shared_ends(b"", b"ab"), (0, 0));
    }
}
