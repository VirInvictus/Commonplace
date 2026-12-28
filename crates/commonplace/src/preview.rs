//! The local WebKit preview, with a persistent page and in-place swaps.

use std::cell::{Cell, RefCell};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use webkit6::prelude::*;

use crate::preview_model::{Rendered, html_escape};

const SCHEME: &str = "commonplace-preview";
const BASE: &str = "commonplace-preview://local/";
const CSS: &str = include_str!("../assets/preview/preview.css");
const SCRIPT: &str = include_str!("../assets/preview/preview.js");
const KATEX: &str = include_str!("../assets/preview/katex.js");
const KATEX_CSS: &str = include_str!("../assets/preview/katex.css");
const MERMAID: &str = include_str!("../assets/preview/mermaid.js");
const HIGHLIGHT: &str = include_str!("../assets/preview/highlight.js");
const HIGHLIGHT_LIGHT: &str = include_str!("../assets/preview/highlight-light.css");
const HIGHLIGHT_DARK: &str = include_str!("../assets/preview/highlight-dark.css");
const ASSET_LIMIT: usize = 1024 * 1024;

macro_rules! fonts {
    ($($name:literal),+ $(,)?) => {
        const FONTS: &[(&str, &[u8])] = &[
            $(($name, include_bytes!(concat!("../assets/preview/fonts/", $name)))),+
        ];
    };
}
fonts!(
    "SourceSerif4Variable-Roman.woff2",
    "SourceSerif4Variable-Italic.woff2",
    "KaTeX_AMS-Regular.woff2",
    "KaTeX_Caligraphic-Bold.woff2",
    "KaTeX_Caligraphic-Regular.woff2",
    "KaTeX_Fraktur-Bold.woff2",
    "KaTeX_Fraktur-Regular.woff2",
    "KaTeX_Main-Bold.woff2",
    "KaTeX_Main-BoldItalic.woff2",
    "KaTeX_Main-Italic.woff2",
    "KaTeX_Main-Regular.woff2",
    "KaTeX_Math-BoldItalic.woff2",
    "KaTeX_Math-Italic.woff2",
    "KaTeX_SansSerif-Bold.woff2",
    "KaTeX_SansSerif-Italic.woff2",
    "KaTeX_SansSerif-Regular.woff2",
    "KaTeX_Script-Regular.woff2",
    "KaTeX_Size1-Regular.woff2",
    "KaTeX_Size2-Regular.woff2",
    "KaTeX_Size3-Regular.woff2",
    "KaTeX_Size4-Regular.woff2",
    "KaTeX_Typewriter-Regular.woff2",
);

const LIVE_SHELL: &str = r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="referrer" content="no-referrer">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src commonplace-preview:; style-src commonplace-preview: 'unsafe-inline'; font-src commonplace-preview:; img-src data:; connect-src 'none'; frame-src 'none'; base-uri 'none'; form-action 'none'">
<link rel="stylesheet" href="preview.css"><link rel="stylesheet" href="katex.css">
<link rel="stylesheet" href="highlight-light.css" media="(prefers-color-scheme: light)">
<link rel="stylesheet" href="highlight-dark.css" media="(prefers-color-scheme: dark)">
<style id="cp-theme"></style>
</head><body><main id="wrapper"></main>
<script defer src="katex.js"></script><script defer src="mermaid.js"></script>
<script defer src="highlight.js"></script><script defer src="preview.js"></script>
</body></html>"#;

#[derive(Default)]
struct Theme {
    css: String,
    template: String,
}

struct Page {
    title: String,
    identity: String,
    rendered: Rendered,
}

pub struct Preview {
    pub pane: gtk4::Box,
    web: webkit6::WebView,
    message: gtk4::Label,
    started: Cell<bool>,
    ready: Cell<bool>,
    page: RefCell<Option<Page>>,
    theme: RefCell<Theme>,
}

