//! Pictures kept with the notes, for the preview and saved HTML.
//! Nothing outside the collection is ever read.

use std::path::{Path, PathBuf};

use gtk4::glib;

pub(crate) const LIMIT: u64 = 24 * 1024 * 1024;

const KINDS: [(&str, &str); 8] = [
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("avif", "image/avif"),
    ("bmp", "image/bmp"),
    ("svg", "image/svg+xml"),
];

pub fn kind(path: &Path) -> Option<&'static str> {
    let end = path.extension()?.to_str()?;
    KINDS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(end))
        .map(|(_, mime)| *mime)
}

/// Where a note's relative picture links lead: beside the note, then
/// from the top of the collection.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Album {
    pub beside: PathBuf,
    pub top: PathBuf,
}

impl Album {
    /// The picture a link names, with its type.
    pub fn read(&self, link: &str) -> Option<(&'static str, Vec<u8>)> {
        let (mime, path) = self.resolve(link)?;
        let (bytes, _) = crate::files::read_regular(&path, LIMIT).ok()?;
        Some((mime, bytes))
    }

    fn resolve(&self, link: &str) -> Option<(&'static str, PathBuf)> {
        let link = link.split(['?', '#']).next()?;
        let link = glib::Uri::unescape_string(link, None)?;
        let link = link.trim_start_matches('/');
        let mime = kind(Path::new(link))?;
        let top = self.top.canonicalize().ok()?;
        let path = [&self.beside, &self.top]
            .into_iter()
            .filter_map(|folder| folder.join(link).canonicalize().ok())
            .find(|path| path.starts_with(&top) && path.is_file())?;
        Some((mime, path))
    }

    /// Put the pictures a page names inside it.
    pub fn embed(&self, markup: &str) -> String {
        const OPEN: &str = "<img ";
        let mut out = String::with_capacity(markup.len());
        let mut rest = markup;
        let mut paths = std::collections::HashMap::new();
        let mut data = std::collections::HashMap::new();
        while let Some(at) = rest.find(OPEN) {
            let (before, tag) = rest.split_at(at);
            out.push_str(before);
            let end = tag.find('>').map_or(tag.len(), |end| end + 1);
            let (tag, after) = tag.split_at(end);
            let source = tag.split_once("src=\"").and_then(|(before, tail)| {
                tail.split_once('"')
                    .map(|(link, after)| (before, link, after))
            });
            let embedded = source.and_then(|(before, link, after)| {
                let key = link.split(['?', '#']).next()?.replace("&amp;", "&");
                let (mime, path) = paths
                    .entry(key.clone())
                    .or_insert_with(|| self.resolve(&key))
                    .as_ref()?;
                let encoded = data
                    .entry(path.clone())
                    .or_insert_with(|| {
                        let (bytes, _) = crate::files::read_regular(path, LIMIT).ok()?;
                        Some(glib::base64_encode(&bytes))
                    })
                    .as_ref()?;
                Some(format!(
                    "{before}src=\"data:{mime};base64,{encoded}\"{after}"
                ))
            });
            out.push_str(embedded.as_deref().unwrap_or(tag));
            rest = after;
        }
        out + rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_sources_are_embedded_in_each_image_tag() {
        let top = std::env::temp_dir().join(format!("commonplace-embedded-{}", std::process::id()));
        fs::create_dir_all(&top).unwrap();
        fs::write(top.join("icon.png"), b"picture").unwrap();
        let album = Album {
            beside: top.clone(),
            top: top.clone(),
        };
        let html = album.embed("<img src=\"icon.png\"/><img src=\"icon.png#detail\"/>");
        assert_eq!(
            html.matches("data:image/png;base64,cGljdHVyZQ==").count(),
            2
        );
        fs::remove_file(top.join("icon.png")).unwrap();
        fs::remove_dir(top).unwrap();
    }

    use std::fs;

    #[test]
    fn pictures_come_from_the_collection_and_nowhere_else() {
        let root =
            std::env::temp_dir().join(format!("commonplace-pictures-{}", std::process::id()));
        let top = root.join("notes");
        fs::create_dir_all(top.join("Trips/img")).unwrap();
        fs::write(top.join("Trips/img/a b.png"), b"near").unwrap();
        fs::write(top.join("cover.JPG"), b"top").unwrap();
        fs::write(top.join("secret.md"), b"text").unwrap();
        fs::write(root.join("outside.png"), b"no").unwrap();
        std::os::unix::fs::symlink(root.join("outside.png"), top.join("link.png")).unwrap();
        let album = Album {
            beside: top.join("Trips"),
            top: top.clone(),
        };
        let read = |link: &str| album.read(link).map(|(mime, bytes)| (mime, bytes.len()));
        assert_eq!(read("img/a%20b.png"), Some(("image/png", 4)));
        assert_eq!(read("/img/a%20b.png?x#y"), Some(("image/png", 4)));
        assert_eq!(read("cover.JPG"), Some(("image/jpeg", 3)));
        for link in [
            "../../outside.png",
            "link.png",
            "secret.md",
            "gone.png",
            "",
            "%zz.png",
        ] {
            assert_eq!(read(link), None, "{link}");
        }
        let page =
            "<p><img src=\"cover.JPG\" alt=\"x\" /> and <img src=\"https://a.org/b.png\" /></p>";
        assert_eq!(
            album.embed(page),
            "<p><img src=\"data:image/jpeg;base64,dG9w\" alt=\"x\" /> and <img src=\"https://a.org/b.png\" /></p>"
        );
        fs::remove_dir_all(root).unwrap();
    }
}
