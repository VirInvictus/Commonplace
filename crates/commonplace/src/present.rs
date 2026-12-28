//! What a note looks like in the list: an excerpt without Markdown
//! marks, and a short date.

use std::ops::Range;

use commonplace_core::metadata::{parse_metadata, text_offset};
use commonplace_core::query::find_needles;
use gtk4::glib;

use crate::styles::{self, Style};

/// Pango shapes a whole string before it cuts it short, so a row
/// never hands over more than this.
pub const EXCERPT_CHARS: usize = 400;
const SOURCE_BYTES: usize = 1600;

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Excerpt {
    pub text: String,
    /// Byte ranges of search matches in `text`.
    pub found: Vec<Range<usize>>,
}

/// The first lines under the title, or the lines around the first
/// match when a search is on.
pub fn excerpt(body: &str, needles: &[String]) -> Excerpt {
    let start = text_start(body);
    let rest = &body[start..];
    let mut from = 0;
    // Marks are read from the start of the line, so a cut inside a
    // marked phrase leaves no loose end.
    let mut line_start = 0;
    if !needles.is_empty()
        && let Some(line) = rest
            .split_inclusive('\n')
            .scan(0, |at, line| {
                let start = *at;
                *at += line.len();
                Some((start, line))
            })
            .find(|(_, line)| !find_needles(line, needles).is_empty())
    {
        (from, line_start) = (line.0, line.0);
        // A match deep in a long line would sit past the cut.
        let hit = find_needles(line.1, needles)[0].start;
        if line.1[..hit].chars().count() > 60 {
            let lead = line.1[..hit]
                .char_indices()
                .rev()
                .nth(32)
                .map_or(0, |(at, _)| at);
            from += line.1[lead..hit]
                .find(' ')
                .map_or(lead, |space| lead + space + 1);
            if from - line_start > SOURCE_BYTES {
                line_start = from;
            }
        }
    }
    let mut end = rest.len().min(from + SOURCE_BYTES);
    while !rest.is_char_boundary(end) {
        end -= 1;
    }
    let mut text = String::new();
    if rest[..from].chars().any(|ch| !ch.is_whitespace()) {
        text.push('…');
    }
    text.push_str(&plain(&rest[line_start..end], from - line_start));
    if let Some((cut, _)) = text.char_indices().nth(EXCERPT_CHARS) {
        text.truncate(cut);
    }
    let found = find_needles(&text, needles);
    Excerpt { text, found }
}

/// Where the text under the metadata and title begins.
fn text_start(body: &str) -> usize {
    let mut at = text_offset(body);
    let titled = parse_metadata(&body[..at])
        .metadata
        .title()
        .map(str::to_owned);
    for line in body[at..].split_inclusive('\n') {
        let content = line.trim();
        if content.is_empty() {
            at += line.len();
            continue;
        }
        let repeats = titled
            .as_deref()
            .is_none_or(|title| title == content.trim_start_matches('#').trim());
        return if repeats { at + line.len() } else { at };
    }
    body.len()
}

/// Markdown as running text, without its first bytes.
fn plain(source: &str, skip: usize) -> String {
    // A leading line keeps the scanner from reading a title into it.
    let text = format!("-\n{source}");
    let styled = styles::scan(&text);
    let mut hidden: Vec<Range<usize>> = styled
        .spans
        .iter()
        .filter(|(_, style)| matches!(style, Style::Faint | Style::Rubric))
        .map(|(range, _)| range.clone())
        .collect();
    hidden.sort_by_key(|range| range.start);
    let mut out = String::new();
    let mut space = false;
    let mut hide = hidden.iter().peekable();
    for (at, ch) in text.char_indices().filter(|(at, _)| *at >= skip + 2) {
        while hide.peek().is_some_and(|range| range.end <= at) {
            hide.next();
        }
        if hide.peek().is_some_and(|range| range.contains(&at)) {
            // Words on either side of a table rule stay apart.
            space |= ch == '|';
            continue;
        }
        if ch.is_whitespace() {
            space = true;
            continue;
        }
        if space && !out.is_empty() {
            out.push(' ');
        }
        space = false;
        out.push(ch);
    }
    out
}

/// A short date: the time today, then the weekday, then the day.
pub fn when(then: std::time::SystemTime) -> String {
    let unix = |time: std::time::SystemTime| {
        time.duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |age| age.as_secs() as i64)
    };
    let (Ok(now), Ok(then)) = (
        glib::DateTime::now_local(),
        glib::DateTime::from_unix_local(unix(then)),
    ) else {
        return String::new();
    };
    short_date(&now, &then)
}

fn short_date(now: &glib::DateTime, then: &glib::DateTime) -> String {
    // Whole calendar days, whatever the clocks did in between.
    let day = |date: &glib::DateTime| {
        let (year, month, day) = date.ymd();
        glib::DateTime::from_utc(year, month, day, 0, 0, 0.0)
            .map_or(0, |midnight| midnight.to_unix() / 86_400)
    };
    let days = day(now) - day(then);
    let format = match days {
        0 => "%H:%M",
        1 => return "Yesterday".into(),
        2..=6 => "%A",
        _ if now.year() == then.year() => "%-e %b",
        _ => "%-e %b %Y",
    };
    then.format(format).map(Into::into).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpts_drop_marks_and_join_lines() {
        let body = "Title\n\n**Bold** and [[a link]].\n\n- [ ] do\n- [x] done\n> said\n";
        assert_eq!(excerpt(body, &[]).text, "Bold and a link. do done said");
        assert_eq!(excerpt("Tags: x\n\nT\nafter", &[]).text, "after");
        assert_eq!(excerpt("Book: Dune\nagain", &[]).text, "again");
        assert_eq!(excerpt("Only a title", &[]), Excerpt::default());
        let long = format!("T\n{}", "é ".repeat(4000));
        assert_eq!(excerpt(&long, &[]).text.chars().count(), EXCERPT_CHARS);
    }

    #[test]
    fn a_search_brings_its_match_into_the_excerpt() {
        let body = format!("T\n\n{}\n\nThen the Café opened.", "filler ".repeat(90));
        let shown = excerpt(&body, &["cafe".into()]);
        assert_eq!(shown.text, "…Then the Café opened.");
        assert_eq!(&shown.text[shown.found[0].clone()], "Café");
        let deep = format!("T\n{}needle here", "word ".repeat(60));
        let shown = excerpt(&deep, &["needle".into()]);
        assert!(shown.text.starts_with("…word") && shown.found[0].start < 50);
        let marked = format!("T\n{}==the cheap needle== and on", "word ".repeat(20));
        let shown = excerpt(&marked, &["needle".into()]);
        assert!(
            shown.text.ends_with("the cheap needle and on"),
            "{}",
            shown.text
        );
        // A match in the title alone keeps the opening lines.
        assert_eq!(excerpt("Needle\nbody", &["needle".into()]).text, "body");
    }

    #[test]
    fn dates_shorten_with_distance() {
        let at =
            |text: &str| glib::DateTime::from_iso8601(text, Some(&glib::TimeZone::utc())).unwrap();
        let now = at("2026-12-27T09:00:00Z");
        for (then, wanted) in [
            ("2026-12-27T00:05:00Z", "00:05"),
            ("2026-12-26T23:59:00Z", "Yesterday"),
            ("2026-11-03T10:00:00Z", "3 Nov"),
            ("2025-12-27T10:00:00Z", "27 Dec 2025"),
        ] {
            assert_eq!(short_date(&now, &at(then)).trim(), wanted);
        }
    }
}
