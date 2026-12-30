//! Wiki links, transclusions, and the link index (spec row 65; the
//! scanner ports `AttributedPlainText.m:250-304` rule for rule).
//!
//! Extraction: scan `[[` ... `]]` pairs left to right. The interior
//! may not START with a guard character (the scan resumes right after
//! the `[[`, so inner invalid `[[`s are still found); a newline inside
//! kills the block (the scan resumes after the newline); the interior
//! may not END with a guard character; and the ObjC heuristic rejects
//! blocks whose inner brackets look unbalanced (a `]` at or before the
//! first `[`). The guard set is `[`, `]`, whitespace, and control or
//! illegal characters (`AttributedPlainText.m:240-246`).
//!
//! Upstream stored a link as a `nvalt://find/<title>` SEARCH url: a
//! link resolves through the search engine and never creates a note.
//! Commonplace keeps that search semantics and adds the recorded [CP]
//! improvement (rows 25/65): a rename rewrites only links that can
//! follow the same note unambiguously. `{{transclusion}}` is
//! recognized with cycle detection; expansion is Phase 6/15.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::fold::fold;
use crate::note::Note;

/// One extracted `[[link]]`: the interior text plus its UTF-8 byte span in
/// the body (start inclusive, end exclusive).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WikiLink {
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The interior guard set: brackets, whitespace, control and illegal
/// characters (`antiInteriorSet`, `AttributedPlainText.m:240-246`;
/// `is_whitespace` covers the Unicode whitespace set the guard
/// rejects).
fn is_guard(c: char) -> bool {
    matches!(c, '[' | ']') || c.is_whitespace() || c.is_control()
}

/// The ObjC heuristic (`_StringWithRangeIsProbablyObjC`,
/// `AttributedPlainText.m:291-304`): assuming the range is
/// bookended with matching double brackets, does it contain an
/// unbalanced inner bracket? A `]` strictly after the first `[`
/// looks balanced (accept); otherwise reject.
fn looks_like_objc(interior: &str) -> bool {
    let first_right = interior.find(']');
    let first_left = interior.find('[');
    match (first_right, first_left) {
        // No brackets of either variety: not ObjC (upstream returns
        // NO here first).
        (None, None) => false,
        // Both a left and a right, with the right after the left:
        // balanced-looking, not ObjC.
        (Some(r), Some(l)) => r <= l,
        // A dangling bracket of either kind: ObjC.
        _ => true,
    }
}

