//! Web pages as notes: fetch the page, keep the article, and write it
//! as Markdown (spec row 45).

use dom_smoothie::Readability;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use htmd::HtmlToMarkdown;
use htmd::options::{BulletListMarker, HrStyle, Options};
use webkit6::soup;
use webkit6::soup::prelude::*;

/// Larger than any article, small enough to refuse a video.
const PAGE_LIMIT: usize = 8 * 1024 * 1024;
const TITLE_LIMIT: usize = 120;

#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub title: String,
    pub body: String,
}

/// An address that can be fetched.
pub fn web_address(input: &str) -> Option<glib::Uri> {
    let uri = glib::Uri::parse(input.trim(), glib::UriFlags::ENCODED).ok()?;
    (matches!(uri.scheme().as_str(), "http" | "https") && uri.host().is_some()).then_some(uri)
}

/// Turn HTML into a note. `reader` keeps the article and drops the
/// menus around it; a page with no article is kept whole.
pub fn from_html(html: &str, url: Option<&str>, reader: bool) -> Result<Imported, String> {
    let page =
        Readability::new(html, url, None).map_err(|error| format!("Unreadable page: {error}"))?;
    let mut title = page.doc.select("title").text().trim().to_owned();
    let mut article = None;
    if reader {
        // Parsing takes the page apart, so it works on its own copy.
        let parsed = Readability::new(html, url, None).and_then(|mut page| page.parse());
        if let Ok(found) = parsed {
            title = found.title;
            article = Some(found.content.to_string());
        }
    }
    let html = article.unwrap_or_else(|| {
        if let Some(base) = url {
            for (query, name) in [("a[href]", "href"), ("img[src]", "src")] {
                for node in page.doc.select(query).iter() {
                    let link = node.attr_or(name, "");
                    if !link.starts_with('#')
                        && let Ok(full) =
                            glib::Uri::resolve_relative(Some(base), &link, glib::UriFlags::ENCODED)
                    {
                        node.set_attr(name, &full);
                    }
                }
            }
        }
        page.doc.html().to_string()
    });
    let markdown = HtmlToMarkdown::builder()
        .options(Options {
            hr_style: HrStyle::Dashes,
            bullet_list_marker: BulletListMarker::Dash,
            ul_bullet_spacing: 1,
            ol_number_spacing: 1,
            ..Options::default()
        })
        .skip_tags(vec![
            "head", "script", "style", "noscript", "template", "svg", "iframe", "form", "button",
        ])
        .build()
        .convert(html.as_str())
        .map_err(|error| error.to_string())?;
    let mut title = clean_title(&title);
    let mut body = markdown.trim();
    // A page usually opens with its own title, whole where the one
    // from the browser tab may be cut or carry the site's name.
    let (first, rest) = body.split_once('\n').unwrap_or((body, ""));
    let heading = clean_title(first);
    if first.starts_with('#')
        && !heading.is_empty()
        && !title.is_empty()
        && (title.starts_with(&heading) || heading.starts_with(&title) || heading.ends_with(&title))
    {
        title = heading;
        body = rest.trim_start();
    }
    let mut text = String::new();
    if let Some(url) = url {
        text = format!("From <{url}>\n\n");
    }
    text.push_str(body);
    text.push('\n');
    Ok(Imported { title, body: text })
}

/// One line, without the slashes that would make folders.
pub fn clean_title(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    let line = words.join(" ").replace('/', "-");
    let line = line.trim_start_matches(['.', '#', ' ']);
    line.chars().take(TITLE_LIMIT).collect::<String>()
}

/// Fetch an address. The answer comes on the main loop, as text and
/// its content type.
pub fn fetch(uri: &glib::Uri, done: impl FnOnce(Result<(String, String), String>) + 'static) {
    let message = soup::Message::from_uri("GET", uri);
    let session = soup::Session::new();
    session.set_timeout(20);
    session.set_user_agent("Mozilla/5.0 (compatible; Commonplace)");
    glib::spawn_future_local(async move {
        let fetched = async {
            let stream = session
                .send_future(&message, glib::Priority::DEFAULT)
                .await
                .map_err(|error| error.to_string())?;
            let status = message.status_code();
            if status != 200 {
                return Err(format!("The site answered with error {status}."));
            }
            let mut bytes = Vec::new();
            loop {
                let part = stream
                    .read_bytes_future(64 * 1024, glib::Priority::DEFAULT)
                    .await
                    .map_err(|error| error.to_string())?;
                if part.is_empty() {
                    break;
                }
                bytes.extend_from_slice(&part);
                if bytes.len() > PAGE_LIMIT {
                    return Err("It is larger than 8 MiB.".to_owned());
                }
            }
            let (kind, charset) = message
                .response_headers()
                .and_then(|headers| headers.content_type())
                .map(|(kind, more)| (kind.to_string(), more.get("charset").cloned()))
                .unwrap_or_default();
            Ok((decode(&bytes, charset.as_deref()), kind))
        };
        done(fetched.await);
    });
}

