//! A GtkSourceBuffer per visited note keeps undo and selection with
//! the note. The window owns the save timer and reconciles the store.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4::gdk::{Key, ModifierType};
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;
use sourceview5::prelude::*;

use commonplace_core::config::Config;
use commonplace_core::note::Note;
use commonplace_core::store::Store;

use crate::markdown::{self, Edit, SpanKind};

pub const AUTOSAVE_MS: u64 = 350;
const POSITION_PREFIX: &str = "editor-position-";

/// A single GTK main-loop callback that restarts after each edit.
#[derive(Default)]
pub struct Debounce {
    source: Rc<RefCell<Option<glib::SourceId>>>,
}

impl Debounce {
    pub fn schedule(&self, delay: Duration, callback: impl FnOnce() + 'static) {
        self.cancel();
        let pending = self.source.clone();
        let source = glib::timeout_add_local_once(delay, move || {
            pending.borrow_mut().take();
            callback();
        });
        *self.source.borrow_mut() = Some(source);
    }

    pub fn cancel(&self) {
        if let Some(source) = self.source.borrow_mut().take() {
            source.remove();
        }
    }
}

impl Drop for Debounce {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Document {
    original: Note,
    buffer: sourceview5::Buffer,
    scroll: f64,
}

pub struct Editor {
    pub view: sourceview5::View,
    pub pane: gtk4::Box,
    pub external: gtk4::Button,
    pub recover: gtk4::Button,
    status: gtk4::Label,
    word_count: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
    scratch: sourceview5::Buffer,
    documents: HashMap<PathBuf, Document>,
    active: Option<PathBuf>,
    failed: Option<PathBuf>,
}

impl Editor {
    pub fn new() -> Self {
        let scratch = source_buffer("");
        let view = sourceview5::View::with_buffer(&scratch);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view.set_left_margin(10);
        view.set_right_margin(10);
        view.set_top_margin(8);
        view.set_bottom_margin(8);
        view.add_css_class("monospace");
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .build();
        let pane = gtk4::Box::new(gtk4::Orientation::Vertical, 5);
        let toolbar = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let external = gtk4::Button::with_label("Open in external editor");
        external.set_sensitive(false);
        let recover = gtk4::Button::with_label("Save draft as a copy");
        recover.set_visible(false);
        let word_count = gtk4::Label::new(None);
        word_count.add_css_class("dim-label");
        word_count.set_hexpand(true);
        word_count.set_xalign(1.0);
        let status = gtk4::Label::new(None);
        status.set_wrap(true);
        status.set_xalign(0.0);
        status.set_selectable(true);
        status.add_css_class("error");
        status.set_visible(false);
        toolbar.append(&external);
        toolbar.append(&recover);
        toolbar.append(&word_count);
        pane.append(&scroll);
        pane.append(&toolbar);
        pane.append(&status);
        Self {
            view,
            pane,
            external,
            recover,
            status,
            word_count,
            scroll,
            scratch,
            documents: HashMap::new(),
            active: None,
            failed: None,
        }
    }

    pub fn scratch(&self) -> sourceview5::Buffer {
        self.scratch.clone()
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active.as_deref()
    }

