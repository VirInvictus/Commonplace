//! Web pages as notes: fetch the page, keep the article, and write it
//! as Markdown (spec row 45).

use std::net::IpAddr;
use std::time::Duration;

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
const TRANSFER_LIMIT: Duration = Duration::from_secs(30);
const REDIRECT_LIMIT: usize = 5;

#[derive(Debug, PartialEq, Eq)]
pub struct Imported {
    pub title: String,
    pub body: String,
}

/// An address that can be fetched.
pub fn web_address(input: &str) -> Option<glib::Uri> {
    let uri = glib::Uri::parse(input.trim(), glib::UriFlags::ENCODED).ok()?;
    is_web_address(&uri).then_some(uri)
}

fn is_web_address(uri: &glib::Uri) -> bool {
    matches!(uri.scheme().as_str(), "http" | "https")
        && uri.host().is_some_and(|host| !host.is_empty())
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FetchSource {
    EnteredAddress,
    ExternalLink,
}

pub struct Fetched {
    pub text: String,
    pub kind: String,
    pub address: glib::Uri,
}

/// Cover resolution, redirects, and every body read with one deadline.
pub fn fetch(
    uri: glib::Uri,
    source: FetchSource,
    done: impl FnOnce(Result<Fetched, String>) + 'static,
) {
    glib::spawn_future_local(async move {
        let result = glib::future_with_timeout(TRANSFER_LIMIT, download(uri, source))
            .await
            .unwrap_or_else(|_| Err("The transfer took longer than 30 seconds.".into()));
        done(result);
    });
}

async fn download(mut address: glib::Uri, source: FetchSource) -> Result<Fetched, String> {
    for redirects in 0..=REDIRECT_LIMIT {
        let message = soup::Message::from_uri("GET", &address);
        message.set_flags(soup::MessageFlags::NO_REDIRECT);
        let (_session, stream) = send(&address, &message, source).await?;
        let status = message.status_code();
        let headers = message.response_headers();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = headers.and_then(|headers| headers.one("Location"));
            address = next_address(&address, location.as_deref(), redirects)?;
            continue;
        }
        if status != 200 {
            return Err(format!("The site answered with error {status}."));
        }
        let (kind, charset) = headers
            .and_then(|headers| headers.content_type())
            .map(|(kind, more)| (kind.to_string(), more.get("charset").cloned()))
            .unwrap_or_default();
        let mut bytes = Vec::new();
        loop {
            let part = stream
                .read_bytes_future(64 * 1024, glib::Priority::DEFAULT)
                .await
                .map_err(|error| error.to_string())?;
            if part.is_empty() {
                break;
            }
            if part.len() > PAGE_LIMIT - bytes.len() {
                return Err("It is larger than 8 MiB.".into());
            }
            bytes.extend_from_slice(&part);
        }
        return Ok(Fetched {
            text: decode(&bytes, charset.as_deref()),
            kind,
            address,
        });
    }
    unreachable!("the redirect limit stops the final iteration")
}

fn next_address(
    current: &glib::Uri,
    location: Option<&str>,
    redirects: usize,
) -> Result<glib::Uri, String> {
    if redirects >= REDIRECT_LIMIT {
        return Err("The site redirected too many times.".into());
    }
    location
        .filter(|location| !location.is_empty())
        .and_then(|location| {
            current
                .parse_relative(location, glib::UriFlags::ENCODED)
                .ok()
        })
        .filter(is_web_address)
        .ok_or_else(|| "The site did not redirect to a web address.".into())
}