/// Bytes to text by the declared encoding, the page's own, or UTF-8.
pub fn decode(bytes: &[u8], charset: Option<&str>) -> String {
    if let Ok(text) = std::str::from_utf8(bytes) {
        return text.trim_start_matches('\u{feff}').to_owned();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let own = head.split_once("charset=").map(|(_, rest)| {
        rest.trim_start_matches(['"', '\''])
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric() || "-_".contains(*ch))
            .collect::<String>()
    });
    [charset.map(str::to_owned), own, Some("windows-1252".into())]
        .into_iter()
        .flatten()
        .find_map(|name| {
            let (text, _) = glib::IConv::new("UTF-8", name.as_str())?
                .convert(bytes)
                .ok()?;
            String::from_utf8(text.to_vec()).ok()
        })
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned())
}

/// Fetch a page and turn it into a note, off the main thread where it
/// takes time.
pub fn page(uri: &glib::Uri, reader: bool, done: impl FnOnce(Result<Imported, String>) + 'static) {
    let address = uri.to_str().to_string();
    fetch(uri, move |fetched| {
        let (text, kind) = match fetched {
            Ok(fetched) => fetched,
            Err(error) => return done(Err(error)),
        };
        let html = kind.is_empty() || kind.contains("html") || kind.contains("xml");
        if !html && !kind.starts_with("text/") {
            return done(Err(format!("It is {kind}, not a page of text.")));
        }
        glib::spawn_future_local(async move {
            let note = gio::spawn_blocking(move || {
                if html {
                    return from_html(&text, Some(&address), reader);
                }
                let name = address.split(['?', '#']).next().unwrap_or_default();
                let name = name.trim_end_matches('/').rsplit('/').next();
                Ok(Imported {
                    title: clean_title(name.unwrap_or_default()),
                    body: format!("From <{address}>\n\n{text}"),
                })
            });
            done(
                note.await
                    .unwrap_or_else(|_| Err("The page could not be read.".into())),
            );
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r##"<html><head><title>Marginalia / A History</title>
<script>track()</script></head><body><nav><a href="/home">Home</a> <a href="/shop">Shop</a></nav>
<article><h1>Marginalia / A History</h1>
<p>Coleridge <em>invented</em> the word in 1819, and then he could not stop writing in the books his friends lent him, which made them worth more.</p>
<h2>Why it matters</h2>
<p>A margin is the <strong>cheapest index</strong> ever made, and every reader who has kept one knows it. See <a href="/locke">Locke</a> for the other way.</p>
<ul><li>pencil</li><li>ink</li></ul>
<pre><code>find me</code></pre>
<p>The habit went away when books became cheap, and came back when they became files, because a file has no margins at all.</p>
</article><footer>Cookies, terms, and other small print.</footer></body></html>"##;

    #[test]
    fn a_page_becomes_a_readable_note() {
        let note = from_html(PAGE, Some("https://a.org/x"), true).unwrap();
        assert_eq!(note.title, "Marginalia - A History", "{}", note.body);
        let body = &note.body;
        assert!(
            body.starts_with("From <https://a.org/x>\n\nColeridge *invented*"),
            "{body}"
        );
        for part in [
            "\n## Why it matters\n",
            "**cheapest index**",
            "[Locke](https://a.org/locke)",
            "\n- pencil\n- ink\n",
            "```\nfind me\n```",
        ] {
            assert!(body.contains(part), "{part:?} in {body}");
        }
        assert!(
            !body.contains("Cookies") && !body.contains("Shop"),
            "{body}"
        );
    }

    #[test]
    fn the_whole_page_keeps_everything_but_scripts() {
        let note = from_html(PAGE, Some("https://a.org/x"), false).unwrap();
        assert!(
            note.body.contains("[Shop](https://a.org/shop)"),
            "{}",
            note.body
        );
        assert!(note.body.contains("Cookies"));
        assert!(!note.body.contains("track()"));
        // A fragment without an article still converts.
        let note = from_html("<p>Just <b>this</b></p>", None, true).unwrap();
        assert_eq!(note.body, "Just **this**\n");
        // Without a page title, or with another one, a heading is text.
        let note = from_html("<h2>Hi</h2><p>there</p>", None, false).unwrap();
        assert_eq!(
            (note.title.as_str(), note.body.as_str()),
            ("", "## Hi\n\nthere\n")
        );
        let page = "<title>Field notes on rust</title><h1>Notes</h1><p>x</p>";
        let note = from_html(page, None, false).unwrap();
        assert!(note.body.starts_with("# Notes\n"), "{}", note.body);
    }

    #[test]
    fn titles_and_encodings_are_cleaned() {
        assert_eq!(clean_title("  ../AC/DC \n live "), "-AC-DC live");
        assert_eq!(clean_title("# Heading"), "Heading");
        assert_eq!(decode(b"caf\xe9", None), "café");
        assert_eq!(
            decode(b"<meta charset=\"iso-8859-2\">\xb3", None),
            "<meta charset=\"iso-8859-2\">ł"
        );
        assert!(web_address("https://a.org/%C3%A9").is_some());
        assert!(web_address("file:///etc/passwd").is_none());
    }
}
