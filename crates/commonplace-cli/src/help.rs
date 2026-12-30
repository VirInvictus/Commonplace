//! `--help`, for the command and for each verb. The options come from
//! the table the parser checks calls against, so help and completions
//! offer only what a verb accepts.

use crate::args::{SCHEME_ACTIONS, Verb, allowed_flags};

/// An option's value and what it does.
pub(crate) fn flag(name: &str) -> (&'static str, &'static str) {
    match name {
        "--json" => ("", "Print one line of JSON"),
        "--dir" => ("FOLDER", "Use this notes folder for this call"),
        "--sort" => ("COLUMN", "Sort by title, modified, or created"),
        "--reverse" => ("", "Turn the order around"),
        "--saved" => ("SLOT", "Run the saved search in a slot, 0 to 9"),
        "--out" => ("FOLDER", "Write here, not to ./commonplace-export"),
        "--format" => ("FORMAT", "Write text (the default) or html"),
        "--body" | "--txt" => ("TEXT", "The text under the title"),
        "--text" => ("TEXT", "The text to add"),
        "--stdin" => ("", "Read the text from standard input"),
        "--tags" => ("A,B", "Tag the new note"),
        "--title" => ("TITLE", "The title of the new note, required"),
        "--html" => ("HTML", "Only in the app, which converts pages"),
        "--url" => ("ADDRESS", "Only in the app, which converts pages"),
        "--get" => ("KEY", "Print one setting"),
        "--set" => ("KEY VALUE", "Change a setting"),
        "--unset" => ("KEY", "Remove a setting"),
        "--broken" => ("", "Find references that cannot resolve"),
        "--ambiguous" => ("", "Find references with several possible targets"),
        "--orphans" => (
            "",
            "List notes without a definite reference from another note",
        ),
        "--to" => (
            "TITLE",
            "List references to a note, including possible references",
        ),
        "--from" => ("TITLE", "List references written in a note"),
        "--mentions" => (
            "TITLE",
            "List notes that mention a title outside references",
        ),
        "--help" => ("", "Show this help (also -h)"),
        _ => unreachable!("every option of a verb is described"),
    }
}

pub(crate) fn about(verb: Verb) -> &'static str {
    match verb {
        Verb::Search => "List the notes that match a search",
        Verb::List => "List every note",
        Verb::Open => "Print the path of a note",
        Verb::Cat => "Print the text of a note",
        Verb::Render => "Print a note as HTML",
        Verb::New => "Create a note and print its path",
        Verb::Append => "Add text to the end of a note",
        Verb::Export => "Write notes to a folder as text or HTML",
        Verb::Tags => "List the tags and how many notes have each",
        Verb::Links => "Inspect wiki links and transclusions",
        Verb::Config => "Show or change the settings",
        Verb::Scheme => "Do what a commonplace:// link does",
        Verb::Completions => "Print a completion script for a shell",
    }
}

fn scheme_about(action: &str) -> &'static str {
    match action {
        "find" => "Print the path of a note",
        "make" => "Create a note and print its path",
        _ => "Save a web page as a note, only in the app",
    }
}

const ONE_NOTE: &str = "\
TITLE is how the title of the note begins, in any case. Words from its
text do not find it here: use search for those.";

const ONE_PATH: &str = "\
The path begins with the notes folder as it was given, so a relative
--dir gives a relative path.";

const ROWS: &str = "\
Each line is a title, a tab, and the path inside the notes folder. The
note changed last comes first. --sort starts with A or the oldest.";

struct Page {
    operands: &'static str,
    notes: Vec<&'static str>,
    examples: &'static [&'static str],
}

