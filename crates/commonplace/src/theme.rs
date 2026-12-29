//! Commonplace's own colors and stylesheet over the shared vir-gtk
//! layer. The idea is a manuscript page: one text color, one paper,
//! and a single red (the rubric) that marks structure and nothing
//! else.

use std::path::PathBuf;

use serde_json::Value;
use vir_gtk::theme::Palette;

use crate::prefs::{Appearance, Prefs};

/// The colors a page is drawn with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageColors {
    pub paper: String,
    pub text: String,
    pub dim: String,
    pub heading: String,
    /// Structure: heading marks, bullets, checkboxes, tags.
    pub rubric: String,
    pub caret: String,
    pub link: String,
    pub code_paper: String,
    pub mark: String,
    pub insert: String,
}

impl PageColors {
    pub fn house(dark: bool) -> Self {
        let palette = palette(dark);
        let pick = |dragon: &str, lotus: &str| if dark { dragon } else { lotus }.to_owned();
        Self {
            paper: palette.bg_view.into(),
            text: text(dark).into(),
            dim: dim(dark).into(),
            heading: pick("#dcd7ba", "#2b2b33"),
            rubric: rubric(dark).into(),
            caret: rubric(dark).into(),
            link: pick("#8ba4b0", "#3f5f94"),
            code_paper: palette.bg_card.into(),
            mark: pick("#4d452f", "#e6cf7c"),
            insert: palette.ok.into(),
        }
    }
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette::dragon()
    } else {
        Palette::lotus()
    }
}

/// Secondary text. Lotus's own dim tone is under 3:1 on its paper, so
/// the light side takes the next darker gray in the Kanagawa set.
fn dim(dark: bool) -> &'static str {
    if dark { "#8f8f86" } else { "#6b685a" }
}

fn text(dark: bool) -> &'static str {
    if dark { "#c5c9c5" } else { "#43433f" }
}

fn rubric(dark: bool) -> &'static str {
    if dark { "#c4746e" } else { "#b8354a" }
}

/// Everything drawn from one choice of colors.
#[derive(Clone)]
pub struct Look {
    pub dark: bool,
    pub colors: PageColors,
    /// Second-rank text around the page. A theme may color the marks
    /// on the page as loudly as it likes.
    quiet: String,
    palette: Palette,
    house: bool,
}

impl Look {
    pub fn house(dark: bool) -> Self {
        Self {
            dark,
            colors: PageColors::house(dark),
            quiet: PageColors::house(dark).dim,
            palette: palette(dark),
            house: true,
        }
    }

    /// The look the settings ask for. A theme that cannot be read
    /// falls back to the house colors and says why.
    pub fn choose(prefs: &Prefs) -> (Self, Option<String>) {
        let dark = match prefs.appearance {
            Appearance::Desktop => vir_gtk::portal::system_is_dark(),
            Appearance::Light => false,
            Appearance::Dark => true,
        };
        let name = if dark {
            &prefs.theme_dark
        } else {
            &prefs.theme_light
        };
        if name.is_empty() {
            return (Self::house(dark), None);
        }
        let read = std::fs::read_to_string(theme_folder().join(name))
            .map_err(|error| error.to_string())
            .and_then(|text| ThemeFile::parse(&text));
        match read {
            Ok(theme) => (Self::from_theme(theme.colors(dark)), None),
            Err(error) => (
                Self::house(dark),
                Some(format!("The theme {name} could not be used. {error}")),
            ),
        }
    }

