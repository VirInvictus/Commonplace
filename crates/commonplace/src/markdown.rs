//! Buffer transforms for the editor. Offsets into UTF-8 text are bytes.
//! The widget converts them to character offsets at its boundary.

use std::ops::Range;

pub const NOTE_LIMIT: usize = 300 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct Edit {
    pub replace: Range<usize>,
    pub text: String,
    pub select: Range<usize>,
}

impl Edit {
    fn insert(replace: Range<usize>, text: String) -> Self {
        let caret = replace.start + text.len();
        Self {
            replace,
            text,
            select: caret..caret,
        }
    }

    fn jump(caret: usize) -> Self {
        Self::insert(caret..caret, String::new())
    }
}

pub fn line_at(text: &str, offset: usize) -> Range<usize> {
    let start = text[..offset].rfind('\n').map_or(0, |newline| newline + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |newline| offset + newline);
    start..end
}

fn selected_lines(text: &str, range: &Range<usize>) -> Range<usize> {
    let last = if range.end > range.start && text.as_bytes()[range.end - 1] == b'\n' {
        range.end - 1
    } else {
        range.end
    };
    line_at(text, range.start).start..line_at(text, last).end
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start_matches([' ', '\t']).len()
}

fn quote_prefix(line: &str) -> usize {
    let mut end = indentation(line);
    while line[end..].starts_with('>') {
        end += 1;
        end += indentation(&line[end..]);
    }
    end
}

#[derive(Debug)]
struct Item<'a> {
    outer: usize,
    marker: &'a str,
    content: usize,
    check: Option<usize>,
}

fn item(line: &str) -> Option<Item<'_>> {
    let outer = quote_prefix(line);
    let rest = &line[outer..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let marker_end = if rest.starts_with(['-', '*', '+']) {
        1
    } else if digits > 0 && rest[digits..].starts_with(['.', ')']) {
        digits + 1
    } else {
        return None;
    };
    let spaces = indentation(&rest[marker_end..]);
    if spaces == 0 {
        return None;
    }
    let content = outer + marker_end + spaces;
    let check = ["[ ]", "[x]", "[X]"]
        .iter()
        .any(|marker| line[content..].starts_with(marker))
        .then_some(content);
    Some(Item {
        outer,
        marker: &rest[..marker_end],
        content,
        check,
    })
}

pub fn within_limit(text: &str) -> bool {
    text.len() <= NOTE_LIMIT || text.chars().take(NOTE_LIMIT + 1).count() <= NOTE_LIMIT
}

pub fn word_count(text: &str) -> Option<usize> {
    within_limit(text).then(|| text.split_whitespace().count())
}

pub fn fence(line: &str) -> Option<(u8, usize, &str)> {
    let tail = line.trim_start_matches([' ', '\t']);
    let byte = *tail.as_bytes().first()?;
    if !matches!(byte, b'`' | b'~') {
        return None;
    }
    let length = tail.bytes().take_while(|&ch| ch == byte).count();
    (length >= 3).then(|| (byte, length, tail[length..].trim()))
}

fn track_fence(active: &mut Option<(u8, usize)>, line: &str) {
    if let Some((marker, length, rest)) = fence(line) {
        match *active {
            Some((opener, width)) if marker == opener && length >= width && rest.is_empty() => {
                *active = None;
            }
            None => *active = Some((marker, length)),
            _ => {}
        }
    }
}

fn fence_before(text: &str, start: usize) -> Option<(u8, usize)> {
    let mut active = None;
    for line in text[..start].lines() {
        track_fence(&mut active, line);
    }
    active
}

pub fn task_at(text: &str, caret: usize, click: bool) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let line = line_at(text, caret);
    if fence_before(text, line.start).is_some() {
        return None;
    }
    let check = line.start + item(&text[line.clone()])?.check?;
    if click && !(check..check + 3).contains(&caret) {
        return None;
    }
    let replacement = if text.as_bytes()[check + 1] == b' ' {
        "x"
    } else {
        " "
    };
    Some(Edit {
        replace: check + 1..check + 2,
        text: replacement.into(),
        select: caret..caret,
    })
}

