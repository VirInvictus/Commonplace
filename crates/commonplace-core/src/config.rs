//! The config surface (spec §6): `~/.config/commonplace/config.toml`
//! parsed and written by a hand-rolled TOML subset standing in for
//! upstream's NSKeyedArchiver/NSUserDefaults plumbing (crosswalk §11).
//! The grammar is deliberately tiny: `key = "quoted value"` lines, one
//! section header (`[saved_searches]`), `#` comments, and exactly
//! three escapes (`\\`, `\"`, `\n`). No serde; the engine stays
//! dependency-free.

use std::fs;
use std::path::{Path, PathBuf};

use crate::store::{parent_folder, replace_file, take_turn};

/// The default notes folder [CP; upstream's default was an
/// app-support dir]: `~` expands against `$HOME` at use time.
pub const DEFAULT_NOTES_DIR: &str = "~/Documents/Notes";

/// The saved-search hotkey slots (nvUltra's ⌘1-⌘9/⌘0, Phase 9; shared
/// with the app's Phase 17).
pub const SAVED_SLOTS: [&str; 10] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];

/// The parsed config. `extra_keys` holds top-level keys this version
/// does not recognize; the writer re-emits them in read order so a
/// `--set` never drops foreign keys.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Config {
    pub notes_dir: Option<String>,
    /// `(slot, query)` pairs in read order; slots are `"0"`-`"9"`.
    pub saved_searches: Vec<(String, String)>,
    /// Launch restore (spec row 73, AC:2174-2190): the last search and
    /// the note it led to, written by the app.
    pub last_query: Option<String>,
    pub last_note: Option<String>,
    pub extra_keys: Vec<(String, String)>,
}

#[derive(Debug)]
pub enum ConfigError {
    Parse { line: usize, reason: String },
    Io(std::io::Error),
}

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ConfigError::Parse { line, reason } => {
                write!(f, "config parse error at line {line}: {reason}")
            }
            ConfigError::Io(e) => write!(f, "config I/O error: {e}"),
        }
    }
}

/// Parse the subset. Unknown top-level keys land in `extra_keys`;
/// unknown sections, unquoted values, unknown escapes, duplicate keys,
/// and out-of-vocabulary saved-search slots are parse errors.
pub fn parse_config(text: &str) -> Result<Config, ConfigError> {
    let mut config = Config::default();
    let mut section = Section::Top;
    let err = |line: usize, reason: &str| ConfigError::Parse {
        line,
        reason: reason.to_owned(),
    };

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[') {
            let Some(name) = inner.strip_suffix(']') else {
                return Err(err(line_no, "unterminated section header"));
            };
            if name != "saved_searches" {
                return Err(err(line_no, &format!("unknown section [{name}]")));
            }
            section = Section::Saved;
            continue;
        }
        let assignment = || err(line_no, "expected key = \"value\"");
        let (key, value_src) = if let Some(quoted) = line.strip_prefix('"') {
            let (key, tail) =
                quoted_prefix(quoted, "key").map_err(|reason| err(line_no, &reason))?;
            let value = tail.trim_start().strip_prefix('=').ok_or_else(assignment)?;
            (key, value)
        } else {
            let (key, value) = line.split_once('=').ok_or_else(assignment)?;
            (key.trim().to_owned(), value)
        };
        if key.is_empty() {
            return Err(err(line_no, "empty key"));
        }
        let value_src = value_src.trim();
        let value = parse_quoted(value_src).map_err(|reason| err(line_no, &reason))?;
        match section {
            Section::Top => {
                if key == "notes_dir" {
                    if config.notes_dir.replace(value).is_some() {
                        return Err(err(line_no, "duplicate key notes_dir"));
                    }
                } else if key == "last_query" || key == "last_note" {
                    let slot = if key == "last_query" {
                        &mut config.last_query
                    } else {
                        &mut config.last_note
                    };
                    if slot.replace(value).is_some() {
                        return Err(err(line_no, &format!("duplicate key {key}")));
                    }
                } else {
                    if config.extra(key.as_str()).is_some() {
                        return Err(err(line_no, &format!("duplicate key {key}")));
                    }
                    config.extra_keys.push((key, value));
                }
            }
            Section::Saved => {
                if !SAVED_SLOTS.contains(&key.as_str()) {
                    return Err(err(line_no, "saved_searches keys must be the slots 0-9"));
                }
                if config.saved_searches.iter().any(|(k, _)| *k == key) {
                    return Err(err(line_no, &format!("duplicate key {key}")));
                }
                config.saved_searches.push((key, value));
            }
        }
    }
    Ok(config)
}