/// Extract the wiki links of a body, in document order.
pub fn wiki_links(body: &str) -> Vec<WikiLink> {
    let mut links = Vec::new();
    let mut scan = 0usize;
    while let Some(open_rel) = body[scan..].find("[[") {
        let open = scan + open_rel;
        let interior_start = open + 2;
        let Some(end_rel) = body[interior_start..].find("]]") else {
            break;
        };
        let interior_end = interior_start + end_rel;
        let interior = &body[interior_start..interior_end];

        // First-char guard: resume right after the `[[` so inner
        // invalid `[[`s are still scanned.
        if interior.starts_with(is_guard) {
            scan = interior_start;
            continue;
        }
        // Newline trap: resume after the newline, not after the
        // `]]`. Upstream's newlineCharacterSet covers CR, NEL, and
        // the Unicode line/paragraph separators too.
        if let Some((nl_rel, nl_char)) = interior
            .char_indices()
            .find(|(_, c)| matches!(*c, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'))
        {
            scan = interior_start + nl_rel + nl_char.len_utf8();
            continue;
        }
        // Last-char guard or ObjC shape: no link here, but the scan
        // continues after the `]]`.
        let last_ok = interior
            .chars()
            .next_back()
            .map(|c| !is_guard(c))
            .unwrap_or(false);
        if last_ok && !looks_like_objc(interior) {
            links.push(WikiLink {
                start: interior_start,
                end: interior_end,
                text: interior.to_owned(),
            });
        }
        scan = interior_end + 2;
    }
    links
}

/// The `{{transclusion}}` targets in a body, in document order.
/// Grammar pinned simply (row 65): a non-empty interior with no
/// braces and no newline.
pub fn transclusions(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut scan = 0;
    while let Some((span, name)) = next_transclusion(body, scan) {
        out.push(name.to_owned());
        scan = span.end;
    }
    out
}

/// The first well-formed `{{name}}` at or after `scan`. Braces left
/// open at the end of a line are text, like the line itself.
pub(crate) fn next_transclusion(
    body: &str,
    mut scan: usize,
) -> Option<(std::ops::Range<usize>, &str)> {
    loop {
        let open = scan + body[scan..].find("{{")?;
        let start = open + 2;
        let line_end = body[start..].find('\n').map_or(body.len(), |at| start + at);
        let Some(length) = body[start..line_end].find("}}") else {
            scan = line_end;
            continue;
        };
        let end = start + length + 2;
        let name = body[start..start + length].trim();
        if !name.is_empty() && !name.contains(['{', '}']) {
            return Some((open..end, name));
        }
        scan = end;
    }
}

/// Replace an already selected folded label within a body. This
/// text-only helper has no knowledge of note identity or ambiguity.
pub fn rewrite_links_for_rename(body: &str, old_folded: &str, new_title: &str) -> Option<String> {
    rewrite_matching_links(body, new_title, |label| fold(label) == old_folded)
}

pub(crate) fn rewrite_matching_links(
    body: &str,
    new_title: &str,
    matches: impl Fn(&str) -> bool,
) -> Option<String> {
    let mut out = String::with_capacity(body.len());
    let mut cursor = 0usize;
    for link in wiki_links(body) {
        if matches(&link.text) {
            out.push_str(&body[cursor..link.start]);
            out.push_str(new_title);
            cursor = link.end;
        }
    }
    if cursor == 0 {
        return None;
    }
    out.push_str(&body[cursor..]);
    Some(out)
}

/// Exact candidates in the note arena used to build a [`LinkTargets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkTarget<'a> {
    Missing,
    Unique(usize),
    Ambiguous(&'a [usize]),
}

/// Folded display titles and filename stems for one snapshot of the
/// note arena. Each path can count only once for a given label.
#[derive(Debug, Default, Clone)]
pub struct LinkTargets {
    candidates: HashMap<String, Vec<usize>>,
}

impl LinkTargets {
    pub fn build(notes: &[Note]) -> Self {
        let mut candidates: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, note) in notes.iter().enumerate() {
            let title = note.folded_title.as_ref();
            candidates.entry(title.to_owned()).or_default().push(index);
            if let Some(stem) = note.path.file_stem() {
                let stem = fold(&stem.to_string_lossy());
                if stem != title {
                    candidates.entry(stem).or_default().push(index);
                }
            }
        }
        // A conflict copy keeps its note's title. Links go on meaning
        // the note while there is one.
        let copies: Vec<bool> = notes
            .iter()
            .map(|note| crate::note::is_conflict_copy(&note.path))
            .collect();
        if copies.contains(&true) {
            for indexes in candidates.values_mut() {
                if indexes.iter().any(|&index| !copies[index]) {
                    indexes.retain(|&index| !copies[index]);
                }
            }
        }
        Self { candidates }
    }

    /// Report every exact candidate, even when one matches by title
    /// and another matches by stem. Search still uses its own ranking.
    pub fn resolve(&self, label: &str) -> LinkTarget<'_> {
        let found = self.resolve_folded(&fold(label));
        // Links written before titles dropped their heading marks.
        match crate::note::heading_marks(label) {
            marks if marks > 0 && found == LinkTarget::Missing => {
                self.resolve_folded(&fold(&label[marks..]))
            }
            _ => found,
        }
    }

    fn resolve_folded(&self, label: &str) -> LinkTarget<'_> {
        match self.candidates.get(label).map(Vec::as_slice).unwrap_or(&[]) {
            [] => LinkTarget::Missing,
            [index] => LinkTarget::Unique(*index),
            indexes => LinkTarget::Ambiguous(indexes),
        }
    }

    pub(crate) fn transclusion_target<'n>(
        &self,
        notes: &'n [Note],
        label: &str,
    ) -> Option<&'n Note> {
        let LinkTarget::Unique(index) = self.resolve_transclusion(notes, label) else {
            return None;
        };
        Some(&notes[index])
    }

    fn resolve_transclusion(&self, notes: &[Note], label: &str) -> LinkTarget<'_> {
        let folded = fold(label);
        match self.resolve_folded(&folded) {
            // A stem can disqualify a title match, but a stem alone cannot embed a note.
            LinkTarget::Unique(index) if notes[index].folded_title.as_ref() != folded => {
                LinkTarget::Missing
            }
            target => target,
        }
    }
}