pub fn newline(text: &str, selection: Range<usize>) -> Option<Edit> {
    if selection.start != selection.end || !within_limit(text) {
        return None;
    }
    let caret = selection.start;
    let range = line_at(text, caret);
    let line = &text[range.clone()];
    let at = caret - range.start;
    if let Some((marker, width, _)) = fence(line)
        && fence_before(text, range.start).is_none()
        && caret == range.end
        && !text[range.end..].lines().any(|line| {
            matches!(fence(line), Some((found, count, "")) if found == marker && count >= width)
        })
    {
        let indent = &line[..indentation(line)];
        let body = format!("\n{indent}");
        let closing = (marker as char).to_string().repeat(width);
        return Some(Edit {
            replace: selection,
            text: format!("{body}\n{indent}{closing}"),
            select: caret + body.len()..caret + body.len(),
        });
    }
    if fence_before(text, range.start).is_some() || fence(line).is_some() {
        let indent = &line[..indentation(line).min(at)];
        return (!indent.is_empty()).then(|| Edit::insert(selection, format!("\n{indent}")));
    }
    if let Some(item) = item(line) {
        let content = item.check.map_or(item.content, |check| {
            check + 3 + indentation(&line[check + 3..])
        });
        if at < content {
            return None;
        }
        if line[content..].trim().is_empty() {
            return Some(Edit::insert(range, line[..item.outer].to_owned()));
        }
        let marker = item.marker;
        let next = marker[..marker.len() - 1]
            .parse::<u64>()
            .ok()
            .and_then(|number| {
                number
                    .checked_add(1)
                    .map(|number| format!("{number}{}", &marker[marker.len() - 1..]))
            })
            .unwrap_or_else(|| marker.to_owned());
        let checkbox = if item.check.is_some() { "[ ] " } else { "" };
        return Some(Edit::insert(
            selection,
            format!("\n{}{next} {checkbox}", &line[..item.outer]),
        ));
    }
    let outer = quote_prefix(line).min(at);
    if outer == 0 {
        return None;
    }
    if line[..outer].contains('>') && line[outer..].trim().is_empty() {
        let quote = line[..outer].rfind('>').unwrap_or(outer);
        return Some(Edit::insert(range, line[..quote].to_owned()));
    }
    Some(Edit::insert(selection, format!("\n{}", &line[..outer])))
}

pub fn newline_at_edge(text: &str, caret: usize, above: bool) -> Edit {
    let line = line_at(text, caret);
    if above {
        Edit {
            replace: line.start..line.start,
            text: "\n".into(),
            select: line.start..line.start,
        }
    } else {
        Edit::insert(line.end..line.end, "\n".into())
    }
}

pub fn erase_to_start(text: &str, selection: Range<usize>) -> Edit {
    let range = if selection.is_empty() {
        line_at(text, selection.start).start..selection.start
    } else {
        selection
    };
    Edit::insert(range, String::new())
}

pub fn task_tab(text: &str, caret: usize) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let range = line_at(text, caret);
    let line = &text[range.clone()];
    if fence_before(text, range.start).is_some() {
        return None;
    }
    let check = item(line)?.check?;
    let after = check + 3 + indentation(&line[check + 3..]);
    (caret < range.start + after).then(|| Edit::jump(range.start + after))
}

pub fn wiki_at(text: &str, caret: usize) -> Option<&str> {
    let range = line_at(text, caret);
    if !within_limit(text) || fence_before(text, range.start).is_some() {
        return None;
    }
    let line = &text[range.clone()];
    let caret = caret - range.start;
    commonplace_core::links::wiki_links(line)
        .into_iter()
        .find(|link| (link.start.saturating_sub(2)..=link.end + 2).contains(&caret))
        .map(|link| &line[link.start..link.end])
}

pub fn cycle_marker(text: &str, selection: Range<usize>) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let range = line_at(text, selection.start);
    if fence_before(text, range.start).is_some() {
        return None;
    }
    let line = &text[range.clone()];
    let outer = quote_prefix(line);
    let (end, next) = match item(line) {
        Some(item) => (
            item.content,
            match item.marker {
                "-" => "* ",
                "*" => "+ ",
                "+" => "1. ",
                _ => "",
            },
        ),
        None => (outer, "- "),
    };
    let start = range.start + outer;
    let end = range.start + end;
    let translate = |offset: usize| {
        if offset >= end {
            offset - (end - start) + next.len()
        } else {
            offset.min(start + next.len())
        }
    };
    Some(Edit {
        replace: start..end,
        text: next.into(),
        select: translate(selection.start)..translate(selection.end),
    })
}

