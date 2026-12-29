//! The search-field state machine (spec row 73): contract §1J ported
//! from nvALT's DualField/AppController pair (map §3) as a headless
//! model that answers events with ACTIONS. The GTK shell applies the
//! actions; the model never touches a widget, so the whole behavior
//! table tests without GTK. Event order matters: the shell feeds
//! [`FieldModel::set_view`] after every refilter so Return/arrows/
//! completion see the same rows the list shows.

use commonplace_core::fold::fold;
use commonplace_core::query::creation;

/// One row of the current filtered view: identity plus display data.
/// The shell rebuilds these after each refilter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub path: String,
    pub title: String,
}

/// What the shell should do. The model computes; the shell applies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Re-run the filter view for the model's current text and feed
    /// it back through [`FieldModel::set_view`].
    Refilter,
    /// Replace the field's text; `select` positions a selected range
    /// (the completion remainder, AC:1725-1741) in characters, or
    /// `None` to park the caret at the end.
    SetText {
        text: String,
        select: Option<(usize, usize)>,
    },
    /// Keep the field's text selected after a list navigation
    /// (AC:1465-1481: arrows forward with the text kept selected).
    KeepFieldSelected,
    /// Select this visible position (or deselect with `None`).
    SelectRow(Option<usize>),
    /// Move keyboard focus.
    Focus(Focus),
    /// Create a note titled with the field text and focus its body
    /// (AC:2149-2171, the create side of search-as-create). The tags
    /// are the ones the search was inside of.
    CreateNote { title: String, tags: Vec<String> },
    /// Edit (focus the editor body of) the selected note
    /// (AC:2121-2126, the edit side of Return).
    EditNote { path: String },
    /// Persist (or clear) the launch-restore state.
    SaveRestore { query: String, path: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Field,
    Editor,
}

/// A followed-link bookmark (map §1.7, `NoteBookmark` h:24-41): a
/// note plus the search string that led to it. Pushed by every route
/// ([`FieldModel::open`]), popped by the snapback button, and lazily
/// cleared after any typed search (upstream schedules
/// `clearFollowedLinks` after every `setSnapbackString:`,
/// DualField.m:337-338).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapback {
    pub query: String,
    pub path: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FieldModel {
    text: String,
    /// The text the user typed, completion remainders excluded; the
    /// deselect (Esc, Cmd-D) restores it and selection changes never
    /// overwrite it (delta §1 3.0.39).
    typed_text: String,
    view: Vec<Row>,
    selected: Option<usize>,
    /// The single-slot snapback string (m:1837-1838): the typed
    /// search captured when a selection lands by filtering; cleared
    /// when the user types again (m:1708). This slot is retained for
    /// library callers. With an empty link history, the button uses
    /// the current typed query through the normal deselect action.
    snapback_string: Option<String>,
    /// The followed-link history (DualField.m:306-326): route-pushed,
    /// button-popped.
    followed_links: Vec<Snapback>,
    /// The current note, tracked for the snapback's `path` and launch
    /// restore.
    current: Option<String>,
    /// Launch restore pending: the first view feed selects the
    /// restored note (AC:2174-2190), then this clears so normal
    /// searching never re-selects an old note.
    restore_pending: bool,
    /// The last edit shortened the query, so the next view must not
    /// complete it again. Without this a completed title could never
    /// be erased back to a shorter one.
    deleting: bool,
    /// The next view answers a new search rather than a refresh.
    typing: bool,
    /// The next view follows an explicit clear, which deselects.
    cleared: bool,
    /// Typing never selects or completes a title (a preference).
    plain: bool,
}

/// Direction for the arrow keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dir {
    Up,
    Down,
}

impl FieldModel {
    /// A fresh model; `restore` carries the saved search + note for
    /// launch restore (AC:2174-2190).
    pub fn new(restore: Option<(String, Option<String>)>) -> Self {
        let mut model = FieldModel::default();
        if let Some((query, path)) = restore {
            model.text = query.clone();
            model.typed_text = query;
            model.current = path;
            model.restore_pending = true;
        }
        model
    }

