//! What each stretch of a note is, for the page to set in type. The
//! scan is headless and works a line at a time; offsets are bytes.

use std::ops::Range;

use commonplace_core::fold::fold;
use commonplace_core::metadata::{parse_metadata, text_offset};
use commonplace_core::tags::inline_tag_ranges;

use crate::markdown;

/// Paragraph styles first, then the inline ones that sit on top.
/// Declaration order is the tag priority order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Style {
    Meta,
    Title,
    Heading1,
    Heading2,
    Heading3,
    Quote,
    Code,
    /// The opening fence, which gives the block room at the top.
    CodeTop,
    Table,
    Strong,
    Emphasis,
    CodeSpan,
    Link,
    Tag,
    Highlight,
    Insert,
    Delete,
    Comment,
    Replace,
    Done,
    /// Syntax that structures the page: heading marks, bullets.
    Rubric,
    /// Syntax the reader looks past: emphasis marks, link targets.
    Faint,
}

impl Style {
    pub const ALL: [Style; 22] = [
        Style::Meta,
        Style::Title,
        Style::Heading1,
        Style::Heading2,
        Style::Heading3,
        Style::Quote,
        Style::Code,
        Style::CodeTop,
        Style::Table,
        Style::Strong,
        Style::Emphasis,
        Style::CodeSpan,
        Style::Link,
        Style::Tag,
        Style::Highlight,
        Style::Insert,
        Style::Delete,
        Style::Comment,
        Style::Replace,
        Style::Done,
        Style::Rubric,
        Style::Faint,
    ];
}

/// A paragraph whose leading marks hang: heading marks out in the
/// margin, list marks beside a block of wrapped text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hang {
    pub line: Range<usize>,
    pub prefix: Range<usize>,
    /// The heading style the prefix is set in, for heading marks.
    pub heading: Option<Style>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Styled {
    pub spans: Vec<(Range<usize>, Style)>,
    pub hangs: Vec<Hang>,
}

/// Scan a note. Past the editor's size limit the page stays plain.
pub fn scan(text: &str) -> Styled {
    let mut found = Styled::default();
    if !markdown::within_limit(text) {
        return found;
    }
    let meta_end = text_offset(text);
    if meta_end > 0 {
        found.spans.push((0..meta_end, Style::Meta));
    }
    let mut titled = parse_metadata(&text[..meta_end]).metadata.title().map(fold);
    let mut title_due = true;
    let mut fence = None;
    let mut base = meta_end;
    for line in text[meta_end..].split_inclusive('\n') {
        let whole = base..base + line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        let end = base + content.len();
        base = whole.end;
        if content.trim().is_empty() {
            if fence.is_some() {
                found.spans.push((whole, Style::Code));
            }
            continue;
        }
        let first = std::mem::take(&mut title_due);
        if fence.is_some() || markdown::fence(content).is_some() {
            let edge = markdown::fence(content).is_some();
            if fence.is_none() {
                found.spans.push((whole.clone(), Style::CodeTop));
            }
            markdown::track_fence(&mut fence, content);
            if edge {
                found.spans.push((whole.start..end, Style::Faint));
            }
            found.spans.push((whole, Style::Code));
            continue;
        }
        let marks = heading_marks(content);
        if first
            && titled
                .take()
                .is_none_or(|title| marks > 0 || title == fold(content.trim()))
        {
            line_with_prefix(&mut found, whole, marks, Some(Style::Title));
            continue;
        }
        if marks > 0 {
            let style = match content.bytes().take_while(|&byte| byte == b'#').count() {
                1 => Style::Heading1,
                2 => Style::Heading2,
                _ => Style::Heading3,
            };
            let start = whole.start + marks;
            line_with_prefix(&mut found, whole, marks, Some(style));
            inline(&text[start..end], start, &mut found.spans);
            continue;
        }
        if is_rule(content) {
            found.spans.push((whole, Style::Faint));
            continue;
        }
        if content.trim_start().starts_with('|') {
            found.spans.push((whole.clone(), Style::Table));
            if content.chars().all(|ch| "|-: ".contains(ch)) {
                found.spans.push((whole, Style::Faint));
                continue;
            }
            for (at, _) in content.match_indices('|') {
                let at = whole.start + at;
                found.spans.push((at..at + 1, Style::Faint));
            }
            continue;
        }
        let quoted = markdown::quote_prefix(content);
        if content[..quoted].contains('>') {
            found.spans.push((whole.clone(), Style::Quote));
        }
        let mut prefix = quoted;
        if let Some(item) = markdown::item(content) {
            prefix = item.content;
            let marker = whole.start + item.outer;
            found
                .spans
                .push((marker..marker + item.marker.len(), Style::Rubric));
            if let Some(check) = item.check {
                let at = whole.start + check;
                found.spans.push((at..at + 3, Style::Rubric));
                prefix = check + 3 + markdown::indentation(&content[check + 3..]);
                if content.as_bytes()[check + 1] != b' ' || content.trim_end().ends_with(" @done") {
                    found.spans.push((whole.start + prefix..end, Style::Done));
                }
            }
        }
        let inline_from = whole.start + prefix;
        if prefix > 0 && content[..prefix].trim() != "" {
            line_with_prefix(&mut found, whole.clone(), prefix, None);
            if content[..quoted].contains('>') {
                found
                    .spans
                    .push((whole.start..whole.start + quoted, Style::Rubric));
            }
        }
        inline(&text[inline_from..end], inline_from, &mut found.spans);
    }
    found
}

