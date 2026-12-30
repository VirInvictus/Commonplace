//! Hand-rolled argument parsing (spec §6: stdlib only; a parser crate
//! would be a deliberate decision). Unknown verbs, unknown flags, flags
//! that do not apply to the verb, and wrong positional counts are
//! usage errors (exit 2).

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Search,
    List,
    Open,
    New,
    Append,
    Export,
    Tags,
    Links,
    Cat,
    Render,
    Config,
    Completions,
    Scheme,
}

impl Verb {
    pub fn name(self) -> &'static str {
        match self {
            Verb::Search => "search",
            Verb::List => "list",
            Verb::Open => "open",
            Verb::New => "new",
            Verb::Append => "append",
            Verb::Export => "export",
            Verb::Tags => "tags",
            Verb::Links => "links",
            Verb::Cat => "cat",
            Verb::Render => "render",
            Verb::Config => "config",
            Verb::Completions => "completions",
            Verb::Scheme => "scheme",
        }
    }

    /// In the order help lists them.
    pub(crate) const ALL: [Verb; 13] = [
        Verb::Search,
        Verb::List,
        Verb::Open,
        Verb::Cat,
        Verb::Render,
        Verb::New,
        Verb::Append,
        Verb::Export,
        Verb::Tags,
        Verb::Links,
        Verb::Config,
        Verb::Scheme,
        Verb::Completions,
    ];

    fn from_name(name: &str) -> Option<Verb> {
        Verb::ALL.into_iter().find(|verb| verb.name() == name)
    }
}

pub(crate) const SCHEME_ACTIONS: [&str; 3] = ["find", "make", "markdownify"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortArg {
    Title,
    Modified,
    Created,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Flags {
    /// Show the verb's help and do nothing else.
    pub help: bool,
    pub json: bool,
    pub dir: Option<String>,
    pub sort: Option<SortArg>,
    pub reverse: bool,
    pub out: Option<String>,
    pub format: Option<String>,
    pub body: Option<String>,
    pub text: Option<String>,
    pub stdin: bool,
    pub saved: Option<u8>,
    pub get: Option<String>,
    pub set: Option<(String, String)>,
    pub unset: Option<String>,
    pub title: Option<String>,
    pub txt: Option<String>,
    pub tags: Option<String>,
    pub html: Option<String>,
    pub url: Option<String>,
    pub broken: bool,
    pub ambiguous: bool,
    pub orphans: bool,
    pub to: Option<String>,
    pub from: Option<String>,
    pub mentions: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Invocation {
    pub verb: Verb,
    pub flags: Flags,
    pub positionals: Vec<String>,
}

#[derive(Debug, PartialEq)]
pub enum ParseError {
    UnknownVerb(String),
    UnknownFlag(String),
    FlagNotForVerb {
        flag: &'static str,
        verb: &'static str,
    },
    MissingFlagValue(String),
    BadFlagValue {
        flag: String,
        reason: String,
    },
    BadPositionalCount {
        verb: &'static str,
        reason: String,
    },
}

impl std::fmt::Display for ParseError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ParseError::UnknownVerb(v) if v.is_empty() => write!(f, "no verb given"),
            ParseError::UnknownVerb(v) => write!(f, "unknown verb `{v}`"),
            ParseError::UnknownFlag(flag) => write!(f, "unknown flag `{flag}`"),
            ParseError::FlagNotForVerb { flag, verb } => {
                write!(f, "flag `{flag}` does not apply to `{verb}`")
            }
            ParseError::MissingFlagValue(flag) => write!(f, "flag `{flag}` needs a value"),
            ParseError::BadFlagValue { flag, reason } => {
                write!(f, "flag `{flag}`: {reason}")
            }
            ParseError::BadPositionalCount { verb, reason } => {
                write!(f, "`{verb}`: {reason}")
            }
        }
    }
}