    /// Return a newly attached buffer for the window to connect. A
    /// watcher echo or a dirty draft retains its existing undo stack.
    pub fn show(
        &mut self,
        note: Option<&Note>,
        config: &Config,
        may_create: bool,
    ) -> Option<sourceview5::Buffer> {
        let path = note.map(|note| note.path.as_path());
        let switched = path != self.active_path();
        if switched {
            self.remember_scroll();
        }
        let Some(note) = note else {
            self.active = None;
            self.view.set_buffer(Some(&self.scratch));
            self.view.set_editable(may_create);
            self.external.set_sensitive(false);
            self.word_count.set_text("");
            return None;
        };
        if let Some(doc) = self.documents.get_mut(&note.path)
            && (doc.buffer.is_modified() || doc.original.body == note.body)
        {
            if !doc.buffer.is_modified() {
                doc.original = note.clone();
            }
            let buffer = doc.buffer.clone();
            let scroll = doc.scroll;
            if switched {
                self.attach_buffer(&buffer, scroll);
            }
            self.active = Some(note.path.clone());
            self.view.set_editable(true);
            self.external.set_sensitive(true);
            self.update_word_count(&buffer);
            return None;
        }
        let existing = self.documents.get(&note.path);

        let (caret, scroll) = existing.map_or_else(
            || read_position(config, &note.path),
            |doc| (doc.buffer.cursor_position(), doc.scroll),
        );
        let buffer = source_buffer(note.body.as_str());
        buffer.place_cursor(&buffer.iter_at_offset(caret.min(buffer.char_count())));
        let doc = Document {
            original: note.clone(),
            buffer: buffer.clone(),
            scroll,
        };
        self.attach_buffer(&buffer, doc.scroll);
        self.documents.insert(note.path.clone(), doc);
        self.active = Some(note.path.clone());
        self.view.set_editable(true);
        self.external.set_sensitive(true);
        self.update_word_count(&buffer);
        Some(buffer)
    }

    fn attach_buffer(&self, buffer: &sourceview5::Buffer, value: f64) {
        self.view.set_buffer(Some(buffer));
        let scroll = self.scroll.vadjustment();
        let view = self.view.downgrade();
        let buffer = buffer.clone().upcast::<gtk4::TextBuffer>();
        glib::idle_add_local_once(move || {
            if view.upgrade().is_some_and(|view| view.buffer() == buffer) {
                scroll.set_value(value);
            }
        });
    }

    fn remember_scroll(&mut self) {
        if let Some(path) = &self.active
            && let Some(doc) = self.documents.get_mut(path)
        {
            doc.scroll = self.scroll.vadjustment().value();
        }
    }

    pub fn write_positions(&mut self, config: &mut Config) {
        self.remember_scroll();
        for (path, doc) in &self.documents {
            let key = position_key(path);
            let value = format!("{},{}", doc.buffer.cursor_position(), doc.scroll);
            if let Some((_, old)) = config.extra_keys.iter_mut().find(|(name, _)| *name == key) {
                *old = value;
            } else {
                config.extra_keys.push((key, value));
            }
        }
    }

    pub fn update_word_count(&self, buffer: &sourceview5::Buffer) {
        let count = (buffer.char_count() as usize <= markdown::NOTE_LIMIT)
            .then(|| markdown::word_count(&buffer_text(buffer)))
            .flatten();
        self.word_count
            .set_text(&count.map_or_else(String::new, |count| {
                format!("{count} {}", if count == 1 { "word" } else { "words" })
            }));
    }

    pub fn toggle_word_count(&self) {
        self.word_count.set_visible(!self.word_count.is_visible());
    }

    pub fn message(&self, message: &str) {
        self.status.set_text(message);
        self.status.set_visible(!message.is_empty());
    }

    /// Flush all dirty buffers. Each write uses the snapshot taken
    /// when that buffer was loaded or last saved successfully.
    pub fn flush(&mut self, store: &mut Store) -> bool {
        self.failed = None;
        let mut saved = true;
        for (path, doc) in &mut self.documents {
            if !doc.buffer.is_modified() {
                continue;
            }
            let body = buffer_text(&doc.buffer);
            if body == doc.original.body.as_str() {
                doc.buffer.set_modified(false);
                continue;
            }
            match store.save_note_if_unchanged(&doc.original, &body) {
                Ok(note) => {
                    doc.original = note;
                    doc.buffer.set_modified(false);
                }
                Err(error) => {
                    saved = false;
                    self.status
                        .set_text(&format!("Draft kept for {}. {error}", path.display()));
                    self.failed = Some(path.clone());
                }
            }
        }
        self.recover.set_visible(!saved);
        self.status.set_visible(!saved);
        saved
    }