    /// The window around a themed page. The shell's tones are mixed
    /// from the theme's paper and text, so both belong together.
    fn from_theme(colors: PageColors) -> Self {
        let dark = luminance(&colors.paper) < luminance(&colors.text);
        let base = palette(dark);
        // The palette type holds constants. Themes change by hand, so
        // these few short strings are left to live.
        let keep = |color: String| -> &'static str { Box::leak(color.into_boxed_str()) };
        let tone = |amount: f64| keep(mix(&colors.paper, &colors.text, amount));
        let on = |color: &str| keep(readable(color, &colors.paper, &colors.text, 4.5));
        let quiet = readable(
            &mix(&colors.paper, &colors.text, 0.6),
            &colors.paper,
            &colors.text,
            4.5,
        );
        let accent = keep(colors.rubric.clone());
        let on_accent = [&colors.paper, &colors.text]
            .into_iter()
            .max_by(|a, b| contrast(a, accent).total_cmp(&contrast(b, accent)))
            .expect("two choices");
        let palette = Palette {
            bg: tone(0.0),
            bg_window: tone(0.035),
            bg_view: tone(0.0),
            bg_header: tone(0.05),
            bg_card: tone(0.05),
            fg: keep(colors.text.clone()),
            fg_dim: keep(quiet.clone()),
            heading: keep(colors.heading.clone()),
            accent,
            on_accent: keep(on_accent.clone()),
            grid: tone(0.16),
            warn: on(base.warn),
            err: on(base.err),
            ok: on(base.ok),
            bg_raised: tone(0.09),
        };
        Self {
            dark,
            colors,
            quiet,
            palette,
            house: false,
        }
    }

    /// Color the whole app.
    pub fn install(&self, prefs: &Prefs) {
        if let Some(settings) = gtk4::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(self.dark);
        }
        vir_gtk::theme::install_stylesheet(&vir_gtk::theme::base_css(&self.palette));
        vir_gtk::theme::install_app_stylesheet(&self.app_css(prefs));
    }

    /// The application sheet, spliced for this look and page face.
    fn app_css(&self, prefs: &Prefs) -> String {
        crate::template::fill(
            &self.palette.replace_tokens(APP_CSS),
            "@",
            &[
                ("@SERIF@", &css_name(&prefs.page_font)),
                ("@SIZE@", &format!("{}px", prefs.page_size)),
                ("@TEXT@", &self.colors.text),
                ("@DIM@", &self.quiet),
                ("@CARET@", &self.colors.caret),
                ("@RUBRIC@", &self.colors.rubric),
            ],
        )
    }

    /// What the preview changes from its own sheet. Empty when nothing
    /// was chosen, so exported pages keep following their reader.
    pub fn preview_css(&self, prefs: &Prefs) -> String {
        let usual = Prefs::default();
        let mut css = String::new();
        if !self.house {
            let colors = &self.colors;
            css = format!(
                ":root {{ color-scheme: {}; --paper: {}; --raised: {}; --text: {}; \
                 --heading: {}; --dim: {}; --link: {}; --rubric: {}; --border: {}; --mark: {}; }}\n",
                if self.dark { "dark" } else { "light" },
                colors.paper,
                colors.code_paper,
                colors.text,
                colors.heading,
                self.quiet,
                colors.link,
                colors.rubric,
                self.palette.grid,
                colors.mark,
            );
        }
        if prefs.page_font != usual.page_font {
            css.push_str(&format!(
                "body {{ font-family: \"{}\", serif; }}\n",
                css_name(&prefs.page_font)
            ));
        }
        if prefs.page_size != usual.page_size || prefs.page_leading != usual.page_leading {
            css.push_str(&format!(
                "body {{ font-size: {}px; line-height: {}; }}\n",
                prefs.page_size, prefs.page_leading
            ));
        }
        if prefs.measure() != usual.measure() {
            css.push_str(&format!(
                "#wrapper {{ max-width: {}px; }}\n",
                prefs.measure()
            ));
        }
        css
    }
}

/// A family name that cannot end the string it is quoted in.
fn css_name(name: &str) -> String {
    name.chars()
        .filter(|ch| !ch.is_control() && !"\"\\{};<>".contains(*ch))
        .collect()
}

const APP_CSS: &str = include_str!("../assets/app.css");

pub fn theme_folder() -> PathBuf {
    gtk4::glib::user_data_dir()
        .join("commonplace")
        .join("themes")
}

/// The installed theme files, by name.
pub fn installed() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(theme_folder())
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.to_lowercase().ends_with(".theme"))
        .collect();
    names.sort_by_key(|name| name.to_lowercase());
    names
}