fn line_with_prefix(found: &mut Styled, line: Range<usize>, prefix: usize, style: Option<Style>) {
    if let Some(style) = style {
        found.spans.push((line.clone(), style));
    }
    if prefix > 0 {
        let marks = line.start..line.start + prefix;
        if style.is_some() {
            found.spans.push((marks.clone(), Style::Rubric));
        }
        found.hangs.push(Hang {
            line,
            prefix: marks,
            heading: style,
        });
    }
}

/// The byte length of an ATX prefix, its space included.
fn heading_marks(line: &str) -> usize {
    let marks = line.bytes().take_while(|&byte| byte == b'#').count();
    if (1..=6).contains(&marks) && line[marks..].starts_with(' ') {
        marks + markdown::indentation(&line[marks..])
    } else {
        0
    }
}

fn is_rule(line: &str) -> bool {
    let bare: String = line.split_whitespace().collect();
    bare.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|&mark| bare.chars().all(|ch| ch == mark))
}

const CRITIC: [(&str, &str, Style); 6] = [
    ("{==", "==}", Style::Highlight),
    ("{++", "++}", Style::Insert),
    ("{--", "--}", Style::Delete),
    ("{>>", "<<}", Style::Comment),
    ("{~~", "~~}", Style::Replace),
    ("==", "==", Style::Highlight),
];

const EMPHASIS: [(&str, Style); 5] = [
    ("**", Style::Strong),
    ("__", Style::Strong),
    ("~~", Style::Delete),
    ("*", Style::Emphasis),
    ("_", Style::Emphasis),
];

