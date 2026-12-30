//! Shell completion scripts (spec §6's [CP] `completions` verb), made
//! from the verbs and options the parser accepts.

use crate::args::{SCHEME_ACTIONS, Verb, allowed_flags};
use crate::help::{about, flag};

/// The completion script for `bash`, `zsh`, or `fish`.
pub fn script(shell: &str) -> String {
    match shell {
        "bash" => bash(),
        "zsh" => zsh(),
        "fish" => fish(),
        _ => unreachable!("the verb validates the shell"),
    }
}

const SHELLS: &str = "bash zsh fish";
const SORTS: &str = "title modified created";
const FORMATS: &str = "text html";
const SLOTS: &str = "0 1 2 3 4 5 6 7 8 9";

/// Every verb, and each `scheme` action, with its options.
fn calls() -> impl Iterator<Item = (Verb, Option<&'static str>, Vec<&'static str>)> {
    Verb::ALL.into_iter().flat_map(|verb| {
        let actions = match verb {
            Verb::Scheme => SCHEME_ACTIONS.map(Some).to_vec(),
            _ => vec![None],
        };
        actions.into_iter().map(move |action| {
            let flags = allowed_flags(verb, action).iter().copied();
            (verb, action, flags.chain(["--help"]).collect())
        })
    })
}

fn verbs() -> String {
    Verb::ALL.map(Verb::name).join(" ")
}

fn bash() -> String {
    let flags: String = calls()
        .map(|(verb, action, flags)| {
            let action = action.unwrap_or("*");
            let flags = flags.join(" ") + " -h";
            format!("        {}:{action}) words=\"{flags}\" ;;\n", verb.name())
        })
        .collect();
    format!(
        r#"_commonplace_cli() {{
    local cur="${{COMP_WORDS[COMP_CWORD]}}" prev="${{COMP_WORDS[COMP_CWORD-1]}}" words=""
    case "$prev" in
        --dir|--out)
            compopt -o filenames 2>/dev/null
            mapfile -t COMPREPLY < <(compgen -d -- "$cur")
            return ;;
        --sort) words="{SORTS}" ;;
        --format) words="{FORMATS}" ;;
        --saved) words="{SLOTS}" ;;
        *) case "$COMP_CWORD:${{COMP_WORDS[1]}}" in
            1:*) words="{verbs} -h --help --version" ;;
            2:completions) words="{SHELLS} -h --help" ;;
            2:scheme) words="{actions} -h --help" ;;
        esac ;;
    esac
    [ -n "$words" ] || case "${{COMP_WORDS[1]}}:${{COMP_WORDS[2]}}" in
{flags}    esac
    mapfile -t COMPREPLY < <(compgen -W "$words" -- "$cur")
}}
complete -F _commonplace_cli commonplace-cli
"#,
        verbs = verbs(),
        actions = SCHEME_ACTIONS.join(" "),
    )
}

/// Text inside single quotes, for zsh.
fn zsh_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

fn zsh() -> String {
    let verbs: String = Verb::ALL
        .map(|verb| zsh_quoted(&format!("{}:{}", verb.name(), about(verb))))
        .join(" ");
    let flags: String = calls()
        .map(|(verb, action, flags)| {
            let action = action.unwrap_or("*");
            let flags: Vec<String> = flags
                .into_iter()
                .map(|name| zsh_quoted(&format!("{name}:{}", flag(name).1)))
                .collect();
            let flags = flags.join(" ") + " '-h:Show this help'";
            format!("        {}:{action}) choices=({flags}) ;;\n", verb.name())
        })
        .collect();
    format!(
        r#"#compdef commonplace-cli
_commonplace_cli() {{
    local -a choices
    case "$words[CURRENT-1]" in
        --dir|--out) _files -/; return ;;
        --sort) compadd {SORTS}; return ;;
        --format) compadd {FORMATS}; return ;;
        --saved) compadd {SLOTS}; return ;;
    esac
    case "$CURRENT:$words[2]" in
        2:*)
            choices=({verbs})
            _describe 'verb' choices
            compadd -- -h --help --version
            return ;;
        3:completions) compadd -- {SHELLS} -h --help; return ;;
        3:scheme) compadd -- {actions} -h --help; return ;;
    esac
    case "$words[2]:$words[3]" in
{flags}    esac
    _describe -o 'option' choices
}}
# The file is the function when zsh loads it from fpath.
if [[ "$funcstack[1]" == _commonplace-cli ]]; then
    _commonplace_cli "$@"
else
    compdef _commonplace_cli commonplace-cli
fi
"#,
        actions = SCHEME_ACTIONS.join(" "),
    )
}

/// Text inside single quotes, for fish.
fn fish_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\\', r"\\").replace('\'', r"\'"))
}

fn fish() -> String {
    let line =
        |when: &str, rest: String| format!("complete -c commonplace-cli -n '{when}' {rest}\n");
    let mut out = String::new();
    out += &line(
        "__fish_use_subcommand",
        "-s h -l help -d 'Show this help'".to_owned(),
    );
    for verb in Verb::ALL {
        let about = fish_quoted(about(verb));
        out += &line(
            "__fish_use_subcommand",
            format!("-f -a {} -d {about}", verb.name()),
        );
    }
    for (verb, words) in [
        ("completions", SHELLS.to_owned()),
        ("scheme", SCHEME_ACTIONS.join(" ")),
    ] {
        let when = format!(
            "__fish_seen_subcommand_from {verb}; and not __fish_seen_subcommand_from {words}"
        );
        out += &line(&when, format!("-f -a '{words}'"));
    }
    for (verb, action, flags) in calls() {
        let mut when = format!("__fish_seen_subcommand_from {}", verb.name());
        if let Some(action) = action {
            when += &format!("; and __fish_seen_subcommand_from {action}");
        }
        for name in flags {
            let (value, about) = flag(name);
            let takes = match name {
                "--dir" | "--out" => " -r".to_owned(),
                "--sort" => format!(" -x -a '{SORTS}'"),
                "--format" => format!(" -x -a '{FORMATS}'"),
                "--saved" => format!(" -x -a '{SLOTS}'"),
                _ if value.is_empty() => String::new(),
                _ => " -x".to_owned(),
            };
            let long = name.trim_start_matches('-');
            let short = if name == "--help" { " -s h" } else { "" };
            out += &line(
                &when,
                format!("-l {long}{short}{takes} -d {}", fish_quoted(about)),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_name_the_whole_surface() {
        for shell in ["bash", "zsh", "fish"] {
            let script = script(shell);
            for (verb, action, flags) in calls() {
                assert!(script.contains(verb.name()), "{shell}: {}", verb.name());
                assert!(script.contains(action.unwrap_or_default()), "{shell}");
                for flag in flags {
                    let flag = match shell {
                        "fish" => flag.replacen("--", "-l ", 1),
                        _ => flag.to_owned(),
                    };
                    assert!(script.contains(&flag), "{shell}: {flag}");
                }
            }
        }
    }

    /// zsh runs the file itself on the first Tab, and has no `complete`.
    #[test]
    fn the_zsh_script_completes_when_loaded_by_name() {
        let script = script("zsh");
        assert!(script.starts_with("#compdef commonplace-cli\n"));
        assert!(script.contains("_commonplace_cli \"$@\""));
        assert!(!script.contains("complete -F"));
    }
}
