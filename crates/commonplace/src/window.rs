//! The two-pane NV shell (spec rows 71-73): the search field above the
//! results list, the editor right, the sort picker between them, the
//! folder watched live. The field runs the headless state machine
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
use sourceview5::prelude::BufferExt;

use commonplace_core::config::Config;
use commonplace_core::search::{FilterState, SortColumn, SortOptions, sort_visible};
use commonplace_core::store::{CollectionOptions, Store, load_collection};

use crate::collections::Collections;
use crate::editor::{self, AUTOSAVE_MS, Debounce, Editor};
use crate::field::{Action, Dir, FieldModel, Focus, Row};
use crate::lists::{NoteNode, body_preview, note_factory};
use crate::preview::Preview;
use crate::preview_model;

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
    applying_collection: bool,
    config: Config,
    config_path: PathBuf,
    sort: SortOptions,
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
    stack: Stack,
    search: SearchEntry,
    editor: Editor,
    preview: Rc<Preview>,
    preview_wait: Debounce,
    autosave: Debounce,
    restyle: Debounce,
    composing: bool,
    deferred_reconcile: bool,
}

type Shared = Rc<RefCell<State>>;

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
        .title(format!("Commonplace {}", commonplace_core::VERSION))
        .default_width(980)
        .default_height(680)
        .build();

    let root = Box::new(Orientation::Vertical, 6);
    root.set_margin_top(6);
    root.set_margin_bottom(6);
    root.set_margin_start(6);
    root.set_margin_end(6);
    window.set_child(Some(&root));

    // The search field: the one field, on top.
    let search = SearchEntry::new();
    search.set_placeholder_text(Some("Search or create"));
    search.set_search_delay(25);
    root.append(&search);

    // The controls row: the column sort picker and its direction.
    let controls = Box::new(Orientation::Horizontal, 6);
    let sort_model = gtk4::StringList::new(&["Date Modified", "Date Created", "Title"]);
    let picker = DropDown::builder().model(&sort_model).build();
    picker.set_selected(0); // upstream's default: date modified
    let reverse = ToggleButton::with_label("Reverse");
    reverse.set_active(true); // upstream's default: date modified, reversed
    // Binary state, not a suggested action: vir-gtk 1.5.0's quiet checked
    // default renders it so, and the app-tier shim filed for it is gone.
    controls.append(&picker);
    controls.append(&reverse);
    let collection_names = gtk4::StringList::new(&[]);
    for collection in &collections.entries {
        collection_names.append(&collection.name);
    }
    let collection_picker = DropDown::builder()
        .model(&collection_names)
        .tooltip_text("Active collection")
        .build();
    collection_picker.set_selected(collections.active as u32);
    let add_collection = Button::with_label("Add folder");
    let collection_settings = Button::with_label("Collection settings");
    controls.append(&collection_picker);
    controls.append(&add_collection);
    controls.append(&collection_settings);
    let preview_toggle = ToggleButton::with_label("Preview");
    preview_toggle.set_tooltip_text(Some("Toggle live Markdown preview (Ctrl+Alt+P)"));
    controls.append(&preview_toggle);
    root.append(&controls);

    // The panes: list left, editor right.
    let paned = Paned::new(Orientation::Horizontal);
    paned.set_position(380);
    paned.set_vexpand(true);
    root.append(&paned);

    let list_store = gio::ListStore::new::<NoteNode>();
    let selection = SingleSelection::new(Some(list_store.clone()));
    selection.set_autoselect(false);
    selection.set_can_unselect(true);
    let list = ListView::new(Some(selection.clone()), Some(note_factory()));
    let scrolled = ScrolledWindow::new();
    scrolled.set_child(Some(&list));
    scrolled.set_vexpand(true);

    let stack = Stack::new();
    stack.add_named(&scrolled, Some("list"));
    let empty_label = Label::new(None);
    empty_label.set_wrap(true);
    empty_label.add_css_class("dimmed");
    empty_label.set_valign(Align::Center);
    empty_label.set_halign(Align::Center);
    stack.add_named(&empty_label, Some("empty"));
    paned.set_start_child(Some(&stack));

    let editor = Editor::new();
    let preview = Preview::new();
    let document_panes = Paned::new(Orientation::Horizontal);
    document_panes.set_start_child(Some(&editor.pane));
    document_panes.set_end_child(Some(&preview.pane));
    document_panes.set_position(360);
    paned.set_end_child(Some(&document_panes));
    let editor_view = editor.view.clone();
    let external = editor.external.clone();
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

    let state: Shared = Rc::new(RefCell::new(State {
        store,
        folder: folder.clone(),
        collections,
        watch: None,
        applying_collection: false,
        config,
        config_path,
        sort: SortOptions::default(),
        field,
        applying_text: false,
        applying_selection: false,
        pending_restore: None,
        restore_save_source: None,
        list_store,
        selection: selection.clone(),
        stack: stack.clone(),
        search: search.clone(),
        editor,
        preview: preview.clone(),
        preview_wait: Debounce::default(),
        autosave: Debounce::default(),
        restyle: Debounce::default(),
        composing: false,
        deferred_reconcile: false,
    }));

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
        let weak = Rc::downgrade(&state);
        let list_panes = paned.clone();
        let previous = std::cell::Cell::new(None);
        preview_toggle.connect_toggled(move |toggle| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            let visible = toggle.is_active();
            if visible {
                previous.set(Some(list_panes.position()));
                let list_width = list_panes.position().min(290);
                list_panes.set_position(list_width);
                document_panes.set_position((list_panes.width() - list_width) / 2);
            } else if let Some(width) = previous.take() {
                list_panes.set_position(width);
            }
            state.borrow().preview.set_visible(visible);
            schedule_preview(&state);
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let parent = window.downgrade();
        preview.export.connect_clicked(move |_| {
            let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) else {
                return;
            };
            let borrowed = state.borrow();
            let Some(path) = borrowed.editor.active_path() else {
                return;
            };
            let Some(note) = borrowed.store.find_by_path(path) else {
                return;
            };
            let draft = editor::buffer_text(&borrowed.editor.view.buffer());
            let rendered = preview_model::render(
                &draft,
                0,
                note.display_title(),
                borrowed.store.notes(),
                &borrowed.folder,
                true,
            );
            borrowed
                .preview
                .save_html(&parent, note.display_title(), &rendered);
        });
    }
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

    {
        let weak = Rc::downgrade(&state);
        collection_picker.connect_selected_notify(move |picker| {
            let Some(state) = weak.upgrade() else {
                return;
            };
            if state.borrow().applying_collection {
                return;
            }
            let index = picker.selected() as usize;
            if !switch_collection(&state, index) {
                let current = state.borrow().collections.active;
                state.borrow_mut().applying_collection = true;
                picker.set_selected(current as u32);
                state.borrow_mut().applying_collection = false;
            }
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let parent = window.downgrade();
        add_collection.connect_clicked(move |_| {
            let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) else {
                return;
            };
            let picker = collection_picker.clone();
            let names = collection_names.clone();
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
                    let mut borrowed = state.borrow_mut();
                    let index = borrowed.collections.add(path);
                    let name = (index >= names.n_items() as usize)
                        .then(|| borrowed.collections.entries[index].name.clone());
                    drop(borrowed);
                    if let Some(name) = name {
                        names.append(&name);
                    }
                    picker.set_selected(index as u32);
                });
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let parent = window.downgrade();
        collection_settings.connect_clicked(move |_| {
            if let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) {
                show_collection_settings(&state, &parent);
            }
        });
    }

    // Sort picker + reverse flip -> repopulate.
    {
        let state = state.clone();
        picker.connect_selected_notify(move |picker| {
            state.borrow_mut().sort.column = match picker.selected() {
                1 => SortColumn::DateCreated,
                2 => SortColumn::Title,
                _ => SortColumn::DateModified,
            };
            populate(&state);
        });
    }
    {
        let state = state.clone();
        reverse.connect_toggled(move |button| {
            state.borrow_mut().sort.reverse = button.is_active();
            populate(&state);
        });
    }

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
            let position = path
                .as_deref()
                .and_then(|path| visible_position_of(&list_store_from(&state), path));
            let actions = state.borrow_mut().field.on_external_selection(position);
            refresh_editor(&state);
            apply_actions(&state, actions);
        });
    }
    {
        let weak = Rc::downgrade(&state);
        let parent = window.downgrade();
        external.connect_clicked(move |_| {
            let (Some(state), Some(parent)) = (weak.upgrade(), parent.upgrade()) else {
                return;
            };
            if !flush_editor(&state) {
                return;
            }
            if let Some(path) = state.borrow().editor.active_path()
                && let Err(error) = editor::launch_external(&parent, path)
            {
                state
                    .borrow()
                    .editor
                    .message(&format!("Could not open the external editor. {error}"));
            }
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
        let parent = window.downgrade();
        let toggle = preview_toggle.clone();
        let controller = EventControllerKey::new();
        controller.set_propagation_phase(PropagationPhase::Capture);
        controller.connect_key_pressed(move |_, key, _, mods| {
            let Some(state) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let alt = mods.contains(gdk::ModifierType::ALT_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            if ctrl && !alt && !shift && key == Key::l {
                state.borrow().search.grab_focus();
            } else if ctrl && alt && !shift && key == Key::p {
                toggle.set_active(!toggle.is_active());
            } else if ctrl && !alt && !shift && key == Key::q {
                if let Some(parent) = parent.upgrade() {
                    parent.close();
                }
            } else if ctrl && !alt && shift && key.to_lower() == Key::e {
                let external = state.borrow().editor.external.clone();
                external.emit_clicked();
            } else if ctrl && !alt && shift && key.to_lower() == Key::k {
                state.borrow().editor.toggle_word_count();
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
            let mut text = borrowed.field.text().to_owned();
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

    window.present();
    window
}

/// The degraded window: the folder could not be opened; the empty
/// state names the path and the reason. No watch (nothing to watch).
fn build_empty(app: &Application, folder: &Path, reason: &str) -> gtk4::ApplicationWindow {
    let window = ApplicationWindow::builder()
        .application(app)
        .title(format!("Commonplace {}", commonplace_core::VERSION))
        .default_width(680)
        .default_height(320)
        .build();
    let label = Label::new(Some(&format!(
        "The notes folder could not be opened.\n\n{}\n\nConfigure it with:\n  commonplace-cli config --set notes_dir {}",
        reason,
        folder.display()
    )));
    label.set_wrap(true);
    label.set_valign(Align::Center);
    label.set_halign(Align::Center);
    label.add_css_class("dimmed");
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
            eprintln!("commonplace: reconcile failed: {e}");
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
        Err(error) => eprintln!("commonplace: watch failed: {error}"),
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
                        Err(e) => {
                            eprintln!("commonplace: create failed: {e}");
                            continue;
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
                select_by_path(state, &path.display().to_string());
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
                select_by_path(state, &path);
                let view = state.borrow().editor.view.clone();
                view.grab_focus();
            }
            Action::SaveRestore { query, path } => {
                schedule_restore_save(state, query, path);
            }
        }
    }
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
    let path = selected_path(&borrowed.selection).map(PathBuf::from);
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
    drop(borrowed);
    if let Some(buffer) = buffer {
        connect_editor_buffer(state, &buffer);
    }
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
        // Enforce the cap immediately so the language engine never
        // receives a new highlighting pass over a large buffer.
        if buffer.char_count() as usize > crate::markdown::NOTE_LIMIT {
            buffer.set_highlight_syntax(false);
        }
        let weak = Rc::downgrade(&state);
        let buffer = buffer.clone();
        borrowed
            .restyle
            .schedule(std::time::Duration::from_millis(45), move || {
                if let Some(state) = weak.upgrade() {
                    let borrowed = state.borrow();
                    editor::style(&buffer);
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

fn select_by_path(state: &Shared, wanted: &str) {
    let borrowed = state.borrow();
    let list_store = borrowed.list_store.clone();
    drop(borrowed);
    for position in 0..list_store.n_items() {
        let node = list_store
            .item(position)
            .and_downcast::<NoteNode>()
            .expect("the model is NoteNode");
        if node.path() == wanted {
            apply_selection(state, Some(position));
            return;
        }
    }
}

fn list_store_from(state: &Shared) -> gio::ListStore {
    state.borrow().list_store.clone()
}

fn visible_position_of(list_store: &gio::ListStore, path: &str) -> Option<usize> {
    (0..list_store.n_items())
        .find(|position| {
            list_store
                .item(*position)
                .and_downcast::<NoteNode>()
                .is_some_and(|node| node.path() == path)
        })
        .map(|p| p as usize)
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
    let (view_rows, selected_path) = {
        let borrowed = state.borrow();
        let notes = borrowed.store.notes();
        let mut indexes: Vec<usize> = (0..notes.len()).collect();
        sort_visible(&mut indexes, notes, borrowed.sort);

        let query = borrowed.field.text().to_owned();
        let visible: Vec<usize> = if query.is_empty() {
            indexes
        } else {
            let mut filter = FilterState::new(borrowed.sort);
            match filter.update(&query, notes) {
                Ok(view) => view,
                Err(e) => {
                    // Grammar failures keep the previous results
                    // showing (row 59's error values, row 17's
                    // selection contract).
                    eprintln!("commonplace: query error: {e}");
                    return;
                }
            }
        };

        let selected_path = selected_path(&borrowed.selection);
        let rows: Vec<Row> = visible
            .iter()
            .map(|&index| {
                let note = &notes[index];
                Row {
                    path: note.path.display().to_string(),
                    title: note.display_title().to_owned(),
                }
            })
            .collect();
        (rows, selected_path)
    };

    let (list_store, stack, nodes) = {
        let borrowed = state.borrow();
        let nodes: Vec<_> = view_rows
            .iter()
            .map(|row| {
                let body = borrowed
                    .store
                    .find_by_path(Path::new(&row.path))
                    .map_or("", |note| note.body.as_str());
                let relative = Path::new(&row.path).strip_prefix(&borrowed.folder).ok();
                let display = relative
                    .filter(|path| path.components().count() > 1)
                    .map_or_else(|| row.title.clone(), |path| path.display().to_string());
                NoteNode::new(&display, &body_preview(body), &row.path)
            })
            .collect();
        (borrowed.list_store.clone(), borrowed.stack.clone(), nodes)
    };
    let position = view_rows
        .iter()
        .position(|row| Some(row.path.as_str()) == selected_path.as_deref())
        .map(|position| position as u32);
    state.borrow_mut().applying_selection = true;
    list_store.splice(0, list_store.n_items(), &nodes);
    stack.set_visible_child_name(if nodes.is_empty() { "empty" } else { "list" });
    apply_selection(state, position);

    // The model sees the fresh view (and answers with completion
    // actions); the applying guard keeps its SetText out of the
    // changed signal.
    let actions = state.borrow_mut().field.set_view(view_rows);
    apply_actions(state, actions);
}

fn selected_path(selection: &SingleSelection) -> Option<String> {
    if selection.selected() == LIST_INVALID_POSITION {
        return None;
    }
    selection
        .selected_item()
        .and_downcast::<NoteNode>()
        .map(|node| node.path())
}
