//! The preferences window. Every control takes effect as it changes,
//! so the page behind it is the sample.

use std::rc::Rc;

use gtk4::prelude::*;
use gtk4::*;

use super::Shared;
use super::folders::load_folder;
use crate::fonts::SERIF;
use crate::prefs::{Appearance, BOLDS, BULLETS, INDENTS, ITALICS, LEADINGS, Prefs, SIZES, WIDTHS};
use crate::theme;

/// Change one setting and show it.
fn change(state: &Shared, edit: impl FnOnce(&mut Prefs)) {
    let mut prefs = state.borrow().prefs.borrow().clone();
    edit(&mut prefs);
    super::watch::apply_prefs(state, prefs);
}

/// What a button in the window does.
type Run = fn(&Shared, &Window);

/// A pane of labeled rows.
struct Pane {
    root: Box,
    state: std::rc::Weak<std::cell::RefCell<super::State>>,
}

impl Pane {
    fn new(state: &Shared) -> Self {
        let root = Box::new(Orientation::Vertical, 0);
        root.add_css_class("cp-pane");
        Self {
            root,
            state: Rc::downgrade(state),
        }
    }

    fn heading(&self, text: &str) {
        let label = Label::new(Some(text));
        label.set_xalign(0.0);
        label.add_css_class("cp-pane-head");
        self.root.append(&label);
    }

    fn row(&self, name: &str, note: &str, control: &impl IsA<Widget>) {
        let line = Box::new(Orientation::Horizontal, 18);
        line.add_css_class("cp-pane-row");
        let words = Box::new(Orientation::Vertical, 1);
        words.set_hexpand(true);
        words.set_valign(Align::Center);
        let title = Label::with_mnemonic(name);
        title.set_xalign(0.0);
        title.set_mnemonic_widget(Some(control));
        words.append(&title);
        if !note.is_empty() {
            let note = Label::new(Some(note));
            note.set_xalign(0.0);
            note.set_wrap(true);
            note.set_max_width_chars(44);
            note.add_css_class("cp-pane-note");
            words.append(&note);
            control
                .as_ref()
                .update_property(&[accessible::Property::Description(&note.text())]);
        }
        control.as_ref().set_valign(Align::Center);
        line.append(&words);
        line.append(control);
        self.root.append(&line);
    }

    fn switch(&self, name: &str, note: &str, on: bool, set: fn(&mut Prefs, bool)) {
        let switch = Switch::builder().active(on).build();
        let state = self.state.clone();
        switch.connect_active_notify(move |switch| {
            if let Some(state) = state.upgrade() {
                change(&state, |prefs| set(prefs, switch.is_active()));
            }
        });
        self.row(name, note, &switch);
    }

    fn choice(
        &self,
        name: &str,
        note: &str,
        choices: &[&str],
        at: usize,
        set: impl Fn(&mut Prefs, usize) + 'static,
    ) -> DropDown {
        let pick = DropDown::from_strings(choices);
        pick.set_selected(at as u32);
        let state = self.state.clone();
        pick.connect_selected_notify(move |pick| {
            if let Some(state) = state.upgrade() {
                change(&state, |prefs| set(prefs, pick.selected() as usize));
            }
        });
        self.row(name, note, &pick);
        pick
    }

    fn number(
        &self,
        name: &str,
        note: &str,
        (least, most, step): (f64, f64, f64),
        value: f64,
        set: fn(&mut Prefs, f64),
    ) {
        let spin = SpinButton::with_range(least, most, step);
        spin.set_value(value);
        spin.set_width_chars(5);
        let state = self.state.clone();
        spin.connect_value_changed(move |spin| {
            if let Some(state) = state.upgrade() {
                change(&state, |prefs| set(prefs, spin.value()));
            }
        });
        self.row(name, note, &spin);
    }

    fn buttons(&self, buttons: &[(&str, Run)]) {
        let line = Box::new(Orientation::Horizontal, 8);
        line.add_css_class("cp-pane-row");
        for (name, run) in buttons {
            let button = Button::with_mnemonic(name);
            let (state, run) = (self.state.clone(), *run);
            button.connect_clicked(move |button| {
                let window = button.root().and_downcast::<Window>();
                if let (Some(state), Some(window)) = (state.upgrade(), window) {
                    run(&state, &window);
                }
            });
            line.append(&button);
        }
        self.root.append(&line);
    }
}

