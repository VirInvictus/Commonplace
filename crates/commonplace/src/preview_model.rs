//! Markdown rendering and source mapping independent of the web view.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;
use std::time::Duration;

use commonplace_core::fold::fold;
use commonplace_core::links::{LinkTarget, LinkTargets, transclusions};
use commonplace_core::metadata::{parse_metadata, text_offset};
use commonplace_core::note::Note;
use commonplace_core::render::{ExpansionBudget, NoteTransclusions};
use comrak::{Options, markdown_to_html};

use crate::markdown;

const SMALL_PAUSE_MS: u64 = 50;
const LARGE_PAUSE_MS: u64 = 600;
const WINDOW: usize = 64 * 1024;
const LOOKBACK: usize = 16 * 1024;

pub struct Rendered {
    pub markup: String,
    pub source_lines: Vec<usize>,
}

/// How long typing rests before the preview follows.
pub fn pause(characters: usize) -> Duration {
    Duration::from_millis(if characters > markdown::NOTE_LIMIT {
        LARGE_PAUSE_MS
    } else {
        SMALL_PAUSE_MS
    })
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
    let mut clipped = if full {
        0..body.len()
    } else {
        slice(body, caret)
    };
    let omitted = clipped.start > 0;
    let mut opening = String::new();
    let mut title_line = None;
    if !omitted {
        let head = opening_of(body, title);
        clipped.start = head.start;
        clipped.end = clipped.end.max(head.start);
        title_line = head.title_line;
        opening = head.markup;
    }
    let first_line = body[..clipped.start]
        .bytes()
        .filter(|&byte| byte == b'\n')
        .count()
        + 1;
    let resolver = NoteTransclusions::new(notes);
    let mut budget = ExpansionBudget::default();
    let mut source_lines = Vec::new();
    let mut expanded = String::new();
    for (index, line) in body[clipped.clone()].split_inclusive('\n').enumerate() {
        let mut embedded = resolver.expand_part(line, Some(title), &mut budget);
        if title_line == Some(index) {
            embedded.insert_str(0, "# ");
        }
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
    options.extension.highlight = true;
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
    markup.push_str(&opening);
    if omitted {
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

struct Opening {
    /// Where the text starts, past any metadata.
    start: usize,
    /// The line, counted from there, to set as the page title.
    title_line: Option<usize>,
    /// What stands above the text: a metadata title the text does not
    /// repeat, and the metadata tags.
    markup: String,
}

/// The first line of a note is its title, so the page sets it as one.
fn opening_of(body: &str, title: &str) -> Opening {
    let start = text_offset(body);
    let metadata = parse_metadata(&body[..start]).metadata;
    let mut markup = String::new();
    let mut lines = body[start..].lines().enumerate();
    let first = lines.find(|(_, line)| !line.trim().is_empty());
    let given = metadata
        .title()
        .map(str::trim)
        .filter(|given| !given.is_empty());
    let bare = first.map_or("", |(_, line)| line.trim_start_matches('#').trim());
    let mut title_line = None;
    if given.is_some_and(|given| fold(given) != fold(bare)) {
        markup.push_str(&format!("<h1>{}</h1>\n", html_escape(title)));
    } else if let Some((index, line)) = first {
        let underlined = lines.next().is_some_and(|(_, next)| {
            let next = next.trim();
            !next.is_empty()
                && (next.chars().all(|ch| ch == '=') || next.chars().all(|ch| ch == '-'))
        });
        let plain = !underlined
            && markdown::item(line).is_none()
            && markdown::fence(line).is_none()
            && !line.starts_with([' ', '\t', '#', '>', '|', '!', '{', '<', '$']);
        // "#tag" opens a title too: only "# " is a heading mark.
        let tagged = line.starts_with('#') && !line.trim_start_matches('#').starts_with(' ');
        title_line = (plain || tagged).then_some(index);
    }
    let tags = metadata.tags();
    if !tags.is_empty() {
        markup.push_str("<p class=\"tags\">");
        for tag in tags {
            markup.push_str(&format!("<span>#{}</span>", html_escape(&tag)));
        }
        markup.push_str("</p>\n");
    }
    Opening {
        start,
        title_line,
        markup,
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

    #[test]
    fn the_first_line_is_the_page_title() {
        let show = |body: &str, title: &str| render(body, 0, title, &[], Path::new(""), false);
        let page = show("Été\nnext line\n", "Été");
        assert!(page.markup.contains(">Été</h1>") && page.markup.contains("next line</p>"));
        assert_eq!(page.source_lines, [1, 2]);
        let page = show("Title: Given\nTags: a, b<c\n\nBody\n", "Given");
        assert!(page.markup.starts_with("<h1>Given</h1>"), "{}", page.markup);
        assert!(page.markup.contains("<span>#a</span><span>#b&lt;c</span>"));
        assert!(page.markup.contains("Body</p>") && !page.markup.contains("Tags:"));
        assert_eq!(page.source_lines, [4]);
        for body in [
            "- item\n",
            "> quote\n",
            "```\ncode\n```\n",
            "Set\n===\n",
            "# One\n",
        ] {
            let page = show(body, "");
            assert!(page.markup.matches("<h1").count() <= 1, "{body:?}");
            assert!(!page.markup.contains("# "), "{body:?}: {}", page.markup);
        }
    }
}