impl Preview {
    pub fn new() -> Rc<Self> {
        let context = webkit6::WebContext::new();
        if let Some(security) = context.security_manager() {
            security.register_uri_scheme_as_secure(SCHEME);
            security.register_uri_scheme_as_cors_enabled(SCHEME);
        }
        context.register_uri_scheme(SCHEME, serve_asset);
        let content = webkit6::UserContentManager::new();
        let web = webkit6::WebView::builder()
            .web_context(&context)
            .network_session(&webkit6::NetworkSession::new_ephemeral())
            .user_content_manager(&content)
            .vexpand(true)
            .hexpand(true)
            .build();
        web.set_zoom_level(1.0);
        web.connect_decide_policy(|_, decision, kind| decide_navigation(decision, kind));
        let pane = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
        let message = gtk4::Label::new(None);
        message.set_wrap(true);
        message.set_xalign(0.0);
        message.set_visible(false);
        pane.append(&web);
        pane.append(&message);
        pane.set_visible(false);

        let preview = Rc::new(Self {
            pane,
            web,
            message,
            started: Cell::new(false),
            ready: Cell::new(false),
            page: RefCell::new(None),
            theme: RefCell::new(load_theme()),
        });
        let weak = Rc::downgrade(&preview);
        preview.web.connect_load_changed(move |_, event| {
            if event == webkit6::LoadEvent::Finished
                && let Some(preview) = weak.upgrade()
            {
                preview.ready.set(true);
                preview.update_page();
            }
        });
        preview
    }

    pub fn connect_navigation(
        &self,
        on_wiki: impl Fn(&str) + 'static,
        on_line: impl Fn(usize) + 'static,
    ) {
        let Some(content) = self.web.user_content_manager() else {
            return;
        };
        content.register_script_message_handler("cpWiki", None);
        content.connect_script_message_received(Some("cpWiki"), move |_, value| {
            on_wiki(&value.to_str())
        });
        content.register_script_message_handler("cpLine", None);
        content.connect_script_message_received(Some("cpLine"), move |_, value| {
            if let Ok(line) = value.to_str().parse::<usize>() {
                on_line(line);
            }
        });
    }

    pub fn set_visible(&self, visible: bool) {
        self.pane.set_visible(visible);
        if visible && !self.started.replace(true) {
            self.web.load_html(LIVE_SHELL, Some(BASE));
        }
    }

    pub fn set_page(&self, title: String, identity: String, rendered: Rendered) {
        *self.page.borrow_mut() = Some(Page {
            title,
            identity,
            rendered,
        });
        self.update_page();
    }

    fn update_page(&self) {
        if !self.ready.get() || !self.pane.is_visible() {
            return;
        }
        let page = self.page.borrow();
        let Some(page) = page.as_ref() else {
            return;
        };
        let theme = self.theme.borrow();
        let markup = apply_template(
            &theme.template,
            &page.title,
            &page.rendered.markup,
            &theme.css,
        );
        let lines = page
            .rendered
            .source_lines
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let values = glib::VariantDict::new(None);
        values.insert("markup", markup.as_str());
        values.insert("mapping", lines.as_str());
        values.insert("identity", page.identity.as_str());
        values.insert("css", theme.css.as_str());
        self.web.call_async_javascript_function(
            "await window.cpUpdate(markup, mapping, identity, css);",
            Some(&values.end()),
            None,
            Some(BASE),
            gio::Cancellable::NONE,
            |result| {
                if let Err(error) = result {
                    eprintln!("commonplace: preview update: {error}");
                }
            },
        );
    }

    fn status(&self, message: &str) {
        self.message.set_visible(!message.is_empty());
        self.message.set_text(message);
    }