pub(super) fn show(state: &Shared, parent: &ApplicationWindow) {
    open(state, parent, "page");
}

fn open(state: &Shared, parent: &impl IsA<Window>, at: &str) {
    let stack = Stack::new();
    stack.set_transition_type(StackTransitionType::Crossfade);
    stack.set_transition_duration(90);
    for (name, title, pane) in [
        ("page", "Page", page_pane(state)),
        ("notes", "Notes", notes_pane(state)),
        ("writing", "Writing", writing_pane(state)),
    ] {
        let scroll = ScrolledWindow::builder()
            .child(&pane.root)
            .hscrollbar_policy(PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        stack.add_titled(&scroll, Some(name), title);
    }
    stack.set_visible_child_name(at);
    let side = StackSidebar::new();
    side.set_stack(&stack);
    side.add_css_class("cp-pane-side");
    side.set_width_request(140);
    let panes = Box::new(Orientation::Horizontal, 0);
    panes.append(&side);
    stack.set_hexpand(true);
    panes.append(&stack);
    let window = Window::builder()
        .transient_for(parent)
        .title("Preferences")
        .default_width(680)
        .default_height(620)
        .child(&panes)
        .build();
    window.add_css_class("commonplace");
    vir_gtk::widgets::close_on_escape(&window);
    window.present();
}

/// Build the window again where it was, after a theme joined the
/// lists.
fn reopen(state: &Shared, window: &Window) {
    let Some(parent) = window.transient_for() else {
        return;
    };
    window.close();
    open(state, &parent, "page");
}

fn page_pane(state: &Shared) -> Pane {
    let pane = Pane::new(state);
    let prefs = state.borrow().prefs.borrow().clone();
    pane.heading("Colors");
    pane.choice(
        "_Appearance",
        "",
        &["Follow the desktop", "Light", "Dark"],
        prefs.appearance as usize,
        |prefs, at| {
            prefs.appearance =
                [Appearance::Desktop, Appearance::Light, Appearance::Dark][at.min(2)];
        },
    );
    let themes = theme::installed();
    for (name, house, chosen, dark) in [
        ("_Light theme", "Kanagawa Lotus", &prefs.theme_light, false),
        ("_Dark theme", "Kanagawa Dragon", &prefs.theme_dark, true),
    ] {
        let mut names = vec![house];
        names.extend(
            themes
                .iter()
                .map(|name| name.strip_suffix(".theme").unwrap_or(name)),
        );
        let at = themes.iter().position(|name| name == chosen);
        let themes = themes.clone();
        pane.choice(
            name,
            "",
            &names,
            at.map_or(0, |at| at + 1),
            move |prefs, at| {
                let file = at.checked_sub(1).and_then(|at| themes.get(at));
                let file = file.cloned().unwrap_or_default();
                if dark {
                    prefs.theme_dark = file;
                } else {
                    prefs.theme_light = file;
                }
            },
        );
    }
    pane.buttons(&[
        ("_Import a theme…", import_theme),
        ("_From the web…", |state, window| {
            // The lists here would be out of date once it arrives.
            if let Some(main) = window.transient_for() {
                window.close();
                super::routes::ask_theme_address(state, &main);
            }
        }),
        ("_Open the themes folder", |_, window| {
            let folder = theme::theme_folder();
            let _ = std::fs::create_dir_all(&folder);
            FileLauncher::new(Some(&gio::File::for_path(folder))).launch(
                Some(window),
                gio::Cancellable::NONE,
                |_| {},
            );
        }),
    ]);

    pane.heading("Type");
    let font = FontDialogButton::new(Some(FontDialog::new()));
    font.set_level(FontLevel::Family);
    font.set_use_font(true);
    font.set_font_desc(&pango::FontDescription::from_string(&prefs.page_font));
    let weak = pane.state.clone();
    font.connect_font_desc_notify(move |font| {
        let family = font.font_desc().and_then(|font| font.family());
        if let (Some(state), Some(family)) = (weak.upgrade(), family) {
            change(&state, |prefs| prefs.page_font = family.into());
        }
    });
    pane.row("_Face", "For the page, the preview, and titles.", &font);
    pane.number(
        "_Size",
        "",
        (SIZES.0, SIZES.1, 1.0),
        prefs.page_size,
        |prefs, value| prefs.page_size = value,
    );
    pane.number(
        "Line _height",
        "",
        (LEADINGS.0, LEADINGS.1, 0.05),
        prefs.page_leading,
        // The control counts in floats; keep the file tidy.
        |prefs, value| prefs.page_leading = (value * 100.0).round() / 100.0,
    );
    pane.number(
        "Column _width",
        "Letters to a full line, about.",
        (WIDTHS.0.into(), WIDTHS.1.into(), 2.0),
        prefs.page_width.into(),
        |prefs, value| prefs.page_width = value as i32,
    );
    pane.switch(
        "_Mark found words",
        "On the page and in the list.",
        prefs.mark_found,
        |prefs, on| prefs.mark_found = on,
    );
    pane.buttons(&[("_Use the usual type", |state, window| {
        change(state, |prefs| {
            let usual = Prefs::default();
            prefs.page_font = SERIF.to_owned();
            prefs.page_size = usual.page_size;
            prefs.page_leading = usual.page_leading;
            prefs.page_width = usual.page_width;
        });
        reopen(state, window);
    })]);

    pane.heading("Preview");
    let note = Label::new(Some(
        "A stylesheet or an HTML template of your own goes over the look above. \
         A template puts the note at {%content%}.",
    ));
    note.set_xalign(0.0);
    note.set_wrap(true);
    note.set_max_width_chars(52);
    note.add_css_class("cp-pane-note");
    pane.root.append(&note);
    pane.buttons(&[
        ("Import _CSS…", |state, window| {
            import_preview(state, window, false);
        }),
        ("Import _template…", |state, window| {
            import_preview(state, window, true);
        }),
        ("_Remove both", |state, _| {
            let preview = state.borrow().preview.clone();
            preview.clear_theme();
        }),
    ]);
    pane
}

fn notes_pane(state: &Shared) -> Pane {
    let pane = Pane::new(state);
    let prefs = state.borrow().prefs.borrow().clone();
    pane.heading("Folder");
    let folder = state.borrow().collections.entries[0].folder.clone();
    let button = Button::with_label("Change…");
    let weak = pane.state.clone();
    button.connect_clicked(move |button| {
        let window = button.root().and_downcast::<Window>();
        let (Some(state), Some(window)) = (weak.upgrade(), window) else {
            return;
        };
        let weak = Rc::downgrade(&state);
        let line = button.parent();
        FileDialog::builder()
            .title("Choose a notes folder")
            .build()
            .select_folder(Some(&window), gio::Cancellable::NONE, move |result| {
                let path = result.ok().and_then(|folder| folder.path());
                let (Some(state), Some(path)) = (weak.upgrade(), path) else {
                    return;
                };
                if move_home(&state, &path) {
                    let words = line.and_then(|line| line.first_child());
                    if let Some(note) = words
                        .and_then(|words| words.last_child())
                        .and_downcast::<Label>()
                    {
                        note.set_text(&path.display().to_string());
                    }
                }
            });
    });
    pane.row("_Main folder", &folder.display().to_string(), &button);

    pane.heading("Finding");
    pane.switch(
        "_Complete titles",
        "Fill in the rest of a title as you type, and open that note.",
        prefs.complete_titles,
        |prefs, on| prefs.complete_titles = on,
    );
    pane.switch(
        "#tags match _whole names",
        "Off, #gard finds #garden too.",
        prefs.strict_tags,
        |prefs, on| prefs.strict_tags = on,
    );
    pane.choice(
        "_Return in the list",
        "",
        &["Opens the page", "Renames the note"],
        usize::from(prefs.return_renames),
        |prefs, at| prefs.return_renames = at == 1,
    );

    pane.heading("Other programs");
    if !crate::sandboxed() {
        let editor = Entry::builder()
            .text(&prefs.editor)
            .placeholder_text(
                std::env::var("EDITOR")
                    .ok()
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| "Ask each time".into()),
            )
            .width_chars(20)
            .build();
        let weak = pane.state.clone();
        editor.connect_changed(move |editor| {
            if let Some(state) = weak.upgrade() {
                change(&state, |prefs| prefs.editor = editor.text().trim().into());
            }
        });
        pane.row(
            "Another _editor",
            "The command for Open in another editor.",
            &editor,
        );
    }
    pane.switch(
        "Keep only the _article",
        "Leave menus and small print out of saved web pages.",
        prefs.import_reader,
        |prefs, on| prefs.import_reader = on,
    );
    pane
}

