//! The typeset page: a centered measure of text, headings set in the
//! page serif with their marks hanging in the margin, and wrapped
//! list items aligned beside their bullets. Every note shares one tag
//! table, so a theme or width change is a handful of property writes.

use std::cell::{Cell, RefCell};
use std::ops::Range;
use std::rc::Rc;

use commonplace_core::query::find_needles;
use gtk4::pango;
use gtk4::prelude::*;
use sourceview5::prelude::BufferExt as _;

use crate::prefs::Prefs;
use crate::styles::{self, Style};
use crate::theme::PageColors;

/// How the page is set.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub family: String,
    /// Body size in pixels.
    pub size: f64,
    /// Line height as a multiple of the size.
    pub leading: f64,
    /// The widest the text column gets, in pixels.
    pub measure: i32,
}

impl From<&Prefs> for Setting {
    fn from(prefs: &Prefs) -> Self {
        Self {
            family: prefs.page_font.clone(),
            size: prefs.page_size,
            leading: prefs.page_leading,
            measure: prefs.measure(),
        }
    }
}

/// Wide enough for the marks of a third-level heading to hang.
const MARGIN: i32 = 44;
const HANG_FLOOR: i32 = 6;

struct HangTag {
    prefix: String,
    heading: Option<Style>,
    tag: gtk4::TextTag,
    width: Cell<i32>,
}

/// One styled stretch in character offsets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Placed {
    start: i32,
    end: i32,
    tag: usize,
}

struct Sheet {
    buffer: gtk4::glib::WeakRef<sourceview5::Buffer>,
    placed: Vec<Placed>,
    length: i32,
    /// Characters left untouched at each end since the last pass.
    clean: Rc<Cell<(i32, i32)>>,
}

pub struct Page {
    table: gtk4::TextTagTable,
    tags: Vec<gtk4::TextTag>,
    found: gtk4::TextTag,
    hangs: RefCell<Vec<HangTag>>,
    sheets: RefCell<Vec<Sheet>>,
    context: pango::Context,
    setting: RefCell<Setting>,
    margin: Cell<i32>,
}

impl Page {
    pub fn new(context: pango::Context, colors: &PageColors, setting: Setting) -> Self {
        let table = gtk4::TextTagTable::new();
        let tags = Style::ALL.map(|style| {
            let tag = gtk4::TextTag::new(Some(&format!("cp-{style:?}").to_lowercase()));
            table.add(&tag);
            tag
        });
        let found = gtk4::TextTag::new(Some("cp-found"));
        table.add(&found);
        let page = Self {
            table,
            tags: tags.to_vec(),
            found,
            hangs: RefCell::default(),
            sheets: RefCell::default(),
            context,
            setting: RefCell::new(setting),
            margin: Cell::new(MARGIN),
        };
        page.shape();
        page.color(colors);
        page
    }

    fn tag(&self, style: Style) -> &gtk4::TextTag {
        &self.tags[style as usize]
    }

    /// Everything about the tags except color.
    fn shape(&self) {
        for style in Style::ALL {
            let tag = self.tag(style);
            match style {
                Style::Title | Style::Heading1 | Style::Heading2 | Style::Heading3 => {
                    tag.set_font_desc(Some(&heading_font(style)));
                    tag.set_scale(heading_scale(style));
                    let (above, below) = match style {
                        Style::Title => (0, 12),
                        Style::Heading1 => (16, 8),
                        _ => (10, 4),
                    };
                    tag.set_pixels_above_lines(above);
                    tag.set_pixels_below_lines(below);
                    tag.set_pixels_inside_wrap(2);
                }
                Style::Meta => {
                    tag.set_family(Some("sans-serif"));
                    tag.set_scale(0.74);
                    tag.set_pixels_below_lines(3);
                }
                Style::Quote | Style::Emphasis | Style::Comment => {
                    tag.set_style(pango::Style::Italic);
                }
                Style::Code => {
                    tag.set_family(Some("monospace"));
                    tag.set_scale(0.8);
                    tag.set_indent(14);
                }
                Style::CodeTop => tag.set_pixels_above_lines(7),
                Style::Table | Style::CodeSpan => {
                    tag.set_family(Some("monospace"));
                    tag.set_scale(0.8);
                }
                Style::Strong => tag.set_weight(650),
                Style::Insert => tag.set_underline(pango::Underline::Single),
                Style::Delete | Style::Done => tag.set_strikethrough(true),
                Style::Link | Style::Tag | Style::Highlight => {}
                Style::Replace | Style::Rubric | Style::Faint => {}
            }
        }
    }