    /// Whether typing completes titles.
    pub fn complete_titles(&mut self, on: bool) {
        self.plain = !on;
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// The search in effect: what the user typed, without a
    /// completion remainder. Filtering by the completed title would
    /// narrow the list on the next watcher refresh.
    pub fn query(&self) -> &str {
        &self.typed_text
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn view(&self) -> &[Row] {
        &self.view
    }

    /// The shell reports the fresh filtered view after every refilter
    /// (and at startup). Completion runs here: a typed prefix of the
    /// first title-prefix match gets its remainder inserted and
    /// selected into the field (AC:1725-1741).
    pub fn set_view(&mut self, view: Vec<Row>) -> Vec<Action> {
        let previous_path = self
            .selected
            .and_then(|position| self.view.get(position))
            .map(|row| row.path.clone());
        self.view = view;
        let mut actions = Vec::new();
        let restored = std::mem::take(&mut self.restore_pending)
            .then(|| self.current.clone())
            .flatten()
            .and_then(|current| self.view.iter().position(|row| row.path == current));
        if let Some(position) = restored {
            // Launch restore: the saved note keeps its selection on
            // the first view, with or without a saved search.
            self.selected = Some(position);
            actions.push(Action::SelectRow(Some(position)));
            return actions;
        }
        if self.typed_text.is_empty() {
            // The empty query filters nothing. A note the user picked
            // stays open while the list refreshes around it.
            let kept = previous_path
                .and_then(|path| self.view.iter().position(|row| row.path == path))
                .filter(|_| !self.cleared);
            if self.selected != kept {
                actions.push(Action::SelectRow(kept));
            }
            self.selected = kept;
            self.cleared = false;
            return actions;
        }
        if let Some(position) = previous_path
            .as_ref()
            .filter(|_| !self.typing)
            .and_then(|path| self.view.iter().position(|row| row.path == *path))
        {
            // A refresh, not a search: the selected note stays put.
            if self.selected != Some(position) {
                self.selected = Some(position);
                actions.push(Action::SelectRow(Some(position)));
            }
            return actions;
        }
        let deleting = std::mem::take(&mut self.deleting);
        let typing = std::mem::take(&mut self.typing);
        if let Some(position) = (typing && !deleting && !self.plain)
            .then(|| self.completion())
            .flatten()
        {
            let title = self.view[position].title.clone();
            if title != self.text {
                let end = title.chars().count();
                self.text = title;
                actions.push(Action::SetText {
                    text: self.text.clone(),
                    select: Some((self.typed_text.chars().count(), end)),
                });
            }
            if self.selected != Some(position)
                || previous_path.as_deref() != Some(&self.view[position].path)
            {
                self.selected = Some(position);
                actions.push(Action::SelectRow(Some(position)));
            }
            self.current = Some(self.view[position].path.clone());
        } else if self.selected.is_some() {
            self.selected = None;
            actions.push(Action::SelectRow(None));
        }
        actions
    }

    /// The row to complete to: the first title the typed text begins,
    /// unless a visible title is itself the start of that one. The
    /// shortest such parent wins (NC:1460-1491).
    fn completion(&self) -> Option<usize> {
        let typed = fold(&self.typed_text);
        if typed.trim().is_empty() {
            return None;
        }
        let titles: Vec<String> = self.view.iter().map(|row| fold(&row.title)).collect();
        let first = titles.iter().position(|title| title.starts_with(&typed))?;
        (0..titles.len())
            .filter(|&index| {
                titles[index].starts_with(&typed) && titles[first].starts_with(&titles[index])
            })
            .min_by_key(|&index| titles[index].len())
    }

    /// The user typed into the field (the full new text). Refilter;
    /// the completion remainder (if any) arrives via set_view.
    pub fn on_text_changed(&mut self, text: &str) -> Vec<Action> {
        // User typing clears the snapback slot (m:1708) and, upstream,
        // schedules the followed-link clear after delay 0
        // (DualField.m:337-338): link history survives only until the
        // next user-typed search. Route-driven searches
        // (searchForString:) do not wipe it; they use
        // [`FieldModel::route_search`].
        self.snapback_string = None;
        self.followed_links.clear();
        let deleting = self.typed_text.starts_with(text);
        let actions = self.route_search(text);
        self.deleting = deleting;
        actions
    }

    /// A route-driven search (`searchForString:`, the Phase 18 scheme
    /// routes and the snapback restore): sets the text and refilters
    /// without the user-typing clears.
    pub fn route_search(&mut self, text: &str) -> Vec<Action> {
        self.text = text.to_owned();
        self.typed_text = text.to_owned();
        self.restore_pending = false;
        self.deleting = false;
        self.typing = true;
        self.cleared = text.is_empty();
        vec![
            Action::Refilter,
            Action::SaveRestore {
                query: self.typed_text.clone(),
                path: self.current.clone(),
            },
        ]
    }

    /// Return in the field (AC:2121-2126 -> 2149-2171): a selection
    /// edits; nothing selected creates. Find routes push snapback.
    pub fn on_return(&mut self) -> Vec<Action> {
        match self.selected {
            Some(position) => {
                let path = self.view[position].path.clone();
                self.current = Some(path.clone());
                vec![
                    Action::EditNote { path },
                    Action::Focus(Focus::Editor),
                    Action::SaveRestore {
                        query: self.typed_text.clone(),
                        path: self.current.clone(),
                    },
                ]
            }
            None => {
                let (title, tags) = creation(&self.typed_text);
                if title.is_empty() {
                    return Vec::new();
                }
                vec![
                    Action::CreateNote { title, tags },
                    Action::Focus(Focus::Editor),
                ]
            }
        }
    }

    /// Escape (AC:1428-1453): clear search + selection, refilter,
    /// refocus the field. Ctrl-[ aliases this in the shell.
    pub fn on_escape(&mut self) -> Vec<Action> {
        self.text.clear();
        self.typed_text.clear();
        self.selected = None;
        self.current = None;
        self.cleared = true;
        vec![
            Action::SetText {
                text: String::new(),
                select: None,
            },
            Action::SelectRow(None),
            Action::Refilter,
            Action::Focus(Focus::Field),
        ]
    }

    /// Cmd-D (XIB id 507): deselect and restore the typed search
    /// (undo the completion insertion, keep the user's own text).
    pub fn on_deselect(&mut self) -> Vec<Action> {
        let typed = self.typed_text.clone();
        self.text = typed.clone();
        self.selected = None;
        vec![
            Action::SetText {
                text: typed,
                select: None,
            },
            Action::SelectRow(None),
            Action::Refilter,
        ]
    }

    /// Up/Down (AC:1465-1481): forward to the list, text kept
    /// selected. At the boundaries the selection stays put.
    pub fn on_arrow(&mut self, dir: Dir) -> Vec<Action> {
        if self.view.is_empty() {
            return Vec::new();
        }
        let last = self.view.len() - 1;
        let target = match self.selected {
            None => match dir {
                Dir::Down => 0,
                // Up from nothing selects nothing (upstream keeps the
                // empty selection; the list stays unhighlighted).
                Dir::Up => return Vec::new(),
            },
            Some(position) => {
                if dir == Dir::Down && position == last || dir == Dir::Up && position == 0 {
                    return vec![Action::KeepFieldSelected];
                }
                match dir {
                    Dir::Down => position + 1,
                    Dir::Up => position - 1,
                }
            }
        };
        self.selected = Some(target);
        let path = self.view[target].path.clone();
        self.current = Some(path);
        vec![
            Action::SelectRow(Some(target)),
            Action::KeepFieldSelected,
            Action::SaveRestore {
                query: self.typed_text.clone(),
                path: self.current.clone(),
            },
        ]
    }

    /// Cmd-Up/Down (AC:1501-1508): first/last row.
    pub fn on_arrow_end(&mut self, dir: Dir) -> Vec<Action> {
        if self.view.is_empty() {
            return Vec::new();
        }
        let target = match dir {
            Dir::Up => 0,
            Dir::Down => self.view.len() - 1,
        };
        self.selected = Some(target);
        self.current = Some(self.view[target].path.clone());
        vec![
            Action::SelectRow(Some(target)),
            Action::KeepFieldSelected,
            Action::SaveRestore {
                query: self.typed_text.clone(),
                path: self.current.clone(),
            },
        ]
    }

    /// Tab (AC:1483-1500): empty, eaten; unmatched with a candidate
    /// re-runs the search to trigger completion; else focus the body.
    pub fn on_tab(&mut self) -> Vec<Action> {
        if self.text.trim().is_empty() {
            return Vec::new(); // eaten
        }
        let matched = self.selected.is_some();
        if !matched && !self.view.is_empty() {
            // Re-run the search: the completion machinery runs in
            // set_view on the shell's next feed.
            self.typing = true;
            return vec![Action::Refilter];
        }
        vec![Action::Focus(Focus::Editor)]
    }

    /// Ctrl-U (AC:1538-1548): delete to the beginning of the line.
    /// The field is single-line, so this clears to the caret; the
    /// shell positions the caret, the model answers with the text.
    pub fn on_delete_to_start(&mut self) -> Vec<Action> {
        self.text.clear();
        self.typed_text.clear();
        self.cleared = true;
        vec![
            Action::SetText {
                text: String::new(),
                select: None,
            },
            Action::Refilter,
            Action::SaveRestore {
                query: String::new(),
                path: self.current.clone(),
            },
        ]
    }

    /// The shell reports a selection change NOT driven by the model
    /// (a click in the list). The field keeps its typed text
    /// (delta §1 3.0.39), without an ending completed for another
    /// note; the snapback records the route.
    pub fn on_external_selection(&mut self, position: Option<usize>) -> Vec<Action> {
        self.selected = position;
        let mut actions = Vec::new();
        let row = position.and_then(|position| self.view.get(position));
        let shown = row.is_some_and(|row| row.title == self.text);
        if self.text != self.typed_text && !shown && (row.is_some() || position.is_none()) {
            self.text = self.typed_text.clone();
            actions.push(Action::SetText {
                text: self.text.clone(),
                select: None,
            });
        }
        if let Some(row) = row {
            self.current = Some(row.path.clone());
            // Selection by filtering captures the typed search
            // (m:1837-1838: not from typing itself, not a create).
            let typed = self.typed_text.clone();
            self.set_snapback_string(&typed);
        } else if position.is_none() {
            self.current = None;
        }
        actions.push(Action::SaveRestore {
            query: self.typed_text.clone(),
            path: self.current.clone(),
        });
        actions
    }

    /// Typing in an empty body with nothing selected creates the note
    /// (AC:2054-2057); the shell calls this when the editor receives
    /// text in that state.
    pub fn on_body_typed_empty(&mut self) -> Vec<Action> {
        if self.selected.is_some() {
            return Vec::new();
        }
        let (title, tags) = creation(&self.typed_text);
        if title.is_empty() {
            return Vec::new();
        }
        vec![Action::CreateNote { title, tags }]
    }

    /// A link route pushes the pre-navigation state
    /// (AppController_Importing.m:178: the current note + the field's
    /// search string, taken BEFORE the route navigates away).
    pub fn push_followed_link(&mut self) {
        self.followed_links.push(Snapback {
            query: self.typed_text.clone(),
            path: self.current.clone(),
        });
    }

    /// Go to a search, and to a note in it, keeping the way back.
    pub fn open(&mut self, query: &str, path: Option<String>) -> Vec<Action> {
        self.push_followed_link();
        self.go(Snapback {
            query: query.to_owned(),
            path,
        })
    }

    /// The same without a way back, to correct a route just taken.
    pub fn show(&mut self, query: &str, path: Option<String>) -> Vec<Action> {
        self.go(Snapback {
            query: query.to_owned(),
            path,
        })
    }

    /// The title Return would give a new note.
    pub fn new_title(&self) -> String {
        creation(&self.typed_text).0
    }

    fn go(&mut self, place: Snapback) -> Vec<Action> {
        self.text = place.query.clone();
        self.typed_text = place.query.clone();
        self.current = place.path.clone();
        self.selected = None;
        self.snapback_string = None;
        self.deleting = false;
        self.typing = false;
        self.cleared = place.path.is_none();
        self.restore_pending = place.path.is_some();
        vec![
            Action::SelectRow(None),
            Action::SetText {
                text: place.query.clone(),
                select: None,
            },
            Action::Refilter,
            Action::SaveRestore {
                query: place.query,
                path: place.path.clone(),
            },
            match place.path {
                Some(path) => Action::EditNote { path },
                None => Action::Focus(Focus::Field),
            },
        ]
    }

    /// A note's file moved; everything that remembers it follows.
    pub fn renamed(&mut self, old: &str, new: &str) {
        let remembered = self
            .followed_links
            .iter_mut()
            .map(|place| &mut place.path)
            .chain([&mut self.current])
            .flatten()
            .chain(self.view.iter_mut().map(|row| &mut row.path));
        for path in remembered.filter(|path| *path == old) {
            *path = new.to_owned();
        }
    }

    /// The snapback button (DualField.m:376-382): pop the followed
    /// links when any exist, else deselect all. The link pop restores
    /// the bookmarked search + note.
    pub fn snapback_button(&mut self) -> Vec<Action> {
        match self.followed_links.pop() {
            Some(place) => self.go(place),
            None => self.on_deselect(),
        }
    }

    /// The snapback slot setter (m:1837-1838): the typed search
    /// captured when a selection lands by filtering. Empty and
    /// whitespace-only strings clear the slot, upstream's nil case.
    pub fn set_snapback_string(&mut self, typed: &str) {
        let trimmed = typed.trim();
        self.snapback_string = if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        };
    }

    pub fn snapback_string(&self) -> Option<&str> {
        self.snapback_string.as_deref()
    }

    pub fn has_followed_links(&self) -> bool {
        !self.followed_links.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_path_at_the_same_result_position_is_selected() {
        let mut field = FieldModel::new(None);
        for title in ["Alpha", "Beta"] {
            field.on_text_changed(title);
            let actions = field.set_view(vec![Row {
                path: format!("/{title}.md"),
                title: title.into(),
            }]);
            assert!(actions.contains(&Action::SelectRow(Some(0))));
        }
    }

    fn view() -> Vec<Row> {
        vec![
            Row {
                path: "/notes/Alpha Note.md".into(),
                title: "Alpha Note".into(),
            },
            Row {
                path: "/notes/Alphabet.md".into(),
                title: "Alphabet".into(),
            },
            Row {
                path: "/notes/Beta.md".into(),
                title: "Beta".into(),
            },
        ]
    }

    fn feed(model: &mut FieldModel) -> Vec<Action> {
        model.set_view(view())
    }

    #[test]
    fn typing_a_prefix_inserts_the_completion_remainder_selected() {
        let mut model = FieldModel::new(None);
        let actions = model.on_text_changed("alph");
        assert_eq!(actions.first(), Some(&Action::Refilter));
        feed(&mut model);
        // The field now carries the completed title with the
        // remainder selected.
        assert_eq!(model.text(), "Alpha Note");
    }

    #[test]
    fn empty_query_deselects_and_clears() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alp");
        feed(&mut model);
        assert!(model.selected().is_some());
        let actions = model.on_text_changed("");
        assert_eq!(actions.first(), Some(&Action::Refilter));
        let actions = feed(&mut model);
        assert_eq!(actions, vec![Action::SelectRow(None)]);
        assert!(model.selected().is_none());
    }

    #[test]
    fn return_with_no_selection_creates_the_note() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("brand new note");
        let _ = feed(&mut model); // no title-prefix match: nothing selected
        let actions = model.on_return();
        assert!(
            actions.iter().any(
                |a| matches!(a, Action::CreateNote { title, .. } if title == "brand new note")
            )
        );
        assert!(actions.contains(&Action::Focus(Focus::Editor)));
    }

