//! What a note past 300 × 1024 characters gives up, in one place
//! (spec rows 37 to 39, roadmap Phase 20). One character less and all
//! of it works.

use std::path::Path;
use std::time::Duration;

use crate::markdown::{self, NOTE_LIMIT};
use crate::{preview_model, styles};

/// A note of exactly this many characters, two bytes for most of them,
/// ending in `tail`.
fn note(characters: usize, tail: &str) -> String {
    let filler = characters - "Title\n".len() - tail.chars().count();
    let mut text = String::from("Title\n");
    text.extend(std::iter::repeat_n('é', filler));
    text.push_str(tail);
    assert_eq!(text.chars().count(), characters);
    text
}

#[test]
fn the_limit_is_exact_and_everything_heavy_stops_at_it() {
    for (characters, works) in [(NOTE_LIMIT, true), (NOTE_LIMIT + 1, false)] {
        let end = |text: &str| text.len()..text.len();

        let text = note(characters, "\n**bold**\n");
        assert_eq!(!styles::scan(&text).spans.is_empty(), works, "styles");
        assert_eq!(markdown::word_count(&text).is_some(), works, "word count");

        let text = note(characters, "\n```rust");
        assert_eq!(markdown::newline(&text, end(&text)).is_some(), works);
        let text = note(characters, "\n1. a\n5. b");
        assert_eq!(markdown::renumber(&text, text.len()).is_some(), works);
        let text = note(characters, "\n- [ ] a");
        assert_eq!(markdown::task_at(&text, text.len(), false).is_some(), works);
        let text = note(characters, "\n[[Link");
        let inside = format!("{}]]", &text[..text.len() - 2]);
        let caret = inside.len() - 3;
        assert_eq!(markdown::wiki_at(&inside, caret).is_some(), works);

        // The preview shows a window on the note instead of all of it.
        let text = note(characters, "\n\nthe end\n");
        let shown = |full| preview_model::render(&text, 0, "Title", &[], Path::new("/"), full);
        assert_eq!(shown(false).markup.contains("Later lines omitted"), !works);
        assert!(shown(true).markup.contains("the end"), "exports are whole");
        let pause = if works { 50 } else { 600 };
        assert_eq!(
            preview_model::pause(characters),
            Duration::from_millis(pause)
        );
    }
}