#[derive(PartialEq)]
enum Section {
    Top,
    Saved,
}

/// Parse one quoted value from the trimmed remainder of a line: the
/// value must open with `"`, honor the three escapes, close with `"`,
/// and carry nothing after it but whitespace and an optional comment.
fn parse_quoted(src: &str) -> Result<String, String> {
    let Some(rest) = src.strip_prefix('"') else {
        return Err("values must be quoted strings".to_owned());
    };
    let (out, tail) = quoted_prefix(rest, "value")?;
    let tail = tail.trim();
    if !tail.is_empty() && !tail.starts_with('#') {
        return Err("unexpected text after the closing quote".to_owned());
    }
    Ok(out)
}

fn quoted_prefix<'a>(rest: &'a str, kind: &str) -> Result<(String, &'a str), String> {
    let mut out = String::new();
    let mut chars = rest.chars();
    loop {
        let Some(c) = chars.next() else {
            return Err(format!("unterminated quoted {kind}"));
        };
        match c {
            '"' => break,
            '\\' => match chars.next() {
                Some('\\') => out.push('\\'),
                Some('"') => out.push('"'),
                Some('n') => out.push('\n'),
                Some(other) => {
                    return Err(format!("unknown escape \\{other}"));
                }
                None => return Err(format!("unterminated quoted {kind}")),
            },
            _ => out.push(c),
        }
    }
    Ok((out, chars.as_str()))
}

/// Serialize back to the subset: `notes_dir` first, then foreign keys
/// in read order, then the `saved_searches` section in slot order.
pub fn write_config(config: &Config) -> String {
    let mut out = String::new();
    let quote = |value: &str| -> String {
        let mut q = String::with_capacity(value.len() + 2);
        q.push('"');
        for c in value.chars() {
            match c {
                '\\' => q.push_str("\\\\"),
                '"' => q.push_str("\\\""),
                '\n' => q.push_str("\\n"),
                _ => q.push(c),
            }
        }
        q.push('"');
        q
    };
    if let Some(dir) = &config.notes_dir {
        out.push_str(&format!("notes_dir = {}\n", quote(dir)));
    }
    if let Some(query) = &config.last_query {
        out.push_str(&format!("last_query = {}\n", quote(query)));
    }
    if let Some(note) = &config.last_note {
        out.push_str(&format!("last_note = {}\n", quote(note)));
    }
    for (key, value) in &config.extra_keys {
        let key = if key
            .bytes()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_'))
        {
            std::borrow::Cow::Borrowed(key.as_str())
        } else {
            std::borrow::Cow::Owned(quote(key))
        };
        out.push_str(&format!("{key} = {}\n", quote(value)));
    }
    if !config.saved_searches.is_empty() {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str("[saved_searches]\n");
        let mut slots: Vec<&(String, String)> = config.saved_searches.iter().collect();
        slots.sort_by(|a, b| a.0.cmp(&b.0));
        for (slot, query) in slots {
            out.push_str(&format!("{slot} = {}\n", quote(query)));
        }
    }
    out
}

impl Config {
    /// The config file's location: `$COMMONPLACE_CONFIG` overrides,
    /// else the XDG default `~/.config/commonplace/config.toml`
    /// (`$XDG_CONFIG_HOME` respected). The CLI and the app share it.
    pub fn xdg_path() -> PathBuf {
        config_path(
            std::env::var("COMMONPLACE_CONFIG").ok().as_deref(),
            std::env::var("XDG_CONFIG_HOME").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
        )
    }

    /// Load the config file; a missing file is not an error (spec §6:
    /// defaults apply). Parse and I/O failures are.
    pub fn load(path: &Path) -> Result<Config, ConfigError> {
        match fs::read_to_string(path) {
            Ok(text) => parse_config(&text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config::default()),
            Err(e) => Err(ConfigError::Io(e)),
        }
    }

