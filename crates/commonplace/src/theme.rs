//! Commonplace's own colors and stylesheet over the shared vir-gtk
//! layer. The idea is a manuscript page: one text color, one paper,
//! and a single red (the rubric) that marks structure and nothing
//! else.

use vir_gtk::theme::Palette;

use crate::fonts::SERIF;

/// The colors a page is drawn with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageColors {
    pub paper: String,
    pub text: String,
    pub dim: String,
    pub heading: String,
    /// Structure: heading marks, bullets, checkboxes, tags.
    pub rubric: String,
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

/// The application sheet, spliced for one color scheme.
pub fn app_css(dark: bool) -> String {
    palette(dark)
        .replace_tokens(APP_CSS)
        .replace("@SERIF@", SERIF)
        .replace("@TEXT@", text(dark))
        .replace("@DIM@", dim(dark))
        .replace("@RUBRIC@", rubric(dark))
}

const APP_CSS: &str = include_str!("../assets/app.css");

/// Install the sheet and keep it in step with the desktop's scheme.
pub fn install(owner: &gtk4::ApplicationWindow) {
    let apply = || {
        vir_gtk::theme::install_app_stylesheet(&app_css(vir_gtk::portal::is_dark()));
    };
    apply();
    vir_gtk::portal::connect_dark_changed(owner, move |_| apply());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn luminance(hex: &str) -> f64 {
        let channel = |at: usize| {
            let value = f64::from(u8::from_str_radix(&hex[at..at + 2], 16).unwrap()) / 255.0;
            if value <= 0.03928 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5)
    }

    fn contrast(one: &str, two: &str) -> f64 {
        let (one, two) = (luminance(one), luminance(two));
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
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
            let css = app_css(dark);
            assert!(!css.contains('@'), "{css}");
            assert!(!css.contains("%BG") && !css.contains("%FG"));
        }
    }
}
