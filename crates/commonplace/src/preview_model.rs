//! Markdown rendering and source mapping independent of the web view.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use commonplace_core::links::{LinkTarget, LinkTargets, transclusions};
use commonplace_core::note::Note;
use commonplace_core::render::NoteTransclusions;
use comrak::{Options, markdown_to_html};

use crate::markdown;

pub const SMALL_PAUSE_MS: u64 = 50;
pub const LARGE_PAUSE_MS: u64 = 600;
const WINDOW: usize = 64 * 1024;
const LOOKBACK: usize = 16 * 1024;

pub struct Rendered {
    pub markup: String,
    pub source_lines: Vec<usize>,
}

fn char_to_byte(text: &str, offset: usize) -> usize {
    text.char_indices()
        .nth(offset)
        .map_or(text.len(), |(byte, _)| byte)
}

fn slice(body: &str, caret: usize) -> Range<usize> {
    if markdown::within_limit(body) {
        return 0..body.len();
    }
    let left = caret.saturating_sub(WINDOW);
    let right = caret.saturating_add(WINDOW);
    let left_byte = char_to_byte(body, left);
    let right_byte = char_to_byte(body, right);
    let floor = char_to_byte(body, left.saturating_sub(LOOKBACK));
    let mut start = left_byte;
    // Prefer a complete first line within the bounded lookback.
    if let Some(newline) = body[floor..left_byte].rfind('\n') {
        start = floor + newline + 1;
    }
    let lookback_line = if floor == 0 {
        0
    } else {
        body[floor..start]
            .find('\n')
            .map_or(start, |newline| floor + newline + 1)
    };
    let mut active = None;
    let mut position = lookback_line;
    for line in body[lookback_line..start].split_inclusive('\n') {
        if let Some((marker, width, info)) = markdown::fence(line) {
            match active {
                None => active = Some((position, marker, width)),
                Some((_, open, minimum))
                    if marker == open && width >= minimum && info.is_empty() =>
                {
                    active = None
                }
                _ => {}
            }
        }
        position += line.len();
    }
    if let Some((opener, _, _)) = active {
        start = opener;
    }
    let end = if right_byte == body.len() {
        right_byte
    } else {
        body[start..right_byte]
            .rfind('\n')
            .map_or(right_byte, |newline| {
                let boundary = start + newline + 1;
                if boundary <= char_to_byte(body, caret) {
                    right_byte
                } else {
                    boundary
                }
            })
    };
    start..end
}

pub fn render(
    body: &str,
    caret: usize,
    title: &str,
    notes: &[Note],
    folder: &Path,
    full: bool,
) -> Rendered {
    let clipped = if full {
        0..body.len()
    } else {
        slice(body, caret)
    };
    let first_line = body[..clipped.start]
        .bytes()
        .filter(|&byte| byte == b'\n')
        .count()
        + 1;
    let resolver = NoteTransclusions::new(notes);
    let mut source_lines = Vec::new();
    let mut expanded = String::new();
    for (index, line) in body[clipped.clone()].split_inclusive('\n').enumerate() {
        let embedded = resolver.expand_body(line, Some(title));
        let rendered_lines = embedded.bytes().filter(|&byte| byte == b'\n').count()
            + usize::from(!embedded.ends_with('\n'));
        source_lines.extend(std::iter::repeat_n(first_line + index, rendered_lines));
        expanded.push_str(&embedded);
    }

    let mut options = Options::default();
    options.extension.table = true;
    options.extension.strikethrough = true;
    options.extension.tasklist = true;
    options.extension.autolink = true;
    options.extension.footnotes = true;
    options.extension.math_dollars = true;
    options.render.sourcepos = true;
    let markdown = markdown_to_html(&expanded, &options);
    let mut markup = String::new();
    let targets = LinkTargets::build(notes);
    let mut ambiguity = BTreeMap::new();
    for label in transclusions(&expanded) {
        if let LinkTarget::Ambiguous(indexes) = targets.resolve(&label) {
            let candidates: Vec<_> = indexes
                .iter()
                .map(|&index| {
                    let path = &notes[index].path;
                    path.strip_prefix(folder)
                        .unwrap_or(path)
                        .display()
                        .to_string()
                })
                .collect();
            ambiguity.insert(label, candidates);
        }
    }
    for (label, candidates) in ambiguity {
        markup.push_str("<aside class=\"ambiguous\">");
        markup.push_str(&html_escape(&format!(
            "Ambiguous reference {{{{{label}}}}}. Candidates: {}",
            candidates.join(", ")
        )));
        markup.push_str("</aside>\n");
    }
    if clipped.start > 0 {
        markup.push_str("<p class=\"omitted\">Earlier lines omitted</p>\n");
    }
    markup.push_str(&markdown);
    if clipped.end < body.len() {
        markup.push_str("<p class=\"omitted\">Later lines omitted</p>\n");
    }

    Rendered {
        markup,
        source_lines,
    }
}

pub fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_unicode_notes_clip_in_character_units_and_keep_the_fence_opener() {
        let text = format!(
            "{}\n```rust\n{}\n```\n{}",
            "é\n".repeat(130_000),
            "λ\n".repeat(44_000),
            "end\n".repeat(30_000)
        );
        let caret = 260_000 + 65_540;
        let window = slice(&text, caret);
        assert!(
            text[window.clone()].starts_with("```rust"),
            "{}",
            &text[window.start..window.start + 12]
        );
        assert!(text[window].chars().count() <= 2 * WINDOW + LOOKBACK);
    }

    #[test]
    fn expanded_lines_map_back_to_the_reference_and_ambiguous_links_stay_literal() {
        let folder =
            std::env::temp_dir().join(format!("commonplace-preview-model-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("Child.md"), "Child\n\nembedded\n").unwrap();
        std::fs::write(folder.join("A.md"), "Café\nfirst").unwrap();
        std::fs::write(folder.join("B.md"), "CAFE\nsecond").unwrap();
        let store = commonplace_core::store::load_folder(&folder).unwrap().store;
        let result = render(
            "Root\n\n{{Child}}\n\n{{Cafe}}\n\nAfter",
            0,
            "Root",
            store.notes(),
            &folder,
            false,
        );
        assert_eq!(&result.source_lines[..5], [1, 2, 3, 3, 3]);
        assert!(result.markup.contains("embedded"));
        assert!(result.markup.contains("{{Cafe}}") && result.markup.contains("A.md, B.md"));
        assert!(!result.markup.contains("first") && !result.markup.contains("second"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn preview_scrubs_raw_html_and_has_block_source_positions() {
        let html = render(
            "# Heading\n\n<script>untrusted text</script>",
            0,
            "",
            &[],
            Path::new(""),
            false,
        );
        assert!(
            html.markup.contains("data-sourcepos=\"1:1-1:9\""),
            "{}",
            html.markup
        );
        assert!(!html.markup.contains("untrusted text"));
    }
}