/// Source arena indexes for links into one target note. A source can
/// appear in both lists when its body uses different labels.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Backlinks<'a> {
    pub definite: &'a [usize],
    pub candidates: &'a [usize],
}

#[derive(Debug, Default, Clone)]
struct InboundLinks {
    definite: Vec<usize>,
    candidates: Vec<usize>,
}

/// The derived backlink index over one snapshot of the note arena.
#[derive(Debug, Default, Clone)]
pub struct LinkIndex {
    targets: LinkTargets,
    inbound: Vec<InboundLinks>,
}

impl LinkIndex {
    pub fn build(notes: &[Note]) -> Self {
        let targets = LinkTargets::build(notes);
        let mut inbound = vec![InboundLinks::default(); notes.len()];
        for (source, note) in notes.iter().enumerate() {
            for link in wiki_links(note.body.as_str()) {
                match targets.resolve(&link.text) {
                    LinkTarget::Unique(target) => {
                        record_source(&mut inbound[target].definite, source)
                    }
                    LinkTarget::Ambiguous(candidates) => {
                        for &target in candidates {
                            record_source(&mut inbound[target].candidates, source);
                        }
                    }
                    LinkTarget::Missing => {}
                }
            }
        }
        Self { targets, inbound }
    }

    /// Definite backlinks to a uniquely resolved title. Missing and
    /// ambiguous titles return an empty slice. Query by arena index
    /// for both definite backlinks and candidate backlinks.
    pub fn backlinks_to(&self, display_title: &str) -> &[usize] {
        match self.targets.resolve(display_title) {
            LinkTarget::Unique(target) => self.backlinks_for(target).definite,
            _ => &[],
        }
    }

    pub fn backlinks_for(&self, target: usize) -> Backlinks<'_> {
        self.inbound
            .get(target)
            .map_or_else(Backlinks::default, |links| Backlinks {
                definite: &links.definite,
                candidates: &links.candidates,
            })
    }
}

/// Reference syntax used by the note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReferenceKind {
    WikiLink,
    Transclusion,
}

/// One occurrence in the note arena supplied to [`LinkDiagnostics`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reference<'a> {
    pub source: usize,
    pub kind: ReferenceKind,
    pub label: &'a str,
    pub target: LinkTarget<'a>,
}

impl Reference<'_> {
    pub fn is_self_link(&self) -> bool {
        self.target == LinkTarget::Unique(self.source)
    }
}

/// Offline reports over a notebook snapshot. Building this uses the
/// same target table as the editor. Bodies are scanned on demand.
pub struct LinkDiagnostics<'a> {
    notes: &'a [Note],
    targets: LinkTargets,
}

impl<'a> LinkDiagnostics<'a> {
    pub fn new(notes: &'a [Note]) -> Self {
        Self {
            notes,
            targets: LinkTargets::build(notes),
        }
    }

