//! Pictures kept with the notes, for the preview and saved HTML.
//! Nothing outside the collection is ever read.

use std::path::{Path, PathBuf};

use gtk4::glib;

const LIMIT: u64 = 24 * 1024 * 1024;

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
        let link = link.split(['?', '#']).next()?;
        let link = glib::Uri::unescape_string(link, None)?;
        let link = link.trim_start_matches('/');
        let mime = kind(Path::new(link))?;
        let top = self.top.canonicalize().ok()?;
        let path = [&self.beside, &self.top]
            .into_iter()
            .filter_map(|folder| folder.join(link).canonicalize().ok())
            .find(|path| path.starts_with(&top) && path.is_file())?;
        if path.metadata().ok()?.len() > LIMIT {
            return None;
        }
        Some((mime, std::fs::read(path).ok()?))
    }

    /// Put the pictures a page names inside it.
    pub fn embed(&self, markup: &str) -> String {
        const OPEN: &str = "<img ";
        let mut out = String::with_capacity(markup.len());
        let mut rest = markup;
        while let Some(at) = rest.find(OPEN) {
            let (before, tag) = rest.split_at(at);
            out.push_str(before);
            let end = tag.find('>').map_or(tag.len(), |end| end + 1);
            let (tag, after) = tag.split_at(end);
            out.push_str(&self.embed_one(tag).unwrap_or_else(|| tag.to_owned()));
            rest = after;
        }
        out + rest
    }

    fn embed_one(&self, tag: &str) -> Option<String> {
        let (before, value) = tag.split_once("src=\"")?;
        let (link, after) = value.split_once('"')?;
        let (mime, bytes) = self.read(&link.replace("&amp;", "&"))?;
        let data = glib::base64_encode(&bytes);
        Some(format!("{before}src=\"data:{mime};base64,{data}\"{after}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
