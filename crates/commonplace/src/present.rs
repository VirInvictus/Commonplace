//! What a note looks like in the list: a clean title, an excerpt
//! without Markdown marks, and a short date.

use std::ops::Range;

use commonplace_core::metadata::parse_metadata;
use commonplace_core::note::{Note, NoteTitle};
use commonplace_core::query::find_needles;
use gtk4::glib;

use crate::styles::{self, Style};

/// Pango shapes a whole string before it cuts it short, so a row
/// never hands over more than this.
pub const EXCERPT_CHARS: usize = 400;
const SOURCE_BYTES: usize = 1600;

/// Where a note's text begins, past any metadata block. Most notes
/// have none, and their first line says so without a full parse.
pub fn metadata_end(body: &str) -> usize {
    let first = body.lines().next().unwrap_or_default();
    if !first.contains(':') && !first.starts_with("---") {
        return 0;
    }
    let parsed = parse_metadata(body);
    if parsed.metadata.is_empty() {
        0
    } else {
        parsed.end_offset
    }
}

/// The title as a reader would say it: heading marks dropped, and a
/// note that opens with metadata named by the text below it.
pub fn title(note: &Note) -> String {
    if note.title_override.is_some() {
        return note.display_title().to_owned();
    }
    let body = note.body.as_str();
    let start = metadata_end(body);
    let title = if start == 0 {
        note.display_title().to_owned()
    } else if body[start..].trim().is_empty() {
        note.path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        NoteTitle::from_body(&body[start..]).as_str().to_owned()
    };
    let bare = title.trim_start_matches('#');
    if bare.len() < title.len() && bare.starts_with(' ') && !bare.trim().is_empty() {
        bare.trim().to_owned()
    } else {
        title
    }
}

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
        from = line.0;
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
    text.push_str(&plain(&rest[from..end]));
    if let Some((cut, _)) = text.char_indices().nth(EXCERPT_CHARS) {
        text.truncate(cut);
    }
    let found = find_needles(&text, needles);
    Excerpt { text, found }
}

/// Where the text under the metadata and title begins.
fn text_start(body: &str) -> usize {
    let mut at = metadata_end(body);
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

/// Markdown as running text.
fn plain(source: &str) -> String {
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
    for (at, ch) in text.char_indices().skip(2) {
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

    fn note(text: &str) -> Note {
        let folder = std::env::temp_dir().join(format!(
            "commonplace-present-{}-{}",
            std::process::id(),
            text.len()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("File name.md"), text).unwrap();
        let note = commonplace_core::store::load_folder(&folder)
            .unwrap()
            .store
            .notes()[0]
            .clone();
        std::fs::remove_dir_all(&folder).unwrap();
        note
    }

    #[test]
    fn titles_read_cleanly() {
        for (text, wanted) in [
            ("Plain\nbody", "Plain"),
            ("## Marked\nbody", "Marked"),
            ("#tagged first\n", "#tagged first"),
            ("Tags: a, b\n\nUnder it\n", "Under it"),
            ("Tags: a, b\n", "File name"),
            ("Title: Given\nTags: a\n\nOther\n", "Given"),
        ] {
            assert_eq!(title(&note(text)), wanted, "{text:?}");
        }
    }

    #[test]
    fn excerpts_drop_marks_and_join_lines() {
        let body = "Title\n\n**Bold** and [[a link]].\n\n- [ ] do\n- [x] done\n> said\n";
        assert_eq!(excerpt(body, &[]).text, "Bold and a link. do done said");
        assert_eq!(excerpt("Tags: x\n\nT\nafter", &[]).text, "after");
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