pub fn renumber(text: &str, caret: usize) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let current = line_at(text, caret);
    if fence_before(text, current.start).is_some() {
        return None;
    }
    let current_item = item(&text[current.clone()])?;
    let terminator = current_item.marker.chars().last()?;
    if !matches!(terminator, '.' | ')') {
        return None;
    }
    let matches = |line: &str| {
        let parsed = item(line)?;
        (parsed.outer == current_item.outer && parsed.marker.ends_with(terminator))
            .then(|| parsed.marker[..parsed.marker.len() - 1].parse::<u64>().ok())
            .flatten()
    };
    let mut start = current.start;
    let mut end = current.end;
    while start > 0 {
        let previous = line_at(text, start - 1);
        if matches(&text[previous.clone()]).is_none() {
            break;
        }
        start = previous.start;
    }
    while end < text.len() {
        let next = line_at(text, end + 1);
        if matches(&text[next.clone()]).is_none() {
            break;
        }
        end = next.end;
    }
    let mut number = matches(&text[line_at(text, start)])?;
    let mut replacement = String::new();
    let mut new_caret = start;
    let mut offset = start;
    for (index, line) in text[start..end].split('\n').enumerate() {
        if index > 0 {
            replacement.push('\n');
        }
        let parsed = item(line)?;
        let marker_end = parsed.outer + parsed.marker.len();
        let marker = format!("{number}{terminator}");
        if (offset..=offset + line.len()).contains(&caret) {
            let inner = caret - offset;
            new_caret = start
                + replacement.len()
                + if inner >= marker_end {
                    inner - parsed.marker.len() + marker.len()
                } else {
                    inner.min(parsed.outer + marker.len())
                };
        }
        replacement.push_str(&line[..parsed.outer]);
        replacement.push_str(&marker);
        replacement.push_str(&line[marker_end..]);
        offset += line.len() + 1;
        number = number.saturating_add(1);
    }
    (text[start..end] != replacement).then_some(Edit {
        replace: start..end,
        text: replacement,
        select: new_caret..new_caret,
    })
}

pub fn indent(text: &str, selection: Range<usize>, out: bool, force: bool) -> Option<Edit> {
    let range = selected_lines(text, &selection);
    let block = &text[range.clone()];
    let structured = item(block.lines().next().unwrap_or_default()).is_some()
        || block.trim_start().starts_with('>');
    if !structured && !force && selection.is_empty() {
        return None;
    }
    Some(map_lines(text, selection, |line| {
        if out {
            let amount = if line.starts_with('\t') {
                1
            } else {
                indentation(line).min(4)
            };
            line[amount..].to_owned()
        } else {
            format!("    {line}")
        }
    }))
}

fn map_lines(text: &str, selection: Range<usize>, transform: impl Fn(&str) -> String) -> Edit {
    let range = selected_lines(text, &selection);
    let mut output = String::new();
    let mut start = selection.start;
    let mut end = selection.end;
    let mut pos = range.start;
    for (index, line) in text[range.clone()].split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        let changed = transform(line);
        let adjust = |offset: usize| {
            let relative = offset - pos;
            let relative = if changed.len() >= line.len() {
                relative + changed.len() - line.len()
            } else {
                relative.saturating_sub(line.len() - changed.len())
            };
            range.start + output.len() + relative.min(changed.len())
        };
        if (pos..=pos + line.len()).contains(&selection.start) {
            start = adjust(selection.start);
        }
        if (pos..=pos + line.len()).contains(&selection.end) {
            end = adjust(selection.end);
        }
        output.push_str(&changed);
        pos += line.len() + 1;
    }
    if selection.end > range.end {
        end = range.start + output.len() + 1;
    }
    Edit {
        replace: range,
        text: output,
        select: start..end,
    }
}

pub fn quote(text: &str, selection: Range<usize>, remove: bool) -> Edit {
    map_lines(text, selection, |line| {
        if remove {
            let indent = indentation(line);
            if let Some(rest) = line[indent..].strip_prefix('>') {
                return format!(
                    "{}{}",
                    &line[..indent],
                    rest.strip_prefix(' ').unwrap_or(rest)
                );
            }
            return line.to_owned();
        }
        format!("> {line}")
    })
}

pub fn heading(text: &str, selection: Range<usize>, lower: bool) -> Edit {
    map_lines(text, selection, |line| {
        let count = line.bytes().take_while(|&ch| ch == b'#').count();
        if count > 0 && !line[count..].starts_with(' ') {
            return line.to_owned();
        }
        if lower {
            if count == 6 {
                line.to_owned()
            } else if count == 0 {
                format!("# {line}")
            } else {
                format!("#{line}")
            }
        } else if count == 1 {
            line[2..].to_owned()
        } else {
            line[usize::from(count > 0)..].to_owned()
        }
    })
}

