//! Read-only link reports over the same notebook the other verbs read.

use std::fmt::Write;

use commonplace_core::links::{LinkDiagnostics, LinkTarget, Reference, ReferenceKind};
use commonplace_core::store::Store;

use super::{Env, VerbOutput, context, note_record, relative_note_path};
use crate::args::Invocation;
use crate::json::Json;

pub(super) fn run(env: &Env, invocation: &Invocation) -> VerbOutput {
    let ctx = match context(env, invocation) {
        Ok(ctx) => ctx,
        Err(output) => return output,
    };
    let diagnostic = LinkDiagnostics::new(ctx.store.notes());
    let flags = &invocation.flags;
    let mut rows = Report::new(&ctx.store, invocation.flags.json);
    let report = if flags.orphans {
        rows.notes(diagnostic.orphans());
        "orphans"
    } else if let Some((report, title)) = [
        ("to", flags.to.as_deref()),
        ("from", flags.from.as_deref()),
        ("mentions", flags.mentions.as_deref()),
    ]
    .into_iter()
    .find_map(|(report, title)| title.map(|title| (report, title)))
    {
        let target = match diagnostic.resolve(title) {
            LinkTarget::Unique(target) => target,
            LinkTarget::Missing => {
                return VerbOutput::trouble(vec![format!("links: no note matches `{title}`")]);
            }
            LinkTarget::Ambiguous(_) => {
                return VerbOutput::trouble(vec![format!(
                    "links: `{title}` matches several notes. Specify a unique title or filename stem."
                )]);
            }
        };
        match report {
            "to" => rows.references(diagnostic.backlinks(target)),
            "from" => rows.references(diagnostic.from_note(target)),
            _ => rows.notes(diagnostic.unlinked_mentions(target)),
        }
        report
    } else if flags.broken {
        rows.references(diagnostic.broken());
        "broken"
    } else if flags.ambiguous {
        rows.references(diagnostic.ambiguous());
        "ambiguous"
    } else {
        rows.references(
            diagnostic
                .references()
                .filter(|reference| !matches!(reference.target, LinkTarget::Unique(_))),
        );
        "problems"
    };

    if rows.json {
        VerbOutput::json_success(
            "links",
            vec![
                ("report", Json::Str(report.to_owned())),
                ("count", Json::Int(rows.matches.len() as i64)),
                ("matches", Json::Arr(rows.matches)),
            ],
            ctx.warnings,
        )
    } else {
        VerbOutput {
            stderr: ctx.warnings,
            ..VerbOutput::ok(rows.text)
        }
    }
}

struct Report<'a> {
    store: &'a Store,
    json: bool,
    matches: Vec<Json>,
    text: String,
}

impl<'a> Report<'a> {
    fn new(store: &'a Store, json: bool) -> Self {
        Self {
            store,
            json,
            matches: Vec::new(),
            text: String::new(),
        }
    }

    fn notes(&mut self, notes: impl IntoIterator<Item = usize>) {
        for index in notes {
            if self.json {
                self.matches.push(Json::Obj(note_record(self.store, index)));
            } else {
                let title = self.store.notes()[index].display_title();
                let path = relative_note_path(self.store, index);
                writeln!(self.text, "{title}\t{}", path.display()).unwrap();
            }
        }
    }

    fn references<'n>(&mut self, references: impl IntoIterator<Item = Reference<'n>>) {
        for reference in references {
            let kind = match reference.kind {
                ReferenceKind::WikiLink => "wiki",
                ReferenceKind::Transclusion => "transclusion",
            };
            let (status, targets) = match &reference.target {
                LinkTarget::Missing => ("broken", &[][..]),
                LinkTarget::Ambiguous(targets) => ("ambiguous", *targets),
                LinkTarget::Unique(target) => (
                    if reference.is_self_link() {
                        "self"
                    } else {
                        "resolved"
                    },
                    std::slice::from_ref(target),
                ),
            };
            let label = reference.label;
            if self.json {
                let source = Json::Obj(note_record(self.store, reference.source));
                let targets = targets
                    .iter()
                    .map(|&index| Json::Obj(note_record(self.store, index)));
                self.matches.push(Json::Obj(vec![
                    ("source", source),
                    ("kind", Json::Str(kind.to_owned())),
                    ("label", Json::Str(label.to_owned())),
                    ("status", Json::Str(status.to_owned())),
                    ("targets", Json::Arr(targets.collect())),
                ]));
            } else {
                let path = relative_note_path(self.store, reference.source);
                write!(self.text, "{}\t{kind}\t{label}\t{status}", path.display()).unwrap();
                for &index in targets {
                    let path = relative_note_path(self.store, index);
                    write!(self.text, "\t{}", path.display()).unwrap();
                }
                self.text.push('\n');
            }
        }
    }
}
