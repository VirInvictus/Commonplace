//! A GtkSourceBuffer per visited note keeps undo and selection with
//! the note. The window owns the save timer and reconciles the store.

mod search;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gtk4::gdk::{Key, ModifierType};
use gtk4::glib::{self, Propagation};
use gtk4::prelude::*;

use commonplace_core::config::Config;
use commonplace_core::note::Note;
use commonplace_core::store::Store;

use crate::draft_review::{Excerpt, REVIEW_LIMIT};
use crate::linked::LinkedLine;
use crate::markdown::{self, Edit};
use crate::page::Page;
use crate::prefs::Prefs;
use crate::tagline::TagLine;
use crate::theme::Look;

pub const AUTOSAVE_MS: u64 = 350;
const NOTICE_SECS: u64 = 12;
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
    pub recover: gtk4::Button,
    review: gtk4::Button,
    /// Takes back what the last notice reported.
    pub undo: gtk4::Button,
    pub tags: Rc<TagLine>,
    pub linked: LinkedLine,
    notice_wait: Debounce,
    pub page: Rc<Page>,
    blank: gtk4::Box,
    blank_title: gtk4::Label,
    blank_text: gtk4::Label,
    status: gtk4::Label,
    word_count: gtk4::Label,
    scroll: gtk4::ScrolledWindow,
    scratch: sourceview5::Buffer,
    composing: Rc<Cell<bool>>,
    numbering: Rc<ListNumbering>,
    search: search::Navigation,
    documents: HashMap<PathBuf, Document>,
    active: Option<PathBuf>,
    failed: Option<PathBuf>,
}

impl Editor {
    pub fn new(look: &Look, prefs: &Prefs, tags: Rc<TagLine>, linked: LinkedLine) -> Self {
        let view = sourceview5::View::new();
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view.set_top_margin(34);
        view.set_bottom_margin(140);
        view.add_css_class("cp-page");
        let page = Rc::new(Page::new(
            view.create_pango_context(),
            &look.colors,
            prefs.into(),
        ));
        space_lines(&view, &page);
        let scratch = page.buffer("");
        view.set_buffer(Some(&scratch));
        let scroll = gtk4::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .hexpand(true)
            .build();
        fit_measure(&scroll, &view, &page);

        let blank_title = gtk4::Label::new(None);
        blank_title.add_css_class("cp-blank-title");
        blank_title.set_wrap(true);
        blank_title.set_max_width_chars(34);
        blank_title.set_justify(gtk4::Justification::Center);
        let blank_text = gtk4::Label::new(None);
        blank_text.add_css_class("cp-blank-text");
        blank_text.set_wrap(true);
        blank_text.set_justify(gtk4::Justification::Center);
        let blank = gtk4::Box::new(gtk4::Orientation::Vertical, 10);
        blank.set_halign(gtk4::Align::Center);
        blank.set_valign(gtk4::Align::Center);
        blank.set_margin_start(24);
        blank.set_margin_end(24);
        blank.set_can_target(false);
        blank.append(&blank_title);
        blank.append(&blank_text);
        let overlay = gtk4::Overlay::new();
        overlay.set_child(Some(&scroll));
        overlay.add_overlay(&blank);

        let pane = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let foot = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
        foot.add_css_class("cp-foot");
        pane.set_width_request(300);
        let review = gtk4::Button::with_label("Review draft");
        review.set_action_name(Some("win.review-draft"));
        review.set_visible(false);
        let recover = gtk4::Button::with_label("Save draft as a copy");
        recover.set_visible(false);
        let word_count = gtk4::Label::new(None);
        word_count.set_xalign(1.0);
        let undo = gtk4::Button::with_label("Undo");
        undo.add_css_class("cp-undo");
        undo.set_visible(false);
        let status = gtk4::Label::new(None);
        status.set_wrap(true);
        status.set_xalign(0.0);
        status.set_selectable(true);
        status.set_visible(false);
        for button in [&review, &recover, &undo] {
            button.set_valign(gtk4::Align::Center);
        }
        tags.root.set_hexpand(true);
        word_count.set_hexpand(true);
        word_count.set_halign(gtk4::Align::End);
        foot.append(&tags.root);
        foot.append(&status);
        foot.append(&undo);
        foot.append(&review);
        foot.append(&recover);
        foot.append(&word_count);
        pane.append(&overlay);
        pane.append(&linked.root);
        pane.append(&foot);
        let composing = Rc::new(Cell::new(false));
        let preedit = composing.clone();
        view.connect_preedit_changed(move |_, text| preedit.set(!text.is_empty()));
        Self {
            view,
            pane,
            recover,
            review,
            undo,
            tags,
            linked,
            notice_wait: Debounce::default(),
            page,
            blank,
            blank_title,
            blank_text,
            status,
            word_count,
            scroll,
            scratch,
            composing,
            numbering: Rc::default(),
            search: search::Navigation::default(),
            documents: HashMap::new(),
            active: None,
            failed: None,
        }
    }

