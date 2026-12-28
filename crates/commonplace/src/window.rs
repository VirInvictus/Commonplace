//! The two-pane NV shell (spec rows 71-73): the search field across the
//! top, the index of notes left, the page right, the folder watched
//! live. Everything else is a window action behind the menu. The field runs the headless state machine
//! ([`crate::field::FieldModel`], contract §1J) and this shell applies
//! its actions; the list runs on the house shape (house §Q3); the
//! editor keeps one undo buffer per visited note and flushes drafts
//! through the guarded store write path.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gtk4::gdk;
use gtk4::gdk::Key;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use gtk4::*;

use commonplace_core::config::Config;
use commonplace_core::query::needles;
use commonplace_core::search::{FilterState, SortColumn, SortOptions, sort_visible};
use commonplace_core::store::{CollectionOptions, Store, load_collection};

use crate::collections::Collections;
use crate::editor::{self, AUTOSAVE_MS, Debounce, Editor};
use crate::field::{Action, Dir, FieldModel, Focus, Row};
use crate::lists::{self, NoteNode, Record, Rows};
use crate::preview::Preview;
use crate::preview_model;
use crate::theme::{self, PageColors};
use crate::{keys, present};

const APP_ID: &str = "io.github.virinvictus.Commonplace";

pub fn app_id() -> &'static str {
    APP_ID
}

/// The restore-save debounce (the config file is written at most this
/// often from launch-restore updates).
const RESTORE_SAVE_DEBOUNCE_MS: u64 = 500;

/// The window state, main-thread only (everything lives behind the
/// Rc the GTK callbacks share).
struct State {
    store: Store,
    folder: PathBuf,
    collections: Collections,
    watch: Option<crate::watch::WatchHandle>,
    config: Config,
    config_path: PathBuf,
    sort: SortOptions,
    /// The running search and the store revision it has seen.
    filter: Option<(u64, FilterState)>,
    field: FieldModel,
    /// Guard: the shell is applying a model-driven SetText, so the
    /// entry's changed signal must not feed back into the model.
    applying_text: bool,
    /// Guard: a model-driven SelectRow is in flight, so the selection
    /// handler must not treat it as an external click.
    applying_selection: bool,
    pending_restore: Option<(String, Option<String>)>,
    restore_save_source: Option<glib::SourceId>,
    list_store: gio::ListStore,
    selection: SingleSelection,
    search: SearchEntry,
    rows: Rc<Rows>,
    chrome: Chrome,
    /// What the search looks for, marked in excerpts and on the page.
    needles: Vec<String>,
    query_error: Option<String>,
    editor: Editor,
    preview: Rc<Preview>,
    preview_wait: Debounce,
    autosave: Debounce,
    restyle: Debounce,
    composing: bool,
    deferred_reconcile: bool,
}

type Shared = Rc<RefCell<State>>;

/// The parts of the window that describe state instead of holding it.
struct Chrome {
    window: glib::WeakRef<ApplicationWindow>,
    hint: Label,
    count: Label,
    sort: MenuButton,
    collection: MenuButton,
    stack: Stack,
    empty: Label,
}

