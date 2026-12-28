//! The settings, typed. They live in the shared config file as
//! top-level keys, and a key is written only when it differs from the
//! default, so the file says what someone chose and nothing else.

use commonplace_core::config::Config;

use crate::fonts::SERIF;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    Desktop,
    Light,
    Dark,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    pub appearance: Appearance,
    /// Theme files by name, empty for the house colors.
    pub theme_light: String,
    pub theme_dark: String,
    pub page_font: String,
    /// Body size in pixels.
    pub page_size: f64,
    /// Line height as a multiple of the size.
    pub page_leading: f64,
    /// How many letters a full line holds, about.
    pub page_width: i32,
    pub mark_found: bool,

    /// A command for Open in another editor. Empty asks `$EDITOR`.
    pub editor: String,
    pub return_renames: bool,
    pub complete_titles: bool,
    pub strict_tags: bool,
    /// Keep only the article of an imported page.
    pub import_reader: bool,

    pub auto_pair: bool,
    /// Return repeats the bullet, number, or quote mark of the line.
    pub continue_lists: bool,
    /// Tab indents any line instead of only list items.
    pub tab_indents: bool,
    /// Spaces per step, or 0 for a tab.
    pub indent: usize,
    pub bold: String,
    pub italic: String,
    pub bullet: String,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            appearance: Appearance::Desktop,
            theme_light: String::new(),
            theme_dark: String::new(),
            page_font: SERIF.to_owned(),
            page_size: 18.0,
            page_leading: 1.65,
            page_width: 66,
            mark_found: true,
            editor: String::new(),
            return_renames: false,
            complete_titles: true,
            strict_tags: false,
            import_reader: true,
            auto_pair: true,
            continue_lists: true,
            tab_indents: false,
            indent: 4,
            bold: "**".into(),
            italic: "*".into(),
            bullet: "-".into(),
        }
    }
}

pub const SIZES: (f64, f64) = (12.0, 32.0);
pub const LEADINGS: (f64, f64) = (1.2, 2.2);
pub const WIDTHS: (i32, i32) = (40, 120);
/// The average letter of a book face, as a part of its size.
const LETTER: f64 = 0.522;
pub const BOLDS: [&str; 2] = ["**", "__"];
pub const ITALICS: [&str; 2] = ["*", "_"];
pub const BULLETS: [&str; 3] = ["-", "*", "+"];
pub const INDENTS: [usize; 3] = [4, 2, 0];

impl Prefs {
    /// Read the settings. A value that makes no sense is the default.
    pub fn read(config: &Config) -> Self {
        let mut prefs = Self::default();
        let flag = |key: &str, at: &mut bool| match config.extra(key) {
            Some("true") => *at = true,
            Some("false") => *at = false,
            _ => {}
        };
        flag("mark_found", &mut prefs.mark_found);
        flag("return_renames", &mut prefs.return_renames);
        flag("complete_titles", &mut prefs.complete_titles);
        flag("strict_tags", &mut prefs.strict_tags);
        flag("import_reader", &mut prefs.import_reader);
        flag("auto_pair", &mut prefs.auto_pair);
        flag("continue_lists", &mut prefs.continue_lists);
        flag("tab_indents", &mut prefs.tab_indents);
        let text = |key: &str, at: &mut String, allowed: &[&str]| {
            if let Some(value) = config.extra(key).filter(|value| !value.trim().is_empty())
                && (allowed.is_empty() || allowed.contains(&value))
            {
                value.clone_into(at);
            }
        };
        text("theme_light", &mut prefs.theme_light, &[]);
        text("theme_dark", &mut prefs.theme_dark, &[]);
        text("page_font", &mut prefs.page_font, &[]);
        text("editor", &mut prefs.editor, &[]);
        text("bold", &mut prefs.bold, &BOLDS);
        text("italic", &mut prefs.italic, &ITALICS);
        text("bullet", &mut prefs.bullet, &BULLETS);
        let number = |key: &str| {
            config
                .extra(key)
                .and_then(|value| value.parse::<f64>().ok())
        };
        let within = |key: &str, (least, most): (f64, f64)| {
            number(key).filter(|value| (least..=most).contains(value))
        };
        if let Some(size) = within("page_size", SIZES) {
            prefs.page_size = size;
        }
        if let Some(leading) = within("page_leading", LEADINGS) {
            prefs.page_leading = leading;
        }
        if let Some(width) = within("page_width", (WIDTHS.0.into(), WIDTHS.1.into())) {
            prefs.page_width = width as i32;
        }
        if let Some(indent) = config.extra("indent").and_then(|value| value.parse().ok())
            && INDENTS.contains(&indent)
        {
            prefs.indent = indent;
        }
        prefs.appearance = match config.extra("appearance") {
            Some("light") => Appearance::Light,
            Some("dark") => Appearance::Dark,
            _ => Appearance::Desktop,
        };
        prefs
    }