    pub fn recover(&mut self, store: &mut Store) -> bool {
        let Some(path) = self.failed.clone() else {
            return false;
        };
        let Some(doc) = self.documents.get(&path) else {
            return false;
        };
        let title = format!("Draft of {}", doc.original.display_title());
        let result = store.create_note(&title, &buffer_text(&doc.buffer));
        match result {
            Ok(_) => {
                self.documents.remove(&path);
                self.failed = None;
                // The next refresh attaches a clean buffer even when
                // the selection still points to the original path.
                self.active = None;
                self.flush(store);
                true
            }
            Err(error) => {
                self.message(&format!("Could not save the draft copy. {error}"));
                false
            }
        }
    }
}

fn position_key(path: &Path) -> String {
    let mut key = POSITION_PREFIX.to_owned();
    use std::fmt::Write as _;
    for byte in path.as_os_str().as_encoded_bytes() {
        let _ = write!(key, "{byte:02x}");
    }
    key
}

fn read_position(config: &Config, path: &Path) -> (i32, f64) {
    let key = position_key(path);
    config
        .extra_keys
        .iter()
        .find(|(name, _)| *name == key)
        .and_then(|(_, value)| value.split_once(','))
        .and_then(|(caret, scroll)| {
            Some((
                caret.parse::<i32>().ok()?.max(0),
                scroll.parse::<f64>().ok()?,
            ))
        })
        .filter(|(_, scroll)| scroll.is_finite() && *scroll >= 0.0)
        .unwrap_or_default()
}

fn source_buffer(text: &str) -> sourceview5::Buffer {
    let buffer = sourceview5::Buffer::new(None::<&gtk4::TextTagTable>);
    let language = sourceview5::LanguageManager::default().language("markdown");
    buffer.set_language(language.as_ref());
    buffer.set_highlight_matching_brackets(true);
    buffer.set_text(text);
    buffer.set_enable_undo(true);
    buffer.set_modified(false);
    buffer.create_tag(Some("cp-highlight"), &[("background", &"#6c5935")]);
    buffer.create_tag(Some("cp-insert"), &[("foreground", &"#78997a")]);
    buffer.create_tag(
        Some("cp-delete"),
        &[("foreground", &"#c4746e"), ("strikethrough", &true)],
    );
    buffer.create_tag(Some("cp-comment"), &[("foreground", &"#8a8a9e")]);
    buffer.create_tag(Some("cp-replace"), &[("foreground", &"#7fb4ca")]);
    buffer.create_tag(Some("cp-done"), &[("strikethrough", &true)]);
    style(&buffer);
    buffer
}

const TAGS: [&str; 6] = [
    "cp-highlight",
    "cp-insert",
    "cp-delete",
    "cp-comment",
    "cp-replace",
    "cp-done",
];

pub fn buffer_text(buffer: &impl IsA<gtk4::TextBuffer>) -> String {
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string()
}

pub fn style(buffer: &sourceview5::Buffer) {
    let highlight = buffer.char_count() as usize <= markdown::NOTE_LIMIT;
    buffer.set_highlight_syntax(highlight);
    if !highlight {
        for name in TAGS {
            buffer.remove_tag_by_name(name, &buffer.start_iter(), &buffer.end_iter());
        }
        return;
    }
    let text = buffer_text(buffer);
    let offsets: Vec<_> = text
        .char_indices()
        .map(|(byte, _)| byte)
        .chain([text.len()])
        .collect();
    let mut desired: [BTreeSet<(i32, i32)>; TAGS.len()] = Default::default();
    for (range, kind) in markdown::spans(&text) {
        let index = match kind {
            SpanKind::Highlight => 0,
            SpanKind::Insert => 1,
            SpanKind::Delete => 2,
            SpanKind::Comment => 3,
            SpanKind::Replace => 4,
            SpanKind::Done => 5,
        };
        let (Ok(start), Ok(end)) = (
            offsets.binary_search(&range.start),
            offsets.binary_search(&range.end),
        ) else {
            continue;
        };
        desired[index].insert((start as i32, end as i32));
    }

    // GtkTextBuffer moves existing tags with edits. Repaint only the
    // changed spans, leaving untouched lines and their tags in place.
    for (name, new) in TAGS.into_iter().zip(desired) {
        let Some(tag) = buffer.tag_table().lookup(name) else {
            continue;
        };
        let mut existing = BTreeSet::new();
        let mut iter = buffer.start_iter();
        while !iter.is_end() {
            let start = iter.offset();
            let tagged = iter.has_tag(&tag);
            if !iter.forward_to_tag_toggle(Some(&tag)) {
                iter = buffer.end_iter();
            }
            if tagged {
                existing.insert((start, iter.offset()));
            }
        }
        for &(start, end) in existing.difference(&new) {
            buffer.remove_tag(
                &tag,
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
        }
        for &(start, end) in new.difference(&existing) {
            buffer.apply_tag(
                &tag,
                &buffer.iter_at_offset(start),
                &buffer.iter_at_offset(end),
            );
        }
    }
}

fn byte_offset(text: &str, offset: i32) -> usize {
    text.char_indices()
        .nth(offset.max(0) as usize)
        .map_or(text.len(), |(byte, _)| byte)
}

fn selection(buffer: &gtk4::TextBuffer, text: &str) -> Range<usize> {
    if let Some((start, end)) = buffer.selection_bounds() {
        byte_offset(text, start.offset())..byte_offset(text, end.offset())
    } else {
        let caret = byte_offset(text, buffer.cursor_position());
        caret..caret
    }
}

fn select(buffer: &gtk4::TextBuffer, text: &str, range: Range<usize>) {
    let at = |byte: usize| buffer.iter_at_offset(text[..byte].chars().count() as i32);
    buffer.select_range(&at(range.end), &at(range.start));
}

fn apply(buffer: &gtk4::TextBuffer, mut text: String, edit: Edit) {
    let start = text[..edit.replace.start].chars().count() as i32;
    let end = text[..edit.replace.end].chars().count() as i32;
    if !edit.replace.is_empty() || !edit.text.is_empty() {
        buffer.begin_user_action();
        buffer.delete(
            &mut buffer.iter_at_offset(start),
            &mut buffer.iter_at_offset(end),
        );
        buffer.insert(&mut buffer.iter_at_offset(start), &edit.text);
        buffer.end_user_action();
    }
    text.replace_range(edit.replace, &edit.text);
    select(buffer, &text, edit.select);
}

fn renumber_and_end_action(buffer: &gtk4::TextBuffer) {
    let text = buffer_text(buffer);
    let caret = byte_offset(&text, buffer.cursor_position());
    if let Some(edit) = markdown::renumber(&text, caret) {
        apply(buffer, text, edit);
    }
    buffer.end_user_action();
}

pub fn wire_editing(
    view: &sourceview5::View,
    auto_pair: bool,
    titles: impl Fn() -> Vec<String> + 'static,
    follow: impl Fn(&str) + 'static,
) {
    let history = RefCell::new(Vec::<Range<usize>>::new());
    let last = RefCell::new(None::<(gtk4::TextBuffer, Range<usize>)>);
    let timer = Debounce::default();
    let numbering_buffer = Rc::new(RefCell::new(None::<gtk4::TextBuffer>));
    let controller = gtk4::EventControllerKey::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = view.downgrade();
    controller.connect_key_pressed(move |_, key, _, mods| {
        let Some(view) = weak.upgrade() else {
            return Propagation::Proceed;
        };
        let ctrl = mods.contains(ModifierType::CONTROL_MASK);
        let alt = mods.contains(ModifierType::ALT_MASK);
        let shift = mods.contains(ModifierType::SHIFT_MASK);
        let buffer = view.buffer();
        if let Some(previous) = numbering_buffer.borrow_mut().take() {
            timer.cancel();
            renumber_and_end_action(&previous);
        }
        if !view.is_editable() {
            return Propagation::Proceed;
        }
        let structured = matches!(
            key,
            Key::Return
                | Key::KP_Enter
                | Key::Tab
                | Key::ISO_Left_Tab
                | Key::F6
                | Key::F7
                | Key::BackSpace
        ) || ctrl
            && matches!(
                key.to_lower(),
                Key::b
                    | Key::i
                    | Key::y
                    | Key::z
                    | Key::l
                    | Key::k
                    | Key::t
                    | Key::Up
                    | Key::Down
                    | Key::bracketleft
                    | Key::bracketright
                    | Key::less
                    | Key::greater
            )
            || alt && matches!(key, Key::Up | Key::Down)
            || !ctrl
                && !alt
                && auto_pair
                && key.to_unicode().is_some_and(|ch| "()[]{}`'\"".contains(ch));
        if !structured {
            return Propagation::Proceed;
        }
        if buffer.char_count() == 0 {
            return Propagation::Proceed;
        }
        let text = buffer_text(&buffer);
        let range = selection(&buffer, &text);
        let key = key.to_lower();

        if alt && !ctrl && matches!(key, Key::Up | Key::Down) {
            if !last
                .borrow()
                .as_ref()
                .is_some_and(|(previous, selected)| *previous == buffer && *selected == range)
            {
                history.borrow_mut().clear();
            }
            let next = if key == Key::Up {
                let next = markdown::expand(&text, range.clone());
                if next != range {
                    history.borrow_mut().push(range.clone());
                }
                next
            } else {
                history.borrow_mut().pop().unwrap_or(range)
            };
            select(&buffer, &text, next.clone());
            *last.borrow_mut() = Some((buffer, next));
            return Propagation::Stop;
        }
        if ctrl && !alt && key == Key::z {
            if shift {
                buffer.redo();
            } else {
                buffer.undo();
            }
            return Propagation::Stop;
        }
        let edit = match (key, ctrl, alt, shift) {
            (Key::Return | Key::KP_Enter, false, false, false) => markdown::newline(&text, range),
            (Key::Return | Key::KP_Enter, true, false, false) => {
                if let Some(target) = markdown::wiki_at(&text, range.start) {
                    follow(target);
                    return Propagation::Stop;
                }
                Some(markdown::newline_at_edge(&text, range.end, false))
            }
            (Key::Return | Key::KP_Enter, true, false, true) => {
                Some(markdown::newline_at_edge(&text, range.start, true))
            }
            (Key::BackSpace, true, false, false) => Some(markdown::erase_to_start(&text, range)),
            (Key::k, true, true, false) => Some(markdown::wrap(&text, range, "[", "]()")),
            (Key::F6, false, false, false) => Some(markdown::reference(&text, range, false)),
            (Key::F7, false, false, false) => Some(markdown::reference(&text, range, true)),
            (Key::t, true, true, false) => markdown::task_at(&text, range.start, false),
            (Key::l, true, true, false) => markdown::cycle_marker(&text, range),
            (Key::l, true, false, true) => Some(markdown::wrap(&text, range, "[[", "]]")),
            (Key::b, true, false, false) => Some(markdown::wrap(&text, range, "**", "**")),
            (Key::i, true, false, false) => Some(markdown::wrap(&text, range, "*", "*")),
            (Key::y, true, false, false) => Some(markdown::wrap(&text, range, "~~", "~~")),
            (Key::Up | Key::Down, true, true, false) => {
                markdown::move_block(&text, range, key == Key::Up)
            }
            (Key::greater | Key::less, true, false, true) => {
                Some(markdown::quote(&text, range, key == Key::less))
            }
            (Key::bracketleft | Key::bracketright, true, true, false) => {
                Some(markdown::heading(&text, range, key == Key::bracketright))
            }
            (Key::bracketleft | Key::bracketright, true, false, false) => {
                markdown::indent(&text, range, key == Key::bracketleft, true)
            }
            (Key::Tab, false, false, false) if range.is_empty() => {
                markdown::complete_reference(&text, range.start, &titles)
                    .or_else(|| markdown::task_tab(&text, range.start))
                    .or_else(|| markdown::indent(&text, range, false, false))
            }
            (Key::Tab | Key::ISO_Left_Tab, false, alt, shift) => {
                markdown::indent(&text, range, key == Key::ISO_Left_Tab || shift, alt)
            }
            (Key::BackSpace, false, false, false) if auto_pair && range.is_empty() => {
                markdown::remove_pair(&text, range.start)
            }
            (_, false, false, _) if auto_pair => key
                .to_unicode()
                .and_then(|ch| markdown::pair(&text, range, ch)),
            _ => None,
        };
        let Some(edit) = edit else {
            return Propagation::Proceed;
        };
        *last.borrow_mut() = None;
        let renumber = matches!(
            key,
            Key::Return | Key::KP_Enter | Key::Tab | Key::ISO_Left_Tab | Key::l
        ) && markdown::within_limit(&text);
        if renumber {
            buffer.begin_user_action();
        }
        apply(&buffer, text, edit);
        if renumber {
            *numbering_buffer.borrow_mut() = Some(buffer);
            let pending = numbering_buffer.clone();
            timer.schedule(Duration::from_millis(50), move || {
                if let Some(buffer) = pending.borrow_mut().take() {
                    renumber_and_end_action(&buffer);
                }
            });
        }
        Propagation::Stop
    });
    view.add_controller(controller);

    let click = gtk4::GestureClick::new();
    click.set_button(1);
    let weak = view.downgrade();
    click.connect_pressed(move |gesture, count, x, y| {
        if count != 1 {
            return;
        }
        let Some(view) = weak.upgrade() else {
            return;
        };
        let (x, y) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
        if let Some(iter) = view.iter_at_location(x, y) {
            let buffer = view.buffer();
            let text = buffer_text(&buffer);
            if let Some(edit) = markdown::task_at(&text, byte_offset(&text, iter.offset()), true) {
                apply(&buffer, text, edit);
                gesture.set_state(gtk4::EventSequenceState::Claimed);
            }
        }
    });
    view.add_controller(click);
}

pub fn launch_external(parent: &gtk4::ApplicationWindow, path: &Path) -> Result<(), String> {
    if let Some(command) = std::env::var_os("EDITOR").filter(|value| !value.is_empty()) {
        let words = glib::shell_parse_argv(&command).map_err(|error| error.to_string())?;
        let (program, args) = words
            .split_first()
            .ok_or_else(|| String::from("EDITOR is empty"))?;
        return run_editor(program, args, path);
    }
    let path = path.to_owned();
    let parent_ref = parent.downgrade();
    gtk4::FileDialog::builder()
        .title("Choose an editor executable")
        .build()
        .open(Some(parent), gtk4::gio::Cancellable::NONE, move |result| {
            let Ok(file) = result else {
                return;
            };
            let outcome = file
                .path()
                .ok_or_else(|| String::from("Choose a local executable"))
                .and_then(|program| run_editor(program.as_os_str(), &[], &path));
            if let Err(error) = outcome
                && let Some(parent) = parent_ref.upgrade()
            {
                gtk4::AlertDialog::builder()
                    .message("Could not open the external editor")
                    .detail(&error)
                    .build()
                    .show(Some(&parent));
            }
        });
    Ok(())
}

fn run_editor(
    program: &std::ffi::OsStr,
    args: &[std::ffi::OsString],
    path: &Path,
) -> Result<(), String> {
    let mut child = std::process::Command::new(program)
        .args(args)
        .arg(path)
        .spawn()
        .map_err(|error| error.to_string())?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Instant;

    #[test]
    fn autosave_debounce_restarts_and_flush_can_cancel() {
        let timer = Debounce::default();
        let called = Rc::new(Cell::new(0));
        let first = called.clone();
        timer.schedule(Duration::from_millis(10), move || first.set(1));
        let second = called.clone();
        timer.schedule(Duration::from_millis(25), move || second.set(2));
        let context = glib::MainContext::default();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(15) {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(called.get(), 0);
        while called.get() == 0 && start.elapsed() < Duration::from_secs(2) {
            context.iteration(false);
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(called.get(), 2);
        timer.schedule(Duration::ZERO, || panic!("a cancelled save ran"));
        timer.cancel();
        context.iteration(false);
    }
}