/// Keep a theme file and choose it for the appearance it suits.
pub fn add(name: &str, text: &str, prefs: &mut Prefs) -> Result<(), String> {
    let theme = ThemeFile::parse(text)?;
    let stem = name.strip_suffix(".theme").unwrap_or(name);
    let stem = crate::import::clean_title(&stem.replace(['\\', '%'], "-"));
    if stem.is_empty() {
        return Err("The theme needs a name.".into());
    }
    let file = format!("{stem}.theme");
    let folder = theme_folder();
    std::fs::create_dir_all(&folder)
        .and_then(|()| std::fs::write(folder.join(&file), text))
        .map_err(|error| error.to_string())?;
    let [light, dark] = theme.appearances();
    if light {
        prefs.theme_light.clone_from(&file);
    }
    if dark {
        prefs.theme_dark = file;
    }
    Ok(())
}

/// An editor theme in the format MultiMarkdown Composer started and
/// nvALT reads: JSON styles by element, with optional `light` and
/// `dark` sections laid over the shared ones.
pub struct ThemeFile(serde_json::Map<String, Value>);

impl ThemeFile {
    pub fn parse(text: &str) -> Result<Self, String> {
        let Ok(Value::Object(theme)) = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        else {
            return Err("It is not a JSON theme file.".into());
        };
        let theme = Self(theme);
        if !theme.appearances().into_iter().any(|available| available) {
            return Err("It names no text color.".into());
        }
        Ok(theme)
    }

    /// Whether it changes between light and dark.
    pub fn follows(&self) -> bool {
        ["light", "dark"]
            .iter()
            .any(|key| self.0.contains_key(*key))
    }

    fn appearances(&self) -> [bool; 2] {
        let has_text = |dark| self.find(dark, &["textView"], "foregroundColor").is_some();
        if self.follows() {
            [has_text(false), has_text(true)]
        } else if has_text(false) {
            let colors = self.colors(false);
            let dark = luminance(&colors.paper) < luminance(&colors.text);
            [!dark, dark]
        } else {
            [false, false]
        }
    }

    /// The first of these elements that has the color, in the section
    /// for this appearance and then in the shared part. The theme's own
    /// colors stand in for the text view's.
    fn find(&self, dark: bool, elements: &[&str], field: &str) -> Option<&str> {
        let section = if dark { "dark" } else { "light" };
        let parts = [
            self.0.get(section).and_then(Value::as_object),
            Some(&self.0),
        ];
        for element in elements {
            for part in parts.into_iter().flatten() {
                let own = part.get(*element).and_then(|style| style.get(field));
                let shared = (*element == "textView").then(|| part.get(field)).flatten();
                let color = own.or(shared).and_then(Value::as_str);
                if let Some(color) = color.filter(|color| parse_color(color).is_some()) {
                    return Some(color);
                }
            }
        }
        None
    }

    pub fn colors(&self, dark: bool) -> PageColors {
        let get = |elements: &[&str], field: &str| self.find(dark, elements, field);
        let paper = get(&["textView"], "backgroundColor").map_or_else(
            || palette(dark).bg_view.to_owned(),
            |color| over(color, "#ffffff"),
        );
        let ink = get(&["textView"], "foregroundColor").unwrap_or("#888888");
        let ink = over(ink, &paper);
        let text = readable(&ink, &paper, furthest(&paper), 7.0);
        // A color on the paper, dark or light enough to read.
        let on = |elements: &[&str], field: &str, usual: &str| {
            let color = get(elements, field).unwrap_or(usual);
            readable(&over(color, &paper), &paper, &text, 4.5)
        };
        let faint = mix(&paper, &text, 0.6);
        let heading = on(&["heading1", "heading"], "foregroundColor", &text);
        let shade = |elements: &[&str], usual: String| {
            let color = get(elements, "backgroundColor").map(|color| over(color, &paper));
            // Text stays readable on a tint, so a loud one is thinned.
            let mut tint = color.unwrap_or(usual);
            for _ in 0..12 {
                if contrast(&tint, &text) >= 4.5 {
                    break;
                }
                tint = mix(&tint, &paper, 0.2);
            }
            tint
        };
        PageColors {
            dim: on(&["markup"], "foregroundColor", &faint),
            rubric: heading.clone(),
            caret: on(&["textView"], "caretColor", &heading),
            link: on(
                &["link", "linkParens", "footnote"],
                "foregroundColor",
                &heading,
            ),
            insert: on(&["criticAddition"], "foregroundColor", &text),
            code_paper: shade(&["codeBlock", "codeSpan"], mix(&paper, &text, 0.06)),
            mark: shade(&["highlight"], mix(&paper, &heading, 0.3)),
            heading,
            text,
            paper,
        }
    }
}

