//! What a link to the app asks for: `commonplace://find/…` and the
//! rest of nvALT's route table (delta §3), with nvUltra's `find`.

/// The schemes answered. The last two are upstream's, so a link
/// written for nvALT works once its scheme is handed here.
const SCHEMES: [&str; 4] = ["commonplace", "x-nvultra", "nvalt", "nv"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    /// Search, or open the note these words name.
    Find(String),
    /// Create a note.
    Make {
        title: String,
        body: Body,
        tags: Vec<String>,
    },
    /// Fetch a web page and keep it as a note.
    Page {
        url: String,
        title: String,
        tags: Vec<String>,
        /// Keep only the article. `None` leaves it to the settings.
        reader: Option<bool>,
    },
    /// Install a theme from a web address or a file.
    Theme(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    Text(String),
    Html(String),
}

impl Route {
    pub fn parse(link: &str) -> Option<Self> {
        let (scheme, rest) = link.trim().split_once(':')?;
        if !SCHEMES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(scheme))
        {
            return None;
        }
        let rest = rest.trim_start_matches('/');
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let (host, tail) = path.split_once('/').unwrap_or((path, ""));
        let value = |name: &str| {
            let mut pairs = query.split('&').filter_map(|pair| pair.split_once('='));
            let found = pairs.find(|(key, _)| key.eq_ignore_ascii_case(name));
            found
                .map(|(_, value)| decode(value))
                .filter(|value| !value.is_empty())
        };
        let text = |name: &str| value(name).unwrap_or_default();
        let tags = || {
            text("tags")
                .split(',')
                .map(|tag| tag.trim().to_owned())
                .filter(|tag| !tag.is_empty())
                .collect()
        };
        let page = |url: String| Route::Page {
            url,
            title: text("title"),
            tags: tags(),
            reader: value("readability").map(|on| !matches!(on.as_str(), "0" | "false" | "no")),
        };
        Some(match host.to_ascii_lowercase().as_str() {
            "find" => {
                let words = decode(tail.trim_end_matches('/'));
                Route::Find(if words.is_empty() { text("txt") } else { words })
            }
            "make" | "markdownify" => match (value("url"), value("html")) {
                (Some(url), _) => page(url),
                (None, Some(html)) => Route::Make {
                    title: text("title"),
                    body: Body::Html(html),
                    tags: tags(),
                },
                (None, None) => Route::Make {
                    title: text("title"),
                    body: Body::Text(text("txt")),
                    tags: tags(),
                },
            },
            "add-theme" | "import-theme" | "addtheme" => {
                Route::Theme(value("url").or_else(|| value("path"))?)
            }
            _ => Route::Find(decode(path.trim_end_matches('/'))),
        })
    }
}

/// Keep a link title on one line. Relative slash paths are checked by the store.
pub(super) fn note_title(title: &str) -> String {
    title
        .split(|ch: char| ch.is_whitespace() || ch.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// A link that opens the note with this title.
pub fn link_to(title: &str) -> String {
    let mut link = String::from("commonplace://find/");
    for byte in title.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
            link.push(byte as char);
        } else {
            link.push_str(&format!("%{byte:02X}"));
        }
    }
    link
}

/// Undo percent escapes. A stray `%` stays as written.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = bytes
            .get(at + 1..at + 3)
            .filter(|pair| bytes[at] == b'%' && pair.iter().all(u8::is_ascii_hexdigit))
            .and_then(|pair| std::str::from_utf8(pair).ok())
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        out.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    let text = String::from_utf8_lossy(&out).replace("\r\n", "\n");
    text.chars()
        .filter(|&ch| ch == '\n' || ch == '\t' || !ch.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_title_is_one_line_and_keeps_relative_folder_separators() {
        let Some(Route::Make { title, .. }) =
            Route::parse("commonplace://make?title=Travel%2FNew%0AYork%09Notes&txt=body")
        else {
            panic!("expected a note creation route");
        };
        assert_eq!(note_title(&title), "Travel/New York Notes");
        assert_eq!(note_title("../Outside"), "../Outside");
    }

    fn find(words: &str) -> Option<Route> {
        Some(Route::Find(words.into()))
    }

    #[test]
    fn find_takes_both_upstream_shapes() {
        for link in [
            "commonplace://find/black%20holes",
            "commonplace://find/black holes/",
            "nvalt://find/black%20holes/?NV=k3Jd",
            "x-nvultra://find?txt=black%20holes",
            "x-nvultra://find/?txt=black%20holes",
            "NV://FIND/black%20holes",
            "commonplace:find/black%20holes",
            // Anything else is words to search for.
            "commonplace://black%20holes",
        ] {
            assert_eq!(Route::parse(link), find("black holes"), "{link}");
        }
        assert_eq!(Route::parse("commonplace://"), find(""));
        assert_eq!(Route::parse("commonplace://find/a%2Fb%231"), find("a/b#1"));
        assert_eq!(Route::parse("https://find/words"), None);
        assert_eq!(Route::parse("notes.md"), None);
    }

    #[test]
    fn make_reads_every_field() {
        assert_eq!(
            Route::parse("commonplace://make?title=A%20b&txt=one%0D%0Atwo%00&tags=x,%20y%20z,"),
            Some(Route::Make {
                title: "A b".into(),
                body: Body::Text("one\ntwo".into()),
                tags: vec!["x".into(), "y z".into()],
            })
        );
        assert_eq!(
            Route::parse("nvalt://markdownify?html=%3Cb%3Ehi%3C/b%3E"),
            Some(Route::Make {
                title: String::new(),
                body: Body::Html("<b>hi</b>".into()),
                tags: vec![],
            })
        );
        // A page address wins over the text beside it.
        for (host, readability, reader) in [
            ("make", "", None),
            ("markdownify", "&readability=0", Some(false)),
            ("markdownify", "&readability=1", Some(true)),
        ] {
            assert_eq!(
                Route::parse(&format!(
                    "commonplace://{host}?txt=x&url=https%3A%2F%2Fa.org%2F%3Fb%3D1{readability}"
                )),
                Some(Route::Page {
                    url: "https://a.org/?b=1".into(),
                    title: String::new(),
                    tags: vec![],
                    reader,
                })
            );
        }
    }

    #[test]
    fn themes_need_a_source() {
        for link in [
            "nvalt://add-theme?url=https%3A%2F%2Fa.org%2FPaper.theme",
            "commonplace://import-theme?path=https://a.org/Paper.theme",
        ] {
            let source = Route::Theme("https://a.org/Paper.theme".into());
            assert_eq!(Route::parse(link), Some(source));
        }
        assert_eq!(Route::parse("commonplace://add-theme"), None);
    }

    #[test]
    fn a_link_to_a_note_reads_back() {
        for title in ["Été à Paris", "50% of a/b #1?", "Plain"] {
            assert_eq!(Route::parse(&link_to(title)), find(title));
        }
        assert_eq!(decode("100%"), "100%");
        assert_eq!(decode("%zz%4"), "%zz%4");
        assert_eq!(decode("%é"), "%é");
    }
}
