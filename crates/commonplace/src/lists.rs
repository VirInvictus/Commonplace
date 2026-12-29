//! The note list (spec row 71): `GtkListView` + `SingleSelection`
//! over a `gio::ListStore` of domain objects. A row is a title, a
//! short date, and two lines of excerpt. Only rows on screen compute
//! an excerpt, and nodes for unchanged notes are kept, so a keystroke
//! in a large collection stays cheap.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::SystemTime;

use commonplace_core::note::is_conflict_copy;
use gtk4::glib;
use gtk4::pango;
use gtk4::prelude::*;

use crate::present::{self, Excerpt};

/// The list-side identity of a note. Two equal records draw the same
/// title line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Record {
    pub path: PathBuf,
    pub title: String,
    /// The subfolder inside the collection, empty at the top.
    pub folder: String,
    pub stamp: SystemTime,
}

mod imp {
    use std::cell::OnceCell;

    use gtk4::glib;
    use gtk4::glib::subclass::prelude::*;

    #[derive(Default)]
    pub struct NoteNode {
        pub record: OnceCell<super::Record>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NoteNode {
        const NAME: &'static str = "CommonplaceNoteNode";
        type Type = super::NoteNode;
        type ParentType = glib::Object;
    }

    impl ObjectImpl for NoteNode {}
}

glib::wrapper! {
    pub struct NoteNode(ObjectSubclass<imp::NoteNode>);
}

impl NoteNode {
    pub fn new(record: Record) -> Self {
        use gtk4::glib::subclass::prelude::ObjectSubclassIsExt;
        let node: Self = glib::Object::new();
        let _ = node.imp().record.set(record);
        node
    }

    pub fn record(&self) -> &Record {
        use gtk4::glib::subclass::prelude::ObjectSubclassIsExt;
        self.imp()
            .record
            .get()
            .expect("a node is built with its record")
    }

    pub fn path(&self) -> &Path {
        &self.record().path
    }
}

/// Replace the list's contents, keeping the node of every unchanged
/// note and leaving equal stretches at either end alone.
pub fn update(store: &gtk4::gio::ListStore, records: Vec<Record>) {
    let old: Vec<NoteNode> = store
        .iter::<NoteNode>()
        .map(|node| node.expect("the list holds notes"))
        .collect();
    let known: HashMap<&Path, &NoteNode> = old.iter().map(|node| (node.path(), node)).collect();
    let new: Vec<NoteNode> = records
        .into_iter()
        .map(|record| match known.get(record.path.as_path()) {
            Some(node) if *node.record() == record => (*node).clone(),
            _ => NoteNode::new(record),
        })
        .collect();
    let head = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    if head + tail < old.len() || head + tail < new.len() {
        store.splice(
            head as u32,
            (old.len() - head - tail) as u32,
            &new[head..new.len() - tail],
        );
    }
}

type Lookup = dyn Fn(&Path) -> Option<Excerpt>;

/// A row's title and tags as edited in place.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edited {
    pub path: PathBuf,
    pub title: String,
    pub tags: Vec<String>,
}

type Finish = dyn Fn(Option<Edited>);

/// The rows on screen, which can be redrawn when a search changes
/// what their excerpts should show, and edited in place.
pub struct Rows {
    bound: RefCell<Vec<gtk4::ListItem>>,
    lookup: Box<Lookup>,
    editing: RefCell<Option<(PathBuf, gtk4::Box)>>,
}

impl Rows {
    pub fn new(lookup: impl Fn(&Path) -> Option<Excerpt> + 'static) -> Rc<Self> {
        Rc::new(Self {
            bound: RefCell::default(),
            lookup: Box::new(lookup),
            editing: RefCell::default(),
        })
    }

