# Commonplace: the contract

This is the source of truth for behavior. Before changing semantics,
change this file first. The parity tables in section 5 are filled from
the research corpus (`research/`) and cite it; when the code and this
file disagree, this file wins and the code gets fixed.

## 1. Purpose

Commonplace is a Linux port of the Notational Velocity line: the
original NV by Zachary Schneirov, Brett Terpstra's nvALT fork, and the
public surface of the closed-source nvUltra. It exists to put that
line's defining interaction (one field that finds notes and becomes
them) on Linux, over plain files, without a database, without an
account, and without giving up keyboard-first speed. It is built as an
ode to the bloggers and their commonplace books.

## 2. Definitions

- **note**: one plain-text file in the notes folder, titled by its
  first line.
- **notes folder**: the directory a collection watches. No metadata
  store is required inside it.
- **collection**: one notes folder plus its settings (nvUltra's term;
  NV called it "the notes folder").
- **index**: the in-memory derived structure used for search. Always
  rebuildable from the folder alone.
- **search-as-create**: the field behavior where a query that matches
  nothing becomes a new note's title.

## 3. Core invariants

1. **Notes are files.** Creating, editing, renaming, and deleting a
   note is creating, editing, renaming, and deleting a file. No
   database is required for operation; any cache the engine keeps is
   derived and safe to delete.
2. **Search-first.** One field drives find-and-create. Typing filters
   the list incrementally; a no-match query is a new note title, not
   an error.
3. **Atomic writes.** The engine never leaves a half-written note on
   disk. Saves replace atomically. Creation publishes a complete file
   at an unused path and retries with the next suffix if occupied.
4. **External changes are first-class.** Files changed outside the app
   are picked up (file watching plus scan), never clobbered, and never
   locked. The folder must stay syncthing-safe: no lock files, no
   sidecars that other tools must respect. The evidence for this and
   the one above is `crates/commonplace/tests/convergence.rs`: the
   app's store, the CLI, and an outside program write to one folder
   together, and afterwards all agree, no reported write is missing,
   and the folder holds notes only.
5. **Local-first.** Fully functional offline. No cloud sync in scope
   (files stay syncthing-friendly instead; a Simplenote importer may
   exist as a one-way converter, never as a sync engine).
6. **Engine/GUI split.** `commonplace-core` is GUI-free and
   dependency-free and tests headless. The app crate owns the whole
   GTK stack. The CLI talks to the same engine.
7. **Keyboard-first.** Every core flow (search, open, create, tag,
   preview, export) must be reachable without the mouse, in the NV
   tradition.

## 4. Non-goals

- Cloud sync engines (Simplenote two-way sync is out of scope per the
  2026-11-17 scoping decision; importers are allowed).
- RTF as an authoring format. Commonplace uses plain text and Markdown.
  Convert existing RTF notes to plain text before importing them.
- A plugin system. nvALT's customization surface (templates, CSS) is
  ported as configuration, not as a plugin API.
- Library encryption, at 1.0. NV shipped transparent library
  encryption, but invariant 1 (notes are plain files) rules out an
  encrypted container as the default; any encryption design is a
  post-1.0 decision. The gate was answered on 2026-12-27: deferred, and
  if it reopens the candidate is one age-encrypted file per note with
  its key in the desktop keyring (roadmap Phase 22).
- Export formats beyond HTML and plain text (Phase 7 cut list, map §1.5
  `exportNoteAsFormat:` and map §7 note 2): RTF, DOC, and WordML
  export (Cocoa attributed-string machinery with no Linux analog),
  Textile (upstream shelled to a Ruby script), and `.blor` (NV's
  proprietary single-db archive, never a files-first shape).
- Stickies import (map §1.5): an macOS Stickies reader with no Linux
  analog.
- MultiMarkdown as a render engine (ultra §6): nvUltra embeds
  libMultiMarkdown, but no alive Rust bindings crate exists (crates §1)
  and upstream MMD is deprecated toward MMD 7 with no migration
  statement; comrak is the engine behind the render boundary instead.
- Finder tags and upstream file dates on exported files: the tag export
  has no Linux analog (row 64 divergence), and an exported file carries
  its export time. Imported notes do keep their dates (row 46).
- A browser extension. nvALT shipped one for Safari; web clippers are
  the browser's own ecosystem, and the `make` link does the same job
  from any bookmarklet or script (row 47).

## 5. Parity program

Parity is tracked per feature against three tiers, each tagged:

- **[NV]**: original Notational Velocity semantics (the port base).
- **[ALT]**: nvALT additions and changes (primary port base tree).
- **[ULTRA]**: nvUltra behaviors known from public docs only (facts;
  nvUltra source is closed and is never decompiled or redistributed).
- **[CP]**: Commonplace's own additions or deliberate divergences.

The table below is filled from `research/nv-source-map.md`,
`research/nvalt-delta.md`, `research/nvultra-feature-survey.md`, and
`research/linux-ecosystem-brief.md`, and every row carries a phase
number from `roadmap.md`.

