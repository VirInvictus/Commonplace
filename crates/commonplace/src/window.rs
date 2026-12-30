//! The two-pane NV shell (spec rows 71-73): the search field across the
//! top, the index of notes left, the page right, the folder watched
//! live. Everything else is a window action behind the menu. The field runs the headless state machine
//! ([`crate::field::FieldModel`], contract §1J) and this shell applies
//! its actions; the list runs on the house shape (house §Q3); the
//! editor keeps one undo buffer per visited note and flushes drafts
//! through the guarded store write path.

mod actions;
mod bring;
mod folders;
mod notes;
mod routes;
mod settings;
mod watch;
mod welcome;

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
use commonplace_core::links::LinkIndex;
use commonplace_core::query::needles;
use commonplace_core::search::{FilterState, SortColumn, SortOptions, sort_visible};
use commonplace_core::store::{Store, StoreError, load_collection};

use crate::bookmarks::Bookmarks;
use crate::collections::Collections;
use crate::discard::Discarded;
use crate::editor::{self, AUTOSAVE_MS, Debounce, Editor};
use crate::field::{Action, Dir, FieldModel, Focus, Row};
use crate::linked::LinkedLine;
use crate::lists::{self, NoteNode, Record, Rows};
use crate::pictures::Album;
use crate::prefs::Prefs;
use crate::present;
use crate::preview::Preview;
use crate::preview_model;
use crate::shelf::{Ask, Shelf};
use crate::tagline::TagLine;
use crate::theme::Look;

use actions::{install_actions, main_menu, note_menu, sort_menu};
use folders::name_collections;
use watch::{reconcile_and_populate, redress, schedule_restore_save, start_watching, watch_themes};

const APP_ID: &str = "io.github.virinvictus.Commonplace";

pub fn app_id() -> &'static str {
    APP_ID
}