    #[test]
    fn return_with_selection_edits() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alpha");
        let _ = feed(&mut model);
        let actions = model.on_return();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::EditNote { path } if path.contains("Alpha")))
        );
    }

    #[test]
    fn escape_clears_everything_and_refocuses() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alp");
        let _ = feed(&mut model);
        let actions = model.on_escape();
        assert_eq!(model.text(), "");
        assert!(model.selected().is_none());
        assert!(actions.contains(&Action::Refilter));
        assert!(actions.contains(&Action::Focus(Focus::Field)));
        assert!(actions.contains(&Action::SelectRow(None)));
    }

    #[test]
    fn arrows_forward_and_keep_the_field_selected() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("al");
        let _ = feed(&mut model); // Alpha Note selected by completion
        let start = model.selected();
        let actions = model.on_arrow(Dir::Down);
        assert_eq!(model.selected(), Some(start.unwrap() + 1));
        assert!(actions.contains(&Action::KeepFieldSelected));
        // Up from the top row stays put and still keeps the selection.
        let actions = model.on_arrow(Dir::Up);
        assert!(actions.contains(&Action::KeepFieldSelected));
        // Up from no selection selects nothing.
        let mut empty_model = FieldModel::new(None);
        empty_model.on_text_changed("");
        let _ = feed(&mut empty_model);
        assert!(empty_model.on_arrow(Dir::Up).is_empty());
    }

    #[test]
    fn cmd_arrows_jump_to_the_ends() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("a");
        let _ = feed(&mut model);
        let actions = model.on_arrow_end(Dir::Down);
        assert_eq!(model.selected(), Some(view().len() - 1));
        assert!(actions.contains(&Action::SelectRow(Some(view().len() - 1))));
        let _ = model.on_arrow_end(Dir::Up);
        assert_eq!(model.selected(), Some(0));
    }

    #[test]
    fn tab_eats_empty_and_focuses_editor_when_matched() {
        let mut model = FieldModel::new(None);
        assert!(model.on_tab().is_empty(), "empty query: Tab is eaten");
        model.on_text_changed("alpha");
        let _ = feed(&mut model);
        let actions = model.on_tab();
        assert_eq!(actions, vec![Action::Focus(Focus::Editor)]);
    }

    #[test]
    fn tab_on_unmatched_with_candidates_refilters_for_completion() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("zzz");
        let _ = feed(&mut model); // no match, nothing selected
        let actions = model.on_tab();
        assert_eq!(actions, vec![Action::Refilter]);
    }

    #[test]
    fn selection_change_keeps_the_typed_text() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        let _ = feed(&mut model); // completion inserted
        model.on_external_selection(Some(0));
        assert_eq!(model.text(), "Alpha Note", "the completed note itself");
        let actions = model.on_external_selection(Some(2));
        assert_eq!(model.text(), "alph", "3.0.39: typed text kept");
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::SaveRestore { .. }))
        );
    }

    #[test]
    fn a_completed_ending_goes_with_its_note() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        let _ = feed(&mut model);
        assert_eq!(model.text(), "Alpha Note");
        let actions = model.on_external_selection(None);
        assert_eq!(model.text(), "alph");
        assert!(matches!(&actions[0], Action::SetText { text, .. } if text == "alph"));
    }

    #[test]
    fn cmd_d_restores_the_typed_search() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        let _ = feed(&mut model);
        assert_eq!(model.text(), "Alpha Note");
        let actions = model.on_deselect();
        assert_eq!(model.text(), "alph");
        assert!(model.selected().is_none());
        assert!(actions.contains(&Action::Refilter));
    }

    #[test]
    fn snapback_slot_lifecycle() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        let _ = feed(&mut model);
        // A selection landing by filtering captures the typed search
        // (m:1837-1838).
        let _ = model.on_external_selection(Some(0));
        assert_eq!(model.snapback_string(), Some("alph"));
        // Typing clears the slot (m:1708).
        let _ = model.on_text_changed("beta");
        assert_eq!(model.snapback_string(), None);
        // Whitespace-only clears it too (the nil case, DF:331-339).
        model.set_snapback_string("   ");
        assert_eq!(model.snapback_string(), None);
    }

    #[test]
    fn followed_links_pop_through_the_button() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alpha");
        let _ = feed(&mut model);
        let _ = model.on_return(); // on Alpha Note
        // A route pushes the pre-navigation state (AI:177-179), then
        // navigates: the beta search reveals Beta.
        model.push_followed_link();
        let _ = model.route_search("beta");
        let _ = feed(&mut model);
        let _ = model.on_return(); // on Beta
        model.push_followed_link();
        assert!(model.has_followed_links());

        // User typing wipes the link history (the delayed clear,
        // DF:337-338); route searches never do.
        let mut wiped = model.clone();
        let _ = wiped.on_text_changed("gamma");
        assert!(!wiped.has_followed_links());

        let actions = model.snapback_button();
        assert_eq!(model.text(), "beta", "the last link pops first");
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::EditNote { path } if path.contains("Beta")))
        );

        let actions = model.snapback_button();
        assert_eq!(model.text(), "alpha", "back to what was typed");
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::EditNote { path } if path.contains("Alpha")))
        );

        // The empty stack falls back to deselect-all (DF:376-382).
        let actions = model.snapback_button();
        assert!(actions.contains(&Action::SelectRow(None)));
        assert!(actions.contains(&Action::Refilter));
    }

    #[test]
    fn opening_a_note_selects_it_and_leads_back() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alphab");
        feed(&mut model);
        let beta = view()[2].path.clone();
        let actions = model.open("", Some(beta.clone()));
        assert!(actions.contains(&Action::EditNote { path: beta }));
        assert_eq!(feed(&mut model), [Action::SelectRow(Some(2))]);
        // The note it came from is renamed meanwhile.
        model.renamed("/notes/Alphabet.md", "/notes/Letters.md");
        let actions = model.snapback_button();
        assert_eq!(model.query(), "alphab");
        assert!(actions.contains(&Action::EditNote {
            path: "/notes/Letters.md".into()
        }));
    }

    #[test]
    fn a_search_inside_a_tag_creates_a_tagged_note() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("tag:garden ");
        model.set_view(Vec::new());
        assert!(model.on_return().is_empty(), "a tag alone is no title");
        model.on_text_changed("tag:garden Compost");
        model.set_view(Vec::new());
        assert!(model.on_return().contains(&Action::CreateNote {
            title: "Compost".into(),
            tags: vec!["garden".into()],
        }));
    }

    #[test]
    fn typing_in_an_empty_body_creates_when_nothing_is_selected() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("draft title");
        let _ = feed(&mut model);
        let actions = model.on_body_typed_empty();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::CreateNote { title, .. } if title == "draft title"))
        );

        // With a selection, body typing is just editing.
        let mut selected = FieldModel::new(None);
        selected.on_text_changed("alpha");
        let _ = feed(&mut selected);
        assert!(selected.on_body_typed_empty().is_empty());
    }

    #[test]
    fn ctrl_u_clears_the_field() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alpha beta");
        let actions = model.on_delete_to_start();
        assert_eq!(model.text(), "");
        assert!(actions.contains(&Action::Refilter));
        assert!(actions.iter().any(|action| {
            matches!(action, Action::SaveRestore { query, .. } if query.is_empty())
        }));
    }

    #[test]
    fn launch_restore_seeds_the_search_and_note() {
        let mut model = FieldModel::new(Some((
            "alpha".to_owned(),
            Some("/notes/Alpha Note.md".to_owned()),
        )));
        assert_eq!(model.text(), "alpha");
        // The shell feeds the first view; the restored note keeps its
        // selection through it.
        let feed_actions = feed(&mut model);
        assert_eq!(model.selected(), Some(0), "the restored note is selected");
        assert!(feed_actions.contains(&Action::SelectRow(Some(0))));
        let actions = model.on_return();
        assert!(
            actions
                .iter()
                .any(|a| matches!(a, Action::EditNote { path } if path.contains("Alpha")))
        );
    }

    #[test]
    fn launch_restore_without_a_search_reopens_the_note() {
        let mut model = FieldModel::new(Some((String::new(), Some("/notes/Beta.md".into()))));
        assert_eq!(feed(&mut model), vec![Action::SelectRow(Some(2))]);
        // Watcher refreshes leave the open note alone; clearing the
        // field lets it go.
        assert!(feed(&mut model).is_empty());
        assert_eq!(model.selected(), Some(2));
        model.on_text_changed("");
        assert_eq!(feed(&mut model), vec![Action::SelectRow(None)]);
    }

    #[test]
    fn completion_can_be_turned_off() {
        let mut model = FieldModel::new(None);
        model.complete_titles(false);
        model.on_text_changed("alph");
        assert!(
            !feed(&mut model)
                .iter()
                .any(|action| matches!(action, Action::SetText { .. }))
        );
        assert_eq!((model.text(), model.selected()), ("alph", None));
        // Return then creates, as it says beside the field.
        assert!(
            matches!(&model.on_return()[..], [Action::CreateNote { title, .. }, ..] if title == "alph")
        );
    }

    #[test]
    fn deleting_never_completes_again() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        feed(&mut model);
        assert_eq!(model.text(), "Alpha Note");
        // Backspace removes the selected remainder, then a character.
        for typed in ["alph", "alp"] {
            model.on_text_changed(typed);
            let actions = feed(&mut model);
            assert_eq!(model.text(), typed);
            assert!(!actions.iter().any(|a| matches!(a, Action::SetText { .. })));
        }
        assert_eq!(model.selected(), None);
        assert!(matches!(
            &model.on_return()[0],
            Action::CreateNote { title, .. } if title == "alp"
        ));
        model.on_text_changed("alph");
        feed(&mut model);
        assert_eq!(model.text(), "Alpha Note", "typing on completes again");
    }

    #[test]
    fn a_refresh_keeps_the_search_and_the_selection() {
        let mut model = FieldModel::new(None);
        model.on_text_changed("alph");
        feed(&mut model);
        assert_eq!(model.query(), "alph", "the remainder is not searched for");
        model.on_external_selection(Some(1));
        let mut moved = view();
        moved.swap(0, 1);
        assert_eq!(model.set_view(moved), vec![Action::SelectRow(Some(0))]);
        assert_eq!(model.view()[0].title, "Alphabet");
    }

    #[test]
    fn completion_counts_characters_and_prefers_the_shortest_parent() {
        let rows = ["Été à Paris, encore", "Été à Paris"].map(|title| Row {
            path: format!("/{title}.md"),
            title: title.into(),
        });
        let mut model = FieldModel::new(None);
        model.on_text_changed("ete");
        let actions = model.set_view(rows.to_vec());
        assert_eq!(
            actions[0],
            Action::SetText {
                text: "Été à Paris".into(),
                select: Some((3, 11)),
            }
        );
        assert_eq!(model.selected(), Some(1));
    }
}