    pub fn save_html(
        self: &Rc<Self>,
        parent: &gtk4::ApplicationWindow,
        title: &str,
        rendered: &Rendered,
        report: impl Fn(&str) + 'static,
    ) {
        let document = export_document(title, &rendered.markup, &self.theme.borrow());
        let filename = commonplace_core::store::derive_filename(title, "html", |_| false);
        gtk4::FileDialog::builder()
            .title("Save as HTML")
            .initial_name(filename)
            .build()
            .save(Some(parent), gio::Cancellable::NONE, move |result| {
                let Ok(file) = result else {
                    return;
                };
                let result = file.replace_contents(
                    document.as_bytes(),
                    None,
                    false,
                    gio::FileCreateFlags::REPLACE_DESTINATION,
                    gio::Cancellable::NONE,
                );
                match result {
                    Ok(_) => report(""),
                    Err(error) => report(&format!("Could not save HTML. {error}")),
                }
            });
    }

    /// Theme choices beside the page they change.
    pub fn show_theme(self: &Rc<Self>, parent: &gtk4::ApplicationWindow) {
        let window = gtk4::Window::builder()
            .transient_for(parent)
            .title("Preview theme")
            .default_width(380)
            .build();
        vir_gtk::widgets::close_on_escape(&window);
        let items = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
        items.set_margin_top(14);
        items.set_margin_bottom(14);
        items.set_margin_start(14);
        items.set_margin_end(14);
        let file = gtk4::Button::with_label("Import CSS file");
        let template = gtk4::Button::with_label("Import HTML template");
        let url = gtk4::Entry::builder()
            .placeholder_text("https://…/theme.css")
            .build();
        let import = gtk4::Button::with_label("Import CSS from URL");
        let reset = gtk4::Button::with_label("Use default theme");
        items.append(&file);
        items.append(&template);
        items.append(&url);
        items.append(&import);
        items.append(&reset);
        window.set_child(Some(&items));
        window.present();

        for (button, asset) in [(file, "active.css"), (template, "active.html")] {
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |button| {
                let Some(parent) = button.root().and_downcast::<gtk4::Window>() else {
                    return;
                };
                let weak = weak.clone();
                gtk4::FileDialog::builder()
                    .title("Choose a preview theme asset")
                    .build()
                    .open(Some(&parent), gio::Cancellable::NONE, move |result| {
                        if let (Ok(file), Some(preview)) = (result, weak.upgrade())
                            && let Some(path) = file.path()
                        {
                            let result =
                                read_asset(&path).and_then(|text| write_asset(asset, &text));
                            preview.theme_result(result);
                        }
                    });
            });
        }
        let weak = Rc::downgrade(self);
        import.connect_clicked(move |_| {
            let Some(preview) = weak.upgrade() else {
                return;
            };
            let input = url.text();
            let Some(uri) = parse_theme_url(input.as_str()) else {
                preview.status("Enter an HTTP or HTTPS theme URL.");
                return;
            };
            let request = webkit6::soup::Message::from_uri("GET", &uri);
            let session = webkit6::soup::Session::new();
            session.set_timeout(15);
            let weak = Rc::downgrade(&preview);
            let message = request.clone();
            session.send_and_read_async(
                &request,
                glib::Priority::DEFAULT,
                gio::Cancellable::NONE,
                move |result| {
                    let Some(preview) = weak.upgrade() else {
                        return;
                    };
                    let outcome = if message.status() != webkit6::soup::Status::Ok {
                        Err(format!("Theme download returned {:?}", message.status()))
                    } else {
                        result
                            .map_err(|error| error.to_string())
                            .and_then(|bytes| decode_asset(&bytes))
                            .and_then(|text| write_asset("active.css", &text))
                    };
                    preview.theme_result(outcome);
                },
            );
        });
        let weak = Rc::downgrade(self);
        reset.connect_clicked(move |_| {
            if let Some(preview) = weak.upgrade() {
                preview.theme_result(
                    write_asset("active.css", "").and_then(|()| write_asset("active.html", "")),
                );
            }
        });
    }

    fn theme_result(&self, result: Result<(), String>) {
        match result {
            Ok(()) => {
                *self.theme.borrow_mut() = load_theme();
                self.status("");
                self.update_page();
            }
            Err(error) => self.status(&error),
        }
    }
}