pub fn wrap(text: &str, selection: Range<usize>, left: &str, right: &str) -> Edit {
    let inside = &text[selection.clone()];
    let start = selection.start + left.len();
    let end = start + inside.len();
    Edit {
        replace: selection,
        text: format!("{left}{inside}{right}"),
        select: start..end,
    }
}

pub fn pair(text: &str, selection: Range<usize>, typed: char) -> Option<Edit> {
    if selection.is_empty() && ")]}\"'`".contains(typed) && text[selection.end..].starts_with(typed)
    {
        return Some(Edit::jump(selection.end + typed.len_utf8()));
    }
    let end = match typed {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        '"' | '\'' | '`' => typed,
        _ => return None,
    };
    let previous = text[..selection.start].chars().next_back();
    let next = text[selection.end..].chars().next();
    if selection.is_empty()
        && (next.is_some_and(char::is_alphanumeric)
            || (matches!(typed, '\'' | '"' | '`')
                && previous.is_some_and(|ch| ch.is_alphanumeric() || ch == typed)))
    {
        return None;
    }
    Some(wrap(text, selection, &typed.to_string(), &end.to_string()))
}

pub fn remove_pair(text: &str, caret: usize) -> Option<Edit> {
    let left = text[..caret].chars().next_back()?;
    let right = text[caret..].chars().next()?;
    matches!(
        (left, right),
        ('(', ')') | ('[', ']') | ('{', '}') | ('"', '"') | ('\'', '\'') | ('`', '`')
    )
    .then(|| {
        Edit::insert(
            caret - left.len_utf8()..caret + right.len_utf8(),
            String::new(),
        )
    })
}

fn block_at(text: &str, offset: usize) -> Range<usize> {
    let mut block = line_at(text, offset);
    let base = &text[block.clone()];
    if base.trim().is_empty() || item(base).is_some() || fence(base).is_some() {
        return block;
    }
    while block.start > 0 {
        let previous = line_at(text, block.start - 1);
        let line = &text[previous.clone()];
        if line.trim().is_empty() || item(line).is_some() || fence(line).is_some() {
            break;
        }
        block.start = previous.start;
    }
    while block.end < text.len() {
        let next = line_at(text, block.end + 1);
        let line = &text[next.clone()];
        if line.trim().is_empty() || item(line).is_some() || fence(line).is_some() {
            break;
        }
        block.end = next.end;
    }
    block
}

pub fn move_block(text: &str, selection: Range<usize>, up: bool) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let block = if selection.is_empty() {
        block_at(text, selection.start)
    } else {
        block_at(text, selection.start).start..block_at(text, selection.end).end
    };
    let other = if up {
        let mut position = block.start.checked_sub(1)?;
        while text[line_at(text, position)].trim().is_empty() {
            position = line_at(text, position).start.checked_sub(1)?;
        }
        block_at(text, position)
    } else {
        let mut position = block.end + 1;
        while position < text.len() && text[line_at(text, position)].trim().is_empty() {
            position = line_at(text, position).end + 1;
        }
        if position >= text.len() {
            return None;
        }
        block_at(text, position)
    };
    let here = &text[block.clone()];
    let there = &text[other.clone()];
    if up {
        let carry = &text[other.end..block.start];
        let start = other.start + selection.start - block.start;
        Some(Edit {
            replace: other.start..block.end,
            text: format!("{here}{carry}{there}"),
            select: start..start + selection.len(),
        })
    } else {
        let carry = &text[block.end..other.start];
        let start = block.start + there.len() + carry.len() + selection.start - block.start;
        Some(Edit {
            replace: block.start..other.end,
            text: format!("{there}{carry}{here}"),
            select: start..start + selection.len(),
        })
    }
}

pub fn expand(text: &str, selection: Range<usize>) -> Range<usize> {
    let line = selected_lines(text, &selection);
    let block = block_at(text, selection.start).start..block_at(text, selection.end).end;
    let word_start = text[..selection.start]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| !ch.is_whitespace())
        .last()
        .map_or(selection.start, |(at, _)| at);
    let word_end = text[selection.end..]
        .find(char::is_whitespace)
        .map_or(text.len(), |end| selection.end + end);
    [word_start..word_end, line, block, 0..text.len()]
        .into_iter()
        .find(|range| {
            range.start <= selection.start && range.end >= selection.end && *range != selection
        })
        .unwrap_or(selection)
}