    pub fn color(&self, colors: &PageColors) {
        let set = |style: Style, color: &str| self.tag(style).set_foreground(Some(color));
        set(Style::Meta, &colors.dim);
        for style in [
            Style::Title,
            Style::Heading1,
            Style::Heading2,
            Style::Heading3,
            Style::Strong,
        ] {
            set(style, &colors.heading);
        }
        set(Style::Link, &colors.link);
        set(Style::Tag, &colors.rubric);
        set(Style::Insert, &colors.insert);
        set(Style::Delete, &colors.dim);
        set(Style::Comment, &colors.dim);
        set(Style::Replace, &colors.link);
        set(Style::Done, &colors.dim);
        set(Style::Rubric, &colors.rubric);
        set(Style::Faint, &colors.dim);
        self.tag(Style::Code)
            .set_paragraph_background(Some(&colors.code_paper));
        self.tag(Style::CodeSpan)
            .set_background(Some(&colors.code_paper));
        self.tag(Style::Highlight)
            .set_background(Some(&colors.mark));
        let struck = gtk4::gdk::RGBA::parse(&colors.dim)
            .ok()
            .map(|dim| dim.with_alpha(0.6));
        for style in [Style::Delete, Style::Done] {
            self.tag(style).set_strikethrough_rgba(struck.as_ref());
        }
        self.found.set_background(Some(&colors.mark));
        self.found.set_foreground(Some(&colors.text));
    }

    /// Set the page another way.
    pub fn set(&self, setting: Setting) {
        *self.setting.borrow_mut() = setting;
        for hang in self.hangs.borrow().iter() {
            hang.width.set(self.width_of(&hang.prefix, hang.heading));
        }
        self.place_hangs();
    }

    /// The pixels to add between lines for the chosen line height.
    pub fn line_gap(&self) -> i32 {
        let setting = self.setting.borrow();
        let mut font = pango::FontDescription::new();
        font.set_family(&setting.family);
        font.set_absolute_size(setting.size * f64::from(pango::SCALE));
        let metrics = self.context.metrics(Some(&font), None);
        let natural = f64::from(metrics.ascent() + metrics.descent()) / f64::from(pango::SCALE);
        (setting.size * setting.leading - natural).round().max(0.0) as i32
    }

    /// Center the measure in a view this wide. Returns the margin the
    /// view should use on both sides.
    pub fn fit(&self, width: i32) -> i32 {
        let margin = ((width - self.setting.borrow().measure) / 2).max(MARGIN);
        if self.margin.replace(margin) != margin {
            self.place_hangs();
        }
        margin
    }

    fn place_hangs(&self) {
        for hang in self.hangs.borrow().iter() {
            self.place_hang(hang);
        }
    }

    fn place_hang(&self, hang: &HangTag) {
        let margin = self.margin.get();
        let width = hang.width.get();
        hang.tag.set_indent(-width);
        hang.tag.set_left_margin(if hang.heading.is_some() {
            (margin - width).max(HANG_FLOOR)
        } else {
            margin
        });
    }

    fn width_of(&self, prefix: &str, heading: Option<Style>) -> i32 {
        let setting = self.setting.borrow();
        let mut font = heading.map(heading_font).unwrap_or_default();
        font.set_family(&setting.family);
        let scale = heading.map_or(1.0, heading_scale);
        font.set_absolute_size(setting.size * scale * f64::from(pango::SCALE));
        let layout = pango::Layout::new(&self.context);
        layout.set_font_description(Some(&font));
        layout.set_text(prefix);
        layout.pixel_size().0
    }

    /// The tag index for a hanging prefix, made on first sight.
    /// Indexes past the fixed styles address the hanging tags.
    fn hang_index(&self, prefix: &str, heading: Option<Style>) -> usize {
        let mut hangs = self.hangs.borrow_mut();
        let found = hangs
            .iter()
            .position(|hang| hang.prefix == prefix && hang.heading == heading);
        self.tags.len()
            + found.unwrap_or_else(|| {
                let tag = gtk4::TextTag::new(None);
                self.table.add(&tag);
                let hang = HangTag {
                    prefix: prefix.to_owned(),
                    heading,
                    tag,
                    width: Cell::new(self.width_of(prefix, heading)),
                };
                self.place_hang(&hang);
                hangs.push(hang);
                hangs.len() - 1
            })
    }