| # | Feature | Tier | Phase | Notes/citation |
|---|---------|------|-------|----------------|
| 1 | Notes as individual plain-text files | NV, ALT | 1, 4 | NV shipped file-per-note as a format option but defaulted to a compressed, optionally-encrypted single DB (as did nvALT 1.x/2.x); nvALT 3.0.1 flipped the default to plain-text `.md` files (commit c050f15; brief, map §4/§8) |
| 2 | Plain-text extensions `md txt text utf8 taskpaper`, `md` default | ALT | 1, 4 | map §4 (`NotationPrefs.m:252-271`) |
| 3 | First-line title, 60-char cap, break-at-space, "Untitled Note" | NV | 1 | map §4 (`NSString_NV.m:265-328`) |
| 4 | Filename rules: `:`→`-`, leading `.`→`_`, 255 cap, `title.N.ext` collisions | ALT | 4 | map §4 (`NotationFileManager.m:412-456`; the reserve is `3 + ext + 2`, collisions case-insensitive against every other note's basename-minus-extension, the note's own allowed extension kept on rename). Two Linux divergences recorded here: the cap counts filename **bytes** (upstream counted UTF-16 units for HFS), and save temp files are dot-prefixed so a crash mid-write can never be re-admitted by the scan (upstream relied on extension-less random names). The Linux path separator joins the sanitization set: `/` folds to `-` beside upstream's `:` (the HFS separator whose replacement was the original rule) |
| 5 | Atomic writes (temp + publish) | ALT | 4 | Upstream swapped inodes with `FSExchangeObjects` (`NotationFileManager.m:544-611`). Commonplace writes and fsyncs a hidden temporary file in the same folder. Saves replace via rename. Creates and path-changing renames publish without replacing via `renameat2(RENAME_NOREPLACE)` on GNU/Linux, or a hard link when no-replace rename is unavailable. Rename checks and removes the source after publication. A reader sees only complete notes. |
| 6 | External-change reconciliation | ALT | 4, 10, 20 | map §4; inotify at 10 |
| 7 | Delete to trash | NV | 4 | map §4; freedesktop Trash [CP shape]: the engine's delete takes an injected removal sink and never links a trash dependency; the `trash` crate 5.4 wires the sink in the app crate since v0.10.0. There is no confirmation: a notice offers Undo, which refuses to write over a file that took the old place. The receipt is found by reading only the home Trash and the ones above the note, since listing every mounted drive is slow and hangs on a dead one |
| 8 | Query: implicit AND, no operators | NV | 2 | map §2 tokenization |
| 9 | Query: quoted exact phrases | NV, ULTRA | 2 | map §2; ultra search-syntax |
| 10 | Query: boolean AND/OR/NOT, `&&`/`||`/`!`, parens | ULTRA | 2 | ultra search-syntax (manual snapshot verified) |
| 11 | Query: `#tag` prefix matching | ALT | 2 | delta §1 (`TagSearch`); ULTRA strict full-name mode is the flag |
| 12 | Case-insensitive matching | NV, ULTRA | 2, 3 | map §2 lowercase caches |
| 13 | Diacritic folding | ULTRA | 2 | ultra search-syntax; deliberate NV divergence |
| 14 | No inverted index; per-note string caches | NV | 3 | map §2; deliberate design preserved |
| 15 | Incremental prefix-resume filtering | NV | 3, 11 | map §2 PHASE 1 + `useCachedPositions` |
| 16 | Stable column sort, title tiebreak, no relevance score | NV | 3 | map §2 (`sortAndRedisplayNotes`) |
| 17 | Title-prefix autocomplete drives selection; prefix parents | NV | 3, 11 | map §2 PHASE 4 |
| 18 | Search/create single field; no-match becomes new note | NV | 11 | map §3 (`createNoteIfNecessary`) |
| 19 | Field state machine (Return/Escape/Tab/arrows/launch restore) | NV, ALT | 11 | map §3, every behavior cited |
| 20 | Field keeps typed text on selection | ALT | 11 | delta §1 (3.0.39) |
| 21 | Snapback stack | NV | 11, 17 | map §1.7; followed links push, Alt+Left pops them, and with none left it returns to the typed search |
| 22 | Tag sidebar + tag tokens + multi-note apply | ALT | 17 | delta §1 (3.0.13/14); map §1.6; the sidebar is the shelf (F9), shared with bookmarks and saved searches and hidden until asked for. Chips sit under the page; ones that only part of the selection carries are dimmed. A comma or Return ends a tag. Edits write the `Tags:` metadata, and removing an inline tag drops its `#` and keeps the word |
| 23 | MMD metadata blocks as primary tag store | ULTRA | 5 | ultra tagging-and-metadata |
| 24 | Inline `#tags` in body count as tags | ALT | 5 | delta §1 |
| 25 | `[[wiki links]]` + rename rewriting | ALT, ULTRA, CP | 5, 14 | ultra advanced-features; upstream's `updateLinksToNote:` hook is an empty stub (contract §3B: rename never rewrote links in NV or nvALT), so rewriting on rename is Commonplace's improvement [CP, decided]. Since v0.10.0 the app shows the links that follow, the ambiguous ones that stay, and the ones the new title would break, and applies the rename only if they are still the same. Following a link opens the one note it names; a missing or ambiguous name becomes the search, where Return creates |
| 26 | `{{transclusion}}` | ULTRA | 5, 15 | ultra advanced-features; expanded pre-render [CP] |
| 27 | Derived backlink index | CP | 5, 19 | brief §2 gap. The app names the linking notes under the page, newest first, three at most and a search for the rest (v0.11.0) |
| 28 | Markdown editor highlighting with a 300 × 1024 character cap | ALT | 13 | delta §6 (`MarkdownHighlight.h:6`). Commonplace scans the note itself (`styles.rs`) and applies text tags to the changed stretch only; the language engine is off. The result is the typeset page described under "The page" below. |
| 29 | Task lists (`- [ ]` full behavior set) | ALT | 13 | delta §6 (`TaskList.h`) |
| 30 | List continuation + 0.05s renumbering + marker cycling | ALT | 14 | delta §6; map §1.4 |
| 31 | Fence continuation + bounded-close (return-hang fix) | ALT | 14 | map §1.4 (m:4985) |
| 32 | Auto-pairing with backtick fence rules | ALT | 14 | delta §6 (`NVAutoPair`) |
| 33 | Reference-link completion, F6/F7 | ALT | 14 | delta §6 |
| 34 | Paragraph move + expand/shrink selection | ALT | 14 | delta §6 (3.0.7 batch) |
| 35 | Per-note undo stacks | NV | 12 | map §7 note 8. Each visited note has its own undo buffer during a session. Undo and redo schedule autosave. |
| 36 | Per-note scroll/caret restore | ALT | 12 | delta §1 (3.0.40). Positions persist in the app config when the window closes. |
| 37 | Word count, blank past 300 × 1024 characters | ALT | 12 | delta §1 (3.0.38). Ctrl+Shift+K toggles the count. |
| 38 | Live preview, debounce 0.05s/0.6s | ALT | 15 | map §5 (`PreviewSlice.h`) |
| 39 | Preview slicing above 300 × 1024 characters | ALT | 15 | map §5. Preview renders up to 64 × 1024 characters on either side of the caret plus bounded fence lookback. |
| 40 | In-place content swap + scroll-to-edit | ALT | 15 | map §5 (m:650-666, `PreviewSync`). Preview restores its source anchor after swapping content, and double-clicking a block reveals its source line. |
| 41 | Preview themes (CSS), editor themes (`.theme`) | ALT | 15, 19 | map §5 theming. Reads nvALT 3.1.1 theme JSON, with optional `light` and `dark` sections over the shared keys; see "Preferences and themes" below |
| 42 | Local KaTeX, Mermaid, highlight.js, and preview wiki links | ALT, CP | 15 | map §5 preview-js. WebKit loads only app assets automatically. Raw HTML is scrubbed and ambiguous transclusions list candidate paths. |
| 43 | Preview templates | ALT | 15 | map §5. A template uses `{%content%}`, `{%title%}`, and optional `{%style%}` slots. |
| 44 | Export: multi-note, HTML + text (RTF/DOC cut, rationale) | NV, ALT | 7 | map §1.5; spec §4 |
| 45 | Import: URL + Readability + markdownify | ALT | 18 | delta §1 (3.0.15/16). `dom_smoothie` finds the article and `htmd` writes the Markdown, in the app crate only. Pages over 8 MiB, other schemes, and answers that are not text are refused. The note starts with its title and a `From <address>` line, and a title never makes a folder |
| 46 | Simplenote: one-way importer only, no sync | CP | 21 | scoping decision 2026-11-17; upstream kept live sync (map §6). The export `.zip`, or the `notes.json` in it, in the current shape or the older list. Kept: text, tags, the Markdown flag as `.md` or `.txt`, the modified time, and pins as bookmarks (formats §2). Everything else is dropped, trashed notes stay behind, and a note whose text the folder already holds is skipped, so a second import adds nothing (v0.12.0). Text and HTML files come in the same way, from **Import notes** or a drop on the list |
| 47 | URL scheme find/make/markdownify/add-theme | ALT | 18 | delta §3 route table; `x-nvultra://find` courtesy shape [CP]. The schemes `commonplace`, `x-nvultra`, `nvalt`, and `nv` parse alike and the first two are registered. `find` opens the one note the words name and searches otherwise, an unknown host is a search, and the NV/SN id parameters are read and ignored. `make` never overwrites. `add-theme` shows the address and waits for a yes, since any page can hold a link |
| 48 | Saved searches on hotkey slots | ULTRA | 9, 17 | ultra §1; shared CLI/app store [CP]; Ctrl+Shift+0 to 9 in the app, by the digit printed on the key in any layout |
| 49 | Collections: unlimited folders, subfolders flat, slash titles | ULTRA | 16 | ultra §1 |
| 50 | Preferences panes parity (General/Notes/Editing/Fonts/Debug) | ALT | 19 | delta §4 inventory, as three pages: Page, Notes, Writing. Not carried: the Debug page (messages go to the journal), the list font (rows are set to fit), spell checking (needs a library that is not a dependency), and styled paste: Ctrl+V pastes text and Ctrl+Shift+V turns formatted text into Markdown (v0.12.0) |
| 51 | Library encryption | NV | 22 | gated; recommendation defer past 1.0 (spec §4) |
| 52 | Flatpak + desktop + metainfo + scheme handler | CP | 23 | brief §3 baseline; house packaging |
| 53 | `Title:` metadata overrides the displayed title | CP | 5 | formats §1: nvALT has zero `Title:` awareness, nvUltra undocumented; the override rule is Commonplace's pinned decision |
| 54 | Encoding read path: UTF-8 always, leading BOM stripped, invalid UTF-8 never lossily replaced | CP | 1 | recorded divergence (roadmap translation layer 4): upstream resolves per-file encodings via the `com.apple.TextEncoding` xattr, BOM, then heuristics, and writes the xattr back (`NoteObject.m:1554,1369-1381`); Linux has no analog, so Commonplace pins UTF-8. The decoder is `NoteBody::from_utf8`; undecodable files surface as per-file warnings at the store level (row 56). Consequence, accepted: a UTF-16 BOM file (which upstream decodes, `NSData_transformations.m:313-321`) loads as an `InvalidUtf8` warning here, never a silent transcode |
| 55 | Load-time display title derives from the content's first line; the file's own name is only its path. The line is read below any metadata block and without heading marks, so the list, links, search, and exports all use one title | CP | 1 | deliberate divergence from upstream's scan: scanned files load there with title = filename minus extension (`initWithCatalogEntry:`, `NoteObject.m:579-580`; `setFilename:withExternalTrigger:` m:826), and `updateFromData:` (m:1536) never re-derives from content. Commonplace applies the row-3 first-line rule at scan so externally created folders list by their content. An unfenced block counts as metadata here only when it holds a known key (`Title`, `Tags`, `Author`, and the like), so a note called "Book: Dune" keeps its title. A rename rewrites the `Title:` value or the title line, keeps heading marks, and goes above a first line that holds more than the title (v0.9.0) |
| 56 | Scan warnings are per-file values; the note stays admitted where its metadata was readable | CP | 1 | `LoadWarning::{InvalidUtf8 { path }, ReadFailed { path, reason }}`, returned with the store in path-sorted order. Stat-able but unreadable/undecodable files load with an empty body ("Untitled Note"), the upstream parallel being the blank note `initWithCatalogEntry:` keeps when `updateFromCatalogEntry:` fails (`NoteObject.m:588-595`); entries that cannot even be stat-ed (broken symlinks) are skipped with a warning. Phase 1's view order is path-sorted (deterministic); the column sorts are row 16's Phase 3, where upstream's default (date modified, reverse) lands |
| 57 | Tag-word matching: nvALT prefix matching by default, full-name strict mode as the flag | NV, ALT, ULTRA | 2 | DECISION (roadmap Phase 2, ledger row): `#xyz` tokens (token length >= 2 after trim, so one char minimum after `#`; `TagSearch.m:27-40`, added 3.0.13/14, delta §1) match any tag title by folded prefix (`NVTagTitlesMatchPrefix`, `TagSearch.m:126-139`) or the literal `#xyz` substring in title/body/labels (the 3.0.19 fix, `TagSearch.m:120-124`), and `#a #b` ANDs. The ULTRA-toggle strict mode requires the complete tag name (ultra search-syntax: "partial tag matches do not work"); `tag:X` (case-insensitive `tag`) is the full-name operator form in both modes. The tag store has landed (Phase 5): `#word` queries prefix-match folded tag titles beside the literal rule, and `tag:` full-names them; names of several words are quoted, `tag:"two words"` (v0.10.0); creating a note from a tag search takes the rest of the text as the title and the tags as its tags; the strict full-name toggle is `strict_tags` in the preferences and the CLI honors it (v0.11.0); a `tag:X` term no longer matches a longer tag that starts with X |
| 58 | Diacritic folding: on, case + Latin diacritics, for queries and caches | ULTRA | 2 | DECISION (roadmap Phase 2, ledger row): queries and per-note caches fold case AND strip diacritics before matching (ultra search-syntax: "strips diacritics ... in addition to ignoring case"; "bucher" matches "Bücher"). Recorded divergence from NV, whose match is byte-wise `strstr` over lowercased UTF-8 with diacritics significant (map §2), and from nvALT's own tag-prefix check, which is lowercase-only (`TagSearch.m:9-15`): Commonplace folds there too. Fold scope: Unicode canonical decomposition to one ASCII base letter plus combining marks (Latin-1, Extended-A/B, Extended Additional); letters without decompositions (æ, ø, đ, ł, þ, ß) are base letters, not diacritics, and stay themselves |
| 59 | Query grammar superset: parens > NOT > AND > OR, implicit AND, uppercase keyword operators, NV separators preserved | NV, ALT, ULTRA | 2 | ULTRA adds booleans with keyword and symbol forms (`AND`, `&&`, `&`; `OR`, `||`, `|`; `NOT`, `!`), parentheses, and quoted exact ordered phrases; without an operator, implicit AND (ultra search-syntax, all examples uppercase). Resolutions Commonplace pins where the grammars overlap: (1) operators are the uppercase keywords and the symbols only, so lowercase `and`/`or`/`not` stay ordinary terms (NV lowercased the whole query before tokenizing, map §2, so NV queries never contained uppercase operators); (2) `:` keeps NV's token-separator role over `space : tab CR LF` (`NotationController.m:1396`) except in the leading `tag:` operator, so `#unix:admin` is `#unix` AND `admin` (the split nvALT's highlighter documents, `TagSearch.m:90-91`); (3) any `"` switches the whole query to phrase mode per NV's re-tokenization (`TagSearch.m:14-19`, `NotationController.m:1396`), where quoted segments are exact ordered needles and an unterminated quote extends to the end, and tokens are trimmed of surrounding whitespace, where upstream's filter path kept raw strsep tokens including stray spaces (the trim matches the parse side so one needle set governs both); (4) the empty query filters nothing (invariant 2); (5) grammar failures (unclosed paren, unbalanced close, operator missing an operand) are error values, never app errors |
| 60 | dateCreated from the file's birth time where the filesystem provides it, else the modified time; sort keys and tiebreaks | CP | 3 | upstream reads the HFS createDate at load (`NoteObject.m:1517-1525`); Linux exposes statx btime through `Metadata::created()`, which some filesystems do not provide, so Commonplace falls back to the mtime rather than failing the load. Recorded here with the sort machinery: the title comparator works on the folded key (byte order, locale-free, consistent with row 58) where upstream used case-insensitive `CFStringCompare`, and its UUID-bytes final tiebreak (`NoteObject.m:208-210`) becomes a path tiebreak, since a files-first engine has no per-note UUIDs. The labels column joins at Phase 5; the incremental filter's prefix-resume path applies to plain AND-chains (the NV grammar upstream's resume was built for), while operator and group queries re-filter naively from all notes, where upstream has no resume semantics to preserve |
| 61 | Syncthing conflict files are ordinary notes | CP | 4 | `*.sync-conflict-*` files pass scan admission like any note (their extensions are ordinary), never hidden and never merged; the list marks one as a conflict, and a link never means the copy while its note exists (v0.12.0); a create whose derived filename collides with one resolves through the row-4 collision suffix, per the 2026-11-17 scoping decision |
| 62 | Write coalescing: two independent handles | ALT | 4 | Public `WriteCoalescer` and `CoalesceFire` are retained for the Windows port. An edit rearms the 2.7 s debounce and leaves the 15 s cadence running (`NotationController.m:1082-1100`). A flush clears both handles. The Linux desktop uses the 350 ms policy in Editor writes. The CLI writes synchronously. |
| 63 | External-change reconciliation keys on path + re-stat | ALT | 4 | the Phase 4 reconcile rescans with row-1 admission and diffs by path: new paths add, missing paths remove, `(mtime, size)`-changed paths re-read (upstream's `synchronizeNotesFromDirectory` change triple at `NotationDirectoryManager.m:358-360`; rename detection by CNID/content is upstream identity bookkeeping a path-keyed store does not need: `statx` btime survives external renames anyway). Link rewriting happens only on engine-issued renames; upstream never rewrote links on any path (contract §3B: the hook is an empty stub) |
| 64 | The tag store: MMD metadata blocks primary, inline `#tags` counted, derived indexes, no Finder tags | ULTRA, CP | 5 | nvUltra's metadata tagging (row 23) plus inline `#tags` as a [CP] superset; both indexes are derived and rebuildable from bodies alone. No Finder-tag parity: the recorded divergence (map §7 note 5, no desktop-standard tag store on Linux). The `tags:` value is nvUltra's comma-separated convention (formats §1.3); the inline-tag grammar is pinned by Commonplace (nvUltra's exact inline rule is undocumented): a `#` at a word boundary followed by letters/digits/hyphens/underscores, holding at least one letter, and outside code, URLs, and link targets. The metadata value may also be a YAML list, `[a, b]` or one `- a` per line (v0.10.0), where a quoted value may hold a comma and stays one tag (v0.13.1) |
| 65 | Wiki-link extraction ports contract §3B's scanner; rename rewrites uniquely resolved links | ALT, CP | 5 | extraction: bracket-pair scan whose interior may not start or end with the guard set (`[`, `]`, whitespace, control/illegal chars, `AttributedPlainText.m:240-246`), a newline kills the block (the scan resumes after the newline, m:272-276), and the ObjC unbalanced-inner-bracket heuristic excludes code-like blocks (m:291-304); upstream stored links as `nvalt://find/` searches, and its rename hook `updateLinksToNote:` is an empty stub (NC:833-835): Commonplace's rename rewriting is the recorded [CP] improvement (row 25). Exact candidates are distinct note paths with a matching folded display title or filename stem. Backlinks distinguish unique targets from ambiguous candidates. Rename checks both the old target and the replacement against the current collection, keeps ambiguous and missing links literal, refuses a stale source, skips changed referrers, and publishes to an unoccupied destination. The newline trap uses the Unicode newline set upstream's trap covered (`\n`, `\r`, U+0085, U+2028/2029), not just `\n`. `{{transclusion}}` is recognized with cycles rejected (an unresolvable target ends its branch, never the walk); expansion is Phase 6/15 |
| 66 | Render boundary: `render::Renderer` trait in core, comrak wired in the frontends | CP | 6 | DECISION (crates §1, confirmed 2026-11-20): core defines the `Renderer` trait plus a dependency-free test stub; comrak 1.0.0 is the sanctioned frontend dependency (pinned `=1.0.0`, MSRV 1.89 inside stable CI, crates §1 risk note). Alternatives recorded: pulldown-cmark 0.13.6 (no sourcepos-in-HTML, narrower extension surface) and libMultiMarkdown FFI (no alive bindings crate). Renderer output stays safe by default (raw HTML scrubbed); `unsafe` joins only where injection needs it and the sanitize story is decided in the same phase (Phase 15). Wikilinks are deliberately NOT parsed by the renderer: `[[X]]` survives as literal text so the needs-wiki detection fires (upstream Apex parity, where cmark-gfm also passed `[[...]]` through); math dollars are enabled so math spans land in the HTML |
| 67 | Transclusion expansion runs pre-render | ULTRA, CP | 6 | row 26's [CP] shape landed: `render::expand_transclusions` expands `{{title}}` depth-first against a resolver (a unique folded exact display title, with a different note of the same folded filename stem counted as a conflict), recursing into the expanded bodies; a repeat of an in-flight folded title rejects that cycle (the offending literal `{{...}}` stays in the output and the branch ends), a missing or ambiguous target stays literal and never stops the walk, and one render allows 16 levels, 1,024 lookups, and 1 MiB of transcluded source. A reference left over when the budget ends stays literal. The original note is kept in full when the renderer uses the full-note view |
| 68 | Preview preparation and detection | ALT, CP | 6, 15 | The app keeps comrak source positions for scroll sync. WebKit links wiki text, sets math, and turns Mermaid blocks into diagrams while preserving their source anchors. Only fenced code with a language gets highlighted, and an HTML export includes the highlighter only when it needs it. The core preview helpers retain the earlier nvALT-compatible transformations for library callers (map §5, PreviewRender.m). |
| 69 | Export: multi-note dir to dir, single note to HTML/text; `.md` and `.html` extensions | NV, ALT | 7 | upstream's per-note export (`exportNoteAsFormat:toDirectory:`, map §1.5) with `pathExtensionForFormat` (`PlainTextFormat` = `md`, `HTMLFormat` = `html`, NotationPrefs.m:918-929). Text export is the body verbatim, byte-stable through re-import (row 70); HTML export runs the row-66 render boundary after row-67 transclusion expansion (the [CP] pipeline: expand, then render), wrapped in a minimal standalone document with the display title escaped into `<title>`. Export filenames derive under the row-4 rules against the export directory, reusing `store::write::derive_filename` (upstream's `:`→`/` re-fix at m:1740 becomes the row-4 fold: Linux folds both separators to `-`); a collision in the target dir, in any letter case and even with another export running, takes the row-4 `.N` suffix rather than upstream's sheet-level overwrite refusal [CP shape]. The exported file's Finder tags and catalog dates are not carried (no Linux analog; see §4) |
| 70 | Text export is round-trip byte-stable; HTML export is well-formed | CP | 7 | the fixed point: exporting a re-imported export reproduces byte-identical files (`load_folder` over the export dir, export again, compare), and the first export writes the in-memory body verbatim (the load path strips a leading BOM, row 54, so the exported bytes are the stored body's). HTML well-formedness is asserted by a dependency-free tag-balance check over the emitted documents in both the core (stub renderer) and frontend (comrak) test suites |
| 71 | The app shell: two-pane vertical layout, GtkListView list, sort picker, empty state | NV, ALT, CP | 10 | the NV layout (search field above the results list, editor right, map §1.2) on the house list shape (row 17's Phase 10 DECISION, house §Q3): `GtkListView` + `MultiSelection` (v0.10.0; `SingleSelection` before) over a `gio::ListStore` of `glib::wrapper!` domain GObjects, rows via `SignalListItemFactory` with the bind-time recycling discipline (stale classes wiped, notify handlers disconnected in unbind); the preview body is hard-capped at 400 chars before Pango (Viaduct's load-bearing row rule); the sort menu carries Title/Date Modified/Date Created, each starting in its reading order (dates newest first, titles A to Z), with no labels column, since tags have the shelf and the tag line; since v0.9.0 the field spans the top of the window, the count and sort head the list, and every other command is a window action behind the menu; an empty state pages the list when the folder (not a query) has no notes [CP shape] |
| 72 | File watching: notify 8.x + debouncer-full in the app crate; the reconcile pass stays the truth | ALT, CP | 10 | DECISION (crates §2, confirmed 2026-11-20): `notify` 8.2.2 + `notify-debouncer-full` 0.7, app-crate-only (the engine keeps zero dependencies); atomic saves arrive as Create+Rename pairs which the debouncer merges, and v8's single pending From can mispair interleaved rename batches, so every debounce tick re-runs the Phase 4 reconcile (row 63: path + re-stat keying) and the events only decide WHEN to reconcile, never WHAT changed; upstream's FSEvents stream maps here (map §1.1, translation layer 4) |
| 73 | The search-field state machine: contract §1J ported as a headless, action-driven model | NV, ALT | 11 | the DualField/AppController behaviors 1:1 (map §3, contract §1J): per-keystroke refilter with the completion remainder inserted and selected (AC:1725-1741: typing a title prefix selects the match and the field shows the full title with the typed part + selected remainder), Return edits the selected note or creates one titled with the field text (AC:2121-2171), typing in an empty body creates (AC:2054-2057), Escape clears field + selection, refilters, refocuses the field (AC:1428-1453), Up/Down forward to the list with the field's text kept selected (AC:1465-1481), Cmd-Up/Down first/last row (AC:1501-1508), Tab eaten when empty, re-completes on unmatched-with-candidate, else focuses the body (AC:1483-1500), Ctrl-U deletes to line start (AC:1538-1548), the deselect (Esc, Cmd-D XIB 507) restores the typed search, the field keeps typed text when the selection changes (delta §1 3.0.39) and drops an ending completed for another note, the snapback stack pushes on find routes (AI:177-179), and the search in effect is always the typed text, never the completed title, and deleting never completes again; a query that does not parse yet keeps the last rows but selects only a title the text still begins; launch restores the last search and last note, with or without a search, from config keys `last_query`/`last_note` [CP] (AC:2174-2190). The model is GTK-free and returns actions the shell applies (the Quire evaluator pattern), so the whole table tests headless; the empty query deselects and clears (invariant 2); typing while the list is focused forwards to the field (NTV:976-984, crosswalk §2 capture-controller forwarding) |

### Editor writes

The editor saves after 350 ms without edits and flushes on note
switch, close, and external-editor launch. Each save checks the disk
against the editor's own snapshot, swaps the files in one step
(`renameat2` with `RENAME_EXCHANGE`), and checks what came out: if
someone wrote in between, their file goes back and the save is
refused. A filesystem without the swap gets the check alone. A save
keeps the file's permissions and writes through a symlink. A
conflicting file or deletion keeps the draft available to save as
a copy. **Review draft** shows a read-only comparison of the draft
with a fresh disk read. It shows up to 300 KiB of each version and
reports missing or unreadable files. **Refresh disk** reads the file
again. Opening, refreshing, and closing the review leave the file
and draft intact. Watcher echoes retain undo history. A clean open buffer may reload external edits once
input-method composition ends. The external editor receives the note
file directly, and the normal watcher reads its changes. The editor remembers
the caret and scroll position for each note.

Markdown shortcuts leave active input-method composition to GTK and
work in empty notes. A save finishes any pending list renumbering
before it takes the text from the buffer. The list edit and its
renumbering share one undo step.

### The page

A note is set, not just shown. The rules are the same for the editor
and the preview.

- The text column is centered in its pane and holds about 66
  characters: 620 px at 18 px. The count is a setting and the width
  grows with the type.
- The page face is Source Serif 4, bundled and registered for the
  process only. Nothing is installed and no font is assumed. Another
  face can be chosen. Code,
  tables, and metadata use the system monospace and sans faces.
- The first line of a note is its title and is set as one. A
  metadata block steps back in small type, and its `Title:` names the
  note in the list and preview.
- Heading marks hang in the left margin. List, task, and quote marks
  stay in the column and wrapped lines align with the text after them.
- One accent, the rubric, marks structure: heading marks, bullets,
  checkboxes, tags, the caret, and the selected row. Other syntax is
  dimmed. Nothing is hidden and the file is never changed by display.
- Text, headings, links, and dimmed text keep a contrast of at least
  4.5:1 with the paper in both Kanagawa schemes and in any imported
  theme, and the page follows
  the desktop's scheme while it runs.
- With Mark found enabled, a search highlights its words in the excerpts
  and on the page, including while the editor has focus. Tag words,
  excluded words, and single ASCII letters are skipped. Page highlights
  and match navigation pause past 300 × 1024 characters.
- When a search opens a note, a visible match keeps the viewport where
  it is. If all matches are off-screen, the page scrolls to the first
  one without moving the caret or replacing the saved scroll position.
  F3 and Shift+F3 move the caret to the next and previous match, with
  wraparound. An empty search restores the saved caret and scroll position.

### Commands on notes

- A command acts on every selected note. With more than one selected
  the page is blank and says how many, and Return does nothing.
- Open drafts are saved first. A failed save stops the command.
- Ctrl+R or F2 edits the title and tags in the row. Return in the list
  opens the page, or edits the row when `return_renames` is `true` in
  the configuration. Row editing keeps quoted commas inside their
  tags. Changing the selected notes clears unfinished tag entry.
- Delete in the list moves notes to the Trash. Backspace, which NV
  also used, goes to the search field instead. Undo restores each note
  whose path is free and retains the blocked receipts for another try.
- Bookmarks pair a note with the search that found it. They are the
  top-level keys `bookmark-N-note` and `bookmark-N-search`, follow a
  rename, and are hidden while their note is missing. `shelf` keeps the
  shelf open.

### Preferences and themes

- Settings are top-level string keys in the shared config file:
  `appearance`, `theme_light`, `theme_dark`, `page_font`, `page_size`,
  `page_leading`, `page_width`, `mark_found`, `editor`,
  `return_renames`, `complete_titles`, `strict_tags`, `import_reader`,
  `auto_pair`, `continue_lists`, `tab_indents`, `indent`, `bold`,
  `italic`, and `bullet`. The window also keeps `shelf`, `sort`,
  `descending`, and `word_count`. A default is not written, and a value
  that makes no sense reads as the default.
- The app saves only the keys it changed since it last read the file,
  over whatever the file holds then. A file that cannot be parsed is
  left alone.
- A change shows at once and is written after a short pause.
- Themes live in `$XDG_DATA_HOME/commonplace/themes`. A theme with
  `light` or `dark` sections fits the appearances it defines. Shared
  colors may complete either appearance. A theme with shared colors
  alone fits the appearance of its paper. The shell's tones are mixed
  from the theme's paper and text, and the caret stays at 4.5:1 or better
  against the paper. Font and line-height keys in a theme are ignored.
  Saving a theme file recolors the open window.
- An imported stylesheet goes over the theme in the preview. Each
  template slot is substituted once, using the original template.
- Pictures show when they are files in the collection, looked up
  beside the note and then from the top of the folder, up to 24 MiB.
  Saved HTML holds them inside the file. Nothing outside the folder is
  read and nothing is fetched. A picture dropped on the page from
  elsewhere is copied beside the note.

### One window

The app runs once per session. A second launch presents the open
window and hands over its links and files. A file opens when it is a
note in the current folder.

Page imports requested by a link display the address and wait for
confirmation. Each HTTP or HTTPS hop must use a resolved public address.
The connection uses that address directly and verifies TLS for the
named host. Use the address dialog to import a page from a local network.
The transfer allows five redirects, 30 seconds in total, and 8 MiB of
page data. The note cites the final address. A note creation link folds
whitespace and controls in its title to spaces. Relative slash paths
follow the normal collection rules.

### Without a folder

A first run offers to make the default folder or to choose one, and
creates nothing before that. A folder that was chosen and has gone is
never made again, since it may be on a drive that is not connected.

### App collections

Replacing the main folder saves the new folder and its basename
together. A failed load keeps the previous folder and name. On a
successful collection switch the app saves the previous notes' caret
and scroll positions, releases their undo buffers, and clears the
previous collection's Trash undo.

The app scans the active folder and its visible subfolders using
that collection's extension settings. A relative slash title
creates directories inside the active collection and uses the final
component as the note title. Empty, absolute, dot-prefixed and
parent components are refused. The recursive scan skips symlinks.
The flat CLI entry point keeps its current admission and filename
rules. Collection settings are top-level configuration keys so
existing CLI writers preserve them without changing their folder.

## 6. Machine surfaces

The CLI is the scriptable half. The verb surface (additive from 1.0,
spec §7): `search`, `list`, `open`, `new`, `append`, `export`, `tags`,
`cat`, `render`, `config`, `completions` (shell completion scripts),
`scheme` (find/make/markdownify), and `links` (read-only link reports).
Argument parsing uses the standard library.

Value-taking options require a value before the next long option. Use
`--option=value` for a single value that begins with `--`. A bare
`--` ends option parsing and treats the remaining words as arguments.
In `--set KEY -- VALUE`, the marker still introduces the single
literal config value. The note
content options are `new --body` and `append --text`; both verbs also
take `--stdin` as a content source. Each verb and `scheme` action
accepts only the options it uses, and `config` one operation per call.
Anything else is a usage error before a file is touched.

`--help` and `-h` print the verbs. Either option after a verb or
`scheme` action prints its page. Help exits 0 as plain text and reads
neither the config nor the notes. Help and the completion scripts take
their options from the parser's own table.

`open`, `cat`, `render`, `append`, and `scheme find` act on one note:
the first whose title begins with the text, by the selection rule of
the search field (row 17), never one that only contains it.
The path of a single note is the notes folder as given joined with the
file, so a relative `--dir` gives a relative path. `search` and `list`
give paths inside the notes folder, as does `links`. `scheme find`
requires a nonblank query.

`links` reports wiki links and transclusions in note path and text order.
Use at most one report option per call. Without one, the report
includes broken and ambiguous references. `--broken` and `--ambiguous`
select those individually. `--to TITLE` includes definite and possible
backlinks. `--from TITLE` lists outgoing references, including links
to the note itself. `--orphans` lists notes with no definite reference
from another note. `--mentions TITLE` lists other notes containing the
whole title outside wiki links and transclusions. Title matches fold case
and diacritics. A title argument resolves by exact display title or file
stem. An unresolved or ambiguous title argument exits 1. An empty
report exits 0, as does a report containing findings.

Bare `export` uses path order. A query or an explicit `--sort` or
`--reverse` uses the same ordering rules as `search`. Export assigns
filename collision suffixes in that order.

- **Exit codes** (house exit-taxonomy style, pinned at Phase 8):
  **0** success, including an empty result when empty is a valid
  answer (report verbs: `search`, `list`, `tags`, `export`, `links`);
  **1** trouble: runtime failures (store or I/O errors) and failed
  resolutions where a target was required (`open`, `cat`, `render`,
  `append` against a query that matches nothing); **2** usage error
  (unknown verb or flag, a missing or malformed argument, an empty
  required title, an unknown config key, an unknown shell for
  `completions`). The house "findings" leg of 1 applies to
  verdict-shaped verbs, of which the pinned surface has none: data
  rows are not findings, so `list` on a full folder exits 0.
- **`--json`**: every verb takes `--json`, printing exactly one JSON
  envelope on stdout (`verb`, `ok: true`, and the verb's payload);
  shapes are additive from their first release and pinned by snapshot
  tests. Trouble and usage paths stay one clean line on stderr; JSON
  rides success only. Warnings about files that could not be read go to
  stderr in both forms, never among the results. The envelope writer
  is hand-rolled (crosswalk §11).
  `search` and `list` return an integer `count` and a `matches` array
  with string `title` and `path` fields in each row. `tags` returns an
  integer `count` and a `tags` array with a string `tag` and an
  integer `notes` count in each row. `export` returns integer counts
  `written` and `skipped` and a string `out_dir`.
  `links` returns `report` (`problems`, `broken`, `ambiguous`, `orphans`,
  `to`, `from`, or `mentions`), an integer `count`, and a `matches` array.
  Orphan and mention rows contain `title` and `path`. Reference rows
  contain a `source` note object (`title`, `path`), `kind` (`wiki` or
  `transclusion`), `label` (the reference text without delimiters),
  `status` (`broken`, `ambiguous`, `resolved`, or `self`), and a `targets`
  array of note objects. Plain reference output is tab-separated with
  source path, kind, label, status, and any target paths.
  `open`, `new`, and `append` return `path`; `cat` returns `body`;
  `render` returns `html`. `completions` returns `shell` and `script`.
  `scheme find` and `scheme make` return `action` and `path`.
  `scheme markdownify` directs the caller to the app and exits 1. Bare
  `config` returns the serialized `config`; keyed operations include
  `action` and `key`. A get returns `value` (null for an unset slot)
  and a set or unset returns the config file `path`.
- **Config**: `~/.config/commonplace/config.toml` (XDG; the
  `COMMONPLACE_CONFIG` env var overrides the path), parsed and written
  by a hand-rolled TOML subset in core (quoted-string key/values, one
  section header, `#` comments; no serde, no arrays, no nested
  tables; crosswalk §11's ~300-line subset standing in for upstream's
  NSKeyedArchiver/NSUserDefaults plumbing). The top-level keys
  include `notes_dir` (default `~/Documents/Notes`), `last_query`,
  and `last_note`. The app writes the last two for launch restore.
  A leading `~` in the configured folder expands against `$HOME`
  when it is set and nonempty. A missing config uses defaults.
  On disk, the `[saved_searches]` section uses slots `"0"`–`"9"`.
  The `config --get`, `--set`, and `--unset` commands accept
  `notes_dir` and the dotted names `saved.0` through `saved.9`.
  Other names are usage errors. Writes preserve the app's keys and
  unrecognized top-level keys.

Saves by the app and the CLI take an exclusive advisory lock on the
directory for one save. Scans take a shared lock while collecting its
entries. When a scan misses a known note, refresh checks the path
directly and reads it if it still meets the collection rules. Locks
create no files and time out after one second. The save still checks
the note's own text if it proceeds without a lock. When another writer
was first, `append` reads the note again and adds its text to that, so
no append is lost. A note that could not be read is never appended to.

The settings file is replaced in one step, by changed keys, under the
same kind of lock. One that does not parse is never written: the CLI
exits 1, and the app says so and keeps its changes to itself.
Duplicate keys are parse errors, including keys unknown to the app.
Quoted keys round-trip, and a bare settings filename uses the current
directory for its save lock.

`new` and `scheme make` take `--tags a,b` and write them as the note's
`Tags:` line. Web pages need the app: `scheme make --html`, `--url`,
and `scheme markdownify` exit 1 and name the link to use.

## 7. Versioning

Single-source `VERSION` at the repo root; the workspace `Cargo.toml`
mirrors it. Patchnotes entries are `## vX.Y.Z (YYYY-MM-DD): Title`, newest
first. The flag/verb surface is additive from 1.0 (the bindery-cli
stability rule).

## 8. Packaging

The app id is `io.github.virinvictus.Commonplace`. One install tree
(`scripts/install.sh`) serves a source install, the archive on each
release, and the Flatpak: both programs, the desktop file with the
`commonplace` and `x-nvultra` link handlers, AppStream metadata, icons,
licenses, and shell completions. The Flatpak builds without a network
from a list that a test holds to `Cargo.lock`. Its permissions are the
display, the home folder, and the network for the two commands that ask
for an address. Moving a note to the Trash and opening it in another
program go through the desktop there. `VERSION`, `Cargo.toml`, the
newest patchnotes entry, the metadata, and the manifest name one
version.