    /// Write the config in one step, making its folder if need be.
    pub fn save(&self, path: &Path) -> Result<(), ConfigError> {
        fs::create_dir_all(parent_folder(path)).map_err(ConfigError::Io)?;
        replace_file(path, write_config(self).as_bytes()).map_err(ConfigError::Io)
    }

    /// Save what changed since `base`, the config as it was last read
    /// or written, over whatever the file holds now. The CLI and the
    /// app share the file, and neither may undo the other's settings.
    /// Returns what the file holds after. A file that no longer parses
    /// is left alone.
    pub fn save_changes(&self, base: &Config, path: &Path) -> Result<Config, ConfigError> {
        let folder = parent_folder(path);
        fs::create_dir_all(folder).map_err(ConfigError::Io)?;
        let _turn = take_turn(folder);
        let mut now = Config::load(path)?;
        let pick = |ours: &Option<String>, base: &Option<String>, now: &mut Option<String>| {
            if ours != base {
                now.clone_from(ours);
            }
        };
        pick(&self.notes_dir, &base.notes_dir, &mut now.notes_dir);
        pick(&self.last_query, &base.last_query, &mut now.last_query);
        pick(&self.last_note, &base.last_note, &mut now.last_note);
        merge_pairs(&self.extra_keys, &base.extra_keys, &mut now.extra_keys);
        merge_pairs(
            &self.saved_searches,
            &base.saved_searches,
            &mut now.saved_searches,
        );
        now.save(path)?;
        Ok(now)
    }

    /// A key only the app reads.
    pub fn extra(&self, key: &str) -> Option<&str> {
        let pair = self.extra_keys.iter().find(|(name, _)| name == key);
        pair.map(|(_, value)| value.as_str())
    }

    /// Set a key only the app reads, or drop it.
    pub fn set_extra(&mut self, key: &str, value: Option<String>) {
        put(&mut self.extra_keys, key, value);
    }

    /// The effective notes folder: the configured value or the
    /// default, with a leading `~` expanded against `$HOME` (an unset
    /// `$HOME` leaves the literal path, documented in spec §6).
    pub fn notes_dir(&self) -> PathBuf {
        let home = std::env::var("HOME").unwrap_or_default();
        self.notes_dir_from(Path::new(&home))
    }

    /// Resolve the configured notes folder against a supplied home directory.
    /// An empty home directory leaves a leading tilde literal.
    pub fn notes_dir_from(&self, home: &Path) -> PathBuf {
        let path = self.notes_dir.as_deref().unwrap_or(DEFAULT_NOTES_DIR);
        if !home.as_os_str().is_empty() {
            if path == "~" {
                return home.to_path_buf();
            }
            if let Some(rest) = path.strip_prefix("~/") {
                return home.join(rest);
            }
        }
        PathBuf::from(path)
    }

    /// The saved query in one hotkey slot, if set.
    pub fn saved_query(&self, slot: &str) -> Option<&str> {
        self.saved_searches
            .iter()
            .find(|(k, _)| k == slot)
            .map(|(_, v)| v.as_str())
    }
}

type Pairs = Vec<(String, String)>;

fn put(pairs: &mut Pairs, key: &str, value: Option<String>) {
    let at = pairs.iter().position(|(name, _)| name == key);
    match (at, value) {
        (Some(at), Some(value)) => pairs[at].1 = value,
        (Some(at), None) => drop(pairs.remove(at)),
        (None, Some(value)) => pairs.push((key.to_owned(), value)),
        (None, None) => {}
    }
}

fn merge_pairs(ours: &Pairs, base: &Pairs, now: &mut Pairs) {
    let get = |pairs: &Pairs, key: &str| {
        let pair = pairs.iter().find(|(name, _)| name == key);
        pair.map(|(_, value)| value.clone())
    };
    for (key, _) in base.iter().filter(|(key, _)| get(ours, key).is_none()) {
        put(now, key, None);
    }
    for (key, value) in ours {
        if get(base, key).as_ref() != Some(value) {
            put(now, key, Some(value.clone()));
        }
    }
}