async fn send(
    uri: &glib::Uri,
    message: &soup::Message,
    source: FetchSource,
) -> Result<(soup::Session, gio::InputStream), String> {
    let session = soup::Session::builder()
        .timeout(20)
        .user_agent("Mozilla/5.0 (compatible; Commonplace)");
    let session = if source == FetchSource::ExternalLink {
        let host = uri
            .host()
            .filter(|_| uri.userinfo().is_none())
            .ok_or_else(|| "Use a public web address without a username or password.".to_owned())?;
        let addresses = gio::Resolver::default()
            .lookup_by_name_future(&host)
            .await
            .map_err(|error| error.to_string())?;
        let address = addresses
            .iter()
            .find(|address| address.to_str().parse().is_ok_and(public_address))
            .ok_or_else(|| "Links can fetch only public web addresses.".to_owned())?;
        let port =
            u16::try_from(uri.port()).unwrap_or(if uri.scheme() == "https" { 443 } else { 80 });
        let endpoint = gio::InetSocketAddress::new(address, port);
        use_tls_identity(message, gio::NetworkAddress::new(&host, port));
        // Connect to the address just checked. The HTTP Host and TLS
        // identity still use the original name, with normal certificate checks.
        session
            .remote_connectable(&endpoint)
            .proxy_resolver(&gio::SimpleProxyResolver::new(None, &[] as &[&str]))
            .build()
    } else {
        session.build()
    };
    let stream = session
        .send_future(message, glib::Priority::DEFAULT)
        .await
        .map_err(|error| error.to_string())?;
    Ok((session, stream))
}

fn use_tls_identity(message: &soup::Message, identity: gio::NetworkAddress) {
    // The stream is absent during resolution. The typed Soup binding
    // assumes it is always present and panics on those events.
    message.connect_local("network-event", false, move |args| {
        if args[1].get::<gio::SocketClientEvent>().ok()
            == Some(gio::SocketClientEvent::TlsHandshaking)
            && let Ok(Some(stream)) = args[2].get::<Option<gio::IOStream>>()
            && let Some(tls) = stream.dynamic_cast_ref::<gio::TlsClientConnection>()
        {
            tls.set_server_identity(&identity);
        }
        None
    });
}

fn public_address(address: IpAddr) -> bool {
    match address.to_canonical() {
        IpAddr::V4(address) => {
            let [a, b, c, _] = address.octets();
            !address.is_private()
                && !address.is_loopback()
                && !address.is_link_local()
                && !address.is_documentation()
                && !matches!(
                    (a, b, c),
                    (0 | 224..=255, _, _)
                        | (100, 64..=127, _)
                        | (192, 0, 0)
                        | (192, 88, 99)
                        | (198, 18 | 19, _)
                )
        }
        IpAddr::V6(address) => {
            let [a, b, ..] = address.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!((a, b), (0x2001, 0..=0x1ff | 0xdb8) | (0x2002 | 0x3fff, _))
        }
    }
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
pub fn page(
    uri: glib::Uri,
    reader: bool,
    source: FetchSource,
    done: impl FnOnce(Result<Imported, String>) + 'static,
) {
    fetch(uri, source, move |fetched| {
        let Fetched {
            text,
            kind,
            address,
        } = match fetched {
            Ok(fetched) => fetched,
            Err(error) => return done(Err(error)),
        };
        let html = kind.is_empty() || kind.contains("html") || kind.contains("xml");
        if !html && !kind.starts_with("text/") {
            return done(Err(format!("It is {kind}, not a page of text.")));
        }
        let address = address.to_str();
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

    #[test]
    fn external_import_addresses_must_be_public() {
        for address in [
            "127.0.0.1",
            "10.0.0.1",
            "169.254.1.1",
            "::1",
            "fc00::1",
            "fe80::1",
        ] {
            assert!(!public_address(address.parse().unwrap()), "{address}");
        }
        for address in ["1.1.1.1", "2606:4700::1111"] {
            assert!(public_address(address.parse().unwrap()), "{address}");
        }
    }

    #[test]
    fn page_redirects_have_one_limit_and_keep_relative_locations() {
        let base = web_address("https://example.org/articles/start").unwrap();
        let destination = next_address(&base, Some("next"), 0).unwrap();
        assert_eq!(destination.to_str(), "https://example.org/articles/next");
        assert!(next_address(&base, Some("next"), REDIRECT_LIMIT).is_err());
        assert!(next_address(&base, Some("mailto:reader@example.org"), 0).is_err());
        assert!(next_address(&base, None, 0).is_err());
    }

    #[test]
    fn tls_identity_waits_for_a_stream() {
        let uri = web_address("https://example.org").unwrap();
        let message = soup::Message::from_uri("GET", &uri);
        use_tls_identity(&message, gio::NetworkAddress::new("example.org", 443));
        message.emit_by_name::<()>(
            "network-event",
            &[&gio::SocketClientEvent::Resolving, &None::<gio::IOStream>],
        );
    }
}