fn parse_color(text: &str) -> Option<[f64; 4]> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let pair = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok().map(f64::from);
    match hex.len() {
        3 => {
            let one = |at: usize| {
                let digit = u8::from_str_radix(&hex[at..=at], 16).ok()?;
                Some(f64::from(digit) * 17.0)
            };
            Some([one(0)?, one(1)?, one(2)?, 255.0])
        }
        6 => Some([pair(0)?, pair(2)?, pair(4)?, 255.0]),
        8 => Some([pair(0)?, pair(2)?, pair(4)?, pair(6)?]),
        _ => None,
    }
}

fn hex([red, green, blue]: [f64; 3]) -> String {
    let byte = |value: f64| value.round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", byte(red), byte(green), byte(blue))
}

fn mix(from: &str, to: &str, amount: f64) -> String {
    let (from, to) = (
        parse_color(from).unwrap_or_default(),
        parse_color(to).unwrap_or_default(),
    );
    hex([0, 1, 2].map(|at| from[at] + (to[at] - from[at]) * amount))
}

/// A color that may be see-through, laid on the paper.
fn over(color: &str, paper: &str) -> String {
    let alpha = parse_color(color).map_or(1.0, |color| color[3] / 255.0);
    mix(paper, color, alpha)
}

fn luminance(color: &str) -> f64 {
    let [red, green, blue, _] = parse_color(color).unwrap_or_default();
    let channel = |value: f64| {
        let value = value / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(red) + 0.7152 * channel(green) + 0.0722 * channel(blue)
}

fn contrast(one: &str, two: &str) -> f64 {
    let (one, two) = (luminance(one), luminance(two));
    (one.max(two) + 0.05) / (one.min(two) + 0.05)
}

/// Black or white, whichever is further from the paper.
fn furthest(paper: &str) -> &'static str {
    if contrast(paper, "#000000") > contrast(paper, "#ffffff") {
        "#000000"
    } else {
        "#ffffff"
    }
}