fn serve_asset(request: &webkit6::URISchemeRequest) {
    let path = request.path().unwrap_or_default();
    let entry = match path.as_str() {
        "/preview.css" => Some(("text/css", CSS.as_bytes())),
        "/preview.js" => Some(("text/javascript", SCRIPT.as_bytes())),
        "/katex.css" => Some(("text/css", KATEX_CSS.as_bytes())),
        "/katex.js" => Some(("text/javascript", KATEX.as_bytes())),
        "/mermaid.js" => Some(("text/javascript", MERMAID.as_bytes())),
        "/highlight.js" => Some(("text/javascript", HIGHLIGHT.as_bytes())),
        "/highlight-light.css" => Some(("text/css", HIGHLIGHT_LIGHT.as_bytes())),
        "/highlight-dark.css" => Some(("text/css", HIGHLIGHT_DARK.as_bytes())),
        path => path
            .strip_prefix("/fonts/")
            .and_then(|name| FONTS.iter().find(|(file, _)| *file == name))
            .map(|(_, data)| ("font/woff2", *data)),
    };
    if let Some((mime, bytes)) = entry {
        let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from_static(bytes));
        request.finish(&stream, bytes.len() as i64, Some(mime));
    } else {
        request.finish_error(&mut glib::Error::new(
            gio::IOErrorEnum::NotFound,
            "Preview resource not found",
        ));
    }
}

fn decide_navigation(
    decision: &webkit6::PolicyDecision,
    kind: webkit6::PolicyDecisionType,
) -> bool {
    if !matches!(
        kind,
        webkit6::PolicyDecisionType::NavigationAction
            | webkit6::PolicyDecisionType::NewWindowAction
    ) {
        return false;
    }
    let Some(navigation) = decision.downcast_ref::<webkit6::NavigationPolicyDecision>() else {
        return false;
    };
    let Some(action) = navigation.navigation_action() else {
        return false;
    };
    let uri = action
        .request()
        .and_then(|request| request.uri())
        .unwrap_or_default();
    let local = uri == "about:blank"
        || uri == BASE
        || uri
            .strip_prefix(BASE)
            .is_some_and(|suffix| suffix.starts_with('#'));
    if local && kind == webkit6::PolicyDecisionType::NavigationAction {
        return false;
    }
    decision.ignore();
    if action.navigation_type() == webkit6::NavigationType::LinkClicked
        && matches!(
            uri.split_once(':').map(|(scheme, _)| scheme),
            Some("http" | "https" | "mailto")
        )
        && let Err(error) = gio::AppInfo::launch_default_for_uri(&uri, gio::AppLaunchContext::NONE)
    {
        eprintln!("commonplace: open preview link: {error}");
    }
    true
}

fn theme_folder() -> PathBuf {
    glib::user_data_dir()
        .join("commonplace")
        .join("preview-themes")
}

fn decode_asset(bytes: &[u8]) -> Result<String, String> {
    if bytes.len() > ASSET_LIMIT {
        return Err("A preview theme asset must be smaller than 1 MiB.".into());
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| "A preview theme asset must be UTF-8.".to_owned())
}

