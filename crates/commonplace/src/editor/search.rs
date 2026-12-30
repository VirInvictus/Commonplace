//! Search highlights and the temporary editor viewport used to show them.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gtk4::glib;
use gtk4::prelude::*;

use crate::page::{Page, match_offsets, step_match};

#[derive(Default)]
struct ViewState {
    buffer: glib::WeakRef<sourceview5::Buffer>,
    needles: Vec<String>,
    ranges: Vec<Range<i32>>,
    generation: u64,
    before_scroll: Option<f64>,
}

#[derive(Default)]
pub(super) struct Navigation {
    state: Rc<RefCell<ViewState>>,
}

impl Navigation {
    pub(super) fn reset(&self) {
        let mut state = self.state.borrow_mut();
        let generation = state.generation.wrapping_add(1);
        *state = ViewState {
            generation,
            ..ViewState::default()
        };
    }

    pub(super) fn saved_scroll(&self, current: f64) -> f64 {
        self.state.borrow().before_scroll.unwrap_or(current)
    }

    pub(super) fn edited(&self) {
        let mut state = self.state.borrow_mut();
        state.generation = state.generation.wrapping_add(1);
        state.before_scroll = None;
    }

    pub(super) fn update(
        &self,
        page: &Page,
        view: &sourceview5::View,
        buffer: &sourceview5::Buffer,
        scroll: &gtk4::Adjustment,
        needles: &[String],
    ) {
        let mut state = self.state.borrow_mut();
        let changed_search =
            state.buffer.upgrade().as_ref() != Some(buffer) || state.needles != needles;
        state.ranges = page.mark_found(buffer, needles);
        if !changed_search {
            return;
        }
        state.buffer.set(Some(buffer));
        state.needles = needles.to_vec();
        state.generation = state.generation.wrapping_add(1);

        let generation = state.generation;
        let view = view.downgrade();
        let scroll = scroll.downgrade();
        let state = Rc::downgrade(&self.state);
        // The editor first applies the note's saved position. Inspect the
        // viewport after that has run and GTK has attached the new buffer.
        glib::idle_add_local_once(move || {
            let (Some(view), Some(scroll), Some(state)) =
                (view.upgrade(), scroll.upgrade(), state.upgrade())
            else {
                return;
            };
            let mut state = state.borrow_mut();
            let Some(buffer) = state.buffer.upgrade() else {
                return;
            };
            if state.generation != generation || view.buffer() != buffer {
                return;
            }
            let Some(first) = state.ranges.first() else {
                let saved = state.before_scroll.take();
                drop(state);
                if let Some(saved) = saved {
                    scroll.set_value(saved);
                }
                return;
            };
            if match_in_view(&view, &buffer, &state.ranges) {
                return;
            }
            let mut iter = buffer.iter_at_offset(first.start);
            state.before_scroll.get_or_insert_with(|| scroll.value());
            drop(state);
            view.scroll_to_iter(&mut iter, 0.05, true, 0.0, 0.25);
        });
    }

    pub(super) fn jump(
        &self,
        buffer: &sourceview5::Buffer,
        needles: &[String],
        backwards: bool,
    ) -> Option<i32> {
        if needles.is_empty() || buffer.char_count() as usize > crate::markdown::NOTE_LIMIT {
            return None;
        }
        let text = super::buffer_text(buffer);
        let offset = step_match(
            &match_offsets(&text, needles),
            buffer.cursor_position(),
            backwards,
        )?;
        self.edited();
        Some(offset)
    }
}

fn match_in_view(
    view: &sourceview5::View,
    buffer: &sourceview5::Buffer,
    ranges: &[Range<i32>],
) -> bool {
    let visible = view.visible_rect();
    let y_min = visible.y();
    let y_max = y_min + visible.height();
    ranges.iter().any(|range| {
        let start = view.iter_location(&buffer.iter_at_offset(range.start));
        let end = view.iter_location(&buffer.iter_at_offset(range.end - 1));
        start.y() < y_max && end.y() + end.height() > y_min
    })
}