/// The color, moved toward `strong` until it can be read on `paper`.
fn readable(color: &str, paper: &str, strong: &str, least: f64) -> String {
    (0..=10)
        .map(|step| mix(color, strong, f64::from(step) / 10.0))
        .find(|color| contrast(color, paper) >= least)
        .unwrap_or_else(|| strong.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_section_theme_offers_only_its_appearance() {
        let theme = ThemeFile::parse(
            r##"{"dark":{"textView":{
            "foregroundColor":"#eeeeee","backgroundColor":"#222222","caretColor":"#232323"
        }}}"##,
        )
        .unwrap();
        assert_eq!(theme.appearances(), [false, true]);
        let colors = theme.colors(true);
        assert!(contrast(&colors.caret, &colors.paper) >= 4.5);
    }

    #[test]
    fn font_name_text_is_not_substituted_as_a_css_token() {
        let prefs = Prefs {
            page_font: "Test @SIZE@ @TEXT@".into(),
            ..Prefs::default()
        };
        let css = Look::house(false).app_css(&prefs);
        assert!(css.contains("font-family: \"Test @SIZE@ @TEXT@\""));
    }

    #[test]
    fn page_colors_stay_readable_in_both_schemes() {
        for dark in [true, false] {
            let colors = PageColors::house(dark);
            for (name, color, least) in [
                ("text", &colors.text, 7.0),
                ("heading", &colors.heading, 7.0),
                ("dim", &colors.dim, 4.5),
                ("link", &colors.link, 4.5),
                ("rubric", &colors.rubric, 4.5),
            ] {
                let found = contrast(color, &colors.paper);
                assert!(found >= least, "{name} dark={dark}: {found:.2}");
            }
            assert!(contrast(&colors.text, &colors.mark) >= 4.5, "dark={dark}");
        }
    }

    #[test]
    fn the_stylesheet_has_no_unfilled_tokens() {
        for dark in [true, false] {
            let css = Look::house(dark).app_css(&Prefs::default());
            assert!(!css.contains('@'), "{css}");
            assert!(!css.contains("%BG") && !css.contains("%FG"));
        }
    }

    const SAMPLE: &str = r##"{
        "backgroundColor": "#c3d5cc", "foregroundColor": "#233043",
        "textView": {"backgroundColor": "#f6f2ec", "caretColor": "#405a6d", "lineHeight": 1.5},
        "heading": {"foregroundColor": "#80412d", "bold": 1},
        "markup": {"foregroundColor": "#d8d0c8"},
        "link": {"foregroundColor": "nonsense"},
        "linkParens": {"foregroundColor": "#346553"},
        "highlight": {"backgroundColor": "#002200"},
        "dark": {"foregroundColor": "#e8e0d4", "textView": {"backgroundColor": "#1c1a18"},
                 "heading": {"foregroundColor": "#e09a8680"}}
    }"##;

    #[test]
    fn a_theme_file_colors_both_appearances() {
        let theme = ThemeFile::parse(SAMPLE).unwrap();
        assert!(theme.follows());
        let light = theme.colors(false);
        assert_eq!(
            (light.paper.as_str(), light.text.as_str()),
            ("#f6f2ec", "#233043")
        );
        assert_eq!(
            (light.heading.as_str(), light.link.as_str()),
            ("#80412d", "#346553")
        );
        assert_eq!(light.caret, "#405a6d");
        let dark = theme.colors(true);
        assert_eq!(
            (dark.paper.as_str(), dark.text.as_str()),
            ("#1c1a18", "#e8e0d4")
        );
        assert_eq!(
            theme.find(true, &["textView"], "caretColor"),
            Some("#405a6d")
        );
        assert!(contrast(&dark.caret, &dark.paper) >= 4.5);
        // Whatever the file says, the page can be read.
        for colors in [&light, &dark] {
            for (color, least) in [
                (&colors.text, 7.0),
                (&colors.heading, 4.5),
                (&colors.dim, 4.5),
                (&colors.link, 4.5),
                (&colors.insert, 4.5),
            ] {
                assert!(
                    contrast(color, &colors.paper) >= least,
                    "{color} {colors:?}"
                );
            }
            assert!(contrast(&colors.text, &colors.mark) >= 4.5, "{colors:?}");
            assert!(
                contrast(&colors.text, &colors.code_paper) >= 4.5,
                "{colors:?}"
            );
        }
        let look = Look::from_theme(dark);
        assert!(look.dark);
        let css = look.app_css(&Prefs::default());
        assert!(!css.contains('@') && !css.contains("%BG"));
        assert!(
            look.preview_css(&Prefs::default())
                .contains("--paper: #1c1a18")
        );
    }

    #[test]
    fn a_file_that_is_no_theme_is_refused() {
        for text in ["", "[]", "{}", "body { color: red }", r#"{"textView": 3}"#] {
            assert!(ThemeFile::parse(text).is_err(), "{text}");
        }
        assert_eq!(parse_color("#fff"), Some([255.0; 4]));
        assert_eq!(parse_color("#ffé"), None);
        assert_eq!(over("#ffffff80", "#000000"), "#808080");
    }

    #[test]
    fn the_preview_sheet_says_only_what_was_chosen() {
        let look = Look::house(true);
        assert_eq!(look.preview_css(&Prefs::default()), "");
        let prefs = Prefs {
            page_font: "Bad\"; } body { color: red".into(),
            page_size: 20.0,
            ..Prefs::default()
        };
        let css = look.preview_css(&prefs);
        assert!(
            css.contains("font-family: \"Bad  body  color: red\", serif"),
            "{css}"
        );
        assert!(css.contains("font-size: 20px"));
    }
}