/// Build the window and every behavior inside it. Launch restore
/// (spec row 73): the saved search seeds the field and the saved note
/// keeps its selection through the first populate.
pub fn build(app: &Application, folder: PathBuf) -> gtk4::ApplicationWindow {
    let config_path = Config::xdg_path();
    let config = Config::load(&config_path).unwrap_or_default();
    let mut collections = Collections::from_config(&config);
    let load = || {
        load_collection(
            &collections.current().folder,
            collections.current().options.clone(),
        )
    };
    let store = match load() {
        Ok(outcome) => outcome.store,
        Err(_) if collections.active != 0 => {
            collections.active = 0;
            let current = collections.current();
            match load_collection(&current.folder, current.options.clone()) {
                Ok(outcome) => outcome.store,
                Err(error) => return build_empty(app, &folder, &error.to_string()),
            }
        }
        Err(error) => return build_empty(app, &folder, &error.to_string()),
    };
    let folder = collections.current().folder.clone();

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Commonplace")
        .default_width(1120)
        .default_height(760)
        .build();
    window.add_css_class("commonplace");
    theme::install(&window);

    // The one field is the title of the window.
    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search or create"));
    search.set_search_delay(25);
    search.set_hexpand(true);
    search.add_css_class("cp-field");
    let hint = Label::new(None);
    hint.add_css_class("cp-hint");
    let field_line = Box::new(Orientation::Horizontal, 8);
    field_line.set_hexpand(true);
    field_line.append(&search);
    field_line.append(&hint);

    let collection_button = MenuButton::builder()
        .tooltip_text("Folder of notes")
        .build();
    let preview_toggle = ToggleButton::with_label("Preview");
    preview_toggle.set_action_name(Some("win.preview"));
    preview_toggle.set_tooltip_text(Some("Show the finished page (Ctrl+Alt+P)"));
    let menu_button = MenuButton::builder()
        .icon_name("open-menu-symbolic")
        .tooltip_text("Menu (F10)")
        .primary(true)
        .menu_model(&main_menu())
        .build();
    let bar = Box::new(Orientation::Horizontal, 4);
    bar.add_css_class("cp-bar");
    bar.append(&WindowControls::new(PackType::Start));
    bar.append(&collection_button);
    bar.append(&field_line);
    bar.append(&preview_toggle);
    bar.append(&menu_button);
    bar.append(&WindowControls::new(PackType::End));
    for button in [
        collection_button.upcast_ref::<Widget>(),
        preview_toggle.upcast_ref(),
        menu_button.upcast_ref(),
    ] {
        button.set_valign(Align::Center);
    }
    let handle = WindowHandle::new();
    handle.set_child(Some(&bar));

    // GTK hides a window's titlebar in fullscreen, and this one holds
    // the search field. So the bar is content, and the titlebar slot
    // gets a placeholder that keeps GTK from adding its own.
    let titlebar = Box::new(Orientation::Horizontal, 0);
    titlebar.set_visible(false);
    window.set_titlebar(Some(&titlebar));

    // The index: a count and the sort, then the notes.
    let count = Label::new(None);
    count.set_xalign(0.0);
    count.set_hexpand(true);
    let sort_button = MenuButton::builder()
        .menu_model(&sort_menu())
        .tooltip_text("Sort the list")
        .build();
    let index_head = Box::new(Orientation::Horizontal, 6);
    index_head.add_css_class("cp-index-head");
    index_head.append(&count);
    index_head.append(&sort_button);

    let list_store = gio::ListStore::new::<NoteNode>();
    let selection = SingleSelection::new(Some(list_store.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let list = ListView::new(Some(selection.clone()), None::<SignalListItemFactory>);
    let scrolled = ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(PolicyType::Never)
        .vexpand(true)
        .build();
    let stack = Stack::new();
    stack.add_named(&scrolled, Some("list"));
    let empty = Label::new(None);
    empty.set_wrap(true);
    empty.set_justify(Justification::Center);
    empty.add_css_class("cp-blank-text");
    empty.set_margin_start(18);
    empty.set_margin_end(18);
    stack.add_named(&empty, Some("empty"));
    let index = Box::new(Orientation::Vertical, 0);
    index.add_css_class("cp-index");
    index.set_width_request(230);
    index.append(&index_head);
    index.append(&stack);

    let editor = Editor::new(&PageColors::house(vir_gtk::portal::is_dark()));
    let preview = Preview::new();
    let document_panes = Paned::new(Orientation::Horizontal);
    document_panes.set_start_child(Some(&editor.pane));
    document_panes.set_end_child(Some(&preview.pane));
    document_panes.set_shrink_start_child(false);
    document_panes.set_shrink_end_child(false);
    let paned = Paned::new(Orientation::Horizontal);
    paned.set_start_child(Some(&index));
    paned.set_end_child(Some(&document_panes));
    paned.set_resize_start_child(false);
    paned.set_shrink_start_child(false);
    paned.set_shrink_end_child(false);
    paned.set_position(340);
    paned.set_vexpand(true);
    let content = Box::new(Orientation::Vertical, 0);
    content.append(&handle);
    content.append(&paned);
    window.set_child(Some(&content));
    {
        let page = Rc::downgrade(&editor.page);
        vir_gtk::portal::connect_dark_changed(&window, move |dark| {
            if let Some(page) = page.upgrade() {
                page.color(&PageColors::house(dark));
            }
        });
    }

    let editor_view = editor.view.clone();
    let recover = editor.recover.clone();
    let scratch = editor.scratch();
    let auto_pair = !config
        .extra_keys
        .iter()
        .any(|(key, value)| key == "auto_pair" && value == "false");

    // Launch restore: the saved search seeds the field; the saved
    // note resolves on the first populate.
    let restore = Some((
        config.last_query.clone().unwrap_or_default(),
        config.last_note.clone(),
    ));
    let field = FieldModel::new(restore);
    if !field.text().is_empty() {
        search.set_text(field.text());
    }

    let state: Shared = Rc::new_cyclic(|weak: &std::rc::Weak<RefCell<State>>| {
        let weak = weak.clone();
        let rows = Rows::new(move |path| {
            let state = weak.upgrade()?;
            let state = state.try_borrow().ok()?;
            let note = state.store.find_by_path(path)?;
            Some(present::excerpt(note.body.as_str(), &state.needles))
        });
        list.set_factory(Some(&rows.factory()));
        RefCell::new(State {
            store,
            folder: folder.clone(),
            collections,
            watch: None,
            config,
            config_path,
            sort: SortOptions::default(),
            filter: None,
            field,
            applying_text: false,
            applying_selection: false,
            pending_restore: None,
            restore_save_source: None,
            list_store,
            selection: selection.clone(),
            search: search.clone(),
            rows,
            chrome: Chrome {
                window: window.downgrade(),
                hint,
                count,
                sort: sort_button,
                collection: collection_button,
                stack,
                empty,
            },
            needles: Vec::new(),
            query_error: None,
            editor,
            preview: preview.clone(),
            preview_wait: Debounce::default(),
            autosave: Debounce::default(),
            restyle: Debounce::default(),
            composing: false,
            deferred_reconcile: false,
        })
    });

    let weak = Rc::downgrade(&state);
    let follow = weak.clone();
    editor::wire_editing(
        &editor_view,
        auto_pair,
        move || {
            weak.upgrade().map_or_else(Vec::new, |state| {
                state
                    .borrow()
                    .store
                    .notes()
                    .iter()
                    .map(|note| note.display_title().to_owned())
                    .collect()
            })
        },
        move |target| {
            if let Some(state) = follow.upgrade() {
                let actions = state.borrow_mut().field.route_search(target);
                apply_actions(&state, actions);
            }
        },
    );

    {
        let follow = Rc::downgrade(&state);
        let source = Rc::downgrade(&state);
        preview.connect_navigation(
            move |target| {
                if let Some(state) = follow.upgrade() {
                    let actions = state.borrow_mut().field.route_search(target);
                    apply_actions(&state, actions);
                }
            },
            move |line| {
                if let Some(state) = source.upgrade() {
                    let view = state.borrow().editor.view.clone();
                    if let Ok(line) = i32::try_from(line.saturating_sub(1))
                        && let Some(mut iter) = view.buffer().iter_at_line(line)
                    {
                        view.buffer().place_cursor(&iter);
                        view.scroll_to_iter(&mut iter, 0.1, true, 0.0, 0.15);
                        view.grab_focus();
                    }
                }
            },
        );
    }

    install_actions(app, &window, &state, &paned, &document_panes);
    name_collections(&state);

    // The search field feeds the model; the model's actions come back
    // through apply_actions (the completion SetText arrives inside the
    // applying guard, so the changed signal never re-enters).
    {
        let state = state.clone();
        search.connect_search_changed(move |_| sync_search_text(&state));
    }

    // The field's keys (contract §1J): Escape, arrows, Cmd-arrows
    // (mac Cmd -> Ctrl), Tab, Ctrl-U, Ctrl-[ (the Escape alias).
    {
        let state = state.clone();
        let controller = EventControllerKey::new();
        controller.set_propagation_phase(PropagationPhase::Capture);
        controller.connect_key_pressed(move |_, key, _code, modifier| {
            let shift = modifier.contains(gdk::ModifierType::SHIFT_MASK);
            let ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
            let handled = match (key, ctrl) {
                (Key::Return | Key::KP_Enter, false) if !shift => {
                    sync_search_text(&state);
                    let actions = state.borrow_mut().field.on_return();
                    apply_actions(&state, actions);
                    true
                }
                (Key::Escape, _) => {
                    let actions = state.borrow_mut().field.on_escape();
                    apply_actions(&state, actions);
                    true
                }
                (Key::bracketleft, true) => {
                    let actions = state.borrow_mut().field.on_escape();
                    apply_actions(&state, actions);
                    true
                }
                (Key::Up, false) => {
                    let actions = state.borrow_mut().field.on_arrow(Dir::Up);
                    apply_actions(&state, actions);
                    true
                }
                (Key::Down, false) => {
                    let actions = state.borrow_mut().field.on_arrow(Dir::Down);
                    apply_actions(&state, actions);
                    true
                }
                (Key::Up, true) => {
                    let actions = state.borrow_mut().field.on_arrow_end(Dir::Up);
                    apply_actions(&state, actions);
                    true
                }
                (Key::Down, true) => {
                    let actions = state.borrow_mut().field.on_arrow_end(Dir::Down);
                    apply_actions(&state, actions);
                    true
                }
                (Key::Tab, _) if !shift => {
                    let actions = state.borrow_mut().field.on_tab();
                    apply_actions(&state, actions);
                    true
                }
                (Key::u, true) => {
                    let actions = state.borrow_mut().field.on_delete_to_start();
                    apply_actions(&state, actions);
                    true
                }
                _ => false,
            };
            if handled {
                glib::signal::Propagation::Stop
            } else {
                glib::signal::Propagation::Proceed
            }
        });
        search.add_controller(controller);
    }

    connect_editor_buffer(&state, &scratch);
    {
        let weak = Rc::downgrade(&state);
        editor_view.connect_preedit_changed(move |_, preedit| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let Ok(mut borrowed) = state.try_borrow_mut() else {
                return;
            };
            borrowed.composing = !preedit.is_empty();
            let refresh = !borrowed.composing && std::mem::take(&mut borrowed.deferred_reconcile);
            drop(borrowed);
            if refresh {
                glib::idle_add_local_once(move || reconcile_and_populate(&state));
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        selection.connect_selection_changed(move |selection, _, _| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            if state.borrow().applying_selection {
                return;
            }
            let path = selected_path(selection);
            let list_store = state.borrow().list_store.clone();
            let position = path.and_then(|path| position_of(&list_store, &path));
            let actions = state.borrow_mut().field.on_external_selection(position);
            refresh_editor(&state);
            apply_actions(&state, actions);
        });
    }
    {
        let weak = Rc::downgrade(&state);
        recover.connect_clicked(move |_| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let mut borrowed = state.borrow_mut();
            let State { editor, store, .. } = &mut *borrowed;
            let recovered = editor.recover(store);
            drop(borrowed);
            if recovered {
                populate(&state);
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let controller = EventControllerKey::new();
        controller.set_propagation_phase(PropagationPhase::Capture);
        controller.connect_key_pressed(move |_, key, _, mods| {
            let Some(state) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let plain =
                !mods.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
            if plain && mods.contains(gdk::ModifierType::CONTROL_MASK) && key == Key::l {
                state.borrow().search.grab_focus();
            } else if key == Key::Escape
                && state.borrow().editor.view.has_focus()
                && !state.borrow().composing
            {
                let actions = state.borrow_mut().field.on_escape();
                apply_actions(&state, actions);
            } else {
                return glib::Propagation::Proceed;
            }
            glib::Propagation::Stop
        });
        window.add_controller(controller);
    }

    {
        let weak = Rc::downgrade(&state);
        let focus = EventControllerFocus::new();
        focus.connect_enter(move |_| {
            if let Some(state) = weak.upgrade()
                && let Ok(state) = state.try_borrow()
            {
                state.editor.mark_found(&[]);
            }
        });
        editor_view.add_controller(focus);
    }

    // Typing while the list is focused forwards to the field
    // (NTV:976-984; crosswalk §2: GTK has no event-forwarding
    // primitive, so the capture controller synthesizes the append).
    {
        let state = state.clone();
        let controller = EventControllerKey::new();
        controller.set_propagation_phase(PropagationPhase::Capture);
        controller.connect_key_pressed(move |_, key, _, modifier| {
            let ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
            if ctrl {
                return glib::signal::Propagation::Proceed;
            }
            let Some(ch) = key.to_unicode() else {
                return glib::signal::Propagation::Proceed;
            };
            if ch.is_control() {
                return glib::signal::Propagation::Proceed;
            }
            let mut borrowed = state.borrow_mut();
            let mut text = borrowed.field.query().to_owned();
            text.push(ch);
            let actions = borrowed.field.on_text_changed(&text);
            drop(borrowed);
            // The entry widget shows the appended char (the keystroke
            // originated in the list); the applying guard keeps the
            // changed signal quiet.
            let entry = state.borrow().search.clone();
            state.borrow_mut().applying_text = true;
            entry.set_text(&text);
            entry.select_region(-1, -1);
            state.borrow_mut().applying_text = false;
            apply_actions(&state, actions);
            true.into()
        });
        list.add_controller(controller);
    }

    // Populate once (this resolves the launch-restore selection), then
    // watch the folder: every coalesced event batch is one
    // reconcile-then-repopulate (spec row 72: the events decide WHEN,
    // the reconcile decides WHAT).
    populate(&state);
    start_watching(&state);

    // Flush the debounced restore save when the window closes.
    {
        let state = state.clone();
        window.connect_close_request(move |_| {
            if !flush_editor(&state) {
                return glib::Propagation::Stop;
            }
            {
                let mut borrowed = state.borrow_mut();
                let State { editor, config, .. } = &mut *borrowed;
                editor.write_positions(config);
                let selected = config.last_note.clone();
                let query = config.last_query.clone().unwrap_or_default();
                borrowed.watch.take();
                if borrowed.pending_restore.is_none() {
                    borrowed.pending_restore = Some((query, selected));
                }
            }
            flush_restore(&state);
            glib::Propagation::Proceed
        });
    }

    // Typing always starts in the field, over any restored search.
    {
        let search = state.borrow().search.clone();
        search.grab_focus();
        search.select_region(0, -1);
    }
    window.present();
    window
}

/// The degraded window: the folder could not be opened; the empty
/// state names the path and the reason. No watch (nothing to watch).
fn build_empty(app: &Application, folder: &Path, reason: &str) -> gtk4::ApplicationWindow {
    let window = ApplicationWindow::builder()
        .application(app)
        .title("Commonplace")
        .default_width(680)
        .default_height(320)
        .build();
    window.add_css_class("commonplace");
    theme::install(&window);
    let label = Label::new(Some(&format!(
        "The notes folder could not be opened.\n\n{}\n\nConfigure it with:\n  commonplace-cli config --set notes_dir {}",
        reason,
        folder.display()
    )));
    label.set_wrap(true);
    label.set_valign(Align::Center);
    label.set_halign(Align::Center);
    label.add_css_class("cp-blank-text");
    let pane = Box::new(Orientation::Vertical, 12);
    pane.set_margin_top(18);
    pane.set_margin_bottom(18);
    pane.set_margin_start(18);
    pane.set_margin_end(18);
    let configure = Button::with_label("Choose notes folder");
    configure.set_halign(Align::Center);
    pane.append(&label);
    pane.append(&configure);
    let parent = window.downgrade();
    let app = app.downgrade();
    configure.connect_clicked(move |_| {
        let (Some(parent), Some(app)) = (parent.upgrade(), app.upgrade()) else {
            return;
        };
        let close = parent.downgrade();
        let label = label.clone();
        gtk4::FileDialog::builder()
            .title("Choose a notes folder")
            .build()
            .select_folder(Some(&parent), gio::Cancellable::NONE, move |result| {
                let Ok(folder) = result else {
                    return;
                };
                let Some(path) = folder.path() else {
                    return;
                };
                let config_path = Config::xdg_path();
                let mut config = Config::load(&config_path).unwrap_or_default();
                config.notes_dir = Some(path.to_string_lossy().into_owned());
                let mut collections = Collections::from_config(&config);
                collections.active = 0;
                collections.write(&mut config);
                if let Err(error) = config.save(&config_path) {
                    label.set_text(&error.to_string());
                    return;
                }
                build(&app, path);
                if let Some(close) = close.upgrade() {
                    close.close();
                }
            });
    });
    window.set_child(Some(&pane));
    window.present();
    window
}

/// One reconcile-then-repopulate pass. External events map to this;
/// the reconcile is the truth (row 72).
fn reconcile_and_populate(state: &Shared) {
    {
        let mut borrowed = state.borrow_mut();
        if borrowed.composing {
            borrowed.deferred_reconcile = true;
            return;
        }
        let folder = borrowed.folder.clone();
        if let Err(e) = borrowed.store.reconcile(&folder) {
            borrowed
                .editor
                .message(&format!("Could not read the folder again. {e}"));
            return;
        }
    }
    populate(state);
}

/// Start the process-lifetime watcher: the worker thread owns the
/// watch handle and forwards every coalesced batch to the main loop,
/// where one reconcile-then-repopulate runs (row 72).
fn start_watching(state: &Shared) {
    let (tx, rx) = async_channel::unbounded::<crate::watch::FolderMoved>();
    let folder = state.borrow().folder.clone();
    match crate::watch::spawn(&folder, std::time::Duration::from_millis(300), move |_| {
        let _ = tx.try_send(crate::watch::FolderMoved);
    }) {
        Ok(handle) => state.borrow_mut().watch = Some(handle),
        Err(error) => state.borrow().editor.message(&format!(
            "Changes made outside Commonplace will not show up. {error}"
        )),
    }
    let weak = Rc::downgrade(state);
    glib::spawn_future_local(async move {
        while rx.recv().await.is_ok() {
            let Some(state) = weak.upgrade() else {
                break;
            };
            if state.borrow().folder != folder {
                break;
            }
            reconcile_and_populate(&state);
        }
    });
}

fn switch_collection(state: &Shared, index: usize) -> bool {
    let borrowed = state.borrow();
    if borrowed.collections.active == index {
        return true;
    }
    let Some(collection) = borrowed.collections.entries.get(index) else {
        return false;
    };
    let folder = collection.folder.clone();
    let options = collection.options.clone();
    drop(borrowed);
    if !flush_editor(state) {
        return false;
    }
    let outcome = match load_collection(&folder, options) {
        Ok(outcome) => outcome,
        Err(error) => {
            state.borrow().editor.message(&error.to_string());
            return false;
        }
    };
    let search = {
        let mut borrowed = state.borrow_mut();
        borrowed.watch.take();
        borrowed.folder = folder;
        borrowed.store = outcome.store;
        borrowed.collections.active = index;
        let State {
            editor,
            config,
            collections,
            ..
        } = &mut *borrowed;
        editor.write_positions(config);
        collections.write(config);
        borrowed.field = FieldModel::new(None);
        borrowed.pending_restore = Some((String::new(), None));
        borrowed.applying_text = true;
        borrowed.search.clone()
    };
    search.set_text("");
    state.borrow_mut().applying_text = false;
    apply_selection(state, None);
    populate(state);
    flush_restore(state);
    start_watching(state);
    true
}

fn show_collection_settings(state: &Shared, parent: &ApplicationWindow) {
    let borrowed = state.borrow();
    let active = borrowed.collections.active;
    let collection = borrowed.collections.current();
    let extensions = Entry::builder()
        .text(collection.options.extensions().join(", "))
        .build();
    let default_extension = Entry::builder()
        .text(collection.options.default_extension())
        .build();
    let title = format!("Settings for {}", collection.name);
    drop(borrowed);
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(title)
        .default_width(360)
        .build();
    let row = Box::new(Orientation::Vertical, 8);
    row.set_margin_top(12);
    row.set_margin_bottom(12);
    row.set_margin_start(12);
    row.set_margin_end(12);
    let allowed = Label::new(Some("Allowed extensions (comma separated)"));
    allowed.set_xalign(0.0);
    allowed.set_mnemonic_widget(Some(&extensions));
    let default_label = Label::new(Some("Default extension"));
    default_label.set_xalign(0.0);
    default_label.set_mnemonic_widget(Some(&default_extension));
    let error_label = Label::new(None);
    error_label.set_wrap(true);
    error_label.add_css_class("error");
    let save = Button::with_label("Save");
    save.add_css_class("suggested-action");
    row.append(&allowed);
    row.append(&extensions);
    row.append(&default_label);
    row.append(&default_extension);
    row.append(&error_label);
    row.append(&save);
    dialog.set_child(Some(&row));
    let weak = Rc::downgrade(state);
    let close = dialog.downgrade();
    save.connect_clicked(move |_| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        if !flush_editor(&state) {
            error_label.set_text("Save the open drafts before changing collection settings.");
            return;
        }
        let options = match CollectionOptions::recursive(
            extensions.text().split(','),
            &default_extension.text(),
        ) {
            Ok(options) => options,
            Err(error) => {
                error_label.set_text(error);
                return;
            }
        };
        let mut borrowed = state.borrow_mut();
        let Ok(outcome) = load_collection(&borrowed.folder, options.clone()) else {
            error_label.set_text("Could not reload the collection.");
            return;
        };
        borrowed.store = outcome.store;
        borrowed.collections.entries[active].options = options;
        let State {
            config,
            collections,
            ..
        } = &mut *borrowed;
        collections.write(config);
        let path = borrowed.config_path.clone();
        let config = borrowed.config.clone();
        drop(borrowed);
        if let Err(error) = config.save(&path) {
            error_label.set_text(&error.to_string());
            return;
        }
        populate(&state);
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
    });
    dialog.present();
}

// -- the model boundary ---------------------------------------------------------

/// Apply the model's actions. Refilter loops back through populate
/// (which feeds set_view; the model never answers with a Refilter
/// from there, so this terminates).
fn apply_actions(state: &Shared, actions: Vec<Action>) {
    for action in actions {
        match action {
            Action::Refilter => populate(state),
            Action::SetText { text, select } => {
                let entry = state.borrow().search.clone();
                state.borrow_mut().applying_text = true;
                entry.set_text(&text);
                match select {
                    Some((start, end)) => entry.select_region(start as i32, end as i32),
                    None => entry.select_region(-1, -1),
                }
                state.borrow_mut().applying_text = false;
            }
            Action::KeepFieldSelected => {
                state.borrow().search.select_region(0, -1);
            }
            Action::SelectRow(position) => {
                apply_selection(state, position.map(|index| index as u32));
            }
            Action::Focus(target) => {
                let borrowed = state.borrow();
                if target == Focus::Field {
                    borrowed.search.grab_focus();
                } else {
                    borrowed.editor.view.grab_focus();
                }
            }
            Action::CreateNote { title } => {
                let path = {
                    let mut borrowed = state.borrow_mut();
                    let draft = if borrowed.editor.active_path().is_none() {
                        editor::buffer_text(&borrowed.editor.scratch())
                    } else {
                        String::new()
                    };
                    match borrowed.store.create_note(&title, &draft) {
                        Ok(note) => note.path.clone(),
                        Err(error) => {
                            borrowed
                                .editor
                                .message(&format!("Could not create the note. {error}"));
                            return;
                        }
                    }
                };
                if let Some((_, name)) = title.rsplit_once('/') {
                    let name = name.trim().to_owned();
                    let actions = state.borrow_mut().field.on_text_changed(&name);
                    apply_actions(
                        state,
                        vec![Action::SetText {
                            text: name,
                            select: None,
                        }],
                    );
                    apply_actions(state, actions);
                } else {
                    populate(state);
                }
                // The new note becomes the selection; focus its body.
                select_by_path(state, &path);
                let view = state.borrow().editor.view.clone();
                let scratch = state.borrow().editor.scratch();
                if view.buffer() != scratch {
                    scratch.set_text("");
                    let buffer = view.buffer();
                    buffer.place_cursor(&buffer.end_iter());
                }
                view.grab_focus();
            }
            Action::EditNote { path } => {
                select_by_path(state, Path::new(&path));
                let view = state.borrow().editor.view.clone();
                view.grab_focus();
            }
            Action::SaveRestore { query, path } => {
                schedule_restore_save(state, query, path);
            }
        }
    }
    describe(state);
}

fn sync_search_text(state: &Shared) {
    let mut borrowed = state.borrow_mut();
    let text = borrowed.search.text();
    if borrowed.applying_text || borrowed.field.text() == text.as_str() {
        return;
    }
    let actions = borrowed.field.on_text_changed(text.as_str());
    drop(borrowed);
    apply_actions(state, actions);
}

fn apply_selection(state: &Shared, position: Option<u32>) {
    let selection = {
        let mut borrowed = state.borrow_mut();
        borrowed.applying_selection = true;
        borrowed.selection.clone()
    };
    selection.set_selected(position.unwrap_or(LIST_INVALID_POSITION));
    state.borrow_mut().applying_selection = false;
    refresh_editor(state);
}

fn refresh_editor(state: &Shared) {
    let mut borrowed = state.borrow_mut();
    let path = selected_path(&borrowed.selection);
    let State {
        editor,
        config,
        store,
        field,
        ..
    } = &mut *borrowed;
    if path.as_deref() != editor.active_path() {
        editor.flush(store);
    }
    let note = path.as_deref().and_then(|path| store.find_by_path(path));
    let buffer = editor.show(note, config, !field.text().trim().is_empty());
    if !borrowed.editor.view.has_focus() {
        borrowed.editor.mark_found(&borrowed.needles);
    }
    drop(borrowed);
    if let Some(buffer) = buffer {
        connect_editor_buffer(state, &buffer);
    }
    describe(state);
    schedule_preview(state);
}

fn schedule_preview(state: &Shared) {
    let borrowed = state.borrow();
    if !borrowed.preview.pane.is_visible() {
        return;
    }
    let large = borrowed.editor.view.buffer().char_count() as usize > crate::markdown::NOTE_LIMIT;
    let delay = if large {
        preview_model::LARGE_PAUSE_MS
    } else {
        preview_model::SMALL_PAUSE_MS
    };
    let weak = Rc::downgrade(state);
    borrowed
        .preview_wait
        .schedule(std::time::Duration::from_millis(delay), move || {
            if let Some(state) = weak.upgrade() {
                refresh_preview(&state);
            }
        });
}

fn refresh_preview(state: &Shared) {
    let borrowed = state.borrow();
    if !borrowed.preview.pane.is_visible() {
        return;
    }
    let current = borrowed
        .editor
        .active_path()
        .and_then(|path| borrowed.store.find_by_path(path));
    let buffer = borrowed.editor.view.buffer();
    let body = if current.is_some() {
        editor::buffer_text(&buffer)
    } else {
        String::new()
    };
    let (title, identity) = current.map_or_else(
        || (String::new(), String::new()),
        |note| {
            (
                note.display_title().to_owned(),
                note.path.display().to_string(),
            )
        },
    );
    let rendered = preview_model::render(
        &body,
        buffer.cursor_position().max(0) as usize,
        &title,
        borrowed.store.notes(),
        &borrowed.folder,
        false,
    );
    borrowed.preview.set_page(title, identity, rendered);
}

fn connect_editor_buffer(state: &Shared, buffer: &sourceview5::Buffer) {
    let weak = Rc::downgrade(state);
    buffer.connect_changed(move |buffer| {
        let Some(state) = weak.upgrade() else {
            return;
        };
        let Ok(mut borrowed) = state.try_borrow_mut() else {
            return;
        };
        if borrowed.editor.view.buffer() != *buffer {
            return;
        }
        if borrowed.editor.active_path().is_none() {
            if buffer.char_count() == 0 {
                return;
            }
            let actions = borrowed.field.on_body_typed_empty();
            drop(borrowed);
            apply_actions(&state, actions);
            return;
        }
        let weak = Rc::downgrade(&state);
        borrowed
            .autosave
            .schedule(std::time::Duration::from_millis(AUTOSAVE_MS), move || {
                if let Some(state) = weak.upgrade() {
                    flush_editor(&state);
                }
            });
        let weak = Rc::downgrade(&state);
        let buffer = buffer.clone();
        borrowed
            .restyle
            .schedule(std::time::Duration::from_millis(45), move || {
                if let Some(state) = weak.upgrade() {
                    let borrowed = state.borrow();
                    borrowed.editor.page.style(&buffer);
                    if borrowed.editor.view.buffer() == buffer {
                        borrowed.editor.update_word_count(&buffer);
                    }
                }
            });
        drop(borrowed);
        schedule_preview(&state);
    });
    let weak = Rc::downgrade(state);
    buffer.connect_mark_set(move |buffer, _, mark| {
        if mark.name().as_deref() == Some("insert")
            && buffer.char_count() as usize > crate::markdown::NOTE_LIMIT
            && let Some(state) = weak.upgrade()
            && state.try_borrow().is_ok()
        {
            schedule_preview(&state);
        }
    });
}

fn flush_editor(state: &Shared) -> bool {
    let mut borrowed = state.borrow_mut();
    borrowed.autosave.cancel();
    let State { editor, store, .. } = &mut *borrowed;
    editor.flush(store)
}

fn select_by_path(state: &Shared, wanted: &Path) {
    let list_store = state.borrow().list_store.clone();
    if let Some(position) = position_of(&list_store, wanted) {
        apply_selection(state, Some(position as u32));
    }
}

fn position_of(list_store: &gio::ListStore, wanted: &Path) -> Option<usize> {
    list_store
        .iter::<NoteNode>()
        .position(|node| node.is_ok_and(|node| node.path() == wanted))
}

/// Debounced launch-restore persistence (spec row 73): the config
/// file is rewritten at most once per debounce window, and once more
/// on window close.
fn schedule_restore_save(state: &Shared, query: String, path: Option<String>) {
    let mut borrowed = state.borrow_mut();
    borrowed.pending_restore = Some((query, path));
    if borrowed.restore_save_source.is_some() {
        return;
    }
    let state = state.clone();
    borrowed.restore_save_source = Some(glib::timeout_add_local(
        std::time::Duration::from_millis(RESTORE_SAVE_DEBOUNCE_MS),
        move || {
            flush_restore(&state);
            state.borrow_mut().restore_save_source = None;
            glib::ControlFlow::Break
        },
    ));
}

fn flush_restore(state: &Shared) {
    let Some((query, path)) = state.borrow_mut().pending_restore.take() else {
        return;
    };
    let mut borrowed = state.borrow_mut();
    borrowed.config.last_query = Some(query);
    borrowed.config.last_note = path;
    let path = borrowed.config_path.clone();
    let config = borrowed.config.clone();
    drop(borrowed);
    if let Err(e) = config.save(&path) {
        eprintln!("commonplace: restore save failed: {e}");
    }
}

// -- population -----------------------------------------------------------------

/// The LIST_INVALID_POSITION sentinel, re-exported for callers.
const LIST_INVALID_POSITION: u32 = gtk4::INVALID_LIST_POSITION;

/// Rebuild the list from the store under the field's current query +
/// sort, preserving the selection by path, page the empty state, and
/// feed the fresh view back to the field model (whose completion
/// actions apply before this returns).
fn populate(state: &Shared) {
    let found = {
        let mut borrowed = state.borrow_mut();
        let State {
            store,
            sort,
            field,
            folder,
            needles: marks,
            query_error,
            filter,
            ..
        } = &mut *borrowed;
        let notes = store.notes();
        let query = field.query();
        let visible = if query.is_empty() {
            let mut indexes: Vec<usize> = (0..notes.len()).collect();
            sort_visible(&mut indexes, notes, *sort);
            Ok(indexes)
        } else {
            let revision = store.revision();
            if filter.as_ref().is_none_or(|(seen, _)| *seen != revision) {
                *filter = Some((revision, FilterState::new(*sort)));
            }
            let (_, filter) = filter.as_mut().expect("just filled");
            filter.set_sort(*sort);
            filter.update(query, notes)
        };
        match visible {
            Ok(visible) => {
                *query_error = None;
                // Marking a lone letter would mark half the page.
                *marks = needles(query)
                    .into_iter()
                    .filter(|needle| !needle.is_ascii() || needle.len() > 1)
                    .collect();
                let by_created = sort.column == SortColumn::DateCreated;
                Some(
                    visible
                        .iter()
                        .map(|&index| {
                            let note = &notes[index];
                            Record {
                                path: note.path.clone(),
                                title: note.display_title().to_owned(),
                                folder: note
                                    .path
                                    .strip_prefix(&*folder)
                                    .ok()
                                    .and_then(Path::parent)
                                    .map(|folder| folder.display().to_string())
                                    .unwrap_or_default(),
                                stamp: if by_created { note.created } else { note.mtime },
                            }
                        })
                        .collect::<Vec<_>>(),
                )
            }
            Err(error) => {
                // A half-typed query keeps the last results showing
                // (row 59) and says what it is waiting for.
                *query_error = Some(error.to_string());
                None
            }
        }
    };
    let Some(records) = found else {
        // The kept rows answer an older search, so only a title that
        // still completes the text may stay selected. Return creates
        // a note called "Plans (draft" instead of opening another.
        let view = state.borrow().field.view().to_vec();
        let actions = state.borrow_mut().field.set_view(view);
        apply_actions(state, actions);
        return;
    };

    let view: Vec<Row> = records
        .iter()
        .map(|record| Row {
            path: record.path.display().to_string(),
            title: record.title.clone(),
        })
        .collect();
    let (list_store, rows, selected) = {
        let mut borrowed = state.borrow_mut();
        borrowed.applying_selection = true;
        (
            borrowed.list_store.clone(),
            borrowed.rows.clone(),
            selected_path(&borrowed.selection),
        )
    };
    lists::update(&list_store, records);
    rows.refresh();
    let position = selected.and_then(|path| position_of(&list_store, &path));
    apply_selection(state, position.map(|position| position as u32));

    // The model sees the fresh view (and answers with completion
    // actions); the applying guard keeps its SetText out of the
    // changed signal.
    let actions = state.borrow_mut().field.set_view(view);
    apply_actions(state, actions);
}

fn selected_path(selection: &SingleSelection) -> Option<PathBuf> {
    selection
        .selected_item()
        .and_downcast::<NoteNode>()
        .map(|node| node.path().to_owned())
}

// -- chrome ---------------------------------------------------------------------

/// Say what the window is showing: the count, the sort, what Return
/// would do, and what an empty page is for.
fn describe(state: &Shared) {
    let Ok(borrowed) = state.try_borrow() else {
        return;
    };
    let chrome = &borrowed.chrome;
    let typed = borrowed.field.query().trim();
    let shown = borrowed.list_store.n_items() as usize;
    let total = borrowed.store.len();
    let selected = borrowed.editor.has_note();

    let plural = if total == 1 { "note" } else { "notes" };
    chrome.count.set_text(&if shown == total {
        format!("{total} {plural}")
    } else {
        format!("{shown} of {total} {plural}")
    });
    let column = match borrowed.sort.column {
        SortColumn::DateModified => "Modified",
        SortColumn::DateCreated => "Created",
        SortColumn::Title => "Title",
    };
    let arrow = if borrowed.sort.reverse { "↓" } else { "↑" };
    chrome.sort.set_label(&format!("{column} {arrow}"));
    chrome
        .collection
        .set_label(&borrowed.collections.current().name);

    let hint = match &borrowed.query_error {
        Some(error) => error.trim_start_matches("query has "),
        None if typed.is_empty() => "",
        None if selected => "↵ edit",
        None => "↵ create",
    };
    chrome.hint.set_text(hint);

    chrome
        .stack
        .set_visible_child_name(if shown == 0 { "empty" } else { "list" });
    chrome.empty.set_text(if total == 0 {
        "This folder has no notes yet."
    } else {
        "No note matches."
    });
    if !typed.is_empty() {
        borrowed.editor.set_blank(
            &format!("Create “{typed}”"),
            "Press Return, or start writing here.",
        );
    } else if total == 0 {
        borrowed.editor.set_blank(
            "The first note",
            "Type a title above and press Return to begin.",
        );
    } else {
        borrowed.editor.set_blank(
            "Search or create",
            "Type to find a note. Return opens the match,\nor creates a note with that title.",
        );
    }

    if let Some(window) = chrome.window.upgrade() {
        let title = borrowed
            .editor
            .active_path()
            .and_then(|path| borrowed.store.find_by_path(path))
            .map_or_else(
                || "Commonplace".to_owned(),
                |note| format!("{} · Commonplace", note.display_title()),
            );
        window.set_title(Some(&title));
        for name in ["external", "save-html"] {
            if let Some(action) = window
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(selected);
            }
        }
    }
}

fn main_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let show = gio::Menu::new();
    show.append(Some("Live preview"), Some("win.preview"));
    show.append(Some("Word count"), Some("win.word-count"));
    menu.append_section(None, &show);
    let note = gio::Menu::new();
    note.append(Some("Open in another editor"), Some("win.external"));
    note.append(Some("Save as HTML…"), Some("win.save-html"));
    note.append(Some("Preview theme…"), Some("win.preview-theme"));
    menu.append_section(None, &note);
    let app = gio::Menu::new();
    app.append(Some("Keyboard shortcuts"), Some("win.keys"));
    app.append(Some("Close"), Some("win.close"));
    menu.append_section(None, &app);
    menu
}

fn sort_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    let columns = gio::Menu::new();
    columns.append(Some("Date modified"), Some("win.sort::modified"));
    columns.append(Some("Date created"), Some("win.sort::created"));
    columns.append(Some("Title"), Some("win.sort::title"));
    menu.append_section(None, &columns);
    let order = gio::Menu::new();
    order.append(Some("Descending"), Some("win.descending"));
    menu.append_section(None, &order);
    menu
}

/// Rebuild the folder menu after a collection was added.
fn name_collections(state: &Shared) {
    let borrowed = state.borrow();
    let folders = gio::Menu::new();
    for (index, collection) in borrowed.collections.entries.iter().enumerate() {
        let item = gio::MenuItem::new(Some(&collection.name), None);
        item.set_action_and_target_value(
            Some("win.collection"),
            Some(&(index as i32).to_variant()),
        );
        folders.append_item(&item);
    }
    let edit = gio::Menu::new();
    edit.append(Some("Add a folder…"), Some("win.add-folder"));
    edit.append(Some("Folder settings…"), Some("win.folder-settings"));
    let menu = gio::Menu::new();
    menu.append_section(None, &folders);
    menu.append_section(None, &edit);
    borrowed.chrome.collection.set_menu_model(Some(&menu));
}

/// Applies a new action state, or refuses it by returning false.
type Change = std::boxed::Box<dyn Fn(&Shared, &glib::Variant) -> bool>;

/// Every command that is not a keystroke in the field or on the page.
fn install_actions(
    app: &Application,
    window: &ApplicationWindow,
    state: &Shared,
    panes: &Paned,
    document_panes: &Paned,
) {
    let plain = |name: &str, run: fn(&Shared, &ApplicationWindow)| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(state);
        let parent = window.downgrade();
        action.connect_activate(move |_, _| {
            if let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) {
                run(&state, &parent);
            }
        });
        window.add_action(&action);
    };
    plain("close", |_, window| window.close());
    plain("keys", |_, window| keys::show(window));
    plain("folder-settings", show_collection_settings);
    plain("add-folder", add_folder);
    plain("external", open_external);
    plain("save-html", save_html);
    plain("preview-theme", |state, window| {
        let _ = WidgetExt::activate_action(window, "win.show-preview", None);
        let preview = state.borrow().preview.clone();
        preview.show_theme(window);
    });

    // A stateful action whose change handler may refuse the change.
    let stateful =
        |name: &str, parameter: Option<&glib::VariantTy>, initial: glib::Variant, apply: Change| {
            let action = gio::SimpleAction::new_stateful(name, parameter, &initial);
            let weak = Rc::downgrade(state);
            action.connect_change_state(move |action, value| {
                if let (Some(state), Some(value)) = (weak.upgrade(), value)
                    && apply(&state, value)
                {
                    action.set_state(value);
                }
            });
            window.add_action(&action);
            action
        };
    let (list_panes, document_panes) = (panes.clone(), document_panes.clone());
    let previous = std::cell::Cell::new(None);
    let preview = stateful(
        "preview",
        None,
        false.to_variant(),
        std::boxed::Box::new(move |state, value| {
            let visible = value.get().unwrap_or(false);
            if visible {
                previous.set(Some(list_panes.position()));
                let list_width = list_panes.position().min(290);
                list_panes.set_position(list_width);
                document_panes.set_position((list_panes.width() - list_width) / 2);
            } else if let Some(width) = previous.take() {
                list_panes.set_position(width);
            }
            state.borrow().preview.set_visible(visible);
            schedule_preview(state);
            true
        }),
    );
    let show = gio::SimpleAction::new("show-preview", None);
    show.connect_activate(move |_, _| {
        if preview.state().and_then(|state| state.get()) == Some(false) {
            preview.change_state(&true.to_variant());
        }
    });
    window.add_action(&show);
    stateful(
        "word-count",
        None,
        true.to_variant(),
        std::boxed::Box::new(|state, value| {
            let shown = value.get().unwrap_or(true);
            state.borrow().editor.show_word_count(shown);
            true
        }),
    );
    let descending = stateful(
        "descending",
        None,
        state.borrow().sort.reverse.to_variant(),
        std::boxed::Box::new(|state, value| {
            state.borrow_mut().sort.reverse = value.get().unwrap_or(true);
            populate(state);
            true
        }),
    );
    stateful(
        "sort",
        Some(glib::VariantTy::STRING),
        "modified".to_variant(),
        std::boxed::Box::new(move |state, value| {
            let column = match value.str() {
                Some("created") => SortColumn::DateCreated,
                Some("title") => SortColumn::Title,
                _ => SortColumn::DateModified,
            };
            // Each column starts in the order people read it: newest
            // first for dates, A to Z for titles.
            let newest_first = column != SortColumn::Title;
            state.borrow_mut().sort.column = column;
            descending.change_state(&newest_first.to_variant());
            true
        }),
    );
    let active = state.borrow().collections.active as i32;
    stateful(
        "collection",
        Some(glib::VariantTy::INT32),
        active.to_variant(),
        std::boxed::Box::new(|state, value| {
            value
                .get::<i32>()
                .is_some_and(|index| switch_collection(state, index as usize))
        }),
    );

    for (action, keys) in [
        ("win.preview", "<Control><Alt>p"),
        ("win.word-count", "<Control><Shift>k"),
        ("win.external", "<Control><Shift>e"),
        ("win.keys", "<Control>question"),
        ("win.close", "<Control>q"),
    ] {
        app.set_accels_for_action(action, &[keys]);
    }
}

