//! The keyboard reference, one page of it.

use gtk4::prelude::*;

const KEYS: &[(&str, &[(&str, &str)])] = &[
    (
        "Find",
        &[
            ("Ctrl L", "Go to the field"),
            ("Return", "Edit the match, or create a note"),
            ("Up  Down", "Move through the list"),
            ("Ctrl Up  Down", "Go to the first or last note"),
            ("Ctrl U", "Clear the search field"),
            ("Tab", "Go to the page"),
            ("F3  Shift F3", "Next or previous match on the page"),
            ("Esc", "Clear and start over"),
            ("Ctrl D", "Deselect, keep the search"),
            ("Alt Left", "Back to where a link was followed"),
        ],
    ),
    (
        "Write",
        &[
            ("Ctrl Z  Ctrl Shift Z", "Undo or redo an edit"),
            ("Ctrl B  I  Y", "Bold, italic, struck out"),
            ("F6  F7", "Insert or jump to a reference link or footnote"),
            ("Ctrl Alt K", "Make a link"),
            ("Ctrl Shift L", "Link to another note"),
            ("Ctrl Return or Ctrl click", "Follow a link"),
            ("Ctrl Alt T", "Tick the task"),
            ("Ctrl Shift V", "Paste formatted text as Markdown"),
            ("Ctrl Alt L", "Change the list marker"),
            ("Ctrl Alt [  ]", "Larger or smaller heading"),
            ("Ctrl Shift <  >", "Quote less or more"),
            ("Tab  Shift Tab", "Indent, outdent"),
            ("Ctrl Alt Up  Down", "Move the paragraph"),
            ("Alt Up  Down", "Select more or less"),
        ],
    ),
    (
        "Organize",
        &[
            ("Ctrl R or F2", "Rename in the list"),
            ("Ctrl Shift T", "Add tags"),
            ("Ctrl Shift U", "Save a web page as a note"),
            ("Ctrl Shift I", "Import notes"),
            ("Ctrl Shift D", "Bookmark, or remove the bookmark"),
            ("Ctrl 1 to 9", "Open a bookmark"),
            ("Ctrl Shift 0 to 9", "Run a saved search"),
            ("Delete in the list", "Move to the trash"),
            ("Ctrl Shift Backspace", "Move to the trash from anywhere"),
        ],
    ),
    (
        "Window",
        &[
            ("F9 or Ctrl 0", "Tags and bookmarks"),
            ("Ctrl ,", "Preferences"),
            ("Ctrl Alt P", "Live preview"),
            ("Ctrl Shift K", "Word count"),
            ("Ctrl Shift E", "Open in another editor"),
            ("Ctrl ?", "This list"),
            ("Ctrl Q", "Close"),
        ],
    ),
];

pub fn show(parent: &gtk4::ApplicationWindow) {
    let grid = gtk4::Grid::builder()
        .column_spacing(22)
        .row_spacing(7)
        .margin_top(20)
        .margin_bottom(24)
        .margin_start(28)
        .margin_end(28)
        .build();
    let mut line = 0;
    for (heading, keys) in KEYS {
        let label = gtk4::Label::new(Some(heading));
        label.set_xalign(0.0);
        label.add_css_class("cp-row-title");
        label.set_margin_top(if line == 0 { 0 } else { 14 });
        grid.attach(&label, 0, line, 2, 1);
        line += 1;
        for (key, meaning) in *keys {
            for (column, text) in [(0, key), (1, meaning)] {
                let label = gtk4::Label::new(Some(text));
                label.set_xalign(0.0);
                if column == 0 {
                    label.add_css_class("cp-key");
                }
                grid.attach(&label, column, line, 1, 1);
            }
            line += 1;
        }
    }
    let scroll = gtk4::ScrolledWindow::builder()
        .hscrollbar_policy(gtk4::PolicyType::Never)
        .max_content_height(780)
        .propagate_natural_height(true)
        .child(&grid)
        .build();
    let window = gtk4::Window::builder()
        .transient_for(parent)
        .title("Keyboard shortcuts")
        .child(&scroll)
        .build();
    window.add_css_class("commonplace");
    vir_gtk::widgets::close_on_escape(&window);
    window.present();
}