/// Parse `argv` (without the program name) into an invocation.
pub fn parse(argv: &[String]) -> Result<Invocation, ParseError> {
    let Some(verb_name) = argv.first() else {
        return Err(ParseError::UnknownVerb(String::new()));
    };
    let Some(verb) = Verb::from_name(verb_name) else {
        return Err(ParseError::UnknownVerb(verb_name.clone()));
    };

    let mut flags = Flags::default();
    let mut positionals: Vec<String> = Vec::new();
    let mut rest = &argv[1..];
    while let Some(arg) = rest.first() {
        rest = &rest[1..];
        if arg == "--" {
            positionals.extend_from_slice(rest);
            break;
        }
        if arg == "-h" {
            flags.help = true;
        } else if let Some(option) = arg.strip_prefix("--") {
            let (flag, joined) = match option.split_once('=') {
                Some((flag, value)) => (flag, Some(value)),
                None => (option, None),
            };
            if joined.is_some()
                && matches!(
                    flag,
                    "help"
                        | "json"
                        | "reverse"
                        | "stdin"
                        | "set"
                        | "broken"
                        | "ambiguous"
                        | "orphans"
                )
            {
                return Err(ParseError::UnknownFlag(arg.clone()));
            }
            let mut value = || match joined {
                Some(value) => Ok(value.to_owned()),
                None => next_value(flag, &mut rest),
            };
            match flag {
                "help" => flags.help = true,
                "json" => flags.json = true,
                "reverse" => flags.reverse = true,
                "stdin" => flags.stdin = true,
                "dir" => flags.dir = Some(value()?),
                "sort" => {
                    let value = value()?;
                    flags.sort = Some(match value.as_str() {
                        "title" => SortArg::Title,
                        "modified" => SortArg::Modified,
                        "created" => SortArg::Created,
                        _ => {
                            return Err(ParseError::BadFlagValue {
                                flag: "--sort".to_owned(),
                                reason: "must be title, modified, or created".to_owned(),
                            });
                        }
                    });
                }
                "out" => flags.out = Some(value()?),
                "format" => flags.format = Some(value()?),
                "body" => flags.body = Some(value()?),
                "text" => flags.text = Some(value()?),
                "saved" => {
                    let value = value()?;
                    let slot: u8 = value.parse().map_err(|_| ParseError::BadFlagValue {
                        flag: "--saved".to_owned(),
                        reason: "must be 0-9".to_owned(),
                    })?;
                    if slot > 9 {
                        return Err(ParseError::BadFlagValue {
                            flag: "--saved".to_owned(),
                            reason: "must be 0-9".to_owned(),
                        });
                    }
                    flags.saved = Some(slot);
                }
                "get" => flags.get = Some(value()?),
                "set" => {
                    let key = next_value(flag, &mut rest)?;
                    let value = if matches!(rest.first().map(String::as_str), Some("--")) {
                        let Some((literal, remaining)) = rest[1..].split_first() else {
                            return Err(ParseError::MissingFlagValue("--set".to_owned()));
                        };
                        rest = remaining;
                        literal.clone()
                    } else {
                        next_value(flag, &mut rest)?
                    };
                    flags.set = Some((key, value));
                }
                "unset" => flags.unset = Some(value()?),
                "title" => flags.title = Some(value()?),
                "txt" => flags.txt = Some(value()?),
                "tags" => flags.tags = Some(value()?),
                "html" => flags.html = Some(value()?),
                "url" => flags.url = Some(value()?),
                "broken" => flags.broken = true,
                "ambiguous" => flags.ambiguous = true,
                "orphans" => flags.orphans = true,
                "to" => flags.to = Some(value()?),
                "from" => flags.from = Some(value()?),
                "mentions" => flags.mentions = Some(value()?),
                _ => return Err(ParseError::UnknownFlag(arg.clone())),
            }
        } else {
            positionals.push(arg.clone());
        }
    }

    if !flags.help {
        check_positionals(verb, &positionals)?;
        check_flag_ownership(verb, &flags, &positionals)?;
    }
    Ok(Invocation {
        verb,
        flags,
        positionals,
    })
}