fn page(verb: Verb, action: Option<&str>) -> Page {
    let (operands, notes, examples): (_, Vec<_>, &[_]) = match verb {
        Verb::Search => (
            "[WORDS]",
            vec![
                "\
A note matches when it has every word. OR, NOT, parentheses, \"a phrase\",
and tag:name work too. No words at all list every note.",
                "\
--saved runs a search kept in the settings or on the app's shelf, so it
takes no words of its own.",
                ROWS,
            ],
            &[
                "search black holes",
                "search 'tag:draft (essay OR review)'",
                "search --saved 1",
            ],
        ),
        Verb::List => ("", vec![ROWS], &["list --sort title"]),
        Verb::Open => (
            "TITLE",
            vec![ONE_NOTE, ONE_PATH],
            &["open \"black holes\"", "open black --dir ~/other-notes"],
        ),
        Verb::Cat => ("TITLE", vec![ONE_NOTE], &["cat \"black holes\""]),
        Verb::Render => (
            "TITLE",
            vec![ONE_NOTE],
            &["render \"black holes\" > page.html"],
        ),
        Verb::New => (
            "TITLE",
            vec!["For text that begins with --, write --body=TEXT.", ONE_PATH],
            &[
                "new \"Black holes\" --body \"First line\" --tags draft,space",
                "new Log --stdin < log.txt",
            ],
        ),
        Verb::Append => (
            "TITLE",
            vec![ONE_NOTE, "For text that begins with --, write --text=TEXT."],
            &["append \"black holes\" --text \"One more line\""],
        ),
        Verb::Export => (
            "[WORDS]",
            vec!["Words choose the notes, as in search. No file is ever replaced."],
            &["export --format html --out ~/exports tag:essay"],
        ),
        Verb::Tags => ("", vec![], &["tags"]),
        Verb::Links => (
            "",
            vec![
                "Choose one report. The default lists broken and ambiguous references.",
                "TITLE is an exact title or filename stem. Case and accents are ignored.",
            ],
            &[
                "links --orphans",
                "links --to \"Black holes\"",
                "links --mentions \"Black holes\" --json",
            ],
        ),
        Verb::Config => (
            "",
            vec![
                "Without an option, every setting is printed.",
                "\
KEY is notes_dir, or saved.0 to saved.9 for the saved searches. For a
value that begins with --, write --set KEY -- VALUE.",
            ],
            &[
                "config --set notes_dir ~/Documents/Notes",
                "config --set saved.1 \"tag:draft\"",
                "config --get notes_dir",
            ],
        ),
        Verb::Completions => (
            "bash|zsh|fish",
            vec![],
            &["completions zsh > _commonplace-cli"],
        ),
        Verb::Scheme => match action {
            Some("find") => ("TITLE", vec![ONE_NOTE, ONE_PATH], &["scheme find black"]),
            Some("make") => (
                "",
                vec![ONE_PATH],
                &["scheme make --title \"Black holes\" --txt \"First line\""],
            ),
            Some("markdownify") => (
                "",
                vec![
                    "\
The app converts web pages:
  commonplace 'commonplace://markdownify?url=ADDRESS'",
                ],
                &[],
            ),
            _ => (
                "ACTION",
                vec!["Each action has its own help, such as scheme make --help."],
                &[],
            ),
        },
    };
    Page {
        operands,
        notes,
        examples,
    }
}

fn rows(rows: impl Iterator<Item = (String, &'static str)>) -> String {
    let rows: Vec<_> = rows.collect();
    let width = rows.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    rows.iter()
        .map(|(name, about)| format!("  {name:width$}  {about}\n"))
        .collect()
}

/// What `commonplace-cli --help` prints.
pub fn overview() -> String {
    let verbs = rows(
        Verb::ALL
            .into_iter()
            .map(|verb| (verb.name().to_owned(), about(verb))),
    );
    format!(
        "\
Find, make, and change notes in a folder of plain text files.

Usage: commonplace-cli VERB [WORDS] [OPTIONS]

Verbs:
{verbs}
Options:
  -h, --help  Show this help, or a verb's: commonplace-cli search -h
  --version   Show the version

Settings are in ~/.config/commonplace/config.toml, or in the file that
COMMONPLACE_CONFIG names.
"
    )
}

/// What a verb's `--help` prints.
pub fn verb(verb: Verb, action: Option<&str>) -> String {
    let action = action.filter(|action| verb == Verb::Scheme && SCHEME_ACTIONS.contains(action));
    let page = page(verb, action);
    let name = [Some(verb.name()), action].map(Option::unwrap_or_default);
    let name = name.join(" ");
    let summary = action.map_or(about(verb), scheme_about);
    let usage = [name.trim_end(), page.operands, "[OPTIONS]"];
    let usage: Vec<&str> = usage.into_iter().filter(|part| !part.is_empty()).collect();
    let mut out = format!("{summary}.\n\nUsage: commonplace-cli {}\n", usage.join(" "));
    if verb == Verb::Scheme && action.is_none() {
        let actions = SCHEME_ACTIONS.map(|action| (action.to_owned(), scheme_about(action)));
        out += &format!("\nActions:\n{}", rows(actions.into_iter()));
    }
    for note in page.notes {
        out += &format!("\n{note}\n");
    }
    let flags = allowed_flags(verb, action).iter().chain(&["--help"]);
    let flags = flags.map(|name| {
        let (value, about) = flag(name);
        (format!("{name} {value}").trim_end().to_owned(), about)
    });
    out += &format!("\nOptions:\n{}", rows(flags));
    if !page.examples.is_empty() {
        out += "\nExamples:\n";
        for example in page.examples {
            out += &format!("  commonplace-cli {example}\n");
        }
    }
    out
}