fn config_path(override_path: Option<&str>, xdg: Option<&str>, home: Option<&str>) -> PathBuf {
    if let Some(path) = override_path.filter(|value| !value.is_empty()) {
        return PathBuf::from(path);
    }
    if let Some(path) = xdg.filter(|value| !value.is_empty()) {
        return Path::new(path).join("commonplace/config.toml");
    }
    Path::new(home.unwrap_or_default()).join(".config/commonplace/config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_path_prefers_the_first_nonempty_environment_value() {
        let custom = Some("/scratch/custom.toml");
        let xdg = Some("/scratch/xdg");
        let home = Some("/scratch/home");
        for (override_path, xdg, home, expected) in [
            (custom, xdg, home, "/scratch/custom.toml"),
            (Some(""), xdg, home, "/scratch/xdg/commonplace/config.toml"),
            (
                None,
                Some(""),
                home,
                "/scratch/home/.config/commonplace/config.toml",
            ),
            (None, None, None, ".config/commonplace/config.toml"),
            (
                Some(""),
                Some(""),
                Some(""),
                ".config/commonplace/config.toml",
            ),
        ] {
            assert_eq!(config_path(override_path, xdg, home), Path::new(expected));
        }
    }

    #[test]
    fn notes_dir_expands_tilde_only_when_a_home_is_available() {
        let home = Path::new("/scratch/home");
        for (value, expected) in [
            (None, "/scratch/home/Documents/Notes"),
            (Some("~"), "/scratch/home"),
            (Some("~/Writing"), "/scratch/home/Writing"),
            (Some("~elsewhere"), "~elsewhere"),
        ] {
            let config = Config {
                notes_dir: value.map(str::to_owned),
                ..Config::default()
            };
            assert_eq!(config.notes_dir_from(home), Path::new(expected));
            assert_eq!(
                config.notes_dir_from(Path::new("")),
                Path::new(value.unwrap_or(DEFAULT_NOTES_DIR))
            );
        }
    }

    #[test]
    fn parses_the_pinned_shape() {
        let config = parse_config(
            "# comment\nnotes_dir = \"/home/me/Notes\"\n\n[saved_searches]\n\"1\" = \"query one\"\n\"0\" = \"#tagged\"\n",
        )
        .unwrap();
        assert_eq!(config.notes_dir.as_deref(), Some("/home/me/Notes"));
        assert_eq!(
            config.saved_searches,
            vec![
                ("1".to_owned(), "query one".to_owned()),
                ("0".to_owned(), "#tagged".to_owned()),
            ]
        );
    }

    #[test]
    fn saving_changes_keeps_what_another_program_set() {
        let path = std::env::temp_dir().join(format!("cp-merge-{}.toml", std::process::id()));
        let parse = |text: &str| parse_config(text).unwrap();
        let base = parse(
            "notes_dir = \"/a\"\nshelf = \"true\"\nold = \"x\"\n\n[saved_searches]\n1 = \"one\"\n",
        );
        // The CLI moves the folder and saves a search meanwhile.
        fs::write(
            &path,
            "notes_dir = \"/b\"\nshelf = \"true\"\nold = \"x\"\n\n[saved_searches]\n1 = \"one\"\n2 = \"two\"\n",
        )
        .unwrap();
        let mut ours = base.clone();
        ours.last_query = Some("moon".into());
        ours.set_extra("old", None);
        ours.set_extra("new", Some("y".into()));
        ours.saved_searches.clear();
        let now = ours.save_changes(&base, &path).unwrap();
        assert_eq!(now, Config::load(&path).unwrap());
        assert_eq!(now.notes_dir.as_deref(), Some("/b"));
        assert_eq!(now.last_query.as_deref(), Some("moon"));
        assert_eq!((now.extra("old"), now.extra("new")), (None, Some("y")));
        assert_eq!(now.extra("shelf"), Some("true"));
        assert_eq!(now.saved_searches, [("2".to_owned(), "two".to_owned())]);

        fs::write(&path, "broken").unwrap();
        assert!(ours.save_changes(&base, &path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "broken");
        fs::remove_file(&path).unwrap();
    }

    #[test]
    fn round_trips_keys_and_values() {
        let config = parse_config(
            "notes_dir = \"a\\\\b \\\"q\\\"\"\n\n[saved_searches]\n\"3\" = \"line\\nbreak\"\n",
        )
        .unwrap();
        assert_eq!(
            config.notes_dir.as_deref(),
            Some("a\\b \"q\"".to_string().as_str())
        );
        assert_eq!(config.saved_searches[0].1, "line\nbreak");
        let written = write_config(&config);
        let reparsed = parse_config(&written).unwrap();
        assert_eq!(config, reparsed);
    }

    #[test]
    fn foreign_keys_survive_a_set_round_trip() {
        let config = parse_config("notes_dir = \"/n\"\ncustom_thing = \"kept\"\n").unwrap();
        assert_eq!(
            config.extra_keys,
            vec![("custom_thing".to_owned(), "kept".to_owned())]
        );
        let reparsed = parse_config(&write_config(&config)).unwrap();
        assert_eq!(config, reparsed);
    }

    #[test]
    fn quoted_keys_round_trip_and_duplicates_are_rejected() {
        let config = parse_config(
            r###"
"#foo" = "keep"
"a.b" = "that"
"a=\"name\"" = "too"
"###,
        )
        .unwrap();
        assert_eq!(config.extra("#foo"), Some("keep"));
        assert_eq!(config.extra("a.b"), Some("that"));
        assert_eq!(config.extra("a=\"name\""), Some("too"));
        assert_eq!(parse_config(&write_config(&config)).unwrap(), config);
        assert!(matches!(
            parse_config("some_key = \"first\"\n\"some_key\" = \"second\""),
            Err(ConfigError::Parse { line: 2, .. })
        ));
    }

    #[test]
    fn missing_file_is_defaults_not_an_error() {
        let config = Config::load(Path::new("/nonexistent/commonplace/config.toml")).unwrap();
        assert_eq!(config, Config::default());
    }

    #[test]
    fn malformed_configs_are_parse_errors_with_line_numbers() {
        let e = parse_config("notes_dir = unquoted\n").unwrap_err();
        assert!(matches!(e, ConfigError::Parse { line: 1, .. }));
        let e = parse_config("[other]\nx = \"1\"\n").unwrap_err();
        assert!(matches!(e, ConfigError::Parse { line: 1, .. }));
        let e = parse_config("[saved_searches]\n\"12\" = \"q\"\n").unwrap_err();
        assert!(matches!(e, ConfigError::Parse { line: 2, .. }));
        let e = parse_config("notes_dir = \"a\"\nnotes_dir = \"b\"\n").unwrap_err();
        assert!(matches!(e, ConfigError::Parse { line: 2, .. }));
        let e = parse_config("notes_dir = \"a\\x\"\n").unwrap_err();
        assert!(matches!(e, ConfigError::Parse { line: 1, .. }));
    }

    #[test]
    fn tilde_expands_against_home() {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/home/test".to_owned());
        let config = parse_config("notes_dir = \"~/Documents/Notes\"\n").unwrap();
        assert_eq!(
            config.notes_dir(),
            PathBuf::from(home).join("Documents/Notes")
        );
    }

    /// Settings changed from several places at once are all kept, from
    /// the first write on (#11).
    #[test]
    fn changes_made_at_once_are_all_kept() {
        let folder = std::env::temp_dir().join(format!("commonplace-turns-{}", std::process::id()));
        let path = folder.join("config.toml");
        std::thread::scope(|scope| {
            for writer in 0..4 {
                let path = &path;
                scope.spawn(move || {
                    for step in 0..5 {
                        let base = Config::default();
                        let mut ours = base.clone();
                        ours.extra_keys
                            .push((format!("key_{writer}_{step}"), "x".into()));
                        ours.save_changes(&base, path).unwrap();
                    }
                });
            }
        });
        let kept = Config::load(&path).unwrap();
        let left = fs::read_dir(&folder).unwrap().count();
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(kept.extra_keys.len(), 20, "{:?}", kept.extra_keys);
        assert_eq!(left, 1, "no staging files stay behind");
    }
}