fn writing_pane(state: &Shared) -> Pane {
    let pane = Pane::new(state);
    let prefs = state.borrow().prefs.borrow().clone();
    pane.heading("Typing");
    pane.switch(
        "_Pair brackets and quotes",
        "Typing one adds the other.",
        prefs.auto_pair,
        |prefs, on| prefs.auto_pair = on,
    );
    pane.switch(
        "_Continue lists",
        "Return repeats the bullet, number, or quote mark.",
        prefs.continue_lists,
        |prefs, on| prefs.continue_lists = on,
    );
    pane.choice(
        "_Tab indents",
        "Alt+Tab always indents.",
        &["List items", "Any line"],
        usize::from(prefs.tab_indents),
        |prefs, at| prefs.tab_indents = at == 1,
    );
    pane.choice(
        "_Indent with",
        "",
        &["Four spaces", "Two spaces", "A tab"],
        INDENTS
            .iter()
            .position(|step| *step == prefs.indent)
            .unwrap_or(0),
        |prefs, at| prefs.indent = INDENTS[at.min(2)],
    );
    pane.heading("Marks");
    let place = |marks: &[&str], mark: &str| marks.iter().position(|one| *one == mark).unwrap_or(0);
    pane.choice(
        "_Bold",
        "",
        &["**bold**", "__bold__"],
        place(&BOLDS, &prefs.bold),
        |prefs, at| BOLDS[at.min(1)].clone_into(&mut prefs.bold),
    );
    pane.choice(
        "_Slanted",
        "",
        &["*slanted*", "_slanted_"],
        place(&ITALICS, &prefs.italic),
        |prefs, at| ITALICS[at.min(1)].clone_into(&mut prefs.italic),
    );
    pane.choice(
        "_New lists",
        "",
        &["- item", "* item", "+ item"],
        place(&BULLETS, &prefs.bullet),
        |prefs, at| BULLETS[at.min(2)].clone_into(&mut prefs.bullet),
    );
    pane
}

