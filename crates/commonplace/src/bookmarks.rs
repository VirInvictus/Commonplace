//! Bookmarks: notes with the search they were found by (spec row 21),
//! in the order they were added. The first nine have keys. They live
//! in top-level config keys, which the CLI preserves.

use std::path::{Path, PathBuf};

use commonplace_core::config::Config;

const PREFIX: &str = "bookmark-";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub path: PathBuf,
    pub query: String,
}

#[derive(Debug, Default)]
pub struct Bookmarks(pub Vec<Bookmark>);

impl Bookmarks {
    pub fn from_config(config: &Config) -> Self {
        let read = |key: String| {
            config
                .extra_keys
                .iter()
                .find(|(name, _)| *name == key)
                .map(|(_, value)| value.clone())
        };
        Self(
            (1..)
                .map_while(|slot| {
                    Some(Bookmark {
                        path: read(format!("{PREFIX}{slot}-note"))?.into(),
                        query: read(format!("{PREFIX}{slot}-search")).unwrap_or_default(),
                    })
                })
                .collect(),
        )
    }

    pub fn write(&self, config: &mut Config) {
        config
            .extra_keys
            .retain(|(key, _)| !key.starts_with(PREFIX));
        for (slot, bookmark) in (1..).zip(&self.0) {
            let path = bookmark.path.to_string_lossy().into_owned();
            config
                .extra_keys
                .push((format!("{PREFIX}{slot}-note"), path));
            if !bookmark.query.is_empty() {
                config
                    .extra_keys
                    .push((format!("{PREFIX}{slot}-search"), bookmark.query.clone()));
            }
        }
    }

    pub fn holds(&self, path: &Path) -> bool {
        self.0.iter().any(|bookmark| bookmark.path == path)
    }

    /// Add a bookmark, or take it away when the note has one.
    pub fn toggle(&mut self, path: &Path, query: &str) {
        if self.holds(path) {
            self.0.retain(|bookmark| bookmark.path != path);
        } else {
            self.0.push(Bookmark {
                path: path.to_owned(),
                query: query.to_owned(),
            });
        }
    }

    pub fn renamed(&mut self, old: &Path, new: &Path) {
        for bookmark in &mut self.0 {
            if bookmark.path == old {
                bookmark.path = new.to_owned();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bookmarks_survive_the_config_file_and_a_rename() {
        let mut config = Config {
            extra_keys: vec![("other".into(), "kept".into())],
            ..Config::default()
        };
        let mut marks = Bookmarks::default();
        marks.toggle(Path::new("/n/a.md"), "tag:art");
        marks.toggle(Path::new("/n/b.md"), "");
        marks.toggle(Path::new("/n/c.md"), "");
        marks.toggle(Path::new("/n/b.md"), "");
        marks.renamed(Path::new("/n/c.md"), Path::new("/n/d.md"));
        marks.write(&mut config);
        marks.write(&mut config);
        let text = commonplace_core::config::write_config(&config);
        let config = commonplace_core::config::parse_config(&text).unwrap();
        let read = Bookmarks::from_config(&config);
        assert_eq!(read.0, marks.0);
        assert_eq!(read.0[0].query, "tag:art");
        assert!(read.holds(Path::new("/n/d.md")) && read.0.len() == 2);
        assert_eq!(config.extra_keys.len(), 4);
    }
}