    pub fn refresh(&self) {
        for item in self.bound.borrow().iter() {
            self.draw(item);
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing.borrow().is_some()
    }

    /// The position of the row drawn around `widget`.
    pub fn position_at(&self, widget: &gtk4::Widget) -> Option<u32> {
        self.bound
            .borrow()
            .iter()
            .find(|item| {
                item.child().is_some_and(|row| {
                    widget == &row || widget.is_ancestor(&row) || row.is_ancestor(widget)
                })
            })
            .map(gtk4::ListItem::position)
    }

    /// Turn a row on screen into two fields, title and tags. Return
    /// keeps the changes; Escape or leaving the row does not.
    pub fn edit(
        self: &Rc<Self>,
        path: &Path,
        title: &str,
        tags: &[String],
        finish: impl Fn(Option<Edited>) + 'static,
    ) -> bool {
        self.stop_editing();
        let row = self.bound.borrow().iter().find_map(|item| {
            let node = item.item().and_downcast::<NoteNode>()?;
            (node.path() == path).then(|| item.child()).flatten()
        });
        let Some(row) = row.and_downcast::<gtk4::Box>() else {
            return false;
        };
        let field = |text: &str, hint: &str| {
            gtk4::Entry::builder()
                .text(text)
                .placeholder_text(hint)
                .build()
        };
        let title = field(title, "Title");
        title.add_css_class("cp-row-title");
        let tags = field(
            &commonplace_core::tags::format_tag_list(tags),
            "Tags, separated by commas",
        );
        let fields = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        fields.add_css_class("cp-row-edit");
        fields.append(&title);
        fields.append(&tags);
        let finish: Rc<Finish> = Rc::new(finish);
        let rows = Rc::downgrade(self);
        let done = {
            let path = path.to_owned();
            let (title, tags) = (title.downgrade(), tags.downgrade());
            Rc::new(move |keep: bool| {
                let Some(rows) = rows.upgrade() else { return };
                let read = title.upgrade().zip(tags.upgrade());
                let edited = read.filter(|_| keep).map(|(title, tags)| Edited {
                    path: path.clone(),
                    title: title.text().trim().to_owned(),
                    tags: commonplace_core::tags::parse_tag_list(&tags.text()),
                });
                // Leaving the row and pressing Return both end here;
                // only the first counts.
                if rows.stop_editing() {
                    finish(edited);
                }
            })
        };
        for entry in [&title, &tags] {
            let done = done.clone();
            entry.connect_activate(move |_| done(true));
        }
        let keys = gtk4::EventControllerKey::new();
        keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
        let cancel = done.clone();
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gtk4::gdk::Key::Escape {
                cancel(false);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        fields.add_controller(keys);
        let focus = gtk4::EventControllerFocus::new();
        focus.connect_leave(move |_| {
            let done = done.clone();
            glib::idle_add_local_once(move || done(false));
        });
        fields.add_controller(focus);

        show_text(&row, false);
        row.append(&fields);
        *self.editing.borrow_mut() = Some((path.to_owned(), fields));
        title.grab_focus();
        title.select_region(0, -1);
        true
    }

    /// Put an edited row back. False when none was.
    pub fn stop_editing(&self) -> bool {
        let Some((_, fields)) = self.editing.borrow_mut().take() else {
            return false;
        };
        if let Some(row) = fields.parent().and_downcast::<gtk4::Box>() {
            row.remove(&fields);
            show_text(&row, true);
        }
        self.refresh();
        true
    }

    pub fn factory(self: &Rc<Self>) -> gtk4::SignalListItemFactory {
        let factory = gtk4::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            item.downcast_ref::<gtk4::ListItem>()
                .expect("a list item")
                .set_child(Some(&build_row()));
        });
        let rows = Rc::downgrade(self);
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
            if let Some(rows) = rows.upgrade() {
                rows.draw(item);
                rows.bound.borrow_mut().push(item.clone());
            }
        });
        let rows = Rc::downgrade(self);
        factory.connect_unbind(move |_, item| {
            let item = item.downcast_ref::<gtk4::ListItem>().expect("a list item");
            if let Some(rows) = rows.upgrade() {
                rows.bound.borrow_mut().retain(|bound| bound != item);
                let edited = rows
                    .editing
                    .borrow()
                    .as_ref()
                    .is_some_and(|(_, fields)| fields.parent() == item.child());
                if edited {
                    rows.stop_editing();
                }
            }
        });
        factory
    }

    fn draw(&self, item: &gtk4::ListItem) {
        let (Some(node), Some(row)) = (item.item().and_downcast::<NoteNode>(), item.child()) else {
            return;
        };
        let head = row.first_child().expect("a title line");
        let text = head
            .next_sibling()
            .and_downcast::<gtk4::Label>()
            .expect("an excerpt");
        let title = head
            .first_child()
            .and_downcast::<gtk4::Label>()
            .expect("a title");
        let date = head
            .last_child()
            .and_downcast::<gtk4::Label>()
            .expect("a date");
        let record = node.record();
        title.set_markup(&title_markup(record));
        date.set_text(&present::when(record.stamp));
        let shown = (self.lookup)(&record.path).unwrap_or_default();
        let edited = text.next_sibling().is_some();
        text.set_visible(!shown.text.is_empty() && !edited);
        text.set_text(&shown.text);
        let marks = pango::AttrList::new();
        for range in shown.found {
            let mut bold = pango::AttrInt::new_weight(pango::Weight::Bold);
            bold.set_start_index(range.start as u32);
            bold.set_end_index(range.end as u32);
            marks.insert(bold);
        }
        text.set_attributes(Some(&marks));
    }
}