fn next_value(flag: &str, rest: &mut &[String]) -> Result<String, ParseError> {
    let Some((value, remaining)) = rest
        .split_first()
        .filter(|(value, _)| !value.starts_with("--"))
    else {
        return Err(ParseError::MissingFlagValue(format!("--{flag}")));
    };
    *rest = remaining;
    Ok(value.clone())
}

fn check_positionals(verb: Verb, positionals: &[String]) -> Result<(), ParseError> {
    let (min, max) = match verb {
        Verb::Search | Verb::Export => (0, usize::MAX),
        Verb::List | Verb::Tags | Verb::Links | Verb::Config => (0, 0),
        Verb::Open | Verb::Cat | Verb::Render | Verb::Append => (1, 1),
        Verb::New => (1, usize::MAX),
        Verb::Completions => (1, 1),
        Verb::Scheme => (1, usize::MAX),
    };
    if positionals.len() < min {
        return Err(ParseError::BadPositionalCount {
            verb: verb.name(),
            reason: match min {
                1 => "needs one argument".to_owned(),
                _ => "needs arguments".to_owned(),
            },
        });
    }
    if positionals.len() > max {
        return Err(ParseError::BadPositionalCount {
            verb: verb.name(),
            reason: match max {
                0 => "takes no arguments".to_owned(),
                _ => "takes one argument, so put quotes around words".to_owned(),
            },
        });
    }
    Ok(())
}

/// The flags a call may carry: all of them are used, since a flag that
/// would be ignored is a usage error. `scheme` depends on its action.
pub(crate) fn allowed_flags(verb: Verb, action: Option<&str>) -> &'static [&'static str] {
    match verb {
        Verb::Search => &["--json", "--dir", "--sort", "--reverse", "--saved"],
        Verb::List => &["--json", "--dir", "--sort", "--reverse"],
        Verb::Open | Verb::Cat | Verb::Render | Verb::Tags => &["--json", "--dir"],
        Verb::New => &["--json", "--dir", "--body", "--stdin", "--tags"],
        Verb::Append => &["--json", "--dir", "--text", "--stdin"],
        Verb::Export => &[
            "--json",
            "--dir",
            "--sort",
            "--reverse",
            "--out",
            "--format",
        ],
        Verb::Links => &[
            "--json",
            "--dir",
            "--broken",
            "--ambiguous",
            "--orphans",
            "--to",
            "--from",
            "--mentions",
        ],
        Verb::Config => &["--json", "--get", "--set", "--unset"],
        Verb::Completions => &["--json"],
        Verb::Scheme => match action {
            Some("make") => &[
                "--json", "--dir", "--title", "--txt", "--stdin", "--tags", "--html", "--url",
            ],
            Some("markdownify") => &["--json", "--dir", "--html", "--url"],
            _ => &["--json", "--dir"],
        },
    }
}

fn given_flags(flags: &Flags) -> impl Iterator<Item = &'static str> {
    [
        ("--json", flags.json),
        ("--dir", flags.dir.is_some()),
        ("--sort", flags.sort.is_some()),
        ("--reverse", flags.reverse),
        ("--out", flags.out.is_some()),
        ("--format", flags.format.is_some()),
        ("--body", flags.body.is_some()),
        ("--text", flags.text.is_some()),
        ("--stdin", flags.stdin),
        ("--saved", flags.saved.is_some()),
        ("--get", flags.get.is_some()),
        ("--set", flags.set.is_some()),
        ("--unset", flags.unset.is_some()),
        ("--title", flags.title.is_some()),
        ("--txt", flags.txt.is_some()),
        ("--tags", flags.tags.is_some()),
        ("--html", flags.html.is_some()),
        ("--url", flags.url.is_some()),
        ("--broken", flags.broken),
        ("--ambiguous", flags.ambiguous),
        ("--orphans", flags.orphans),
        ("--to", flags.to.is_some()),
        ("--from", flags.from.is_some()),
        ("--mentions", flags.mentions.is_some()),
    ]
    .into_iter()
    .filter_map(|(flag, given)| given.then_some(flag))
}