pub fn reference(text: &str, selection: Range<usize>, footnote: bool) -> Edit {
    let line = line_at(text, selection.start);
    let current = &text[line.clone()];
    let at = selection.start - line.start;
    let before = &current[..at];
    if let Some(open) = before.rfind('[')
        && let Some(close) = current[open..].find(']').map(|end| open + end)
        && at <= close + 1
    {
        let key = &current[open + 1..close];
        if !key.is_empty() && key.starts_with('^') == footnote {
            let label = format!("[{key}]");
            let definition = format!("{label}:");
            let mut offset = 0;
            for row in text.split_inclusive('\n') {
                if current.trim_start().starts_with(&definition) {
                    if offset != line.start
                        && let Some(position) = row.find(&label)
                    {
                        return Edit::jump(offset + position);
                    }
                } else if let Some(indented) = row.trim_start().strip_prefix(&definition) {
                    return Edit::jump(offset + row.len() - indented.len() + indentation(indented));
                }
                offset += row.len();
            }
        }
    }
    let label = &text[selection.clone()];
    let fallback = if footnote { "note" } else { "link" };
    let base = if label.is_empty() { fallback } else { label };
    let id: String = base
        .chars()
        .map(|ch| {
            if ch.is_alphanumeric() || ch == '-' {
                ch
            } else {
                '-'
            }
        })
        .collect();
    let id = if footnote { format!("^{id}") } else { id };
    let mut unique = id.clone();
    let mut suffix = 2;
    while text
        .lines()
        .any(|line| line.trim_start().starts_with(&format!("[{unique}]:")))
    {
        unique = format!("{id}-{suffix}");
        suffix += 1;
    }
    let marker = if footnote {
        format!("[{unique}]")
    } else {
        format!("[{base}][{unique}]")
    };
    let after = text[selection.end..].trim_end_matches('\n');
    let addition = format!("{marker}{after}\n\n[{unique}]: ");
    Edit::insert(selection.start..text.len(), addition)
}

