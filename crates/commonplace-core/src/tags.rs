//! The tag store (spec row 64): a note's tags are its `Tags:`
//! metadata value (nvUltra's comma-separated convention) PLUS the
//! inline `#tags` found in the body text ([CP] superset), and the
//! indexes over them are derived structures, rebuilt from bodies
//! alone, never authoritative. No Finder-tag parity: the recorded
//! divergence (map §7 note 5).
//!
//! The inline grammar is pinned by Commonplace (nvUltra's exact
//! inline rule is undocumented): a `#` at a word boundary followed by
//! an alphanumeric, continuing with alphanumerics, hyphens, and
//! underscores, ending at the first other character. Code, link
//! targets, and bare numbers are left alone. The scan covers
//! the whole body including any metadata block - a `#word` inside a
//! metadata value counts, the same as nvUltra's literal-`#xyz` search
//! rule (row 57).

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::fold::fold;
use crate::metadata;
use crate::note::Note;

/// The byte ranges of the inline `#tags` in a body, the `#` included.
/// Code, link targets, and bare numbers ("issue #12") are not tags.
pub fn inline_tag_ranges(body: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut at = 0;
    for line in body.split_inclusive('\n') {
        let start = at;
        at += line.len();
        let text = line.trim_start();
        let mark = text.chars().next().filter(|mark| matches!(mark, '`' | '~'));
        let run = mark.map_or(0, |mark| text.chars().take_while(|&ch| ch == mark).count());
        match (fence, mark) {
            (Some((open, length)), Some(mark))
                if mark == open && run >= length && text[run..].trim().is_empty() =>
            {
                fence = None;
            }
            (None, Some(mark)) if run >= 3 => fence = Some((mark, run)),
            (None, _) => tags_in_line(line, start, &mut found),
            _ => {}
        }
    }
    found
}

fn tags_in_line(line: &str, base: usize, found: &mut Vec<Range<usize>>) {
    let mut before = ' ';
    // The run of text since the last space, to tell a URL.
    let mut word = 0;
    let mut at = 0;
    while let Some(ch) = line[at..].chars().next() {
        let rest = &line[at..];
        if ch == '`' {
            let run = rest.len() - rest.trim_start_matches('`').len();
            let ticks = &rest[..run];
            let close = rest[run..].match_indices(ticks).find(|(end, _)| {
                let end = run + end;
                !rest[..end].ends_with('`') && !rest[end + run..].starts_with('`')
            });
            at += close.map_or(run, |(end, _)| run + end + run);
            before = '`';
            continue;
        }
        if ch.is_whitespace() {
            word = at + ch.len_utf8();
        } else if ch == '#' && !before.is_alphanumeric() {
            let name = tag_length(&rest[1..]);
            let run = &line[word..at];
            let target = run.contains("://") || run.ends_with("](");
            let number = rest[1..1 + name].chars().all(|ch| ch.is_ascii_digit());
            if name > 0 && !target && !number {
                found.push(base + at..base + at + 1 + name);
                // A `#` right after a tag starts another.
                before = ' ';
                at += 1 + name;
                continue;
            }
        }
        before = ch;
        at += ch.len_utf8();
    }
}

/// The length of the tag name that opens `text`.
fn tag_length(text: &str) -> usize {
    if !text.starts_with(char::is_alphanumeric) {
        return 0;
    }
    text.find(|ch: char| !ch.is_alphanumeric() && ch != '-' && ch != '_')
        .unwrap_or(text.len())
}

/// The inline `#tags` in a body, in first-appearance order, each
/// still in its original case (matching folds later).
pub fn inline_tags(body: &str) -> Vec<String> {
    inline_tag_ranges(body)
        .into_iter()
        .map(|range| body[range.start + 1..range.end].to_owned())
        .collect()
}