fn inline(text: &str, base: usize, spans: &mut Vec<(Range<usize>, Style)>) {
    let tags = inline_tag_ranges(text);
    let mut at = 0;
    // Closing marks already claimed by an opener further left.
    let mut closers: Vec<(usize, usize)> = Vec::new();
    let mut push = |range: Range<usize>, style| {
        spans.push((base + range.start..base + range.end, style));
    };
    while at < text.len() {
        if let Some(index) = closers.iter().position(|&(start, _)| start == at) {
            at += closers.swap_remove(index).1;
            continue;
        }
        let rest = &text[at..];
        let before = text[..at].chars().next_back();
        let Some(ch) = rest.chars().next() else { break };
        if ch == '\\' {
            at += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
            continue;
        }
        if ch == '`' {
            let ticks = rest.bytes().take_while(|&byte| byte == b'`').count();
            if let Some(end) = rest[ticks..].find(&rest[..ticks]) {
                let stop = at + ticks + end;
                push(at..at + ticks, Style::Faint);
                push(at..stop + ticks, Style::CodeSpan);
                push(stop..stop + ticks, Style::Faint);
                at = stop + ticks;
            } else {
                at += ticks;
            }
            continue;
        }
        if let Some(inner) = rest.strip_prefix("[[")
            && let Some(end) = inner.find("]]").filter(|&end| end > 0)
            && !inner[..end].contains(['[', ']'])
        {
            push(at..at + 2, Style::Faint);
            push(at + 2..at + 2 + end, Style::Link);
            push(at + 2 + end..at + 4 + end, Style::Faint);
            at += end + 4;
            continue;
        }
        if ch == '['
            && let Some(close) = rest.find(']')
        {
            let tail = &rest[close + 1..];
            let target = match tail.as_bytes().first() {
                Some(b'(') => tail.find(')'),
                Some(b'[') => tail.find(']'),
                Some(b':') if text[..at].trim().is_empty() => Some(tail.len() - 1),
                _ if rest.starts_with("[^") => Some(0),
                _ => None,
            };
            if let Some(target) = target {
                let stop = if tail.is_empty() || rest.starts_with("[^") && target == 0 {
                    at + close + 1
                } else {
                    at + close + 1 + target + 1
                };
                push(at..at + 1, Style::Faint);
                push(at + 1..at + close, Style::Link);
                push(at + close..stop, Style::Faint);
                at = stop;
                continue;
            }
        }
        if (rest.starts_with("http://") || rest.starts_with("https://"))
            && before.is_none_or(|ch| !ch.is_alphanumeric())
        {
            let end = rest
                .find(|ch: char| ch.is_whitespace() || matches!(ch, '<' | '>' | ')' | ']'))
                .unwrap_or(rest.len());
            push(at..at + end, Style::Link);
            at += end;
            continue;
        }
        if ch == '#'
            && let Some(tag) = tags.iter().find(|tag| tag.start == at)
        {
            push(tag.clone(), Style::Tag);
            at = tag.end;
            continue;
        }
        if let Some((open, style, end)) = CRITIC.iter().find_map(|&(open, close, style)| {
            let inner = rest.strip_prefix(open)?;
            let end = inner.find(close).filter(|&end| end > 0)?;
            closers.push((at + open.len() + end, close.len()));
            Some((open.len(), style, end))
        }) {
            let close = closers.last().map_or(0, |&(_, length)| length);
            let inner = at + open;
            push(at..inner, Style::Faint);
            push(inner..inner + end, style);
            push(inner + end..inner + end + close, Style::Faint);
            at = inner;
            continue;
        }
        if let Some((mark, style, end)) = EMPHASIS.iter().find_map(|&(mark, style)| {
            let inner = rest.strip_prefix(mark)?;
            if inner.starts_with(char::is_whitespace) || inner.starts_with(&mark[..1]) {
                return None;
            }
            let underscore = mark.starts_with('_');
            if underscore && before.is_some_and(char::is_alphanumeric) {
                return None;
            }
            let end = inner.match_indices(mark).map(|(end, _)| end).find(|&end| {
                let after = &inner[end + mark.len()..];
                end > 0
                    && !inner[..end].ends_with(char::is_whitespace)
                    && (mark.len() == 2
                        || !after.starts_with(mark) && !inner[..end].ends_with(mark))
                    && !(underscore && after.starts_with(char::is_alphanumeric))
            })?;
            Some((mark.len(), style, end))
        }) {
            let inner = at + mark;
            push(at..inner, Style::Faint);
            push(inner..inner + end, style);
            push(inner + end..inner + end + mark, Style::Faint);
            closers.push((inner + end, mark));
            at = inner;
            continue;
        }
        at += ch.len_utf8();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(text: &str) -> Vec<(&str, Style)> {
        scan(text)
            .spans
            .into_iter()
            .map(|(range, style)| (&text[range], style))
            .collect()
    }

    fn only(text: &str, wanted: Style) -> Vec<&str> {
        named(text)
            .into_iter()
            .filter(|(_, style)| *style == wanted)
            .map(|(text, _)| text)
            .collect()
    }

    #[test]
    fn the_first_line_is_the_title_with_or_without_marks() {
        assert_eq!(only("Été\n\nbody", Style::Title), ["Été\n"]);
        let text = "# Été\n\n## Part\nbody";
        assert_eq!(only(text, Style::Title), ["# Été\n"]);
        assert_eq!(only(text, Style::Heading2), ["## Part\n"]);
        assert_eq!(only(text, Style::Rubric), ["# ", "## "]);
        let hangs = scan(text).hangs;
        assert_eq!(hangs[0].heading, Some(Style::Title));
        assert_eq!(&text[hangs[1].prefix.clone()], "## ");
    }

    #[test]
    fn metadata_steps_back_and_the_title_follows_it() {
        let text = "Title: Été\nTags: a\n\nÉté\n\nbody";
        assert_eq!(only(text, Style::Meta), ["Title: Été\nTags: a\n\n"]);
        assert_eq!(only(text, Style::Title), ["Été\n"]);
        // A body that opens with prose is not promoted to a title.
        assert!(only("Title: Été\n\nProse first.", Style::Title).is_empty());
    }

    #[test]
    fn lists_tasks_and_quotes_hang_their_marks() {
        let text = "T\n- one\n  - [x] two #tag\n> quoted *word*\n10. ten";
        assert_eq!(only(text, Style::Rubric), ["-", "-", "[x]", "> ", "10."]);
        assert_eq!(only(text, Style::Done), ["two #tag"]);
        assert_eq!(only(text, Style::Tag), ["#tag"]);
        assert_eq!(only(text, Style::Quote), ["> quoted *word*\n"]);
        assert_eq!(only(text, Style::Emphasis), ["word"]);
        let prefixes: Vec<_> = scan(text)
            .hangs
            .into_iter()
            .map(|hang| text[hang.prefix].to_owned())
            .collect();
        assert_eq!(prefixes, ["- ", "  - [x] ", "> ", "10. "]);
    }

    #[test]
    fn inline_marks_pair_and_nest() {
        let text = "T\n**bold _and_ more** snake_case_name 2 * 3 * 4 ~~gone~~";
        assert_eq!(only(text, Style::Strong), ["bold _and_ more"]);
        assert_eq!(only(text, Style::Emphasis), ["and"]);
        assert_eq!(only(text, Style::Delete), ["gone"]);
        let text = "T\n[[Wiki é]] [text](http://x.y) https://a.b/c, `**no**` \\*no\\*";
        assert_eq!(
            only(text, Style::Link),
            ["Wiki é", "text", "https://a.b/c,"]
        );
        assert_eq!(only(text, Style::CodeSpan), ["`**no**`"]);
        assert!(only(text, Style::Strong).is_empty() && only(text, Style::Emphasis).is_empty());
        assert_eq!(only("T\nsee[^1] and [plain]", Style::Link), ["^1"]);
    }

    #[test]
    fn code_is_left_alone_and_critic_marks_are_not() {
        let text = "T\n```rust\n# not **this**\n\n```\n{++plain++} ==café== {--no--}";
        assert_eq!(
            only(text, Style::Code),
            ["```rust\n", "# not **this**\n", "\n", "```\n"]
        );
        assert_eq!(only(text, Style::CodeTop), ["```rust\n"]);
        assert!(only(text, Style::Strong).is_empty());
        assert_eq!(only(text, Style::Insert), ["plain"]);
        assert_eq!(only(text, Style::Highlight), ["café"]);
        assert_eq!(only(text, Style::Delete), ["no"]);
    }

    #[test]
    fn a_note_past_the_limit_stays_plain() {
        let text = format!("# T\n{}", "é".repeat(markdown::NOTE_LIMIT));
        assert_eq!(scan(&text), Styled::default());
    }

    #[test]
    fn odd_input_never_splits_a_character() {
        for text in [
            "", "#", "**", "`", "[", "[[", "[](", "é\\", "\\é", "==é", "- [x]", "[é]:", "[^é]",
            "*é*é*", "> ", "|é|", "http://", "{++é", "#é", "~~~é", "[a]", "[a]: ",
        ] {
            let doubled = format!("t\n{text}\n{text}");
            for source in [text, doubled.as_str()] {
                for (range, _) in scan(source).spans {
                    assert!(source.get(range.clone()).is_some(), "{source:?} {range:?}");
                }
            }
        }
    }
}
