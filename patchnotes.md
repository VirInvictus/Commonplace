# Patchnotes

Newest first.

## v0.16.0 (2026-12-29): Review conflicting drafts and jump between search matches

- Choose **Review draft** to compare a retained draft with the disk file.
  Refresh the disk view after another change or deletion, then close the
  comparison or save the draft as a separate note. (#16)
- Searches keep their highlights in the editor and show the first match
  when none are visible. Use F3 and Shift+F3 to step through matches.
  Opening a note with an empty search still restores its saved position. (#52)

## v0.15.0 (2026-12-29): Inspect note links from the command line

- Inspect a notebook with `commonplace-cli links`. Report broken and ambiguous
  wiki links and transclusions, orphan notes, backlinks, outgoing references,
  and unlinked mentions. The reports work offline and include JSON output and
  Bash, Zsh, and Fish completion. (#51)
- Use `--` before arguments that look like options, such as
  `commonplace-cli search -- --help`. Use `-h` after a verb or scheme action
  to open its help page. (#42)

## v0.14.7 (2026-12-29): Separate window actions, collections, and file watching

- Separate window commands, collection handling, and file watching from
  the window's shared state and layout. (#50)
- Save launch-restore settings after the search settles and flush them
  on close. (#50)
- On a successful collection switch, save caret and scroll positions,
  release the previous collection's undo buffers, and clear its Trash undo.
  Keep the current collection and its buffers if the new folder cannot load. (#50)

## v0.14.6 (2026-12-29): Honor CLI options and document the shipped contract

- Export respects `--sort` and `--reverse` even without a search query.
  The chosen order determines how files with the same title are named.
- Single-note CLI commands keep scan warnings on stderr in plain and JSON
  modes. Export errors name the failing directory, and `scheme find`
  reports a missing query as a usage error.
- CLI runs resolve the configured notes folder against their supplied home
  directory. New checks cover option diagnostics and ensure a failed
  rename rolls back only the destination it created.
- The spec covers every CLI JSON payload and the app's launch-restore keys.
  It records the Linux desktop's 350 ms autosave and the coalescer retained
  for the Windows port. The roadmap summarizes shipped phases, and the
  README credits the bundled preview libraries.
- CI and release builds explicitly install Fontconfig development files.

## v0.14.5 (2026-12-29): Keep input methods and list edits working

- Let GTK handle keys while an input method is composing, including
  dead-key sequences. (#34)
- Apply Markdown formatting and auto-pairing in empty notes. (#34)
- Finish numbering a list before saving or switching notes, and keep
  the edit and its renumbering in one undo step. (#34)

## v0.14.4 (2026-12-29): Restore trashed notes and keep desktop settings in sync

- Restore each available note when undoing a move to the Trash.
  Occupied paths are left alone, and Undo can retry the blocked notes
  after the path is free. (#30)
- Save a new main notes folder with its own name when it is chosen
  from Preferences or the welcome screen. (#35)
- Keep quoted commas in tags when editing a note in the list. Clear
  unfinished tag text when the selected notes change. (#39)
- Make Ctrl+L and Ctrl+U work with Caps Lock on, keep Alt shortcuts
  out of the search field, and save the cleared search. Leave the
  default sort, direction, and shelf visibility out of settings. (#41)
- Complete the keyboard reference. In Flatpak, opening another editor
  goes through the desktop, so Preferences leaves out the command
  field. A blank EDITOR shows “Ask each time” on the host. (#44)

## v0.14.3 (2026-12-29): Bound imports and keep previews responsive

- Fill preview template slots once. A note title or stylesheet can
  contain the same text as a slot without changing the template. (#29)
- Bound transclusion work across a whole preview or export. References
  that go past the limit stay in the note as written. (#31)
- Require regular files for note, theme, and image imports. Bound the
  bytes read or inflated, and verify ZIP entry headers and sizes. (#32)
- Accept single-appearance nvALT themes, keep the caret readable, and
  preserve literal token text in font names. (#40)
- Skip character indexing when there are no styles to place and encode
  each image once when saving a preview as HTML. (#43)
- Recognize Mermaid blocks separately from highlighted code, so a
  diagram-only export skips the highlighter. Document the live preview
  and the retained core compatibility helpers. (#49)

## v0.14.2 (2026-12-29): Keep notes and settings intact during concurrent edits

- Keep files visible while other programs save them on btrfs.
  Collection scans take a shared directory lock, and refresh checks
  a missing note by path before dropping it. (#26)
- Keep CRLF line endings and the opening fence on a metadata-only
  rename. Recognize the keys in a fenced block that ends at EOF. (#28)
- Use the same title and tag matching for created, imported, and
  reopened notes. Imports strip a leading byte-order mark and use the
  note title when the supplied file name is blank. (#37)
- Preserve quoted settings keys, report duplicate keys, and take
  the save lock for a settings file named with a bare relative path. (#38)

## v0.14.1 (2026-12-29): Confirm web imports opened from links

- Ask before saving a web page opened from a link. Linked imports fetch
  public addresses only, including after redirects. The note cites the
  final address, and a slow transfer ends after 30 seconds. (#27)
- Keep note titles from links on one line. Relative subfolder titles
  still work, and derived filenames contain no control characters. (#33)

## v0.14.0 (2026-12-28): Get help and completion from the CLI itself

- Add `--help` to the CLI, for the command and for each verb. It works
  offline and with a missing notes folder or a broken settings file.
  (#15)
- Make Tab work in zsh. The installed completion script ended in a bash
  command, so it printed an error and offered nothing.
- Offer only the options a verb accepts when completing in bash, zsh,
  and fish, with folders and fixed values for the options that take
  them.
- Print warnings about unreadable files on stderr. `search`, `list`,
  and `tags` mixed them into their results, and `export` left them out.
- Say that `open`, `cat`, `render`, and `append` take one argument when
  they get more, instead of none.
- Describe how those verbs choose a note, and when a printed path is
  relative. (#18)
- List what the app needs to build on Fedora and Ubuntu, how to build
  the CLI alone, and how to try the app beside your own notes. (#19)
- Shorten the finished phases in the roadmap. (#20)

## v0.13.1 (2026-12-28): Keep exports, settings, and tags intact

- Keep two exports that run at the same time from writing over each
  other. Each file gets its own name, also beside one that differs only
  in upper and lower case. (#10)
- Write the settings file in one step, and let the CLI and the app
  change it together. A settings file with a mistake in it is reported
  and left as it is. (#11)
- Offer Undo when only some of the selected notes could be moved to the
  Trash, and say how many were. (#12)
- Drop the filled-in part of a title from the field when that note is
  gone or no longer selected.
- Name the file and the reason when `append` meets a note that is not
  UTF-8 text. Before v0.12.0 it replaced such a note. (#13)
- Refuse CLI flags that a verb would ignore, such as `scheme make
  --body` or `config --get` together with `--set`. (#14)
- Keep watching a folder after another one takes its place. (#17)
- Apply a Ctrl+clicked tag to the whole search when it uses OR, NOT, or
  parentheses, and give the search back on the second click. (#21)
- Export a filtered set of notes as one batch. (#22)
- Read `{{` and `}}` as text when a line break comes between them, in
  the CLI as in the preview. (#23)
- Keep a quoted tag such as `"New York, NY"` whole when other tags in
  its list change. (#25)

## v0.13.0 (2026-12-28): Install Commonplace like any other app

- Install everything with one script: both programs, the icon, the
  desktop file, licenses, and completions for bash, zsh, and fish.
  Each release now has the same files as an archive.
- Build a Flatpak from the manifest in `data/`. The build is offline
  once its sources are fetched. The Trash and other editors go through
  the desktop there.
- Greet a first run with an offer to start a folder or choose one. It
  used to be an error naming a CLI command. A folder that has gone
  missing gets its own message and a second try, and the window
  follows the desktop's light or dark.
- Give the app its icon: a pilcrow whose second stroke is the text
  cursor.
- Add **About Commonplace** to the menu, and `commonplace --version`.
- Leave library encryption out of 1.0. Notes stay plain files.

## v0.12.0 (2026-12-28): Bring your notes in, and write from several places at once

- Import a Simplenote export with **Import notes** (Ctrl+Shift+I) or by
  dropping it on the list. Text, tags, and dates are kept, and pinned
  notes become bookmarks. Text, Markdown, and HTML files come in the
  same way, and importing twice adds nothing twice.
- Paste formatted text as Markdown with Ctrl+Shift+V.
- Drop a file on the page to link it. A picture is copied beside the
  note.
- Show pictures from the notes folder in the preview, and keep them
  inside saved HTML. They used to be blocked.
- Stop two programs that save the same note at the same moment from
  losing one of the changes. A save now checks the text it replaced and
  puts it back if someone else was first. `append` starts over on the
  new text.
- Keep a note's file permissions when saving. A private note became
  readable by everyone on its first save.
- Save through a symlink from the CLI instead of replacing it with a
  copy.
- Mark Syncthing's conflict copies in the list, and keep a copy from
  breaking the `[[links]]` to its note.
- Set tags with `--tags` in `commonplace-cli new` and `scheme make`.
  `new` used to ignore them without saying so.
- Test several writers at once, the size limits of large notes, and the
  speed of a 10,000-note folder on every push.

## v0.11.0 (2026-12-28): Open notes from links and settle your preferences

- Open, search, and create notes from `commonplace://` links.
  `x-nvultra://` links work too, and so do nvALT's when passed on the
  command line. **Copy link** makes one for a note. Install the desktop
  file in `data/` to register them.
- Save a web page as a Markdown note with Ctrl+Shift+U or a link. Only
  the article is kept unless you ask for the whole page.
- Add a Preferences window (Ctrl+comma) for colors, the page face,
  size, line height, line length, tags, list and indent habits, and the
  other editor's command. Changes show as you make them.
- Read nvALT `.theme` files for the whole window and the preview, with
  one for light and one for dark. Unreadable colors are corrected, and
  editing a theme file recolors the open window. A theme offered by a
  link is added only after you agree.
- Name the notes that link to the open one under the page.
- Match whole tag names only, as an option the CLI follows too.
- Keep one window. Starting Commonplace again used to open a second
  one, and now it brings the first forward.
- Stop the app and the CLI from undoing each other's settings. The app
  used to write back the whole file it read at launch.
- Keep `tag:art` from also finding `#artful`.
- Remember the sort order and the word count between runs.
- Drop loose `==` and `**` marks from excerpts that start inside marked
  text, and give code blocks room above their first line.
- Move **Preview theme** from the menu into Preferences. **From the
  web** there takes a theme or a CSS address.

## v0.10.0 (2026-12-27): Tag, bookmark, rename, and trace notes

- Add a shelf at the left with bookmarks, saved searches, and every
  tag with its count. F9 or Ctrl+0 shows it. Click a tag to see its
  notes, and Ctrl+click to combine tags with the search.
- Show a note's tags under the page. Ctrl+Shift+T adds one, with known
  tags offered as you type. With several notes selected, a tag goes to
  all of them, and tags only some of them have are dimmed.
- Rename a note and edit its tags in its row with Ctrl+R or F2. When
  other notes link to it, a dialog first lists the links that will
  follow and the ones that cannot. If the links change while it is
  open, it asks again.
- Select several notes with Shift or Ctrl. Delete in the list, or
  Ctrl+Shift+Backspace anywhere, moves them to the desktop's Trash,
  with an Undo button beside the word count.
- Bookmark a note with the search that found it (Ctrl+Shift+D) and
  open it with Ctrl+1 to 9. Ctrl+Shift+0 to 9 runs a saved search. The
  CLI reads the same searches.
- Follow a `[[link]]` with Ctrl+click as well as Ctrl+Return. The note
  opens itself and Alt+Left comes back. A link to an existing note no
  longer leads to a second one, and a new title waits for Return.
- Right-click a note for its commands. Return in the list opens the
  page.
- Read tags written as YAML lists, find tags of several words with
  `tag:"two words"`, and leave `#` signs in code and web addresses
  alone.
- Create a note from inside a tag search with that tag on it.
- Keep Alt+Left from moving words around in a note.
- Return a cleared search to the top of the list, and drop a completed
  title from the field when another note is picked.
- Keep the caret and undo steps when an open note changes on disk.

## v0.9.0 (2026-12-27): Give notes a typeset page and fix dark mode

- Set notes in Source Serif 4 on a centered column. The first line is
  a title, heading marks hang in the margin, wrapped list items align
  with their text, and Markdown marks step back. The face ships with
  the app and nothing is installed.
- Set the preview in the same face, colors, and width. Titles and
  metadata tags are set as such instead of running into the text,
  `==marks==` render, and saved HTML carries its fonts.
- Rebuild the window around the field, with folders at the left and
  everything else in one menu. Return's effect shows beside the
  field, the list has a count, and Ctrl+? lists the shortcuts.
- Show clean titles, short dates, and excerpts that move to what a
  search found. Found words are marked in the list and on the page.
- Fix the white editor in dark mode. The page now follows the desktop
  between light and dark while it runs.
- Reopen the last note at launch even when no search was saved.
- Let Backspace erase a completed title. It used to complete again
  after every deletion, so a shorter title could not be created.
- Keep the typed search when notes change on disk. The list used to
  narrow to the completed title.
- Create a note when a title has an unfinished parenthesis, instead of
  opening whichever note was selected before.
- Use one title for a note everywhere. `# Garden` is "Garden" in the
  list, the CLI, and exports, and `[[Garden]]` links to it. A note
  that starts with metadata goes by the text below it.
- Keep the text when renaming. A rename used to overwrite the whole
  first line, even when that line was a paragraph, and it dropped
  heading marks.
- Show failures to create a note, read the folder, or watch it in the
  window. They only reached the terminal before.
- Keep typing quick in large folders. Searches resume between
  keystrokes, unchanged rows stay in place, and rescanning a folder no
  longer slows with the square of its size.

## v0.8.0 (2026-12-27): Preview Markdown and switch note collections

- Render live Markdown beside the editor, with offline math, diagrams,
  and code highlighting. Restore scroll across updates, jump to
  source lines, and slice large notes around the caret.
- Import preview themes and templates, save standalone HTML, and
  show candidate paths when a transclusion is ambiguous.
- Switch between collections with independent extension settings
  and watchers. Create nested notes from slash titles. The CLI keeps
  its existing single-folder behavior.

## v0.7.0 (2026-12-27): Edit notes with autosave and Markdown shortcuts

- Edit directly in the GTK pane. Notes autosave against the file
  snapshot the editor loaded, with recovery as a copy when the disk
  changed. Each note keeps its own undo history, caret, and scroll position.
- Open a note in an external editor and see clean on-disk edits reload.
  Watcher updates wait for input-method composition to finish.
- Add Markdown highlighting, task toggles, list and fence editing,
  reference links and footnotes, paragraph movement, and keyboard defaults.
  Highlighting and word count pause past 300 × 1024 characters.

## v0.6.4 (2026-12-27): Preserve ambiguous note links

- Keep ambiguous transclusions literal in `render` and HTML export.
  Folded title duplicates and clashes between a title and another
  note's filename stem leave the reference visible. (#9)
- Distinguish definite backlinks from candidates. Rename updates
  links only when both labels uniquely identify the same note.
  It refuses a changed source, skips changed referrers, and keeps
  occupied destination files intact. (#9)
- Link to issue reporting and the project catalogue from the README.

## v0.6.3 (2026-12-03)

- Serialize overlapping CLI appends on Linux before reading the
  note. Both successful appends persist without adding a lockfile
  to the notes folder. (#4)
- Publish each new note atomically at an unused path. If another
  writer takes the destination, retry with the next collision
  suffix and preserve the existing file. (#4)

## v0.6.2 (2026-12-03)

- Reject missing option values before a following long flag. Pass
  literal flag-shaped text with `--body=VALUE`, `--text=VALUE`, or
  `--stdin`. Config accepts `--set KEY -- VALUE` for a literal
  option-shaped value. (#1)
- Return a success envelope from every CLI verb with `--json`,
  including write confirmations from `new` and `append`. The existing
  report payloads and default output formats stay compatible. (#2)
- Reject `new --text` and `append --body` with a usage diagnostic
  before either command can write a note. (#3)

## v0.6.1 (2026-11-20)

**vir-gtk 1.5.0 adoption: the app-tier quiet-toggle shim is gone; the
upstream default now does what it was fighting for.**

*   **Dropped the `.cp-quiet-toggle` shim.** The sort-direction
    "Reverse" toggle carried an app-tier stylesheet (`style.rs`) whose
    only content was quieting the checked/active paint that vir-gtk's
    base sheet put on every checked button, because the dragon red
    reads pink at button scale and a binary-state toggle is not a
    suggested action. That ask was filed upstream as vir-gtk issue #1,
    and vir-gtk 1.5.0 amended the default: the base sheet's
    `button:active`/`:checked` rule now lifts to the raised tone and
    spends no accent. The shim module, its install call, and the CSS
    class on the toggle are deleted. One deliberate one-step surface
    shift: the toggle's checked background moves from the card tone
    (what the shim painted) to the raised tone (what the base now
    paints); text and border are identical.
*   **vir-gtk lock moved 1.4.3 → 1.5.0** (`d37ef6e`).

## v0.6.0 (2026-11-20)

- The app rises, Phases 10-11 of the roadmap: the first GTK4 window,
  the live list, and the search-field state machine that is the whole
  reason the port exists. The engine and CLI surfaces are unchanged;
  this release is the shell over them.
- The two-pane shell (Phase 10): the NV layout with the search field
  above the note list and the editor pane right; a sort picker
  (Date Modified / Date Created / Title, with the upstream defaults
  date-modified-reversed); an empty state; the degraded window that
  names a missing notes folder instead of crashing. The list runs the
  house shape: `GtkListView` + `SingleSelection` (autoselect off,
  can-unselect on) over a `gio::ListStore` of note GObjects, rows
  through a `SignalListItemFactory` with bind-time recycling, and the
  body preview hard-capped at 400 characters before Pango sees it.
- Styling is vir-gtk (the house styling layer, the libadwaita
  replacement) with the Kanagawa dragon/lotus palettes following the
  system dark/light setting through the portal, re-splicing on every
  flip. vir-gtk joins as a git dependency per its own documented
  consumption model; the app-tier stylesheet carries the quiet-toggle
  override while the crate's accent-as-checked-default stands (filed
  upstream as vir-gtk#1).
- File watching (Phase 10): notify 8.2 + notify-debouncer-full 0.7 in
  the app crate only; every coalesced event batch is one
  reconcile-then-repopulate pass, with the Phase 4 reconcile (path +
  re-stat keying) remaining the truth of what changed. Watch behavior
  tests headless: external temp-plus-rename writes and renames signal
  reconcile.
- The search-field state machine (Phase 11, the defining UX ported
  1:1): typing filters incrementally; a title prefix completes into
  the field with the remainder selected; Return edits the selected
  note or creates one titled with the field text; Escape clears
  field, selection, and refocuses; Up/Down walk the list with the
  field's text kept selected; Ctrl-Up/Down jump to the ends; Tab eats
  when empty, re-completes on an unmatched query with candidates, and
  focuses the body when matched; Ctrl-U clears the line; the field
  keeps its typed text when the selection changes; and typing while
  the list is focused lands in the field. Launch restores the last
  search and last note from the config (`last_query`, `last_note`).
  The snapback machinery follows DualField's actual split: a
  typed-search slot beside a followed-links history that only route
  navigation pushes and only user typing wipes.
- The state machine is a headless model that answers events with
  actions; the GTK shell applies them. The whole behavior table tests
  without GTK (18 unit tests), and the live flow (type, complete,
  Return, relaunch-restore) was verified end to end on the real
  desktop with captures.

## v0.5.0 (2026-11-20)

- The CLI arc, Phases 8-9 of the roadmap: the first runnable
  artifact. `commonplace-cli` now drives the whole engine from the
  shell, and the M1 documentation catch-up milestone fired at the end
  of the arc (the five surfaces re-read against the shipped verbs,
  every README example smoke-run through the real binary).
- Twelve verbs: `search`, `list`, `open`, `new`, `append`, `export`,
  `tags`, `cat`, `render`, `config`, plus the two [CP] additions
  pinned at this phase, `completions` (bash/zsh/fish scripts over the
  pinned surface) and `scheme` (the find/make/markdownify route entry
  points sharing Phase 18's routes; find and make are functional, the
  markdownify/html/tags arms report that the converter lands with the
  import phase). Arg parsing is hand-rolled stdlib (the standing
  decision); the JSON envelope writer is hand-rolled too, so the
  workspace's only external dependency is still comrak.
- Exit taxonomy (spec §6, pinned): 0 success including empty reports;
  1 trouble (runtime failures and failed resolutions where a target
  was required); 2 usage. `--json` prints exactly one envelope per
  verb, shapes pinned by snapshot tests and additive from here.
- Config (spec §6): `~/.config/commonplace/config.toml` parsed and
  written by a hand-rolled TOML subset in the engine (quoted-string
  key/values, one section, three escapes, no serde; foreign keys
  survive every write). `notes_dir` defaults to `~/Documents/Notes`
  [CP]; `saved_searches` carries the nvUltra hotkey slots `0`-`9`,
  shared with the app, invocable as `search --saved N`. Unset slots
  are usage errors; the `config` verb never opens the notes folder,
  so `--set notes_dir` works on a machine that has none yet.
- Resolution semantics: `open`/`cat`/`render`/`append`/`scheme find`
  resolve a query to one note through the Phase 3 selection rule
  (first title-prefix match, prefix parent wins); `--sort` names an
  ascending column and `--reverse` flips it, while the unnamed
  default stays upstream's date-modified-reversed. M1's smoke pass
  caught two real bugs before they shipped: the selection position
  was being read as an arena index (every resolution verb silently
  targeted the first note in path order), and the `config` verb
  opened the notes folder it was supposed to configure.

## v0.4.0 (2026-11-20)

- The render boundary and export core, Phases 6-7 of the roadmap:
  with this release the engine is feature-complete (it loads,
  searches, sorts, filters, writes, tags, links, renders, and exports
  a notes folder, all headless), and the CLI and GUI arcs are next.
- The render boundary (Phase 6): Markdown-to-HTML is a
  `render::Renderer` trait in `commonplace-core`, dependency-free,
  with a plain-text stub renderer as the fixed test oracle. comrak
  1.0.0 lands as the one sanctioned frontend dependency (pinned
  `=1.0.0` in `commonplace-cli`, where the export pipeline consumes
  it; the engine itself still carries zero crates). Wikilinks are
  deliberately un-parsed by the renderer so `[[X]]` survives as
  literal text (upstream Apex parity); math dollars are enabled, and
  the adapter normalizes comrak's `data-math-style` markup to the
  upstream `class="math"` shape so the detection needles stay
  byte-exact.
- Transclusion expansion (Phase 6, the recorded [CP] pipeline):
  `{{title}}` expands depth-first before anything renders, matching
  by folded exact display title; a cycle rejects that branch with the
  offending literal left in place, an unresolvable target stays
  literal without stopping the walk, and depth caps at 16.
- The preview-prep pass (Phase 6): nvALT's
  `NVPreviewHTMLPreparingContent` ported as hand-rolled, regex-free
  scans over rendered HTML: mermaid fences rewrite into
  `<pre class="mermaid">` blocks (both the `language-mermaid` and
  `lang="mermaid"` shapes, case-insensitive), the math/mermaid/wiki
  detection flags compute over the prepared result, completed task
  items gain the `nv-task-done` class with the exact upstream task
  CSS prepended, and code-highlight detection excludes both mermaid
  blocks and inline code.
- Export core (Phase 7): dir-to-dir and single-note export in two
  formats. Plain text writes the body verbatim with a proven
  byte-stable round trip (export, re-import, export again:
  byte-identical). HTML runs expand-then-render into a minimal
  standalone document with the display title escaped into `<title>`.
  Export filenames derive under the row-4 rules against the export
  directory, so `:` and `/` fold to `-` and collisions take the
  case-insensitive `.N` suffix; a preexisting file is never
  overwritten.
- The cut list is recorded in spec §4 with rationale: RTF/DOC/DOCX
  export (Cocoa attributed-string machinery, no Linux analog),
  Textile, Stickies import, the `.blor` archive, MultiMarkdown as a
  render engine, and Finder tags plus upstream catalog dates on
  exported files.

## v0.3.0 (2026-11-17)

- The write path and the tag/link layer, Phases 4-5 of the roadmap:
  the engine now writes notes with nvALT's file rules and carries the
  tag and link graph, still dependency-free and headless.
- Notes become writable (Phase 4): create with upstream's filename
  derivation (colon and the Linux path separator fold to hyphen, a
  leading dot folds to underscore, byte-accurate 255 cap with the
  collision reserve, case-insensitive `.N` suffixes), atomic saves
  (dot-prefixed temp, fsync, `rename(2)` replace; a crash mid-write
  leaves nothing the scan can admit), rename with the
  keep-existing-extension rule and two atomic legs with best-effort
  content rollback, delete through an injected sink (the freedesktop
  `trash` crate wires in at the app phase), rescan-reconcile keyed on
  path plus `(mtime, size)`, and the two-handle write coalescer (a
  2.7 s edit-cancellable debounce beside a 15 s cadence the edit
  never cancels, upstream's asymmetry preserved).
- Tags and metadata (Phase 5): MultiMarkdown metadata blocks parse
  per the pinned v6 grammar (placement, blank-line termination, the
  scanner's key charset, continuation lines, YAML-compat fences, the
  `...` closer); a `Title:` key overrides the display title while the
  raw first line stays the filename source; tags come from the
  metadata `Tags:` value plus inline `#tags`, folded for matching
  (so `#cafe` finds `#café`), indexed derived-and-rebuildable.
- Links (Phase 5): `[[wiki links]]` extract under nvALT's exact
  scanner rules (guard set, the Unicode newline trap, the
  ObjC-bracket heuristic); the derived backlink index maps folded
  link text to notes; renaming a note rewrites the inbound links
  that match its old title, the recorded [CP] improvement over
  upstream's empty stub. `{{transclusion}}` is recognized with cycle
  detection; expansion lands with the preview phases.
- Search integration: tag-word queries consult the tag store
  (`#word` prefix-matches folded tag titles beside the literal
  `#xyz` rule; `tag:` full-names them); the property suite pins the
  incremental filter to the oracle through the new matching. The
  strict full-name toggle for `#word` arrives with preferences
  (Phase 19).
- Correctness fixes from the review passes, user-visible on messy
  input: metadata offsets are byte-accurate (a rename could panic on
  unicode-titled metadata), CRLF notes retitle with their own line
  endings preserved (they previously never retitled at all), the
  URL-grammar rules follow the pinned scanner (a bare-URL first line
  starts no block; a line merely containing a URL is ordinary
  metadata; URL-valued keys like CSS start pairs instead of being
  swallowed as continuations), adjacent inline tags all register,
  and transclusion cycles are found even behind unresolvable
  siblings.

## v0.2.0 (2026-11-17)

- The engine arc, Phases 1-3 of the roadmap: `commonplace-core` now
  loads a notes folder the way nvALT reads one and powers the
  find-as-you-type search headlessly. GUI and CLI surfaces are still
  ahead (Phases 4+).
- Note store read side (Phase 1): `store::load_folder` scans a flat
  folder with nvALT's plain-text admission table (`md txt text utf8
  taskpaper`, case-insensitive; dot-files and the upstream metadata
  filenames skipped), decodes UTF-8 with the BOM stripped, and never
  lossily replaces undecodable files: they load as "Untitled Note"
  with a per-file `LoadWarning`. Display titles derive from the
  content's first line under the upstream rule (60-char cap with
  break-at-space, "Untitled Note"), a recorded divergence from
  upstream's filename-derived load titles.
- Query language (Phase 2): one parser over the NV, nvALT, and
  nvUltra vocabularies: bare words with implicit AND, `:` as a token
  separator, quoted exact phrases, `#tag` words, nvUltra booleans
  (AND/OR/NOT with `&&`/`&`, `||`/`|`, `!` aliases and parentheses,
  uppercase keywords), the full-name `tag:` operator, and case plus
  diacritic folding (`bucher` finds `Bücher`). Grammar failures are
  error values; the empty query filters nothing.
- Search machinery (Phase 3): the incremental keystroke filter with
  the prefix-resume trick, stable two-pass column sorts (title, date
  modified, date created; reverse flips the tiebreaks; defaults
  match upstream's date-modified-reversed), and the autocomplete
  selection rule with prefix parents. Parser and scanner share one
  tokenizer, so `tag:`, quote-segment, and non-breaking-space queries
  filter identically fresh or incrementally. Property tests pin
  incremental == naive at every step; the 10k-note benchmark gates
  keystrokes at 50 ms on release builds (measured: 13-16 ms cold,
  65-90 µs warm).
- The engine stays dependency-free: zero crates in
  `commonplace-core`, hand-rolled folding (a 488-entry Unicode
  canonical-decomposition table), hand-rolled error types, headless
  tests only.

## v0.1.0 (2026-11-17)

- Initial skeleton: three-crate workspace (the `commonplace-core`
  engine, the `commonplace` GTK4 shell, `commonplace-cli`), CI shaped
  from Docket's hardened workflow, the committed research notes under
  `research/`, and the port roadmap in `roadmap.md`. Two local-only,
  gitignored pieces live on the machine but not in the tree: the
  read-only upstream clones under `.repos/` and the page snapshots
  under `research/raw/`. No features yet; this is Phase 0 of the
  roadmap.