    /// Resolve an exact title or filename stem in this notebook.
    pub fn resolve(&self, title: &str) -> LinkTarget<'_> {
        self.targets.resolve(title)
    }

    pub fn references(&self) -> impl Iterator<Item = Reference<'_>> {
        (0..self.notes.len()).flat_map(|source| self.from_note(source))
    }

    pub fn broken(&self) -> impl Iterator<Item = Reference<'_>> {
        self.references()
            .filter(|reference| reference.target == LinkTarget::Missing)
    }

    pub fn ambiguous(&self) -> impl Iterator<Item = Reference<'_>> {
        self.references()
            .filter(|reference| matches!(reference.target, LinkTarget::Ambiguous(_)))
    }

    pub fn from_note(&self, source: usize) -> impl Iterator<Item = Reference<'_>> {
        self.notes
            .get(source)
            .into_iter()
            .flat_map(move |note| reference_spans(note.body.as_str()))
            .map(move |(_, kind, label)| {
                let target = match kind {
                    ReferenceKind::WikiLink => self.resolve(label),
                    ReferenceKind::Transclusion => {
                        self.targets.resolve_transclusion(self.notes, label)
                    }
                };
                Reference {
                    source,
                    kind,
                    label,
                    target,
                }
            })
    }

    /// Definite and possible references to one note.
    pub fn backlinks(&self, target: usize) -> impl Iterator<Item = Reference<'_>> {
        self.references()
            .filter(move |reference| match reference.target {
                LinkTarget::Missing => false,
                LinkTarget::Unique(index) => index == target,
                LinkTarget::Ambiguous(indexes) => indexes.contains(&target),
            })
    }

    /// Notes with no definite reference from another note.
    pub fn orphans(&self) -> impl Iterator<Item = usize> + '_ {
        let mut linked = vec![false; self.notes.len()];
        for reference in self.references() {
            if let LinkTarget::Unique(target) = reference.target
                && !reference.is_self_link()
            {
                linked[target] = true;
            }
        }
        linked
            .into_iter()
            .enumerate()
            .filter_map(|(index, linked)| (!linked).then_some(index))
    }

    /// Notes containing the target's whole title outside wiki links
    /// and transclusions. Each note is returned at most once.
    pub fn unlinked_mentions(&self, target: usize) -> impl Iterator<Item = usize> + '_ {
        let title = self
            .notes
            .get(target)
            .map(|note| note.folded_title.as_ref());
        self.notes
            .iter()
            .enumerate()
            .filter_map(move |(index, note)| {
                let title = title.filter(|title| !title.is_empty() && target != index)?;
                mentions_outside_references(note.body.as_str(), title).then_some(index)
            })
    }
}

fn reference_spans(body: &str) -> Vec<(std::ops::Range<usize>, ReferenceKind, &str)> {
    let mut references: Vec<_> = wiki_links(body)
        .into_iter()
        .map(|link| {
            (
                link.start - 2..link.end + 2,
                ReferenceKind::WikiLink,
                &body[link.start..link.end],
            )
        })
        .collect();
    let mut scan = 0;
    while let Some((span, name)) = next_transclusion(body, scan) {
        scan = span.end;
        references.push((span, ReferenceKind::Transclusion, name));
    }
    references.sort_by_key(|(span, _, _)| span.start);
    references
}

fn mentions_outside_references(body: &str, title: &str) -> bool {
    let mut start = 0;
    for (span, _, _) in reference_spans(body) {
        if span.start > start && mentions_title(&body[start..span.start], title) {
            return true;
        }
        start = start.max(span.end);
    }
    mentions_title(&body[start..], title)
}

fn mentions_title(text: &str, title: &str) -> bool {
    let text = fold(text);
    let in_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut scan = 0;
    while let Some(offset) = text[scan..].find(title) {
        let start = scan + offset;
        let end = start + title.len();
        if !text[..start].chars().next_back().is_some_and(in_word)
            && !text[end..].chars().next().is_some_and(in_word)
        {
            return true;
        }
        // A rejected occurrence can overlap a whole-title match.
        scan = start + title.chars().next().expect("nonempty title").len_utf8();
    }
    false
}

fn record_source(sources: &mut Vec<usize>, source: usize) {
    if sources.last() != Some(&source) {
        sources.push(source);
    }
}

impl crate::store::Store {
    /// The derived link index over the loaded notes; rebuilt per call
    /// and after any mutation (derived and safe to delete).
    pub fn link_index(&self) -> LinkIndex {
        LinkIndex::build(self.notes())
    }

    /// Follow `{{transclusions}}` from a note and detect a cycle.
    /// `Some(cycle)` returns the walk including the repeated path;
    /// `None` means the graph of uniquely resolved transclusions is
    /// acyclic. Missing or ambiguous targets end their branch.
    pub fn transclusion_cycle_from(&self, path: &Path) -> Option<Vec<PathBuf>> {
        let start = self.find_by_path(path)?;
        let mut stack: Vec<PathBuf> = vec![start.path.clone()];
        let mut visited: Vec<PathBuf> = vec![start.path.clone()];
        self.walk_transclusions(&LinkTargets::build(self.notes()), &mut stack, &mut visited)
    }