    pub fn write(&self, config: &mut Config) {
        let usual = Self::default();
        let mut put = |key: &str, value: String, usual: String| {
            config.set_extra(key, (value != usual).then_some(value));
        };
        let look = |appearance: Appearance| match appearance {
            Appearance::Desktop => "desktop".to_owned(),
            Appearance::Light => "light".to_owned(),
            Appearance::Dark => "dark".to_owned(),
        };
        put("appearance", look(self.appearance), look(usual.appearance));
        macro_rules! keys {
            ($($name:ident),+ $(,)?) => {
                $(put(stringify!($name), self.$name.to_string(), usual.$name.to_string());)+
            };
        }
        keys!(
            theme_light,
            theme_dark,
            page_font,
            page_size,
            page_leading,
            page_width,
            mark_found,
            editor,
            return_renames,
            complete_titles,
            strict_tags,
            import_reader,
            auto_pair,
            continue_lists,
            tab_indents,
            indent,
            bold,
            italic,
            bullet,
        );
    }

    /// The settings that change how things look.
    pub fn look(&self) -> impl PartialEq + '_ {
        (
            self.appearance,
            (&self.theme_light, &self.theme_dark, &self.page_font),
            (self.page_size, self.page_leading, self.page_width),
        )
    }

    /// The widest the text column gets, in pixels.
    pub fn measure(&self) -> i32 {
        (f64::from(self.page_width) * self.page_size * LETTER).round() as i32
    }

    /// One step of indentation as text.
    pub fn step(&self) -> String {
        if self.indent == 0 {
            "\t".into()
        } else {
            " ".repeat(self.indent)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn choices_round_trip_and_defaults_stay_out_of_the_file() {
        let mut config = Config::default();
        Prefs::default().write(&mut config);
        assert!(config.extra_keys.is_empty(), "{:?}", config.extra_keys);
        let chosen = Prefs {
            appearance: Appearance::Dark,
            theme_dark: "Paper.theme".into(),
            page_font: "Literata".into(),
            page_size: 21.0,
            page_leading: 1.5,
            page_width: 72,
            auto_pair: false,
            return_renames: true,
            indent: 0,
            bold: "__".into(),
            bullet: "*".into(),
            ..Prefs::default()
        };
        chosen.write(&mut config);
        assert_eq!(config.extra("theme_light"), None);
        assert_eq!(Prefs::read(&config), chosen);
        // Back to the default takes the key out again.
        Prefs::default().write(&mut config);
        assert!(config.extra_keys.is_empty());
    }

    #[test]
    fn nonsense_reads_as_the_default() {
        let mut config = Config::default();
        for (key, value) in [
            ("page_size", "9000"),
            ("page_leading", "NaN"),
            ("page_width", "wide"),
            ("indent", "3"),
            ("bold", "!!"),
            ("auto_pair", "maybe"),
            ("appearance", "sepia"),
            ("page_font", " "),
        ] {
            config.set_extra(key, Some(value.into()));
        }
        assert_eq!(Prefs::read(&config), Prefs::default());
    }
}