    /// A buffer on the shared table, holding `text` with a clean undo
    /// history.
    pub fn buffer(&self, text: &str) -> sourceview5::Buffer {
        let buffer = sourceview5::Buffer::new(Some(&self.table));
        buffer.set_style_scheme(None);
        buffer.set_highlight_syntax(false);
        buffer.set_enable_undo(false);
        buffer.set_text(text);
        buffer.set_enable_undo(true);
        buffer.set_modified(false);
        let clean = Rc::new(Cell::new((0, 0)));
        let touched = clean.clone();
        buffer.connect_insert_text(move |buffer, at, _| {
            let (head, tail) = touched.get();
            let after = buffer.char_count() - at.offset();
            touched.set((head.min(at.offset()), tail.min(after)));
        });
        let touched = clean.clone();
        buffer.connect_delete_range(move |buffer, from, to| {
            let (head, tail) = touched.get();
            let after = buffer.char_count() - to.offset().max(from.offset());
            touched.set((head.min(from.offset().min(to.offset())), tail.min(after)));
        });
        self.sheets.borrow_mut().push(Sheet {
            buffer: buffer.downgrade(),
            placed: Vec::new(),
            length: 0,
            clean,
        });
        self.style(&buffer);
        buffer
    }

    /// Bring a buffer's styles up to date, touching only the stretch
    /// that changed.
    pub fn style(&self, buffer: &sourceview5::Buffer) {
        let text = crate::editor::buffer_text(buffer);
        let placed = self.place(&text);
        let length = buffer.char_count();
        let mut sheets = self.sheets.borrow_mut();
        sheets.retain(|sheet| sheet.buffer.upgrade().is_some());
        let Some(sheet) = sheets
            .iter_mut()
            .find(|sheet| sheet.buffer.upgrade().as_ref() == Some(buffer))
        else {
            return;
        };
        let region = changed(
            &sheet.placed,
            sheet.length,
            &placed,
            length,
            sheet.clean.get(),
        );
        sheet.clean.set((length, length));
        if let Some(region) = region {
            let (from, to) = (
                buffer.iter_at_offset(region.start),
                buffer.iter_at_offset(region.end),
            );
            let hangs = self.hangs.borrow();
            let tag_at = |index: usize| {
                self.tags
                    .get(index)
                    .unwrap_or_else(|| &hangs[index - self.tags.len()].tag)
            };
            for index in 0..self.tags.len() + hangs.len() {
                buffer.remove_tag(tag_at(index), &from, &to);
            }
            for span in &placed {
                let (start, end) = (span.start.max(region.start), span.end.min(region.end));
                if start < end {
                    buffer.apply_tag(
                        tag_at(span.tag),
                        &buffer.iter_at_offset(start),
                        &buffer.iter_at_offset(end),
                    );
                }
            }
        }
        sheet.placed = placed;
        sheet.length = length;
    }

    fn place(&self, text: &str) -> Vec<Placed> {
        let styled = styles::scan(text);
        let mut spans: Vec<(Range<usize>, usize)> = styled
            .spans
            .into_iter()
            .map(|(range, style)| (range, style as usize))
            .collect();
        spans.extend(styled.hangs.into_iter().map(|hang| {
            let index = self.hang_index(&text[hang.prefix], hang.heading);
            (hang.line, index)
        }));
        if spans.is_empty() {
            return Vec::new();
        }
        spans.sort_by_key(|(range, tag)| (range.start, range.end, *tag));
        let chars = CharIndex::new(text);
        spans
            .into_iter()
            .map(|(range, tag)| Placed {
                start: chars.at(range.start),
                end: chars.at(range.end),
                tag,
            })
            .collect()
    }

    /// Mark the search hits and return their offsets in GTK characters.
    pub fn mark_found(&self, buffer: &sourceview5::Buffer, needles: &[String]) -> Vec<Range<i32>> {
        buffer.remove_tag(&self.found, &buffer.start_iter(), &buffer.end_iter());
        if needles.is_empty() || buffer.char_count() as usize > crate::markdown::NOTE_LIMIT {
            return Vec::new();
        }
        let hits = match_offsets(&crate::editor::buffer_text(buffer), needles);
        for range in &hits {
            buffer.apply_tag(
                &self.found,
                &buffer.iter_at_offset(range.start),
                &buffer.iter_at_offset(range.end),
            );
        }
        hits
    }
}

pub(crate) fn match_offsets(text: &str, needles: &[String]) -> Vec<Range<i32>> {
    if needles.is_empty() || !crate::markdown::within_limit(text) {
        return Vec::new();
    }
    let ranges = find_needles(text, needles);
    if ranges.is_empty() {
        return Vec::new();
    }
    let chars = CharIndex::new(text);
    ranges
        .into_iter()
        .filter_map(|range| {
            let start = chars.at(range.start);
            let end = chars.at(range.end);
            (start < end).then_some(start..end)
        })
        .collect()
}