/// The window state, main-thread only (everything lives behind the
/// Rc the GTK callbacks share).
struct State {
    store: Store,
    folder: PathBuf,
    collections: Collections,
    watch: Option<crate::watch::WatchHandle>,
    config: Config,
    /// The config as the file last held it, to save only changes.
    saved: Config,
    config_path: PathBuf,
    /// Shared with the page's key handler.
    prefs: Rc<RefCell<Prefs>>,
    look: Look,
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
    restore_wait: Debounce,
    list_store: gio::ListStore,
    selection: MultiSelection,
    list: ListView,
    shelf: Shelf,
    bookmarks: Bookmarks,
    /// The search the list last showed.
    shown_query: String,
    /// Every tag and how many notes carry it, for one store revision.
    tag_counts: (Option<u64>, Vec<(String, usize)>),
    /// Links between the notes, for the store revision they were read at.
    links: (Option<u64>, LinkIndex),
    /// Rereads the themes when a file in their folder changes.
    themes: Option<gio::FileMonitor>,
    /// The last notes moved to the trash.
    discarded: Option<Discarded>,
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
    config_wait: Debounce,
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
    let (config, unread) = match Config::load(&config_path) {
        Ok(config) => (config, None),
        Err(error) => (Config::default(), Some(unread_settings(&error))),
    };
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
                Err(StoreError::FolderUnreadable { source, .. }) => {
                    return welcome::show(app, &folder, &reason(&source));
                }
            }
        }
        Err(StoreError::FolderUnreadable { source, .. }) => {
            return welcome::show(app, &folder, &reason(&source));
        }
    };
    let folder = collections.current().folder.clone();

    let window = ApplicationWindow::builder()
        .application(app)
        .title("Commonplace")
        .default_width(1120)
        .default_height(760)
        .build();
    window.add_css_class("commonplace");
    let prefs = Prefs::read(&config);
    let (look, trouble) = Look::choose(&prefs);
    look.install(&prefs);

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
    let selection = MultiSelection::new(Some(list_store.clone()));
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

    // The shelf and the tag line are built before the state they act on.
    let target: Rc<RefCell<std::rc::Weak<RefCell<State>>>> = Rc::default();
    let ask: Rc<dyn Fn(Ask)> = {
        let target = target.clone();
        Rc::new(move |ask| {
            let state = target.borrow().upgrade();
            if let Some(state) = state {
                notes::ask(&state, ask);
            }
        })
    };
    let shelf = Shelf::new(ask.clone());
    let tags = Rc::new(TagLine::new(ask.clone()));
    let editor = Editor::new(&look, &prefs, tags, LinkedLine::new(ask));
    let preview = Preview::new();
    preview.dress(look.preview_css(&prefs));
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
    let columns = Box::new(Orientation::Horizontal, 0);
    columns.append(&shelf.root);
    columns.append(&paned);
    paned.set_hexpand(true);
    content.append(&columns);
    window.set_child(Some(&content));
    let editor_view = editor.view.clone();
    let recover = editor.recover.clone();
    let undo = editor.undo.clone();
    let scratch = editor.scratch();
    let prefs = Rc::new(RefCell::new(prefs));
    // Launch restore: the saved search seeds the field; the saved
    // note resolves on the first populate.
    let restore = Some((
        config.last_query.clone().unwrap_or_default(),
        config.last_note.clone(),
    ));
    let mut field = FieldModel::new(restore);
    field.complete_titles(prefs.borrow().complete_titles);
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
        let bookmarks = Bookmarks::from_config(&config);
        RefCell::new(State {
            store,
            folder: folder.clone(),
            collections,
            watch: None,
            sort: read_sort(&config),
            saved: config.clone(),
            config,
            config_path,
            prefs: prefs.clone(),
            look,
            filter: None,
            field,
            applying_text: false,
            applying_selection: false,
            pending_restore: None,
            restore_wait: Debounce::default(),
            list_store,
            selection: selection.clone(),
            list: list.clone(),
            shelf,
            bookmarks,
            shown_query: String::new(),
            tag_counts: Default::default(),
            links: Default::default(),
            themes: None,
            discarded: None,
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
            config_wait: Debounce::default(),
            deferred_reconcile: false,
        })
    });

    *target.borrow_mut() = Rc::downgrade(&state);
    let weak = Rc::downgrade(&state);
    let follow = weak.clone();
    editor::wire_editing(
        &state.borrow().editor,
        prefs,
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
                notes::follow_link(&state, target);
            }
        },
    );

    {
        let follow = Rc::downgrade(&state);
        let source = Rc::downgrade(&state);
        preview.connect_navigation(
            move |target| {
                if let Some(state) = follow.upgrade() {
                    notes::follow_link(&state, target);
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
        vir_gtk::portal::connect_dark_changed(&window, move |_| {
            if let Some(state) = weak.upgrade() {
                redress(&state);
            }
        });
    }
    if let Some(trouble) = unread.or(trouble) {
        state.borrow().editor.message(&trouble);
    }
    watch_themes(&state);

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
            if modifier.contains(gdk::ModifierType::ALT_MASK) {
                return glib::Propagation::Proceed;
            }
            let shift = modifier.contains(gdk::ModifierType::SHIFT_MASK);
            let ctrl = modifier.contains(gdk::ModifierType::CONTROL_MASK);
            let handled = match (key.to_lower(), ctrl) {
                (Key::Return | Key::KP_Enter, false) if !shift => {
                    sync_search_text(&state);
                    // Return means one note. With several selected it
                    // must not fall through to creating another.
                    if state.borrow().selection.selection().size() < 2 {
                        let actions = state.borrow_mut().field.on_return();
                        apply_actions(&state, actions);
                    }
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
                (Key::u, true) if !shift => {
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
            let refresh = preedit.is_empty() && std::mem::take(&mut borrowed.deferred_reconcile);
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
            state.borrow().rows.stop_editing();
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
        undo.connect_clicked(move |_| {
            if let Some(state) = weak.upgrade() {
                notes::undo_discard(&state);
            }
        });
    }
    wire_list(&state);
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
        controller.connect_key_pressed(move |controller, key, _, mods| {
            let Some(state) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let control = gdk::ModifierType::CONTROL_MASK;
            let shift = gdk::ModifierType::SHIFT_MASK;
            let held = mods & (control | shift | gdk::ModifierType::ALT_MASK);
            if key == Key::F3
                && (held.is_empty() || held == shift)
                && jump_to_match(&state, held == shift)
            {
                return glib::Propagation::Stop;
            }
            if held.contains(control)
                && !held.contains(gdk::ModifierType::ALT_MASK)
                && let Some(digit) = digit_key(controller, key)
            {
                if held.contains(shift) {
                    notes::run_search(&state, &digit.to_string());
                    return glib::Propagation::Stop;
                } else if digit > 0 {
                    notes::open_bookmark_slot(&state, digit as usize - 1);
                    return glib::Propagation::Stop;
                }
            }
            let plain =
                !mods.intersects(gdk::ModifierType::ALT_MASK | gdk::ModifierType::SHIFT_MASK);
            if plain && mods.contains(gdk::ModifierType::CONTROL_MASK) && key.to_lower() == Key::l {
                let search = state.borrow().search.clone();
                search.grab_focus();
                search.select_region(0, -1);
            } else if key == Key::Escape
                && state.borrow().editor.view.has_focus()
                && !state.borrow().editor.is_composing()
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
            let shortcut =
                modifier.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::ALT_MASK);
            if shortcut || state.borrow().rows.is_editing() {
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

    {
        let state = state.clone();
        window.connect_close_request(move |_| watch::close(&state));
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

/// What the list does beyond selecting: open, delete, and the menu.
fn wire_list(state: &Shared) {
    let list = state.borrow().list.clone();
    let weak = Rc::downgrade(state);
    list.connect_activate(move |list, _| {
        let Some(state) = weak.upgrade() else { return };
        if state.borrow().rows.is_editing() {
            return;
        }
        // NV's in-list Return: open the page, or rename in place.
        let renames = state.borrow().prefs.borrow().return_renames;
        if renames {
            let _ = list.activate_action("win.rename", None);
        } else {
            state.borrow().editor.view.grab_focus();
        }
    });
    let keys = EventControllerKey::new();
    let weak = Rc::downgrade(state);
    keys.connect_key_pressed(move |controller, key, _, _| {
        let editing = weak
            .upgrade()
            .is_none_or(|state| state.borrow().rows.is_editing());
        if editing || !matches!(key, Key::Delete | Key::KP_Delete) {
            return glib::Propagation::Proceed;
        }
        if let Some(list) = controller.widget() {
            let _ = list.activate_action("win.trash", None);
        }
        glib::Propagation::Stop
    });
    list.add_controller(keys);

    let click = GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .propagation_phase(PropagationPhase::Capture)
        .build();
    let weak = Rc::downgrade(state);
    click.connect_pressed(move |gesture, _, x, y| {
        let (Some(state), Some(list)) = (weak.upgrade(), gesture.widget()) else {
            return;
        };
        let rows = state.borrow().rows.clone();
        let position = list
            .pick(x, y, PickFlags::DEFAULT)
            .and_then(|widget| rows.position_at(&widget));
        let Some(position) = position else { return };
        gesture.set_state(EventSequenceState::Claimed);
        let selection = state.borrow().selection.clone();
        if !selection.is_selected(position) {
            selection.select_item(position, true);
        }
        let Some(holder) = list.parent() else { return };
        let point = list
            .compute_point(&holder, &graphene::Point::new(x as f32, y as f32))
            .unwrap_or_else(graphene::Point::zero);
        let menu = PopoverMenu::from_model(Some(&note_menu()));
        menu.set_parent(&holder);
        menu.set_has_arrow(false);
        menu.set_halign(Align::Start);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        menu.connect_closed(|menu| {
            let menu = menu.clone();
            glib::idle_add_local_once(move || menu.unparent());
        });
        menu.popup();
    });
    list.add_controller(click);
}

/// The digit on a key, whatever Shift turns it into. Shift+1 is "!" on
/// one layout, and on another the digits need Shift to begin with, so
/// an accelerator that names a digit would miss.
fn digit_key(controller: &EventControllerKey, key: Key) -> Option<u32> {
    let digit = |key: Key| key.to_unicode().and_then(|ch| ch.to_digit(10));
    digit(key).or_else(|| {
        let event = controller.current_event()?;
        let event = event.downcast_ref::<gdk::KeyEvent>()?;
        let keys = event.display()?.map_keycode(event.keycode())?;
        keys.into_iter()
            .filter(|(place, _)| place.group() == event.layout() as i32)
            .find_map(|(_, key)| digit(key))
    })
}

/// Bring a row into view.
fn scroll_to(list: &ListView, position: Option<usize>) {
    if let Some(position) = position {
        let _ = list.activate_action("list.scroll-to-item", Some(&(position as u32).to_variant()));
    }
}

/// The settings file is there and makes no sense. Nothing is written
/// over it, so what it says can still be repaired.
fn unread_settings(error: &impl std::fmt::Display) -> String {
    format!(
        "The settings in {} could not be read, and changes to them are not kept. {error}",
        Config::xdg_path().display()
    )
}

/// Why a folder did not open, without its name.
fn reason(error: &std::io::Error) -> String {
    match error.kind() {
        std::io::ErrorKind::NotFound => "it does not exist".into(),
        std::io::ErrorKind::PermissionDenied => "reading it is not allowed".into(),
        _ => error.to_string(),
    }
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
                let widget: Widget = {
                    let borrowed = state.borrow();
                    match target {
                        Focus::Field => borrowed.search.clone().upcast(),
                        Focus::Editor => borrowed.editor.view.clone().upcast(),
                    }
                };
                widget.grab_focus();
            }
            Action::CreateNote { title, tags } => {
                let path = {
                    let mut borrowed = state.borrow_mut();
                    let draft = if borrowed.editor.active_path().is_none() {
                        editor::buffer_text(&borrowed.editor.scratch())
                    } else {
                        String::new()
                    };
                    match borrowed.store.create_note(&title, &draft) {
                        Ok(note) => {
                            if let Err(error) = borrowed.store.edit_tags(&note.path, &tags, &[]) {
                                borrowed
                                    .editor
                                    .message(&format!("Could not tag the note. {error}"));
                            }
                            note.path
                        }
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
    select_rows(state, position.as_slice());
    let list = state.borrow().list.clone();
    scroll_to(&list, position.map(|position| position as usize));
}

fn select_rows(state: &Shared, positions: &[u32]) {
    let selection = {
        let mut borrowed = state.borrow_mut();
        borrowed.applying_selection = true;
        borrowed.selection.clone()
    };
    match positions {
        [] => {
            selection.unselect_all();
        }
        [first, rest @ ..] => {
            selection.select_item(*first, true);
            for position in rest {
                selection.select_item(*position, false);
            }
        }
    }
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
        selection,
        ..
    } = &mut *borrowed;
    if path.as_deref() != editor.active_path() {
        editor.flush(store);
    }
    let note = path.as_deref().and_then(|path| store.find_by_path(path));
    // A page without a note takes text only when it can become one.
    let may_create = selection.selection().size() == 0 && !field.new_title().is_empty();
    let buffer = editor.show(note, config, may_create);
    borrowed.editor.mark_found(&borrowed.needles);
    drop(borrowed);
    if let Some(buffer) = buffer {
        connect_editor_buffer(state, &buffer);
    }
    describe(state);
    schedule_preview(state);
}

fn jump_to_match(state: &Shared, backwards: bool) -> bool {
    let jump = {
        let borrowed = state.borrow();
        borrowed.editor.match_jump(&borrowed.needles, backwards)
    };
    let Some((view, offset)) = jump else {
        return false;
    };
    let buffer = view.buffer();
    let mut iter = buffer.iter_at_offset(offset);
    view.grab_focus();
    buffer.place_cursor(&iter);
    view.scroll_to_iter(&mut iter, 0.05, true, 0.0, 0.25);
    true
}

fn schedule_preview(state: &Shared) {
    let borrowed = state.borrow();
    if !borrowed.preview.pane.is_visible() {
        return;
    }
    let delay = preview_model::pause(borrowed.editor.view.buffer().char_count() as usize);
    let weak = Rc::downgrade(state);
    borrowed.preview_wait.schedule(delay, move || {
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
    let album = album(&borrowed);
    borrowed.preview.set_page(title, identity, rendered, album);
}

/// Where the open note's pictures are.
fn album(state: &State) -> Album {
    let note = state.editor.active_path().and_then(Path::parent);
    Album {
        beside: note.unwrap_or(&state.folder).to_owned(),
        top: state.folder.clone(),
    }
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
        borrowed.editor.note_edited();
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
                        borrowed.editor.mark_found(&borrowed.needles);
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

/// The saved sort. Dates start newest first and titles at A.
fn read_sort(config: &Config) -> SortOptions {
    let column = match config.extra("sort") {
        Some("created") => SortColumn::DateCreated,
        Some("title") => SortColumn::Title,
        _ => SortColumn::DateModified,
    };
    SortOptions {
        column,
        reverse: config
            .extra("descending")
            .map_or(column != SortColumn::Title, |value| value == "true"),
    }
}

/// Ask before something happens. The content says what.
fn confirm(
    parent: &impl IsA<Window>,
    content: &Box,
    accept: &str,
    run: impl FnOnce() + 'static,
) -> Window {
    content.set_margin_top(22);
    content.set_margin_bottom(20);
    content.set_margin_start(26);
    content.set_margin_end(26);
    let cancel = Button::with_label("Cancel");
    let accept = Button::with_label(accept);
    accept.add_css_class("suggested-action");
    let buttons = Box::new(Orientation::Horizontal, 8);
    buttons.set_halign(Align::End);
    buttons.set_margin_top(18);
    buttons.append(&cancel);
    buttons.append(&accept);
    content.append(&buttons);
    let dialog = Window::builder()
        .transient_for(parent)
        .modal(true)
        .resizable(false)
        .child(content)
        .build();
    dialog.add_css_class("commonplace");
    vir_gtk::widgets::close_on_escape(&dialog);
    let close = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
    });
    let close = dialog.downgrade();
    let run = std::cell::Cell::new(Some(run));
    accept.connect_clicked(move |_| {
        if let Some(dialog) = close.upgrade() {
            dialog.close();
        }
        if let Some(run) = run.take() {
            run();
        }
    });
    dialog.set_default_widget(Some(&accept));
    accept.grab_focus();
    dialog.present();
    dialog
}

// -- population -----------------------------------------------------------------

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
            prefs,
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
                let strict = prefs.borrow().strict_tags;
                *filter = Some((revision, FilterState::new(*sort).with_strict_tags(strict)));
            }
            let (_, filter) = filter.as_mut().expect("just filled");
            filter.set_sort(*sort);
            filter.update(query, notes)
        };
        match visible {
            Ok(visible) => {
                *query_error = None;
                // Marking a lone letter would mark half the page.
                *marks = needles(if prefs.borrow().mark_found { query } else { "" })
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
            selected_paths(&borrowed.selection),
        )
    };
    let records_empty = records.is_empty();
    lists::update(&list_store, records);
    rows.refresh();
    let kept: Vec<u32> = selected
        .iter()
        .filter_map(|path| position_of(&list_store, path))
        .map(|position| position as u32)
        .collect();
    select_rows(state, &kept);

    // The model sees the fresh view (and answers with completion
    // actions); the applying guard keeps its SetText out of the
    // changed signal.
    let actions = state.borrow_mut().field.set_view(view);
    apply_actions(state, actions);

    // A new search reads from the top, unless it opened a note.
    let mut borrowed = state.borrow_mut();
    let query = borrowed.field.query().to_owned();
    let changed = std::mem::replace(&mut borrowed.shown_query, query.clone()) != query;
    if changed && borrowed.selection.selection().is_empty() && !records_empty {
        let list = borrowed.list.clone();
        drop(borrowed);
        scroll_to(&list, Some(0));
    }
}

/// The selected notes, in list order.
fn selected_paths(selection: &MultiSelection) -> Vec<PathBuf> {
    let positions = selection.selection();
    (0..positions.size() as u32)
        .filter_map(|nth| selection.item(positions.nth(nth)))
        .filter_map(|item| item.downcast::<NoteNode>().ok())
        .map(|node| node.path().to_owned())
        .collect()
}

/// The selected note, when it is the only one.
fn selected_path(selection: &MultiSelection) -> Option<PathBuf> {
    let mut paths = selected_paths(selection);
    (paths.len() == 1).then(|| paths.remove(0))
}

// -- chrome ---------------------------------------------------------------------

/// Say what the window is showing: the count, the sort, what Return
/// would do, and what an empty page is for.
fn describe(state: &Shared) {
    // Not `is_visible`, which is false until the window is on screen.
    let shelf_visible = state.borrow().shelf.root.get_visible();
    if shelf_visible {
        let items = notes::shelf_items(state);
        state.borrow().shelf.show(items);
    }
    notes::show_tags(state);
    notes::show_links(state);
    let borrowed = state.borrow();
    let chrome = &borrowed.chrome;
    let typed = borrowed.field.query().trim();
    let shown = borrowed.list_store.n_items() as usize;
    let total = borrowed.store.len();
    let selected = borrowed.editor.has_note();
    let several = borrowed.selection.selection().size();
    let title = borrowed.field.new_title();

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
        None if several > 1 || title.is_empty() => "",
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
    if several > 1 {
        borrowed.editor.set_blank(
            &format!("{several} notes selected"),
            "Tags below apply to all of them.\nDelete moves them to the trash.",
        );
    } else if !title.is_empty() {
        borrowed.editor.set_blank(
            &format!("Create “{title}”"),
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
        let marked = borrowed
            .editor
            .active_path()
            .is_some_and(|path| borrowed.bookmarks.holds(path));
        if let Some(action) = window
            .lookup_action("bookmark")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_state(&marked.to_variant());
        }
        for (name, enabled) in [
            ("external", selected),
            ("save-html", selected),
            ("copy-link", selected),
            ("rename", selected),
            ("bookmark", selected),
            ("tags", several > 0),
            ("trash", several > 0),
        ] {
            if let Some(action) = window
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(enabled);
            }
        }
    }
}