fn check_flag_ownership(
    verb: Verb,
    flags: &Flags,
    positionals: &[String],
) -> Result<(), ParseError> {
    let action = (verb == Verb::Scheme)
        .then(|| positionals.first().map(String::as_str))
        .flatten();
    let allowed = allowed_flags(verb, action);
    if let Some(flag) = given_flags(flags).find(|flag| !allowed.contains(flag)) {
        // The option for a note's text has a name of its own per verb.
        let instead = match (verb, flag) {
            (Verb::New, "--text") => "use --body or --stdin with new",
            (Verb::Append, "--body") => "use --text or --stdin with append",
            (Verb::Scheme, "--body" | "--text") if action == Some("make") => {
                "use --txt or --stdin with scheme make"
            }
            _ => {
                let verb = match action {
                    Some("find") => "scheme find",
                    Some("make") => "scheme make",
                    Some("markdownify") => "scheme markdownify",
                    _ => verb.name(),
                };
                return Err(ParseError::FlagNotForVerb { flag, verb });
            }
        };
        return Err(ParseError::BadFlagValue {
            flag: flag.to_owned(),
            reason: instead.to_owned(),
        });
    }
    let changes = [
        flags.get.is_some(),
        flags.set.is_some(),
        flags.unset.is_some(),
    ];
    if changes.iter().filter(|given| **given).count() > 1 {
        return Err(ParseError::BadFlagValue {
            flag: "--get/--set/--unset".to_owned(),
            reason: "only one of them per call".to_owned(),
        });
    }
    if verb == Verb::Links {
        let reports = [
            flags.broken,
            flags.ambiguous,
            flags.orphans,
            flags.to.is_some(),
            flags.from.is_some(),
            flags.mentions.is_some(),
        ];
        if reports.into_iter().filter(|given| *given).count() > 1 {
            return Err(ParseError::BadFlagValue {
                flag: "links".to_owned(),
                reason: "choose one report per call".to_owned(),
            });
        }
        for (flag, title) in [
            ("--to", &flags.to),
            ("--from", &flags.from),
            ("--mentions", &flags.mentions),
        ] {
            if title.as_ref().is_some_and(|title| title.trim().is_empty()) {
                return Err(ParseError::BadFlagValue {
                    flag: flag.to_owned(),
                    reason: "a note title or filename stem is required".to_owned(),
                });
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn option_end_marker_and_short_help_are_distinct() {
        let invocation = parse(&argv(&["search", "--json", "--", "--foo", "-h", "--"])).unwrap();
        assert!(invocation.flags.json);
        assert!(!invocation.flags.help);
        assert_eq!(invocation.positionals, ["--foo", "-h", "--"]);
        let help = parse(&argv(&["scheme", "make", "-h"])).unwrap();
        assert!(help.flags.help);
        assert_eq!(help.positionals, ["make"]);
        let config = parse(&argv(&["config", "--set", "saved.0", "--", "--wide"])).unwrap();
        assert_eq!(config.flags.set, Some(("saved.0".into(), "--wide".into())));
    }

    #[test]
    fn parses_flags_and_positionals() {
        let inv = parse(&argv(&["search", "--json", "alpha", "beta"])).unwrap();
        assert_eq!(inv.verb, Verb::Search);
        assert!(inv.flags.json);
        assert_eq!(inv.positionals, vec!["alpha", "beta"]);
    }

    #[test]
    fn unknown_verb_and_flag_are_parse_errors() {
        assert_eq!(
            parse(&argv(&["frobnicate"])),
            Err(ParseError::UnknownVerb("frobnicate".to_owned()))
        );
        assert_eq!(
            parse(&argv(&["list", "--wat"])),
            Err(ParseError::UnknownFlag("--wat".to_owned()))
        );
        assert_eq!(
            parse(&argv(&[])),
            Err(ParseError::UnknownVerb(String::new()))
        );
    }

    #[test]
    fn positional_counts_are_enforced() {
        assert!(parse(&argv(&["open"])).is_err());
        assert!(parse(&argv(&["open", "a", "b"])).is_err());
        assert!(parse(&argv(&["new"])).is_err());
        assert!(parse(&argv(&["tags", "extra"])).is_err());
        assert!(parse(&argv(&["completions"])).is_err());
        assert!(parse(&argv(&["new", "one", "two"])).is_ok());
    }

    #[test]
    fn flag_ownership_is_enforced() {
        assert!(parse(&argv(&["list", "--saved", "3"])).is_err());
        assert!(parse(&argv(&["search", "--out", "x"])).is_err());
        assert!(parse(&argv(&["open", "--sort", "title"])).is_err());
        assert!(parse(&argv(&["config", "--set", "a", "b", "--unset", "a"])).is_err());
    }

    #[test]
    fn saved_slots_bound_to_0_9() {
        assert!(parse(&argv(&["search", "--saved", "9"])).is_ok());
        assert!(parse(&argv(&["search", "--saved", "0"])).is_ok());
        assert!(parse(&argv(&["search", "--saved", "10"])).is_err());
        assert!(parse(&argv(&["search", "--saved", "x"])).is_err());
    }

    /// Every flag a call names is used, or the call is refused before
    /// anything is written (#14).
    #[test]
    fn a_flag_that_would_be_ignored_is_refused() {
        for call in [
            &["scheme", "make", "--title", "A", "--body", "b"][..],
            &["scheme", "make", "--title", "A", "--text", "b"],
            &["scheme", "find", "First", "--title", "A"],
            &["scheme", "find", "First", "--reverse"],
            &["config", "--get", "saved.2", "--set", "saved.2", "x"],
            &["config", "--get", "saved.2", "--unset", "saved.2"],
            &["config", "--set", "saved.2", "x", "--unset", "saved.2"],
            &["config", "--dir", "/tmp"],
            &["search", "x", "--body", "b"],
            &["search", "x", "--stdin"],
            &["list", "--title", "A"],
            &["open", "x", "--saved", "1"],
            &["cat", "x", "--reverse"],
            &["new", "x", "--title", "A"],
            &["append", "x", "--tags", "a"],
            &["export", "--stdin"],
            &["tags", "--format", "html"],
            &["render", "x", "--format", "html"],
            &["completions", "zsh", "--dir", "/tmp"],
        ] {
            let refused = parse(&argv(call));
            assert!(
                matches!(
                    refused,
                    Err(ParseError::FlagNotForVerb { .. } | ParseError::BadFlagValue { .. })
                ),
                "{call:?}: {refused:?}"
            );
        }
        for call in [
            &[
                "scheme", "make", "--title", "A", "--txt", "b", "--tags", "c", "--json",
            ][..],
            &["scheme", "make", "--title", "A", "--stdin", "--dir", "/tmp"],
            &["scheme", "make", "--title", "A", "--html", "<p>"],
            &["scheme", "markdownify", "--url", "https://example.org"],
            &["scheme", "find", "First", "--dir", "/tmp", "--json"],
            &["config", "--get", "saved.2", "--json"],
            &["config", "--set", "saved.2", "x"],
            &["config", "--unset", "saved.2"],
            &["search", "--saved", "1", "--sort", "title", "--reverse"],
            &[
                "export", "x", "--sort", "title", "--out", "o", "--format", "html",
            ],
            &["new", "x", "--body", "b", "--tags", "a"],
            &["append", "x", "--stdin"],
            &["completions", "zsh", "--json"],
        ] {
            assert!(parse(&argv(call)).is_ok(), "{call:?}");
        }
    }
}