fn import_theme(state: &Shared, window: &Window) {
    let (weak, parent) = (Rc::downgrade(state), window.downgrade());
    FileDialog::builder()
        .title("Choose a .theme file")
        .build()
        .open(Some(window), gio::Cancellable::NONE, move |result| {
            let path = result.ok().and_then(|file| file.path());
            let (Some(state), Some(window), Some(path)) = (weak.upgrade(), parent.upgrade(), path)
            else {
                return;
            };
            match super::routes::add_theme_file(&state, &path) {
                Ok(_) => reopen(&state, &window),
                Err(error) => tell(&window, "The theme was not added.", &error),
            }
        });
}

fn import_preview(state: &Shared, window: &Window, template: bool) {
    let (weak, parent) = (Rc::downgrade(state), window.downgrade());
    FileDialog::builder()
        .title(if template {
            "Choose an HTML template"
        } else {
            "Choose a stylesheet"
        })
        .build()
        .open(Some(window), gio::Cancellable::NONE, move |result| {
            let path = result.ok().and_then(|file| file.path());
            let (Some(state), Some(window), Some(path)) = (weak.upgrade(), parent.upgrade(), path)
            else {
                return;
            };
            let preview = state.borrow().preview.clone();
            match preview.import_theme(&path, template) {
                Ok(()) => {
                    if let Some(main) = window.transient_for() {
                        let _ = WidgetExt::activate_action(&main, "win.show-preview", None);
                    }
                }
                Err(error) => tell(&window, "The file was not used.", &error),
            }
        });
}

fn tell(window: &Window, what: &str, why: &str) {
    AlertDialog::builder()
        .message(what)
        .detail(why)
        .modal(true)
        .build()
        .show(Some(window));
}

/// Make another folder the main one. The old folder stays as it is.
pub(super) fn move_home(state: &Shared, path: &std::path::Path) -> bool {
    let (before, old_folder) = {
        let mut borrowed = state.borrow_mut();
        let before = borrowed.collections.move_home(path);
        let old_folder = borrowed
            .config
            .notes_dir
            .replace(path.to_string_lossy().into_owned());
        (before, old_folder)
    };
    if !load_folder(state, 0) {
        let mut borrowed = state.borrow_mut();
        let home = &mut borrowed.collections.entries[0];
        (home.folder, home.name) = before;
        borrowed.config.notes_dir = old_folder;
        return false;
    }
    super::name_collections(state);
    true
}