fn add_folder(state: &Shared, parent: &ApplicationWindow) {
    let weak = Rc::downgrade(state);
    let window = parent.downgrade();
    gtk4::FileDialog::builder()
        .title("Choose a notes folder")
        .build()
        .select_folder(Some(parent), gio::Cancellable::NONE, move |result| {
            let (Some(state), Some(window)) = (weak.upgrade(), window.upgrade()) else {
                return;
            };
            let Some(path) = result.ok().and_then(|folder| folder.path()) else {
                return;
            };
            let index = state.borrow_mut().collections.add(path);
            name_collections(&state);
            gio::prelude::ActionGroupExt::change_action_state(
                &window,
                "collection",
                &(index as i32).to_variant(),
            );
        });
}

fn open_external(state: &Shared, parent: &ApplicationWindow) {
    if !flush_editor(state) {
        return;
    }
    let borrowed = state.borrow();
    if let Some(path) = borrowed.editor.active_path()
        && let Err(error) = editor::launch_external(parent, path)
    {
        borrowed
            .editor
            .message(&format!("Could not open the external editor. {error}"));
    }
}

fn save_html(state: &Shared, parent: &ApplicationWindow) {
    let borrowed = state.borrow();
    let Some(note) = borrowed
        .editor
        .active_path()
        .and_then(|path| borrowed.store.find_by_path(path))
    else {
        return;
    };
    let draft = editor::buffer_text(&borrowed.editor.view.buffer());
    let title = note.display_title().to_owned();
    let rendered = preview_model::render(
        &draft,
        0,
        &title,
        borrowed.store.notes(),
        &borrowed.folder,
        true,
    );
    let report = Rc::downgrade(state);
    borrowed
        .preview
        .save_html(parent, &title, &rendered, move |error| {
            if let Some(state) = report.upgrade() {
                state.borrow().editor.message(error);
            }
        });
}