fn show_text(row: &gtk4::Box, shown: bool) {
    let mut child = row.first_child();
    while let Some(part) = child {
        part.set_visible(shown);
        child = part.next_sibling();
    }
}

fn title_markup(record: &Record) -> String {
    let mut title = glib::markup_escape_text(&record.title).to_string();
    if is_conflict_copy(&record.path) {
        title.push_str("<span weight=\"normal\" alpha=\"65%\"><i>  conflict</i></span>");
    }
    if record.folder.is_empty() {
        title
    } else {
        let folder = glib::markup_escape_text(&record.folder);
        format!("<span weight=\"normal\" alpha=\"65%\"><i>{folder}/</i></span> {title}")
    }
}

fn build_row() -> gtk4::Box {
    let label = |class: &str| {
        let label = gtk4::Label::new(None);
        label.set_xalign(0.0);
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.add_css_class(class);
        label
    };
    let title = label("cp-row-title");
    title.set_hexpand(true);
    let date = label("cp-row-date");
    date.set_ellipsize(pango::EllipsizeMode::None);
    date.set_valign(gtk4::Align::Baseline);
    title.set_valign(gtk4::Align::Baseline);
    let head = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    head.append(&title);
    head.append(&date);
    let text = label("cp-row-text");
    text.set_wrap(true);
    text.set_wrap_mode(pango::WrapMode::WordChar);
    text.set_lines(2);
    let row = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    row.append(&head);
    row.append(&text);
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_tags_keep_quoted_commas_beside_plain_tags() {
        use commonplace_core::tags::{format_tag_list, parse_tag_list};

        let tags = vec!["New York, NY".to_owned(), "travel".to_owned()];
        let entry = format_tag_list(&tags);
        assert_eq!(entry, "\"New York, NY\", travel");
        assert_eq!(parse_tag_list(&entry), tags);
        assert_eq!(
            parse_tag_list("reading, 'New York, NY', travel"),
            ["reading", "New York, NY", "travel"]
        );
    }

    fn record(name: &str) -> Record {
        Record {
            path: format!("/{name}.md").into(),
            title: name.to_owned(),
            folder: String::new(),
            stamp: SystemTime::UNIX_EPOCH,
        }
    }

    fn nodes(store: &gtk4::gio::ListStore) -> Vec<NoteNode> {
        store.iter::<NoteNode>().map(Result::unwrap).collect()
    }

    #[test]
    fn unchanged_notes_keep_their_rows() {
        let store = gtk4::gio::ListStore::new::<NoteNode>();
        update(&store, ["a", "b", "c", "d"].map(record).to_vec());
        let before = nodes(&store);
        let spliced = Rc::new(RefCell::new(Vec::new()));
        let seen = spliced.clone();
        store.connect_items_changed(move |_, at, removed, added| {
            seen.borrow_mut().push((at, removed, added));
        });
        let mut renamed = record("b");
        renamed.title = "B".into();
        update(&store, vec![record("a"), renamed, record("c"), record("d")]);
        let after = nodes(&store);
        assert_eq!(*spliced.borrow(), [(1, 1, 1)]);
        assert!(before[0] == after[0] && before[1] != after[1] && before[3] == after[3]);
        update(&store, vec![record("d"), record("a")]);
        assert!(nodes(&store) == [before[3].clone(), before[0].clone()]);
        spliced.borrow_mut().clear();
        update(&store, vec![record("d"), record("a")]);
        assert!(spliced.borrow().is_empty(), "no change, no signal");
    }

    #[test]
    fn titles_are_escaped_in_markup() {
        let mut one = record("a < b & c");
        assert_eq!(title_markup(&one), "a &lt; b &amp; c");
        one.folder = "x<y".into();
        assert!(title_markup(&one).contains("x&lt;y/"));
    }
}