    /// Set the page again, after a change of theme or settings.
    pub fn dress(&self, look: &Look, prefs: &Prefs) {
        self.page.color(&look.colors);
        self.page.set(prefs.into());
        space_lines(&self.view, &self.page);
        let width = self.scroll.hadjustment().page_size() as i32;
        if width > 0 {
            let margin = self.page.fit(width);
            self.view.set_left_margin(margin);
            self.view.set_right_margin(margin);
        }
    }

    /// What an empty page says. Shown only while nothing is open.
    pub fn set_blank(&self, title: &str, text: &str) {
        self.blank_title.set_text(title);
        self.blank_text.set_text(text);
        self.blank
            .set_visible(self.active.is_none() && self.scratch.char_count() == 0);
    }

    pub fn has_note(&self) -> bool {
        self.active.is_some()
    }

    pub fn scratch(&self) -> sourceview5::Buffer {
        self.scratch.clone()
    }

    pub fn active_path(&self) -> Option<&Path> {
        self.active.as_deref()
    }

    pub fn is_composing(&self) -> bool {
        self.composing.get()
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
            self.search.reset();
        }
        let Some(note) = note else {
            self.active = None;
            self.view.set_buffer(Some(&self.scratch));
            self.view.set_editable(may_create);
            self.word_count.set_text("");
            return None;
        };
        if let Some(doc) = self.documents.get_mut(&note.path)
            && (doc.buffer.is_modified() || doc.original.body == note.body)
        {
            if !doc.buffer.is_modified() {
                doc.original = note.clone();
            }
            self.reopen(&note.path, switched);
            return None;
        }
        if let Some(doc) = self.documents.get_mut(&note.path) {
            // The file changed under a clean buffer. Editing the new
            // text in keeps the caret, the scroll, and the undo steps.
            replace_text(&doc.buffer, note.body.as_str());
            doc.buffer.set_modified(false);
            doc.original = note.clone();
            self.page.style(&doc.buffer);
            self.reopen(&note.path, switched);
            return None;
        }