/// Complete the identifier at the caret using the current document's
/// definitions, or the current collection's note titles for wiki links.
pub fn complete_reference(
    text: &str,
    caret: usize,
    titles: impl FnOnce() -> Vec<String>,
) -> Option<Edit> {
    if !within_limit(text) {
        return None;
    }
    let range = line_at(text, caret);
    if fence_before(text, range.start).is_some() {
        return None;
    }
    let prefix = &text[range.start..caret];
    let (typed, closing, candidates) = if let Some((_, typed)) = prefix.rsplit_once("[[")
        && !typed.contains(['[', ']', '|', '#'])
    {
        (typed, "]]", titles())
    } else {
        let (_, typed) = prefix.rsplit_once("][")?;
        if typed.contains(['[', ']']) {
            return None;
        }
        let candidates = text
            .lines()
            .filter_map(|line| {
                let (label, _) = line.trim_start().strip_prefix('[')?.split_once("]:")?;
                (!label.starts_with('^')).then(|| label.to_owned())
            })
            .collect();
        (typed, "]", candidates)
    };
    let folded = commonplace_core::fold::fold(typed);
    let title = candidates
        .into_iter()
        .filter(|label| commonplace_core::fold::fold(label).starts_with(&folded))
        .min_by_key(|label| (label.chars().count(), label.to_owned()))?;
    let suffix = text[caret..]
        .strip_prefix(closing)
        .map_or(caret, |_| caret + closing.len());
    Some(Edit::insert(
        caret - typed.len()..suffix,
        format!("{title}{closing}"),
    ))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpanKind {
    Highlight,
    Insert,
    Delete,
    Comment,
    Replace,
    Done,
}

pub fn spans(text: &str) -> Vec<(Range<usize>, SpanKind)> {
    if !within_limit(text) {
        return Vec::new();
    }
    let mut spans = Vec::new();
    let mut active = None;
    let mut base = 0;
    for line in text.split_inclusive('\n') {
        if active.is_some() || fence(line).is_some() {
            track_fence(&mut active, line);
            base += line.len();
            continue;
        }
        if let Some(item) = item(line)
            && let Some(check) = item.check
            && (line.as_bytes()[check + 1] != b' ' || line.trim_end().ends_with(" @done"))
        {
            spans.push((
                base + check + 3..base + line.trim_end_matches(['\r', '\n']).len(),
                SpanKind::Done,
            ));
        }
        let mut tail = line;
        while !tail.is_empty() {
            if tail.starts_with('`') {
                let ticks = tail.bytes().take_while(|&byte| byte == b'`').count();
                let close = &tail[..ticks];
                tail = tail[ticks..]
                    .find(close)
                    .map_or("", |end| &tail[ticks + end + ticks..]);
                continue;
            }
            let pairs = [
                ("{==", "==}", SpanKind::Highlight),
                ("{++", "++}", SpanKind::Insert),
                ("{--", "--}", SpanKind::Delete),
                ("{>>", "<<}", SpanKind::Comment),
                ("{~~", "~~}", SpanKind::Replace),
                ("==", "==", SpanKind::Highlight),
            ];
            if let Some((open, close, kind, len)) = pairs.iter().find_map(|&(open, close, kind)| {
                let inner = tail.strip_prefix(open)?;
                let end = inner.find(close)?;
                (end > 0).then_some((open, close, kind, open.len() + end))
            }) {
                let offset = base + line.len() - tail.len();
                spans.push((offset + open.len()..offset + len, kind));
                tail = &tail[len + close.len()..];
            } else {
                tail = &tail[tail.chars().next().map_or(0, char::len_utf8)..];
            }
        }
        base += line.len();
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apply(source: &str, edit: Edit) -> String {
        let mut result = source.to_owned();
        result.replace_range(edit.replace, &edit.text);
        result
    }

    #[test]
    fn task_continuation_and_empty_exit_follow_nested_quotes() {
        let text = ">   - [x] café";
        assert_eq!(
            apply(text, newline(text, text.len()..text.len()).unwrap()),
            ">   - [x] café\n>   - [ ] "
        );
        let empty = "  - [ ] ";
        assert_eq!(
            apply(empty, newline(empty, empty.len()..empty.len()).unwrap()),
            "  "
        );
        let fenced = "```\n- [ ] inside\n```";
        assert!(task_at(fenced, 8, false).is_none());
    }

    #[test]
    fn fence_closer_and_numbering_are_bounded() {
        let text = "  ```rust";
        let edit = newline(text, text.len()..text.len()).unwrap();
        assert_eq!(edit.select, 12..12);
        assert_eq!(apply(text, edit), "  ```rust\n  \n  ```");
        let ordered = "8. α\n2. β\n9. γ";
        let edit = renumber(ordered, 8).unwrap();
        assert_eq!(apply(ordered, edit), "8. α\n9. β\n10. γ");
        assert!(word_count(&"é".repeat(NOTE_LIMIT)).is_some());
        assert!(word_count(&"é".repeat(NOTE_LIMIT + 1)).is_none());
    }

    #[test]
    fn highlighting_ignores_code_and_marks_completed_tasks() {
        let text = "- [x] ==café== `==literal==`\n```\n{++plain++}\n```\n{--remove--}";
        let marked: Vec<_> = spans(text)
            .into_iter()
            .map(|(range, kind)| (&text[range], kind))
            .collect();
        assert_eq!(
            marked,
            [
                (" ==café== `==literal==`", SpanKind::Done),
                ("café", SpanKind::Highlight),
                ("remove", SpanKind::Delete)
            ]
        );
    }

    #[test]
    fn selection_moves_and_balanced_pairs_preserve_unicode() {
        let text = "first\nsecond\n\n世界\n";
        let moved = move_block(text, 0..0, false).unwrap();
        assert_eq!(apply(text, moved), "世界\n\nfirst\nsecond\n");
        assert_eq!(apply("é", pair("é", 0..2, '(').unwrap()), "(é)");
        assert_eq!(apply("()", remove_pair("()", 1).unwrap()), "");
    }

    #[test]
    fn reference_inserts_and_jumps_to_definition() {
        let edit = reference("target", 0..6, false);
        let text = apply("target", edit);
        assert_eq!(text, "[target][target]\n\n[target]: ");
        let edit = reference(&text, 11..11, false);
        assert_eq!(edit.select.start, text.len());
    }

    #[test]
    fn completion_uses_the_current_note_and_collection() {
        let source = "[text][re\n\n[ref]: /from/this/note";
        let edit = complete_reference(source, 9, Vec::new).unwrap();
        assert_eq!(apply(source, edit), "[text][ref]\n\n[ref]: /from/this/note");
        assert!(complete_reference("[text][re", 9, Vec::new).is_none());
        assert_eq!(
            apply(
                "[[cafe",
                complete_reference("[[cafe", 6, || vec!["Café".into()]).unwrap()
            ),
            "[[Café]]"
        );
    }
}