/// One tag as a person typed it, without its leading `#`.
fn clean_tag(tag: &str) -> String {
    let tag = tag.trim().trim_start_matches('#');
    if tag.chars().all(|ch| ch == ',' || ch.is_whitespace()) {
        return String::new();
    }
    tag.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A body with tags added and removed. New tags go into the `Tags:`
/// metadata, which appears above the title when a note has none yet.
/// Removing an inline `#tag` drops its `#` and keeps the word, so the
/// sentence around it survives. Nothing else changes.
pub fn edit_tags(body: &str, add: &[String], remove: &[String]) -> String {
    let add: Vec<String> = add.iter().map(|tag| clean_tag(tag)).collect();
    let adding = |tag: &str| add.iter().any(|new| fold(new) == fold(tag));
    let removing = |tag: &str| {
        let named = |old: &String| fold(old) == fold(tag) || fold(&clean_tag(old)) == fold(tag);
        !adding(tag) && remove.iter().any(named)
    };

    let block = metadata::text_offset(body);
    let listed = metadata::parse_metadata(&body[..block]).metadata.tags();
    let mut text = String::with_capacity(body.len());
    let mut copied = block;
    let mut inline: Vec<String> = Vec::new();
    for range in inline_tag_ranges(body) {
        if range.start < block {
            continue;
        }
        let tag = &body[range.start + 1..range.end];
        if removing(tag) {
            text.push_str(&body[copied..range.start]);
            copied = range.start + 1;
        } else {
            inline.push(fold(tag));
        }
    }
    text.push_str(&body[copied..]);

    let mut tags: Vec<String> = listed
        .iter()
        .filter(|tag| !removing(tag))
        .cloned()
        .collect();
    for tag in add {
        let folded = fold(&tag);
        if !tag.is_empty() && !inline.contains(&folded) && tags.iter().all(|t| fold(t) != folded) {
            tags.push(tag);
        }
    }
    if tags == listed {
        return body[..block].to_owned() + &text;
    }
    write_tags(&body[..block], &tags, body) + &text
}

/// A tag as a value in a YAML list, quoted unless it is plainly text.
fn list_value(tag: &str) -> String {
    const WORDS: [&str; 9] = ["true", "false", "null", "yes", "no", "on", "off", "y", "n"];
    let plain = tag.starts_with(char::is_alphabetic)
        && tag
            .chars()
            .all(|ch| ch.is_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '/' | '.'))
        && !WORDS.contains(&tag.to_lowercase().as_str());
    if plain {
        tag.to_owned()
    } else {
        format!("\"{}\"", tag.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Parse an editable comma-separated tag list, including quoted commas.
pub fn parse_tag_list(text: &str) -> Vec<String> {
    metadata::split_list(text, ",")
        .into_iter()
        .filter(|tag| !tag.trim().is_empty())
        .collect()
}

/// Format tags for editing without losing the boundaries between them.
pub fn format_tag_list(tags: &[String]) -> String {
    tags.iter()
        .map(|tag| list_value(tag))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A metadata block with its `Tags:` value replaced.
fn write_tags(block: &str, tags: &[String], body: &str) -> String {
    let first = body.split_inclusive('\n').next().unwrap_or_default();
    let newline = if first.ends_with("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let comma = tags.iter().any(|tag| tag.contains(','));
    let value = if comma {
        format!("[{}]", format_tag_list(tags))
    } else {
        tags.join(", ")
    };
    if block.is_empty() {
        return format!("Tags: {value}{newline}{newline}");
    }
    let lines: Vec<&str> = block.split_inclusive('\n').collect();
    let bare = |line: &str| line.trim_end_matches(['\r', '\n']).to_owned();
    let is_key = |line: &str| {
        metadata::meta_line(&bare(line)).is_some_and(|(key, _)| fold(key.trim()) == "tags")
    };
    let is_end = |line: &str| {
        let line = bare(line);
        line.trim().is_empty() || metadata::is_fence(&line) || metadata::is_dot_fence(&line)
    };
    let fenced = metadata::is_fence(&bare(lines[0]));
    let end = (usize::from(fenced)..lines.len())
        .find(|&at| is_end(lines[at]))
        .unwrap_or(lines.len());
    let mut out: Vec<String> = lines.iter().map(|&line| line.to_owned()).collect();
    match lines[..end].iter().position(|line| is_key(line)) {
        Some(at) => {
            let next = (at + 1..end)
                .find(|&line| !metadata::continues_value(&bare(lines[line])))
                .unwrap_or(end);
            let (key, old) = lines[at].split_once(':').expect("a key line has a colon");
            // Only a list can hold a value with a comma in it.
            let line = if old.trim().starts_with('[') && !comma {
                format!("{key}: [{}]{newline}", format_tag_list(tags))
            } else {
                format!("{key}: {value}{newline}")
            };
            out.splice(at..next, (!tags.is_empty()).then_some(line));
            let keys = lines[..end].len() - usize::from(fenced) - (next - at);
            if tags.is_empty() && keys == 0 {
                return String::new();
            }
        }
        None => {
            if end > 0 && !lines[end - 1].ends_with('\n') {
                out[end - 1].push_str(newline);
            }
            out.insert(end, format!("Tags: {value}{newline}"));
        }
    }
    out.concat()
}

/// A note's full tag set: metadata `Tags:` first, then inline `#tags`
/// not already present (first occurrence keeps its case; comparison
/// folds). The `Tags:` metadata and inline `#tags` never double-count
/// the same folded tag.
pub fn note_tags(note: &Note) -> Vec<String> {
    let mut tags: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let metadata = metadata::parse_metadata(note.body.as_str());
    for tag in metadata
        .metadata
        .tags()
        .into_iter()
        .chain(inline_tags(note.body.as_str()))
    {
        if seen.insert(fold(&tag)) {
            tags.push(tag);
        }
    }
    tags
}

/// The derived tag index: folded tag name -> the arena indexes of
/// every note carrying it (by metadata or inline). Rebuilt from
/// scratch by [`TagIndex::build`]; discard and rebuild after any
/// mutation.
#[derive(Debug, Default, Clone)]
pub struct TagIndex {
    index: HashMap<String, Vec<usize>>,
    /// Each tag as its first note spells it.
    spelling: HashMap<String, String>,
}

impl TagIndex {
    pub fn build(notes: &[Note]) -> Self {
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        let mut spelling = HashMap::new();
        for (i, note) in notes.iter().enumerate() {
            let mut seen: Vec<String> = Vec::new();
            for tag in note_tags(note) {
                let folded = crate::fold::fold(&tag);
                if seen.contains(&folded) {
                    continue;
                }
                seen.push(folded.clone());
                spelling.entry(folded.clone()).or_insert(tag);
                index.entry(folded).or_default().push(i);
            }
        }
        TagIndex { index, spelling }
    }

    /// The arena indexes of notes carrying this tag (folded lookup;
    /// a leading `#` on the query is accepted and ignored, so search
    /// tokens work unmodified).
    pub fn notes_for(&self, tag: &str) -> &[usize] {
        let name = tag.strip_prefix('#').unwrap_or(tag);
        self.index
            .get(&crate::fold::fold(name))
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    /// The distinct folded tags in the index, sorted.
    pub fn tags(&self) -> Vec<&str> {
        let mut keys: Vec<&str> = self.index.keys().map(|k| k.as_str()).collect();
        keys.sort();
        keys
    }

    /// Every tag with how many notes carry it, in reading order.
    pub fn counts(&self) -> Vec<(&str, usize)> {
        self.tags()
            .into_iter()
            .map(|tag| (self.spelling[tag].as_str(), self.index[tag].len()))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.index.len()
    }

    pub fn is_empty(&self) -> bool {
        self.index.is_empty()
    }
}

impl crate::store::Store {
    /// The derived tag index over the loaded notes: rebuilt on every
    /// call (it is derived and safe to delete, invariant 1); rebuild
    /// after any mutation before relying on it.
    pub fn tag_index(&self) -> TagIndex {
        TagIndex::build(self.notes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comma_inside_one_tag_survives_reloading_the_note() {
        let body = edit_tags("A note\n", &["New York, NY".into()], &[]);
        assert_eq!(
            metadata::parse_metadata(&body).metadata.tags(),
            ["New York, NY"]
        );
    }
    use crate::note::{NoteBody, NoteTitle};
    use std::path::PathBuf;
    use std::time::SystemTime;

    fn note(title: &str, body: &str) -> Note {
        let title = NoteTitle::from_body(title);
        Note {
            path: PathBuf::from(format!("{}.md", title.as_str())),
            title_override: None,
            folded_title: crate::fold::fold(title.as_str()).into_boxed_str(),
            title,
            body: NoteBody::of(body),
            created: SystemTime::UNIX_EPOCH,
            mtime: SystemTime::UNIX_EPOCH,
            size: 0,
        }
    }

    // The inline grammar (row 64's pinned rule).

    #[test]
    fn simple_inline_tags() {
        assert_eq!(inline_tags("a #tag in text"), ["tag"]);
        assert_eq!(inline_tags("#alpha and #beta"), ["alpha", "beta"]);
    }

    #[test]
    fn hash_needs_a_word_boundary() {
        // mid-word # is not a tag
        assert_eq!(inline_tags("abc#def is not"), Vec::<String>::new());
        // punctuation before is a boundary
        assert_eq!(inline_tags("(#tagged) here"), ["tagged"]);
        assert_eq!(inline_tags("start-of-line\n#next"), ["next"]);
    }

    #[test]
    fn trailing_punctuation_terminates() {
        assert_eq!(inline_tags("the #tag."), ["tag"]);
        assert_eq!(inline_tags("#tag, #other"), ["tag", "other"]);
    }

    #[test]
    fn hyphens_and_underscores_continue_but_must_not_start() {
        assert_eq!(inline_tags("#deep-space-nine"), ["deep-space-nine"]);
        assert_eq!(inline_tags("#my_tag"), ["my_tag"]);
        // a tag cannot START with a hyphen or underscore
        assert_eq!(inline_tags("#-not-a-tag"), Vec::<String>::new());
        assert_eq!(inline_tags("#_also-not"), Vec::<String>::new());
    }

    #[test]
    fn unicode_tags() {
        assert_eq!(inline_tags("café #café time"), ["café"]);
    }

    #[test]
    fn code_links_and_numbers_hold_no_tags() {
        for body in [
            "see https://example.org/page#section",
            "[up](#top)",
            "issue #12",
            "run `make #all` or ``a ` #b``",
            "```\n#include <x>\n```\n",
            "~~~sh\n```\n#one\n~~~",
        ] {
            assert_eq!(inline_tags(body), Vec::<String>::new(), "{body:?}");
        }
        assert_eq!(
            inline_tags("```\nx\n```\n#after #2026-plans `odd #tick"),
            ["after", "2026-plans", "tick"]
        );
    }

    #[test]
    fn yaml_tag_lists_read_like_comma_lists() {
        for text in [
            "---\ntags: [one, \"two words\"]\n---\nT",
            "---\ntags:\n  - one\n  - two words\n---\nT",
            "tags: #one, two words\n\nT",
        ] {
            assert_eq!(
                note_tags(&note("t", text)),
                ["one", "two words"],
                "{text:?}"
            );
        }
    }

    #[test]
    fn editing_tags_changes_only_tags() {
        let edit = |body: &str, add: &[&str], remove: &[&str]| {
            let own = |tags: &[&str]| tags.iter().map(|&tag| tag.to_owned()).collect::<Vec<_>>();
            edit_tags(body, &own(add), &own(remove))
        };
        for (body, add, remove, wanted) in [
            // A plain note gains a block above its title.
            (
                "T\nbody",
                &["a", " #b  c "][..],
                &[][..],
                "Tags: a, b c\n\nT\nbody",
            ),
            ("T\r\nbody", &["a"], &[], "Tags: a\r\n\r\nT\r\nbody"),
            (
                "Book: Dune\nagain",
                &["sf"],
                &[],
                "Tags: sf\n\nBook: Dune\nagain",
            ),
            ("", &["a"], &[], "Tags: a\n\n"),
            // An existing block keeps its shape.
            ("Tags: a\n\nT", &["b", "A"], &[], "Tags: a, b\n\nT"),
            ("Title: X\n\nT", &["b"], &[], "Title: X\nTags: b\n\nT"),
            ("Title: X", &["b"], &[], "Title: X\nTags: b\n"),
            (
                "---\nTitle: X\n---\nT",
                &["b"],
                &[],
                "---\nTitle: X\nTags: b\n---\nT",
            ),
            (
                "---\ntags: [a, b]\nmood: x\n---\nT",
                &["c"],
                &["a"],
                "---\ntags: [b, c]\nmood: x\n---\nT",
            ),
            (
                "---\ntags:\n  - a\n  - b\nmood: x\n---\nT",
                &[],
                &["a"],
                "---\ntags: b\nmood: x\n---\nT",
            ),
            // The last tag takes its line, and an empty block, along.
            ("Tags: a\n\nT", &[], &["A"], "T"),
            ("---\ntags: a\n---\nT", &[], &["a"], "T"),
            ("Title: X\nTags: a\n\nT", &[], &["a"], "Title: X\n\nT"),
            // An inline tag counts as present, and leaves its word.
            ("T\n#a day", &["a"], &[], "T\n#a day"),
            (
                "T\na #Day, a #daylight",
                &[],
                &["day"],
                "T\na Day, a #daylight",
            ),
            ("T\n`#a` #a", &[], &["a"], "T\n`#a` a"),
            ("T", &["", " , "], &["none"], "T"),
        ] {
            assert_eq!(
                edit(body, add, remove),
                wanted,
                "{body:?} +{add:?} -{remove:?}"
            );
        }
    }

    #[test]
    fn counts_keep_the_first_spelling() {
        let notes = [note("a", "#Garden"), note("b", "#garden #art")];
        let index = TagIndex::build(&notes);
        assert_eq!(index.counts(), [("art", 1), ("Garden", 2)]);
    }

    #[test]
    fn the_metadata_tags_key_is_comma_separated() {
        let n = note("t", "tags: startrek, tng\n\nbody");
        assert_eq!(note_tags(&n), ["startrek", "tng"]);
    }

    #[test]
    fn metadata_and_inline_dedup_folded() {
        let n = note("t", "tags: startrek\n\n#STARTREK appears again");
        assert_eq!(note_tags(&n), ["startrek"]);
    }

    #[test]
    fn inline_tags_from_the_metadata_block_count() {
        // The scan covers the whole body: a #word inside a metadata
        // value counts (documented pin in the module header).
        let n = note("t", "Title: my #weird note\n\nbody");
        assert_eq!(note_tags(&n), ["weird"]);
    }

    #[test]
    fn tag_index_maps_folded_tags_to_notes() {
        let notes = vec![
            note("First", "about #startrek"),
            note("Second", "tags: TNG\n\nbody"),
            note("Third", "#startrek and #tng"),
            note("Fourth", "no tags at all"),
        ];
        let index = TagIndex::build(&notes);
        assert_eq!(index.tags(), ["startrek", "tng"]);
        assert_eq!(index.notes_for("startrek"), [0, 2]);
        assert_eq!(index.notes_for("TNG"), [1, 2]);
        // Folded lookup: case-insensitive.
        assert_eq!(index.notes_for("#Startrek"), [0, 2]);
        assert_eq!(index.notes_for("nonexistent"), &[] as &[usize]);
    }

    #[test]
    fn store_builds_the_index() {
        let dir = std::env::temp_dir().join(format!(
            "commonplace-tags-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "First\nabout #startrek\n").unwrap();
        std::fs::write(dir.join("b.md"), "Second\n#startrek again\n").unwrap();
        let store = crate::store::load_folder(&dir).unwrap().store;
        let index = store.tag_index();
        assert_eq!(index.notes_for("STARTREK"), [0, 1]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One value in a YAML list stays one value (#25).
    #[test]
    fn quoted_list_tags_survive_an_edit() {
        let names = |body: &str| metadata::parse_metadata(body).metadata.tags();
        let add = |body: &str, tag: &str| edit_tags(body, &[tag.into()], &[]);
        let trip =
            "---\nTitle: Trip\nTags: [\"New York, NY\", travel]\nMood: x, \"y\"\n---\nbody\n";
        assert_eq!(names(trip), ["New York, NY", "travel"]);

        let more = add(trip, "museum");
        assert_eq!(names(&more), ["New York, NY", "travel", "museum"]);
        assert_eq!(
            more,
            trip.replace("travel]", "travel, museum]"),
            "nothing else changes"
        );
        let less = edit_tags(&more, &[], &["travel".into()]);
        assert_eq!(names(&less), ["New York, NY", "museum"]);
        let gone = edit_tags(&less, &[], &["New York, NY".into()]);
        assert_eq!(names(&gone), ["museum"]);

        // The other spellings, and values that YAML would read as
        // something other than text.
        let single = "---\ntags: ['it''s, fine', \"2024\", \"a \\\"b\\\"\"]\n---\n\nx";
        assert_eq!(names(single), ["it's, fine", "2024", "a \"b\""]);
        let kept = add(single, "z");
        assert_eq!(names(&kept), ["it's, fine", "2024", "a \"b\"", "z"]);
        assert!(kept.contains("\"2024\""), "{kept}");
        let dashed = "---\ntags:\n  - \"Paris, TX\"\n  - food\n---\n\nx";
        assert_eq!(names(dashed), ["Paris, TX", "food"]);
        assert_eq!(names(&add(dashed, "z")), ["Paris, TX", "food", "z"]);

        // Plain MultiMarkdown lists read and write as before.
        assert_eq!(add("Tags: a, b\n\nx", "c"), "Tags: a, b, c\n\nx");
    }
}
