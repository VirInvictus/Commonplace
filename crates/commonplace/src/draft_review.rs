//! Read-only comparison of a recovery draft with the file on disk.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;

use gtk4::gdk;
use gtk4::glib;
use gtk4::prelude::*;

pub(crate) const REVIEW_LIMIT: usize = 300 * 1024;

pub(crate) struct Excerpt {
    text: String,
    truncated: bool,
}

impl Excerpt {
    pub(crate) fn draft(mut text: String, more_chars: bool) -> Self {
        let truncated = more_chars || text.len() > REVIEW_LIMIT;
        if text.len() > REVIEW_LIMIT {
            let mut end = REVIEW_LIMIT;
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            text.truncate(end);
        }
        Self { text, truncated }
    }
}

fn regular_file(metadata: fs::Metadata) -> io::Result<()> {
    if metadata.is_file() {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "The path is not a regular file",
        ))
    }
}

fn read_disk(path: &Path) -> io::Result<Excerpt> {
    regular_file(path.metadata()?)?;
    let file = File::open(path)?;
    regular_file(file.metadata()?)?;
    let mut bytes = Vec::new();
    file.take((REVIEW_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)?;
    decode_disk(bytes)
}

fn decode_disk(mut bytes: Vec<u8>) -> io::Result<Excerpt> {
    let truncated = bytes.len() > REVIEW_LIMIT;
    bytes.truncate(REVIEW_LIMIT);
    let text = match std::str::from_utf8(&bytes) {
        Ok(text) => text,
        Err(error) if truncated && error.error_len().is_none() => {
            std::str::from_utf8(&bytes[..error.valid_up_to()]).expect("validated prefix")
        }
        Err(error) => return Err(io::Error::new(io::ErrorKind::InvalidData, error)),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(text).to_owned();
    Ok(Excerpt { text, truncated })
}

fn first_difference(left: &str, right: &str) -> Option<i32> {
    (left != right).then(|| {
        left.chars()
            .zip(right.chars())
            .take_while(|(left, right)| left == right)
            .count() as i32
    })
}

fn column(title: &str) -> (gtk4::Box, gtk4::Label, gtk4::TextView) {
    let heading = gtk4::Label::new(Some(title));
    heading.add_css_class("heading");
    heading.set_xalign(0.0);
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.set_wrap(true);
    status.set_selectable(true);
    let text = gtk4::TextView::builder()
        .editable(false)
        .monospace(true)
        .wrap_mode(gtk4::WrapMode::WordChar)
        .top_margin(8)
        .bottom_margin(8)
        .left_margin(8)
        .right_margin(8)
        .build();
    let scroll = gtk4::ScrolledWindow::builder()
        .child(&text)
        .vexpand(true)
        .has_frame(true)
        .min_content_width(220)
        .build();
    let column = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    column.append(&heading);
    column.append(&scroll);
    column.append(&status);
    (column, status, text)
}

pub(crate) fn show(parent: &gtk4::ApplicationWindow, path: &Path, draft: Excerpt) {
    let window = gtk4::Window::builder()
        .title("Review draft")
        .transient_for(parent)
        .modal(true)
        .destroy_with_parent(true)
        .default_width(920)
        .default_height(560)
        .build();
    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 12);
    root.set_margin_top(12);
    root.set_margin_bottom(12);
    root.set_margin_start(12);
    root.set_margin_end(12);
    let name = gtk4::Label::new(Some(&path.display().to_string()));
    name.set_xalign(0.0);
    name.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
    name.set_selectable(true);
    root.append(&name);

    let (disk_column, disk_status, disk_view) = column("On disk");
    let (draft_column, draft_status, draft_view) = column("Your draft");
    draft_view.buffer().set_text(&draft.text);
    let truncated = "Showing the beginning of this version.";
    if draft.truncated {
        draft_status.set_text(truncated);
    }
    let panels = gtk4::Paned::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .start_child(&disk_column)
        .end_child(&draft_column)
        .position(440)
        .vexpand(true)
        .wide_handle(true)
        .build();
    root.append(&panels);

    let path = path.to_owned();
    let refresh = move || {
        let offset = match read_disk(&path) {
            Ok(disk) => {
                let offset = first_difference(&disk.text, &draft.text).unwrap_or(0);
                let status = if disk.truncated {
                    truncated
                } else if !draft.truncated && disk.text == draft.text {
                    "These versions match."
                } else {
                    ""
                };
                disk_status.set_text(status);
                disk_view.buffer().set_text(&disk.text);
                offset
            }
            Err(error) => {
                disk_view.buffer().set_text("");
                if error.kind() == io::ErrorKind::NotFound {
                    disk_status.set_text("The file is missing.");
                } else {
                    disk_status.set_text(&format!("Could not read the file. {error}"));
                }
                0
            }
        };
        let views = [disk_view.downgrade(), draft_view.downgrade()];
        glib::idle_add_local_once(move || {
            for view in views.iter().filter_map(glib::WeakRef::upgrade) {
                let mut iter = view.buffer().iter_at_offset(offset);
                view.scroll_to_iter(&mut iter, 0.05, true, 0.0, 0.2);
            }
        });
    };

    let buttons = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    buttons.set_halign(gtk4::Align::End);
    let reread = gtk4::Button::with_label("Refresh disk");
    let close = gtk4::Button::with_label("Close");
    buttons.append(&reread);
    buttons.append(&close);
    root.append(&buttons);
    window.set_child(Some(&root));

    let weak = window.downgrade();
    close.connect_clicked(move |_| {
        if let Some(window) = weak.upgrade() {
            window.close();
        }
    });
    let weak = window.downgrade();
    let keys = gtk4::EventControllerKey::new();
    keys.connect_key_pressed(move |_, key, _, _| {
        if key == gdk::Key::Escape
            && let Some(window) = weak.upgrade()
        {
            window.close();
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    window.add_controller(keys);

    refresh();
    reread.connect_clicked(move |_| refresh());
    window.present();
    close.grab_focus();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disk_review_distinguishes_missing_unreadable_and_changed_versions() {
        let folder =
            std::env::temp_dir().join(format!("commonplace-draft-review-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("Review.md");
        assert_eq!(
            read_disk(&file).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(
            read_disk(&folder).err().unwrap().kind(),
            io::ErrorKind::InvalidInput
        );
        let draft = Excerpt::draft("Title\nLocal edit".to_owned(), false);
        for body in ["Title\nDisk edit", "Title\nSecond edit"] {
            fs::write(&file, body).unwrap();
            let disk = read_disk(&file).unwrap();
            assert_eq!(disk.text, body);
            assert_eq!(first_difference(&disk.text, &draft.text), Some(6));
            assert_eq!(fs::read_to_string(&file).unwrap(), body);
        }
        fs::write(&file, [0xff]).unwrap();
        assert_eq!(
            read_disk(&file).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        fs::remove_file(&file).unwrap();
        assert_eq!(
            read_disk(&file).err().unwrap().kind(),
            io::ErrorKind::NotFound
        );
        assert_eq!(draft.text, "Title\nLocal edit");
        fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn comparison_bounds_each_version_without_splitting_utf8() {
        let prefix = "a".repeat(REVIEW_LIMIT - 1);
        let body = format!("{prefix}é!");
        let disk = decode_disk(body.as_bytes().to_vec()).unwrap();
        let draft = Excerpt::draft(body, false);
        assert!(disk.truncated && draft.truncated);
        assert_eq!(disk.text, prefix);
        assert_eq!(draft.text, prefix);
        assert_eq!(first_difference("é世a", "é世b"), Some(2));
        assert_eq!(first_difference("é世", "é世b"), Some(2));
        assert_eq!(first_difference("é世", "é世"), None);
    }
}