fn read_asset(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    use std::io::Read as _;
    let mut bytes = Vec::new();
    file.take((ASSET_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    decode_asset(&bytes)
}

fn write_asset(filename: &str, text: &str) -> Result<(), String> {
    let folder = theme_folder();
    fs::create_dir_all(&folder).map_err(|error| error.to_string())?;
    gio::File::for_path(folder.join(filename))
        .replace_contents(
            text.as_bytes(),
            None,
            false,
            gio::FileCreateFlags::NONE,
            gio::Cancellable::NONE,
        )
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn load_theme() -> Theme {
    let folder = theme_folder();
    Theme {
        css: read_asset(&folder.join("active.css")).unwrap_or_default(),
        template: read_asset(&folder.join("active.html")).unwrap_or_default(),
    }
}

fn parse_theme_url(input: &str) -> Option<glib::Uri> {
    let uri = glib::Uri::parse(input.trim(), glib::UriFlags::NONE).ok()?;
    (matches!(uri.scheme().as_str(), "http" | "https") && uri.host().is_some()).then_some(uri)
}

fn apply_template(template: &str, title: &str, markup: &str, style: &str) -> String {
    if !template.contains("{%content%}") {
        return markup.to_owned();
    }
    template
        .replace("{%title%}", &html_escape(title))
        .replace(
            "{%style%}",
            &format!("<style>{}</style>", style.replace('<', "\\3c ")),
        )
        .replace("{%content%}", markup)
}

fn inline_script(script: &str) -> String {
    script.replace("</script", "<\\/script")
}

/// Put the font files a stylesheet names inside it, so an exported
/// page reads the same on a machine without them.
fn embed_fonts(css: &str, wanted: impl Fn(&str) -> bool) -> String {
    let mut css = css.to_owned();
    for (name, data) in FONTS {
        let file = format!("fonts/{name}");
        if wanted(name) && css.contains(&file) {
            css = css.replace(
                &file,
                &format!("data:font/woff2;base64,{}", glib::base64_encode(data)),
            );
        }
    }
    css
}

fn export_document(title: &str, markup: &str, theme: &Theme) -> String {
    let mut css = embed_fonts(CSS, |name| {
        !name.contains("Italic")
            || ["<em", "<blockquote", "<h4", "<h5", "<h6"]
                .iter()
                .any(|tag| markup.contains(tag))
            || !theme.css.is_empty()
    });
    if markup.contains("data-math-style") {
        css.push_str(&embed_fonts(KATEX_CSS, |_| true));
    }
    css.push_str(&format!("@media (prefers-color-scheme: light) {{ {HIGHLIGHT_LIGHT} }} @media (prefers-color-scheme: dark) {{ {HIGHLIGHT_DARK} }}"));
    css.push_str(&theme.css);
    let html = apply_template(&theme.template, title, markup, &theme.css);
    let mut scripts = String::new();
    for (needed, script) in [
        (markup.contains("data-math-style"), KATEX),
        (markup.contains("language-mermaid"), MERMAID),
        (markup.contains("language-"), HIGHLIGHT),
        (true, SCRIPT),
    ] {
        if needed {
            scripts.push_str("<script nonce=\"commonplace-static\">");
            scripts.push_str(&inline_script(script));
            scripts.push_str("</script>\n");
        }
    }
    format!(
        "<!doctype html>\n<html lang=\"en\"><head><meta charset=\"utf-8\"><title>{}</title>\n\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; script-src 'nonce-commonplace-static'; style-src 'unsafe-inline'; font-src data:; img-src data:; base-uri 'none'\">\n\
         <style>{}</style></head><body><main id=\"wrapper\" data-static-export=\"true\">{html}</main>{scripts}</body></html>\n",
        html_escape(title),
        css.replace('<', "\\3c "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_stays_local_and_uses_template_slots() {
        let theme = Theme {
            css: "#wrapper { color: red }".into(),
            template: "<h1>{%title%}</h1>{%style%}{%content%}".into(),
        };
        let output = export_document("a < b", "<p>Example</p>", &theme);
        assert!(output.contains("<h1>a &lt; b</h1>") && output.contains("#wrapper { color: red }"));
        assert!(output.contains("default-src 'none'") && output.contains("<p>Example</p>"));
        assert!(!output.contains("<script src=") && !output.contains(BASE));
        assert!(output.contains("data:font/woff2;base64,"));
        assert!(parse_theme_url("file:///tmp/theme.css").is_none());
    }
}
