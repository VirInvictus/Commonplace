//! App collection settings use top-level config keys so even older
//! CLI versions can preserve them as foreign keys.

use std::path::{Path, PathBuf};

use commonplace_core::config::Config;
use commonplace_core::store::{CollectionOptions, DEFAULT_EXTENSION, PLAIN_TEXT_EXTENSIONS};

const ACTIVE: &str = "collection-active";
const PREFIX: &str = "collection-";

pub struct Collection {
    id: u64,
    pub name: String,
    pub folder: PathBuf,
    pub options: CollectionOptions,
}

pub struct Collections {
    pub entries: Vec<Collection>,
    pub active: usize,
}

impl Collections {
    pub fn from_config(config: &Config) -> Self {
        let mut entries = vec![Collection::defaults(0, config.notes_dir())];
        for (key, folder) in &config.extra_keys {
            let Some(id) = key
                .strip_prefix(PREFIX)
                .and_then(|key| key.strip_suffix("-path"))
                .and_then(|id| id.parse::<u64>().ok())
                .filter(|id| *id != 0)
            else {
                continue;
            };
            let path = PathBuf::from(folder);
            if path.as_os_str().is_empty()
                || entries
                    .iter()
                    .any(|entry| entry.folder == path || entry.id == id)
            {
                continue;
            }
            entries.push(Collection::defaults(id, path));
        }
        for entry in &mut entries {
            if let Some(name) = read(config, &key(entry.id, "name")) {
                entry.name = name.to_owned();
            }
            if let Some(extensions) = read(config, &key(entry.id, "extensions"))
                && let Ok(options) = CollectionOptions::recursive(
                    extensions.split(','),
                    read(config, &key(entry.id, "default")).unwrap_or(DEFAULT_EXTENSION),
                )
            {
                entry.options = options;
            }
        }
        let active = read(config, ACTIVE)
            .and_then(|id| id.parse::<u64>().ok())
            .and_then(|id| entries.iter().position(|entry| entry.id == id))
            .unwrap_or(0);
        Self { entries, active }
    }

    /// A replacement home folder starts with its own name.
    pub fn move_home(&mut self, folder: &Path) -> (PathBuf, String) {
        let home = &mut self.entries[0];
        (
            std::mem::replace(&mut home.folder, folder.to_owned()),
            std::mem::replace(&mut home.name, folder_name(folder)),
        )
    }

    pub fn current(&self) -> &Collection {
        &self.entries[self.active]
    }

    pub fn add(&mut self, path: PathBuf) -> usize {
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| equivalent_folder(&entry.folder, &path))
        {
            return index;
        }
        let id = (1..)
            .find(|id| self.entries.iter().all(|entry| entry.id != *id))
            .expect("collection ID space");
        self.entries.push(Collection::defaults(id, path));
        self.entries.len() - 1
    }

    pub fn write(&self, config: &mut Config) {
        set(config, ACTIVE.to_owned(), self.current().id.to_string());
        for entry in &self.entries {
            if entry.id != 0 {
                set(
                    config,
                    key(entry.id, "path"),
                    entry.folder.to_string_lossy().into_owned(),
                );
            }
            set(config, key(entry.id, "name"), entry.name.clone());
            set(
                config,
                key(entry.id, "extensions"),
                entry.options.extensions().join(","),
            );
            set(
                config,
                key(entry.id, "default"),
                entry.options.default_extension().to_owned(),
            );
        }
    }
}

impl Collection {
    fn defaults(id: u64, folder: PathBuf) -> Self {
        let name = folder_name(&folder);
        let options = CollectionOptions::recursive(PLAIN_TEXT_EXTENSIONS, DEFAULT_EXTENSION)
            .expect("standard collection extensions are valid");
        Self {
            id,
            name,
            folder,
            options,
        }
    }
}

fn folder_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

fn key(id: u64, field: &str) -> String {
    format!("{PREFIX}{id}-{field}")
}

fn read<'a>(config: &'a Config, key: &str) -> Option<&'a str> {
    config
        .extra_keys
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
}

fn set(config: &mut Config, key: String, value: String) {
    if let Some((_, setting)) = config.extra_keys.iter_mut().find(|(name, _)| *name == key) {
        *setting = value;
    } else {
        config.extra_keys.push((key, value));
    }
}

fn equivalent_folder(left: &Path, right: &Path) -> bool {
    left == right
        || left
            .canonicalize()
            .is_ok_and(|left| right.canonicalize().is_ok_and(|right| left == right))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replacement_main_folder_keeps_its_name_on_reload() {
        let root =
            std::env::temp_dir().join(format!("commonplace-home-name-{}", std::process::id()));
        let old_folder = root.join("OldNotes");
        let new_folder = root.join("NewNotes");
        let config_path = root.join("config.toml");
        let mut config = Config {
            notes_dir: Some(old_folder.display().to_string()),
            ..Config::default()
        };
        config.set_extra("collection-0-name", Some("Old notes label".into()));
        let mut collections = Collections::from_config(&config);
        let before = collections.move_home(&new_folder);
        assert_eq!(before, (old_folder, "Old notes label".into()));
        config.notes_dir = Some(new_folder.display().to_string());
        collections.write(&mut config);
        config.save(&config_path).unwrap();

        let reloaded = Config::load(&config_path).unwrap();
        assert_eq!(reloaded.extra("collection-0-name"), Some("NewNotes"));
        let collections = Collections::from_config(&reloaded);
        assert_eq!(collections.current().folder, new_folder);
        assert_eq!(collections.current().name, "NewNotes");
        std::fs::remove_file(config_path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }
    use commonplace_core::config::{parse_config, write_config};

    #[test]
    fn collection_settings_round_trip_through_the_shared_config() {
        let mut config =
            parse_config("notes_dir = \"/main\"\n[saved_searches]\n1 = \"recent\"\n").unwrap();
        let mut collections = Collections::from_config(&config);
        assert_eq!(collections.current().folder, Path::new("/main"));
        let index = collections.add("/second".into());
        collections.active = index;
        collections.entries[index].options =
            CollectionOptions::recursive(["md", "note"], "note").unwrap();
        collections.write(&mut config);
        let round_trip = parse_config(&write_config(&config)).unwrap();
        assert_eq!(round_trip.notes_dir(), Path::new("/main"));
        assert_eq!(round_trip.saved_query("1"), Some("recent"));
        let fresh = Collections::from_config(&round_trip);
        assert_eq!(fresh.current().folder, Path::new("/second"));
        assert_eq!(fresh.current().options.default_extension(), "note");
    }
}