        let (caret, scroll) = read_position(config, &note.path);
        let buffer = self.page.buffer(note.body.as_str());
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
        self.update_word_count(&buffer);
        Some(buffer)
    }

    fn reopen(&mut self, path: &Path, switched: bool) {
        let doc = &self.documents[path];
        let (buffer, scroll) = (doc.buffer.clone(), doc.scroll);
        if switched {
            self.attach_buffer(&buffer, scroll);
        }
        self.active = Some(path.to_owned());
        self.view.set_editable(true);
        self.update_word_count(&buffer);
    }

    /// A note's file moved. Its open page, with the undo steps, goes
    /// along.
    pub fn renamed(&mut self, old: &Path, new: &Path, config: &mut Config) {
        if let Some(doc) = self.documents.remove(old) {
            self.documents.insert(new.to_owned(), doc);
        }
        if self.active.as_deref() == Some(old) {
            self.active = Some(new.to_owned());
        }
        forget_position(config, old);
    }

    /// A note is gone, and so is its page.
    pub fn forget(&mut self, path: &Path, config: &mut Config) {
        self.documents.remove(path);
        if self.active.as_deref() == Some(path) {
            self.active = None;
            self.view.set_buffer(Some(&self.scratch));
        }
        forget_position(config, path);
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
            doc.scroll = self.search.saved_scroll(self.scroll.vadjustment().value());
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

    /// Release the old collection's undo buffers after a successful flush.
    pub fn release_documents(&mut self, config: &mut Config) {
        self.write_positions(config);
        self.documents.clear();
        self.message("");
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

    pub fn show_word_count(&self, shown: bool) {
        // The label keeps its place so the page does not shift.
        self.word_count.set_opacity(if shown { 1.0 } else { 0.0 });
    }

    /// Mark what a search found on the open page.
    pub fn mark_found(&self, needles: &[String]) {
        if let Some(document) = self
            .active
            .as_ref()
            .and_then(|path| self.documents.get(path))
        {
            self.search.update(
                &self.page,
                &self.view,
                &document.buffer,
                &self.scroll.vadjustment(),
                needles,
            );
        }
    }

    pub fn match_jump(
        &self,
        needles: &[String],
        backwards: bool,
    ) -> Option<(sourceview5::View, i32)> {
        let document = self
            .active
            .as_ref()
            .and_then(|path| self.documents.get(path))?;
        if self.is_composing() {
            return None;
        }
        let offset = self.search.jump(&document.buffer, needles, backwards)?;
        Some((self.view.clone(), offset))
    }

    pub fn note_edited(&self) {
        self.search.edited();
    }

    /// Report a problem.
    pub fn message(&self, message: &str) {
        self.notice_wait.cancel();
        self.undo.set_visible(false);
        self.status.add_css_class("error");
        self.status.set_text(message);
        self.status.set_visible(!message.is_empty());
    }

    /// Report a problem after something that can still be taken back.
    pub fn problem(&self, message: &str, undo: bool) {
        self.message(message);
        self.undo.set_visible(undo);
    }

    /// Say what was done, for a while, and offer to take it back.
    pub fn notice(&self, message: &str, undo: bool) {
        self.message(message);
        self.status.remove_css_class("error");
        self.undo.set_visible(undo);
        let (status, button) = (self.status.clone(), self.undo.clone());
        let message = message.to_owned();
        self.notice_wait
            .schedule(Duration::from_secs(NOTICE_SECS), move || {
                button.set_visible(false);
                if status.text() == message {
                    status.set_visible(false);
                }
            });
    }

    /// Flush all dirty buffers. Each write uses the snapshot taken
    /// when that buffer was loaded or last saved successfully.
    pub fn flush(&mut self, store: &mut Store) -> bool {
        if let Some(buffer) = self.numbering.finish()
            && let Ok(buffer) = buffer.downcast::<sourceview5::Buffer>()
        {
            self.page.style(&buffer);
            if self.view.buffer() == buffer {
                self.update_word_count(&buffer);
            }
        }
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
                    self.status.add_css_class("error");
                    self.status
                        .set_text(&format!("Draft kept for {}. {error}", path.display()));
                    self.failed = Some(path.clone());
                }
            }
        }
        // A saved draft clears the warning about it and nothing else.
        if !saved || self.recover.is_visible() {
            self.undo.set_visible(false);
            self.status.set_visible(!saved);
        }
        self.recover.set_visible(!saved);
        self.review.set_visible(!saved);
        saved
    }

    pub fn draft_for_review(&self) -> Option<(PathBuf, Excerpt)> {
        let path = self.failed.as_ref()?;
        let draft = &self.documents.get(path)?.buffer;
        let limit = REVIEW_LIMIT as i32;
        let end = draft.iter_at_offset(draft.char_count().min(limit));
        let text = draft.text(&draft.start_iter(), &end, true);
        Some((
            path.clone(),
            Excerpt::draft(text.to_string(), draft.char_count() > limit),
        ))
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

fn forget_position(config: &mut Config, path: &Path) {
    let key = position_key(path);
    config.extra_keys.retain(|(name, _)| *name != key);
}

/// Change a buffer's text by replacing only the part that differs.
fn replace_text(buffer: &sourceview5::Buffer, new: &str) {
    let old = buffer_text(buffer);
    let head = old.chars().zip(new.chars()).take_while(|(a, b)| a == b);
    let head = head.count();
    let (old_length, new_length) = (old.chars().count(), new.chars().count());
    let most = old_length.min(new_length) - head;
    let tail = old
        .chars()
        .rev()
        .zip(new.chars().rev())
        .take(most)
        .take_while(|(a, b)| a == b)
        .count();
    let changed: String = new
        .chars()
        .skip(head)
        .take(new_length - head - tail)
        .collect();
    buffer.begin_user_action();
    let mut start = buffer.iter_at_offset(head as i32);
    let mut end = buffer.iter_at_offset((old_length - tail) as i32);
    buffer.delete(&mut start, &mut end);
    buffer.insert(&mut start, &changed);
    buffer.end_user_action();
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

pub fn buffer_text(buffer: &impl IsA<gtk4::TextBuffer>) -> String {
    buffer
        .text(&buffer.start_iter(), &buffer.end_iter(), true)
        .to_string()
}

/// Keep the text column centered at its measure as the pane resizes.
fn space_lines(view: &sourceview5::View, page: &Page) {
    let gap = page.line_gap();
    view.set_pixels_below_lines(gap);
    view.set_pixels_inside_wrap(gap);
}

fn fit_measure(scroll: &gtk4::ScrolledWindow, view: &sourceview5::View, page: &Rc<Page>) {
    let pending = Rc::new(Cell::new(false));
    let view = view.downgrade();
    let page = Rc::downgrade(page);
    scroll
        .hadjustment()
        .connect_page_size_notify(move |adjustment| {
            // Margins cannot change inside the allocation that
            // reported the width.
            if pending.replace(true) {
                return;
            }
            let (view, page, pending) = (view.clone(), page.clone(), pending.clone());
            let adjustment = adjustment.clone();
            glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                pending.set(false);
                if let (Some(view), Some(page)) = (view.upgrade(), page.upgrade()) {
                    let margin = page.fit(adjustment.page_size() as i32);
                    view.set_left_margin(margin);
                    view.set_right_margin(margin);
                }
                glib::ControlFlow::Break
            });
        });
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

#[derive(Default)]
struct ListNumbering {
    timer: Debounce,
    pending: RefCell<Option<gtk4::TextBuffer>>,
}

impl ListNumbering {
    fn defer(self: &Rc<Self>, buffer: gtk4::TextBuffer) {
        *self.pending.borrow_mut() = Some(buffer);
        let weak = Rc::downgrade(self);
        self.timer.schedule(Duration::from_millis(50), move || {
            if let Some(numbering) = weak.upgrade() {
                numbering.finish();
            }
        });
    }

    fn finish(&self) -> Option<gtk4::TextBuffer> {
        self.timer.cancel();
        let buffer = self.pending.borrow_mut().take()?;
        renumber_and_end_action(&buffer);
        Some(buffer)
    }
}

pub fn wire_editing(
    editor: &Editor,
    prefs: Rc<RefCell<Prefs>>,
    titles: impl Fn() -> Vec<String> + 'static,
    follow: impl Fn(&str) + 'static,
) {
    let view = &editor.view;
    let follow = Rc::new(follow);
    let follow_click = follow.clone();
    let history = RefCell::new(Vec::<Range<usize>>::new());
    let last = RefCell::new(None::<(gtk4::TextBuffer, Range<usize>)>);
    let composing = editor.composing.clone();
    let numbering = editor.numbering.clone();
    let scratch = editor.scratch.downgrade();
    let controller = gtk4::EventControllerKey::new();
    controller.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let weak = view.downgrade();
    controller.connect_key_pressed(move |_, key, _, mods| {
        let Some(view) = weak.upgrade() else {
            return Propagation::Proceed;
        };
        // Let the text view's own input method process composition.
        // Dead keys and Compose are never Markdown commands.
        if !view.is_editable() || composing.get() {
            return Propagation::Proceed;
        }
        numbering.finish();
        let prefs = prefs.borrow();
        let auto_pair = prefs.auto_pair;
        let ctrl = mods.contains(ModifierType::CONTROL_MASK);
        let alt = mods.contains(ModifierType::ALT_MASK);
        let shift = mods.contains(ModifierType::SHIFT_MASK);
        let buffer = view.buffer();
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
        // The scratch buffer creates a note on normal text input.
        // An empty buffer already backed by a note is editable.
        if buffer.char_count() == 0 && scratch.upgrade().is_some_and(|scratch| scratch == buffer) {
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
        let step = prefs.step();
        let edit = match (key, ctrl, alt, shift) {
            (Key::Return | Key::KP_Enter, false, false, false) if prefs.continue_lists => {
                markdown::newline(&text, range)
            }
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
            (Key::l, true, true, false) => markdown::cycle_marker(&text, range, &prefs.bullet),
            (Key::l, true, false, true) => Some(markdown::wrap(&text, range, "[[", "]]")),
            (Key::b, true, false, false) => {
                Some(markdown::wrap(&text, range, &prefs.bold, &prefs.bold))
            }
            (Key::i, true, false, false) => {
                Some(markdown::wrap(&text, range, &prefs.italic, &prefs.italic))
            }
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
                markdown::indent(&text, range, key == Key::bracketleft, true, &step)
            }
            (Key::Tab, false, false, false) if range.is_empty() => {
                markdown::complete_reference(&text, range.start, &titles)
                    .or_else(|| markdown::task_tab(&text, range.start))
                    .or_else(|| markdown::indent(&text, range, false, prefs.tab_indents, &step))
            }
            (Key::Tab | Key::ISO_Left_Tab, false, alt, shift) => {
                let out = key == Key::ISO_Left_Tab || shift;
                markdown::indent(&text, range, out, alt || prefs.tab_indents, &step)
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
            numbering.defer(buffer);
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
            let at = byte_offset(&text, iter.offset());
            if gesture
                .current_event_state()
                .contains(ModifierType::CONTROL_MASK)
            {
                if let Some(target) = markdown::wiki_at(&text, at) {
                    gesture.set_state(gtk4::EventSequenceState::Claimed);
                    follow_click(target);
                }
                return;
            }
            if let Some(edit) = markdown::task_at(&text, at, true) {
                apply(&buffer, text, edit);
                gesture.set_state(gtk4::EventSequenceState::Claimed);
            }
        }
    });
    view.add_controller(click);
}

#[cfg(test)]
mod editing_tests {
    use super::*;

    #[test]
    fn formatting_and_pairs_accept_an_empty_note() {
        let prefs = Prefs::default();
        for (left, right) in [
            (prefs.bold.as_str(), prefs.bold.as_str()),
            (prefs.italic.as_str(), prefs.italic.as_str()),
            ("~~", "~~"),
            ("[", "]()"),
            ("[[", "]]"),
        ] {
            let edit = markdown::wrap("", 0..0, left, right);
            assert_eq!(edit.text, format!("{left}{right}"));
            assert_eq!(edit.select, left.len()..left.len());
        }
        assert_eq!(markdown::pair("", 0..0, '(').unwrap().text, "()");
        assert_eq!(markdown::heading("", 0..0, true).text, "# ");
        assert_eq!(markdown::quote("", 0..0, false).text, "> ");
    }

    #[test]
    fn pending_numbering_finishes_before_a_snapshot_and_undoes_as_one_edit() {
        let buffer = glib::Object::new::<gtk4::TextBuffer>();
        buffer.set_enable_undo(true);
        buffer.set_text("1. first\n2. last");
        let baseline = buffer_text(&buffer);
        buffer.begin_user_action();
        buffer.insert(&mut buffer.iter_at_line(1).unwrap(), "2. added\n");
        buffer.place_cursor(&buffer.iter_at_line(1).unwrap());
        let numbering = ListNumbering::default();
        *numbering.pending.borrow_mut() = Some(buffer.clone());

        assert_eq!(
            numbering
                .finish()
                .map(|buffer| buffer_text(&buffer))
                .as_deref(),
            Some("1. first\n2. added\n3. last")
        );
        assert!(numbering.finish().is_none());
        buffer.undo();
        assert_eq!(buffer_text(&buffer), baseline);
    }
}

pub fn launch_external(
    parent: &gtk4::ApplicationWindow,
    path: &Path,
    chosen: &str,
) -> Result<(), String> {
    if crate::sandboxed() {
        // Commands from the settings are not in here. The desktop asks
        // which program to use.
        let launcher = gtk4::FileLauncher::new(Some(&gtk4::gio::File::for_path(path)));
        launcher.set_always_ask(true);
        launcher.set_writable(true);
        launcher.launch(Some(parent), gtk4::gio::Cancellable::NONE, |_| {});
        return Ok(());
    }
    let command = Some(OsString::from(chosen))
        .filter(|value| !value.is_empty())
        .or_else(|| std::env::var_os("EDITOR").filter(|value| !value.is_empty()));
    if let Some(command) = command {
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