    fn walk_transclusions(
        &self,
        targets: &LinkTargets,
        stack: &mut Vec<PathBuf>,
        visited: &mut Vec<PathBuf>,
    ) -> Option<Vec<PathBuf>> {
        let current = stack.last()?;
        let note = self.find_by_path(current)?;
        for target in transclusions(note.body.as_str()) {
            // An unresolvable target ends ITS BRANCH only, never the
            // walk: a missing sibling must not hide a real cycle
            // behind it.
            let Some(target_note) = targets.transclusion_target(self.notes(), &target) else {
                continue;
            };
            let target_path = &target_note.path;
            if stack.contains(target_path) {
                // A cycle: the stack plus the repeated path.
                let mut cycle = stack.clone();
                cycle.push(target_path.clone());
                return Some(cycle);
            }
            if visited.contains(target_path) {
                // Already fully walked without a cycle.
                continue;
            }
            visited.push(target_path.clone());
            stack.push(target_path.clone());
            if let Some(cycle) = self.walk_transclusions(targets, stack, visited) {
                return Some(cycle);
            }
            stack.pop();
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(path: &str, body: &str) -> Note {
        let title = crate::note::NoteTitle::from_body(body);
        Note {
            path: PathBuf::from(path),
            folded_title: fold(title.as_str()).into_boxed_str(),
            title,
            title_override: None,
            body: crate::note::NoteBody::of(body),
            created: std::time::UNIX_EPOCH,
            mtime: std::time::UNIX_EPOCH,
            size: body.len() as u64,
        }
    }

    #[test]
    fn diagnostics_use_wiki_and_transclusion_resolution_in_document_order() {
        let notes = [
            note(
                "Source.md",
                "Source\n{{Missing}} [[Missing]] [[same]] {{same}} [[Stem]] {{Stem}} [[Source]]",
            ),
            note("One.md", "Same"),
            note("Two.md", "Same"),
            note("Stem.md", "Actual title"),
        ];
        let diagnostics = LinkDiagnostics::new(&notes);
        let broken: Vec<_> = diagnostics.broken().map(|r| (r.kind, r.label)).collect();
        assert_eq!(
            broken,
            [
                (ReferenceKind::Transclusion, "Missing"),
                (ReferenceKind::WikiLink, "Missing"),
                (ReferenceKind::Transclusion, "Stem"),
            ]
        );
        let ambiguous: Vec<_> = diagnostics
            .ambiguous()
            .map(|r| (r.kind, r.target))
            .collect();
        assert_eq!(
            ambiguous,
            [
                (ReferenceKind::WikiLink, LinkTarget::Ambiguous(&[1, 2])),
                (ReferenceKind::Transclusion, LinkTarget::Ambiguous(&[1, 2])),
            ]
        );
        assert_eq!(diagnostics.backlinks(1).count(), 2);
        assert_eq!(diagnostics.backlinks(3).count(), 1);
        assert!(diagnostics.from_note(0).last().unwrap().is_self_link());
        assert_eq!(diagnostics.orphans().collect::<Vec<_>>(), [0, 1, 2]);
    }

    #[test]
    fn mentions_skip_reference_spans_and_require_a_whole_title_in_other_notes() {
        let notes = [
            note("target.md", "Café Notes\nCafé Notes mentions itself"),
            note("linked.md", "Linked\n[[cafe notes]] and {{CAFÉ NOTES}}"),
            note(
                "embedded.md",
                "Embedded\nBefore Cafe Notes, plus [[Café Notes]].",
            ),
            note(
                "compound.md",
                "Compound\nCafé Notebook, not_Cafe Notes or Café Notes2",
            ),
        ];
        let diagnostics = LinkDiagnostics::new(&notes);
        assert_eq!(diagnostics.unlinked_mentions(0).collect::<Vec<_>>(), [2]);
        assert!(diagnostics.unlinked_mentions(999).next().is_none());
        assert!(mentions_title("Xaba aba aba", "aba aba"));
    }

    // Scanner goldens: contract section 3B, rule for rule.

    #[test]
    fn simple_pairs_extract() {
        let links = wiki_links("see [[Target Note]] here");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].text, "Target Note");
    }