pub(crate) fn step_match(hits: &[Range<i32>], caret: i32, backwards: bool) -> Option<i32> {
    let hit = if backwards {
        hits.iter()
            .rev()
            .find(|hit| hit.end <= caret)
            .or_else(|| hits.last())
    } else {
        hits.iter()
            .find(|hit| hit.start > caret)
            .or_else(|| hits.first())
    };
    hit.map(|hit| hit.start)
}

fn heading_scale(style: Style) -> f64 {
    match style {
        Style::Title => 1.72,
        Style::Heading1 => 1.45,
        Style::Heading2 => 1.22,
        _ => 1.05,
    }
}

fn heading_font(style: Style) -> pango::FontDescription {
    let mut font = pango::FontDescription::new();
    font.set_weight(pango::Weight::Semibold);
    // The display cuts of the face, tighter and finer at size.
    if matches!(style, Style::Title | Style::Heading1) {
        font.set_variations(Some("opsz=36"));
    }
    font
}

/// Byte to character offsets without rescanning from the start.
struct CharIndex(Vec<i32>);

impl CharIndex {
    fn new(text: &str) -> Self {
        let mut at = vec![0; text.len() + 1];
        let mut count = 0;
        for (byte, _) in text.char_indices() {
            at[byte] = count;
            count += 1;
        }
        at[text.len()] = count;
        Self(at)
    }

    fn at(&self, byte: usize) -> i32 {
        self.0[byte]
    }
}

/// The stretch of the new text whose tags may be wrong: what was
/// typed or deleted, plus every span that differs from last time.
fn changed(
    old: &[Placed],
    old_length: i32,
    new: &[Placed],
    length: i32,
    clean: (i32, i32),
) -> Option<Range<i32>> {
    let shift = length - old_length;
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let tail = old[head..]
        .iter()
        .rev()
        .zip(new[head..].iter().rev())
        .take_while(|(a, b)| a.tag == b.tag && a.start + shift == b.start && a.end + shift == b.end)
        .count();
    let mut start = clean.0;
    let mut after = clean.1;
    for (spans, total) in [
        (&old[head..old.len() - tail], old_length),
        (&new[head..new.len() - tail], length),
    ] {
        for span in spans {
            start = start.min(span.start);
            after = after.min(total - span.end);
        }
    }
    let start = start.clamp(0, length);
    let end = (length - after).clamp(start, length);
    (start < end).then_some(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn span(start: i32, end: i32, tag: usize) -> Placed {
        Placed { start, end, tag }
    }

    #[test]
    fn only_the_edited_stretch_is_restyled() {
        let old = [span(0, 5, 1), span(10, 14, 2), span(20, 30, 3)];
        // Two characters typed inside the middle span.
        let new = [span(0, 5, 1), span(10, 16, 2), span(22, 32, 3)];
        assert_eq!(changed(&old, 40, &new, 42, (12, 28)), Some(10..16));
        // Nothing moved and nothing was typed.
        assert_eq!(changed(&old, 40, &old, 40, (40, 40)), None);
        // Text deleted and put back leaves equal spans but bare text.
        assert_eq!(changed(&old, 40, &old, 40, (11, 27)), Some(11..13));
        // The whole note was replaced by nothing.
        assert_eq!(changed(&old, 40, &[], 0, (0, 0)), None);
    }

    #[test]
    fn match_navigation_wraps_with_unicode_character_offsets() {
        let needles = ["cafe".to_owned(), "世".to_owned()];
        let hits = match_offsets("☕ Café 한 世 Café", &needles);
        assert_eq!(hits, [2..6, 9..10, 11..15]);
        for (caret, backwards, expected) in [
            (0, false, 2),
            (2, false, 9),
            (5, false, 9),
            (11, false, 2),
            (2, true, 11),
            (3, true, 11),
            (6, true, 2),
            (11, true, 9),
            (15, true, 11),
        ] {
            assert_eq!(step_match(&hits, caret, backwards), Some(expected));
        }
        assert_eq!(step_match(&[], 0, false), None);
        assert!(match_offsets("Café", &[]).is_empty());
        assert!(match_offsets(&"é".repeat(crate::markdown::NOTE_LIMIT + 1), &needles).is_empty());
    }

    #[test]
    fn character_offsets_follow_wide_text() {
        let index = CharIndex::new("é世b");
        assert_eq!(
            [index.at(0), index.at(2), index.at(5), index.at(6)],
            [0, 1, 2, 3]
        );
    }
}
