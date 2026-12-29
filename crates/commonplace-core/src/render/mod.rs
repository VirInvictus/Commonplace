//! The render boundary (spec row 66): Markdown-to-HTML is a trait here,
//! dependency-free, and the frontend crates wire comrak behind it. The
//! pre-render [CP] pipeline also lives here: transclusion expansion
//! (row 67) before any renderer sees the body, and the preview-prep
//! detection pass in [`preview`] (row 68) over the rendered HTML.

pub mod preview;

use crate::links::LinkTargets;
use crate::note::Note;

/// The store-backed transclusion resolver shared by renderers and
/// export. Reuse it to expand several notes from the same snapshot.
pub struct NoteTransclusions<'a> {
    notes: &'a [Note],
    targets: LinkTargets,
}

impl<'a> NoteTransclusions<'a> {
    pub fn new(notes: &'a [Note]) -> Self {
        Self {
            notes,
            targets: LinkTargets::build(notes),
        }
    }

    pub fn expand(&self, note: &Note) -> String {
        self.expand_body(note.body.as_str(), Some(note.display_title()))
    }

    pub fn expand_body(&self, body: &str, root_title: Option<&str>) -> String {
        self.expand_part(body, root_title, &mut ExpansionBudget::default())
    }

    /// Expand one source-mapped fragment, sharing one budget across the note.
    pub fn expand_part(
        &self,
        body: &str,
        root_title: Option<&str>,
        budget: &mut ExpansionBudget,
    ) -> String {
        expand_with_budget(body, root_title, budget, &|label| {
            self.targets
                .transclusion_target(self.notes, label)
                .map(|target| target.body.as_str())
        })
    }
}

/// Maximum transclusion expansion depth (row 67's runaway guard): a
/// chain longer than this keeps its deeper `{{...}}` interiors literal.
pub const MAX_EXPANSION_DEPTH: usize = 16;
pub const MAX_EXPANDED_BYTES: usize = 1024 * 1024;
pub const MAX_EXPANSIONS: usize = 1024;

/// A render can spend this much on resolving and inserting transclusions.
/// The original note is always kept, including any references left literal.
pub struct ExpansionBudget {
    bytes: usize,
    lookups: usize,
}

impl Default for ExpansionBudget {
    fn default() -> Self {
        Self {
            bytes: MAX_EXPANDED_BYTES,
            lookups: MAX_EXPANSIONS,
        }
    }
}

/// Markdown to HTML. Implementations own their option surface; core
/// only pins the boundary so the store, export, and both frontends
/// share one pipeline without dragging a renderer dependency into the
/// engine.
pub trait Renderer {
    fn render_markdown(&self, markdown: &str) -> String;
}

/// Dependency-free test stub (row 66): renders plain text, not
/// Markdown. Each blank-line-separated paragraph becomes one escaped
/// `<p>`; deterministic and well-formed by construction, which makes it
/// the fixed oracle for export and pipeline tests.
pub struct StubRenderer;

impl Renderer for StubRenderer {
    fn render_markdown(&self, markdown: &str) -> String {
        let mut out = String::new();
        let mut para = String::new();
        let mut para_open = false;
        for line in markdown.lines() {
            if line.trim().is_empty() {
                if para_open {
                    push_paragraph(&mut out, &para);
                    para.clear();
                    para_open = false;
                }
            } else {
                if para_open {
                    para.push('\n');
                }
                para.push_str(line);
                para_open = true;
            }
        }
        if para_open {
            push_paragraph(&mut out, &para);
        }
        out
    }
}

fn push_paragraph(out: &mut String, text: &str) {
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str("<p>");
    out.push_str(&escape_html(text));
    out.push_str("</p>");
}

/// The dependency-free HTML escaping helper (`&`, `<`, `>`), shared
/// with the export wrapper's `<title>` slot.
pub(crate) fn escape_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

/// Expand `{{title}}` transclusions depth-first against `resolve`
/// (row 67). The resolver receives the trimmed interior and answers
/// with the target body; the engine's store lookup is a thin adapter
/// over this closure shape. Contracts: folded exact-title equality is
/// the resolver's job (it keys its own matching); an unresolvable
/// target stays literal and never stops the walk; a repeat of an
/// in-flight folded interior rejects that cycle (the offending literal
/// `{{...}}` stays, the branch ends); depth beyond
/// [`MAX_EXPANSION_DEPTH`] stays literal.
///
/// This convenience form runs without a root key, so it cannot see a
/// cycle that resolves back to the root body itself; every real caller
/// (export, the preview pipeline) should prefer
/// [`expand_transclusions_rooted`].
pub fn expand_transclusions(body: &str, resolve: &dyn Fn(&str) -> Option<String>) -> String {
    expand_transclusions_rooted(body, None, resolve)
}

/// [`expand_transclusions`] with the root body's identity seeded: pass
/// `Some(title)` when `body` belongs to a note of that title (any case
/// form; the key is folded here), so a transclusion resolving back to
/// the root (the A -> B -> A shape) is caught as a cycle instead of
/// expanding the root a second time.
pub fn expand_transclusions_rooted(
    body: &str,
    root_key: Option<&str>,
    resolve: &dyn Fn(&str) -> Option<String>,
) -> String {
    expand_with_budget(body, root_key, &mut ExpansionBudget::default(), resolve)
}

fn expand_with_budget<T: AsRef<str>>(
    body: &str,
    root_key: Option<&str>,
    budget: &mut ExpansionBudget,
    resolve: &dyn Fn(&str) -> Option<T>,
) -> String {
    let mut out = String::with_capacity(body.len());
    let mut stack: Vec<String> = root_key.map(crate::fold::fold).into_iter().collect();
    expand_into(body, resolve, &mut stack, 0, budget, &mut out);
    out
}

fn expand_into<T: AsRef<str>>(
    body: &str,
    resolve: &dyn Fn(&str) -> Option<T>,
    stack: &mut Vec<String>,
    depth: usize,
    budget: &mut ExpansionBudget,
    out: &mut String,
) {
    if depth >= MAX_EXPANSION_DEPTH {
        out.push_str(body);
        return;
    }
    let mut scan = 0;
    while let Some((span, name)) = crate::links::next_transclusion(body, scan) {
        if budget.lookups == 0 || budget.bytes == 0 {
            break;
        }
        out.push_str(&body[scan..span.start]);
        scan = span.end;
        let key = crate::fold::fold(name);
        // A cycle ends the branch with the literal span.
        if !stack.contains(&key) {
            budget.lookups -= 1;
            if let Some(target) = resolve(name) {
                let target = target.as_ref();
                if target.len() <= budget.bytes {
                    budget.bytes -= target.len();
                    stack.push(key);
                    expand_into(target, resolve, stack, depth + 1, budget, out);
                    stack.pop();
                    continue;
                }
            }
        }
        out.push_str(&body[span]);
    }
    out.push_str(&body[scan..]);
}

#[cfg(test)]
mod budget_tests {
    use super::*;

    #[test]
    fn expansion_preserves_literal_references_once_the_budget_is_spent() {
        let mut budget = ExpansionBudget {
            bytes: 5,
            lookups: 2,
        };
        let resolve = |name: &str| match name {
            "A" => Some("text"),
            "B" => Some("two"),
            _ => None,
        };
        let first = expand_with_budget("Before {{A}} after", None, &mut budget, &resolve);
        let second = expand_with_budget("{{B}} and {{A}}", None, &mut budget, &resolve);
        assert_eq!(first, "Before text after");
        assert_eq!(second, "{{B}} and {{A}}");
    }
}