    #[test]
    fn two_links_extract_in_order() {
        let links = wiki_links("[[a]] then [[b]]");
        assert_eq!(
            links.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["a", "b"]
        );
    }

    #[test]
    fn first_char_guard_rejects_and_rescans_after_the_brackets() {
        // The interior starts with whitespace: rejected; the inner
        // "[[real]]" (after the whitespace) is still found because the
        // scan resumes after the "[[".
        let links = wiki_links("[[ real]] and [[real]]");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].text, "real");
    }

    #[test]
    fn last_char_guard_rejects_but_the_scan_passes_the_brackets() {
        let links = wiki_links("[[real ]] plus [[ok]]");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].text, "ok");
    }

    #[test]
    fn interior_brackets_are_allowed_when_balanced() {
        let links = wiki_links("[[a [b] c]]");
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].text, "a [b] c");
    }

    #[test]
    fn newline_kills_the_link() {
        let links = wiki_links("[[multi\nline]]");
        assert_eq!(links, &[]);
    }

    #[test]
    fn objc_blocks_are_excluded() {
        // The heuristic's shape: an unbalanced inner bracket rejects
        // the whole span (the upstream comment admits the compound
        // case still slips through; that limitation ports too).
        let links = wiki_links("[[Class alloc] init] and [[real link]]");
        assert_eq!(links, &[]);
    }

    #[test]
    fn unterminated_pairs_extract_nothing() {
        assert_eq!(wiki_links("[[no closer here"), &[]);
    }

    #[test]
    fn char_spans_are_exact() {
        let body = "before [[mid]] after";
        let links = wiki_links(body);
        assert_eq!(links[0].text, "mid");
        assert_eq!(&body[links[0].start..links[0].end], "mid");
    }

    // Transclusion grammar.

    #[test]
    fn transclusions_extract() {
        assert_eq!(
            transclusions("lead {{Embedded}} and {{Other}} tail"),
            ["Embedded", "Other"]
        );
    }

    #[test]
    fn transclusion_guards() {
        // empty, nested-brace, and newline interiors are not targets
        assert_eq!(
            transclusions("{{}} {{a{{b}} {{a\nb}}"),
            Vec::<String>::new()
        );
    }

    // The rename rewrite (row 65's [CP] improvement).

    #[test]
    fn rewrite_matches_folded_and_preserves_the_rest() {
        let body = "see [[Old Title]] and [[old title]] but [[Unrelated]] stays";
        let rewritten = rewrite_links_for_rename(body, &fold("Old Title"), "New Title").unwrap();
        assert_eq!(
            rewritten,
            "see [[New Title]] and [[New Title]] but [[Unrelated]] stays"
        );
    }

    #[test]
    fn no_matching_links_means_no_rewrite() {
        assert_eq!(
            rewrite_links_for_rename("[[Other]] only", &fold("Old Title"), "New Title"),
            None
        );
    }

    #[test]
    fn folded_matching_across_accents() {
        let body = "link [[Café Notes]] here";
        let rewritten = rewrite_links_for_rename(body, &fold("Cafe Notes"), "New Name").unwrap();
        assert_eq!(rewritten, "link [[New Name]] here");
    }

    /// A line break anywhere in the braces keeps them literal, and one
    /// left open does not swallow the next line's (#23).
    #[test]
    fn transclusions_stay_on_one_line() {
        for body in ["{{\nA}}", "{{A\n}}", "{{A\nB}}", "{{\r\nA}}", "{{A"] {
            assert!(transclusions(body).is_empty(), "{body:?}");
            let same = crate::render::expand_transclusions(body, &|_| Some("no".into()));
            assert_eq!(same, body);
        }
        let body = "{{\nopen {{ A }} and {{x{y}} {{B}}";
        assert_eq!(transclusions(body), ["A", "B"]);
        assert_eq!(
            crate::render::expand_transclusions(body, &|name| Some(format!("<{name}>"))),
            "{{\nopen <A> and {{x{y}} <B>"
        );
    }
}
