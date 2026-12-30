# Commonplace roadmap

The port plan: which portions of the Notational Velocity / nvALT /
nvUltra surface get ported, in what order, and the decisions each phase
must answer first. Phases are sequential by dependency, not by calendar;
within a phase, work is shippable to `main` incrementally.

**Checklists.** Every phase carries checkboxes. Tick a box in the
commit that ships the work, never in a batch after the fact, and never
leave an "Unreleased" holding pen: landed work lands released
(patchnotes entry, VERSION bump, tag, GitHub Release; see AGENTS.md,
"Documentation surfaces" and "Release flow"). Documentation updates
ride the same commits as the code they describe; the three
documentation catch-up milestones below exist to catch what slipped,
never to carry planned work.

**How to read a phase.** Every phase names the upstream code it ports
with `file:line` citations into the research corpus:

- `research/nv-source-map.md` (the NV/nvALT code map; "map §N")
- `research/nvalt-delta.md` (the nvALT feature delta; "delta §N")
- `research/nvultra-feature-survey.md` (nvUltra's public surface; "ultra §N")
- `research/linux-ecosystem-brief.md` (Linux prior art + 2026 baseline; "brief §N")
- `research/gtk-prior-art.md` (house GTK evidence: Framework/Docket/Viaduct/Atrium/Quire; "house §N")
- `research/interaction-contract.md` (complete nvALT keymap + nvUltra shortcuts + wiki-link semantics; "contract §N")
- `research/rust-crate-survey.md` (Rust ecosystem for the DECISION gates; "crates §N")
- `research/format-briefs-mmd-simplenote.md` (MMD metadata grammar + Simplenote export schema; "formats §N")
- `research/objc-rust-crosswalk.md` (the ObjC idiom dictionary: delegates, notifications, GCD, undo, runtime tricks; "crosswalk §N")
- `research/rust-model-notes.md` (core type sketches + the index-units contract; "models")

Tiers per `spec.md` §5: **[NV]** original semantics, **[ALT]** nvALT,
**[ULTRA]** nvUltra public docs, **[CP]** Commonplace's own additions
or deliberate divergences. **DECISION** marks a gate: the phase opens
by recording the chosen option here or in `spec.md`, with the
alternatives written down, before code lands.

**Licensing lineage rule** (from map §8): shared upstream files are
ported from the `nvalt/` tree's form (that is the lineage users run);
`scrod/nv` master's post-2011 additions are behavior reference only.
Commonplace is GPL-3.0, which licenses both trees as sources either
way; attribution to Zachary Schneirov rides in README + LICENSE.

**Translation layers.** This is a macOS app being rebuilt for a
Thinkpad, not translated line-for-line. Every layer below crosses a
boundary; each names where the crossing is handled.

1. **Language and framework**: Objective-C/Cocoa → Rust + GTK4. A
   manual port against behavior contracts (the research corpus); no
   upstream code is compiled or linked.
2. **UI toolkit**: NSTextView / NSTableView / legacy WebView →
   GtkSourceView / GtkListView / WebKitGTK. Mapped per phase with
   house evidence (house §Q1-Q5); GTK4's gaps (no in-cell editing,
   no token fields, no NSUndoManager) are exactly where the Phase
   10/12/13/17 decisions live.
3. **Text model**: NSAttributedString everywhere upstream → plain
   String + editor-layer styling here (map §7 note 2). The file on
   disk is plain text in both; the in-memory rich model is an
   upstream artifact we deliberately drop. Also inside this layer:
   **index units**: upstream counts everything in UTF-16 code units
   (the 300KB cap, preview slices, editor offsets); Commonplace
   counts `char`s in-engine and converts to bytes only at the disk
   and comrak boundaries (sketch and rule in
   `research/rust-model-notes.md`, Phase 1 confirms).
4. **Filesystem services**: FSEvents → inotify via the notify crate
   (Phase 10; crates §2); FSExchangeObjects →
   renameat2(RENAME_EXCHANGE) (Phase 4); the com.apple.TextEncoding
   xattr → UTF-8 always + BOM sniff (Phase 1, recorded divergence);
   Finder tags → metadata blocks + inline tags (Phase 5: no
   desktop-standard tag store exists on Linux); the Apple single-DB
   library format → not ported at all (files-only, invariant 1).
5. **Platform services**: Keychain → libsecret (only if Phase 22
   greenlights); Sparkle updates → release artifacts + Flatpak
   (Phase 23); AppleScript/sdef → the CLI + `commonplace://` scheme
   (Phases 8/9/18); ODB external editing → `$EDITOR` + file watch
   (Phase 12); Spotlight was never used upstream (map §7 note 12)
   and is not introduced here.
6. **Keyboard notation**: the research tables are in Mac notation
   (⌘⌥⌃⇧). The Linux keymap derives mechanically: **mac ⌘ → Ctrl**
   (the GTK convention: copy is Ctrl+C), **mac ⌥ → Alt**, mac ⌃
   merges into the Ctrl space, and a binding that needs two
   modifiers maps its second to Alt (mac ⌃⌘X → Ctrl+Alt+X). Known
   collisions for the Phase 14 pass: mac ⌃⌘P (preview) translates
   onto ⌘P's print slot, so preview moves to Ctrl+Alt+P; nvALT's
   ⌃⌘↑/↓ (paragraph move) and nvUltra's ⌃⌥↑/↓ CONVERGE to the same
   Ctrl+Alt+Up/Down on Linux, which resolves the bind-both
   recommendation for free; nvUltra's ⌃⌘↑/↓ line-shift has no free
   translation and stays unbound. The Mac-notation tables in
   `research/interaction-contract.md` stay canonical; Phase 14
   derives and checks the Linux table against them.
7. **Hardware**: none: no Retina, TouchBar, or notch assumptions
   exist in any code we port; HiDPI rides GTK fractional scaling
   (Phase 20 smoke pass).

Layers 1-5 and 7 are already distributed through the phases; layer 6
is new as an explicit pass and joins Phase 14's checklist and the
decision ledger.

---

## Phase 0: Skeleton (done)

- [x] Three-crate workspace (`commonplace-core` engine,
      `commonplace` GTK4 shell, `commonplace-cli`), green tests,
      clippy clean, fmt clean, Docket-shaped CI with fleet pins.
- [x] Contract (`spec.md`), this roadmap, README with the upstream
      acknowledgment and the ode, patchnotes seed, placeholder logo.
- [x] Reference corpus: `.repos/nv` + `.repos/nvalt` clones, 31
      snapshot pages in `research/raw/`, four research notes under
      `research/`.

## Phase 1: Engine: note store, read side

Shipped in v0.2.0 (2026-11-17).

- [x] Read-only store with UTF-8 and BOM handling, first-line titles, extension admission, and scan warnings (map §1, spec rows 1–3 and 54–56).
- [x] Headless fixture tests for the store and its sorted view.

## Phase 2: Engine: query language

Shipped in v0.2.0 (2026-11-17).

- [x] One lexer and parser for bare, quoted, excluded, tag, and scoped terms (delta §1, ultra §2, spec §5).
- [x] Tag prefixes by default, optional whole-tag matching, and diacritic folding. Golden queries cover both upstream vocabularies.

## Phase 3: Engine: matcher, incremental filter, ordering

Shipped in v0.2.0 (2026-11-17).

- [x] Incremental filtering, stable ordering, and title-prefix selection (map §2, models).
- [x] Incremental and full results agree across a 600-step trace. The 10k-note benchmark checks the keystroke budget.

## Phase 4: Engine: write path

Shipped in v0.3.0 (2026-11-17).

- [x] Create, rename, and save with collision handling and atomic writes. Delete uses an injected sink, and reconcile handles external edits (map §1, spec rows 58–62).
- [x] Rename rewrites uniquely resolved links. The engine carries the two-timer coalescer for the Windows port.

## Phase 5: Engine: tags, metadata blocks, links

Shipped in v0.3.0 (2026-11-17).

- [x] Portable inline tags and metadata blocks, with `Title:` display precedence (formats §1).
- [x] Link extraction, rename rewriting, backlinks, and transclusion cycle coverage (contract §3).

## Phase 6: Engine: render boundary + renderer decision

Shipped in v0.4.0 (2026-11-20).

- [x] Core render trait and transclusion expansion with preview detection flags (spec rows 66–68).
- [x] Frontend wiring uses pinned comrak (crates §1). The phase tracked the upstream move from `6a4c000` to `69754e5`.

## Phase 7: Engine: export + import core

Shipped in v0.4.0 (2026-11-20).

- [x] Plain-text and HTML export for a directory or one note, with round-trip and well-formedness tests (map §1.5, spec §4 and rows 69–70).

## Phase 8: CLI: verb surface + machine shapes

Shipped in v0.5.0 (2026-11-20).

- [x] Stdlib CLI parsing, the core note verbs, pinned JSON envelopes and exit codes, and a shared config reader (crosswalk §11, spec §6).

## Phase 9: CLI: saved searches, scheme half, completions

Shipped in v0.5.0 (2026-11-20).

- [x] Numbered saved searches, shell completions, and CLI scheme actions (spec §6).
- [x] M1 verified the five documentation surfaces against the engine and CLI.

## Phase 10: App: shell, list, watching

Shipped in v0.6.0 (2026-11-20).

- [x] GTK4 split window, sorted GtkListView, and Kanagawa styling through vir-gtk (house §Q3, spec rows 71–72).
- [x] File watching with notify and full reconciliation, covered by a test with external edits (crates §2).

## Phase 11: App: the search-field state machine

Shipped in v0.6.0 (2026-11-20).

- [x] Headless search-field model for title completion, navigation, find-and-create, and launch restore (contract §1J, spec row 73).
- [x] GTK applies the model's actions and forwards typing from the list. Body typing to create shipped with the Phase 12 editor.

## Phase 12: App: editor pane

Shipped in v0.7.0 (2026-12-27).

- [x] GtkSourceView editor, Return-to-edit and typing-to-create wired to the search model.
- [x] 350 ms guarded autosave, per-note undo and caret/scroll memory,
      click-below behavior, word count with the 300 × 1024 character cap,
      and external-editor round trip.
- [x] Debounce and stale-write tests. README, spec, and patchnotes updated.

Phase-open re-diff: nvALT moved `69754e5..bceb771` (3.1.1).
The editor defers watcher reloads during IME composition
(`4eb0f7a`, `796c54d`). The modifier-hold word count and preview
popovers were dropped in favor of visible controls.

## Phase 13: App: Markdown editing I: highlighting + tasks

Shipped in v0.7.0 (2026-12-27).

- [x] GtkSourceView Markdown highlighting and themed highlight,
      CriticMarkup, and done spans. The editor stays plain past
      300 × 1024 characters and leaves unchanged tagged ranges alone.
- [x] Task toggle by key and click, continuation, empty checkbox exit,
      checkbox-aware Tab, and fence suppression. Headless transforms tested.
- [x] Spec and patchnotes updated. AppKit faux font attributes were
      dropped in favor of normal GTK font styles.

## Phase 14: App: Markdown editing II: lists, fences, pairs, reflinks

Shipped in v0.7.0 (2026-12-27).

- [x] List and quote continuation, numbering and marker cycling,
      bounded fence closing, indent/outdent, and auto-pairing.
- [x] Reference-link and footnote commands, completion based on the
      active buffer, paragraph movement, and structural selection.
      The nvALT note-switch fix (`fe64e5d`) informs completion.
- [x] Linux defaults for shipped editor commands, including F6/F7.
      Ctrl+Alt+Up/Down moves blocks, Ctrl+Alt+brackets changes heading
      level, and Ctrl+Shift+angle brackets changes quote depth.
      Ctrl+Alt+P is reserved for preview and upstream line-shift
      stays unbound. Headless goldens, spec, and patchnotes updated.

## Phase 15: App: preview pane

Shipped in v0.8.0 (2026-12-27).

- [x] Live WebKitGTK preview with 50 ms and 600 ms debounce, bounded
      Unicode slices around the caret for large notes, in-place
      content swapping, per-note anchor restoration, and source sync.
- [x] Offline KaTeX, Mermaid, and highlight.js. Clickable wiki links,
      literal ambiguous transclusions with candidate paths, XDG CSS
      themes, template slots, and standalone HTML export.
- [x] Spec and patchnotes updated. Marked integration remains a
      macOS-specific cut.

Phase-open re-diff: nvALT 3.1.1 (`bceb771`) ships Apex 1.1.62
(`44eeff7`) and light/dark theme fixes (`85fb22d`, `cdf1b4e`).
Commonplace keeps comrak and uses theme-specific local styles. The
WebKit page stays loaded for DOM swaps and restores an anchor
against the new source map.

## Phase 16: App: collections (notebooks)

Shipped in v0.8.0 (2026-12-27).

- [x] Folder switcher with separate active stores and watchers.
      Configure allowed extensions and the default extension per
      collection.
- [x] Nested notes display as relative paths, and slash titles
      create subfolders within the active collection.
- [x] Config round-trip, path isolation, and legacy flat scan verified.
      Spec, README, and patchnotes updated.

## Phase 16A: App: the typeset page

Shipped in v0.9.0 (2026-12-27). Added because the app should be design
and typography forward. The contract is spec "The page".

- [x] One bar, a list that reads as typeset rows, and the page and
      preview on one bundled face, measure, and palette, in light and
      dark.
- [x] The bugs found on the way, in the v0.9.0 patch notes.

---

## Phase 17: App: tags UI, bookmarks, row editing

Shipped in v0.10.0 (2026-12-27). The contract is spec "Commands on
notes".

- [x] The shelf and the tag line, tags on several notes at once, rename
      in the row with its backlinks shown first, and the Trash with
      undo.
- [x] Bookmarks and saved searches on number keys. On Linux Ctrl+0 (or
      F9) shows the shelf, Ctrl+1 to 9 open bookmarks, and Ctrl+Shift+0
      to 9 run saved searches. Upstream's Mac tables are in contract §1
      and §2, and the choice between them is in the ledger.

## Phase 18: App: URL scheme + deep linking + single instance

Shipped in v0.11.0 (2026-12-28). The contract is spec "One window" and
"Links from other programs" in the README; upstream's route table is in
delta §3 and its link rules in contract §3B.

- [x] `commonplace://` find, make, markdownify, and add-theme, the same
      shapes under `x-nvultra://`, and page import, pulled forward from
      Phase 21.
- [x] The desktop registers the scheme, and a second launch hands its
      link to the running window.

Phase-open re-diff: nvALT moved from 6a4c000 to bceb771 (3.1.1). Its
light and dark themes, line height, and backlinks in the window were
taken. The Note Graph window was cut.

## Phase 19: App: preferences + theming

Shipped in v0.11.0 (2026-12-28). The contract is spec "Preferences and
themes"; upstream's panes are in delta §4.

- [x] One typed `Prefs` value behind three pages: Page, Notes, and
      Writing. Upstream's hidden keys are config keys where they still
      make sense.
- [x] nvALT `.theme` files for the window, and CSS or a template for the
      preview.
- [x] "Linked from" under the page, and M2 (below).

## Phase 20: Hardening: sync-safety, perf, large notes

Shipped in v0.12.0 (2026-12-28).

- [x] Convergence and conflict-file tests interleave editor, CLI, and external writes without sidecar files (spec §3).
- [x] Large-note behavior covered end to end, 10k-note CI gates, and a native Wayland smoke pass at 1x and 2x. The fractional-scale check is in Phase 24.

## Phase 21: Importers

Shipped in v0.12.0 (2026-12-28).

- [x] One-way Simplenote archive import (formats §2), file import and drops, and HTML-to-Markdown import and paste (crosswalk §10).
- [x] The URL scheme covers browser automation (spec §4).

## Phase 22: Encryption

Gate recorded in v0.13.0 (2026-12-28).

- [x] Encryption deferred past 1.0. One age-encrypted file per note with keys in the desktop keyring is the candidate if the decision reopens (crates §4, spec §4).

## Phase 23: Packaging + release infrastructure

Shipped in v0.13.0 (2026-12-28).

- [x] Desktop file, metainfo, icons, and one install script for the archive and Flatpak (spec §8).
- [x] The tag workflow runs the checks and publishes the GitHub Release with the install archive.

## Phase 24: Parity audit + 1.0

Goal: the contract-is-the-promise release (the bindery 1.0
precedent).

Deliverables: the spec §5 parity table verified row-by-row against
the research corpus (a claim-verifier pass over every confirmed/
refuted row); doc-drift + release-audit fleet passes; the perf
gates re-run on real note collections; patchnotes + roadmap
reconciliation; 1.0 tagged only after all of it is green.
Post-1.0 the flag/verb surface is additive (spec §7).

- [ ] parity table verified row-by-row (claim-verifier dispatch)
- [ ] doc-drift + release-audit passes green
- [ ] perf gates re-run on real note collections
- [ ] a look on a 1.25x or 1.5x screen (from Phase 20)
- [ ] patchnotes + roadmap reconciliation (M3)
- [ ] 1.0 tagged + GitHub Release cut

---

## Documentation catch-up milestones

Documentation updates ride the commits that ship the code (AGENTS.md,
"Documentation surfaces"); there is no Unreleased holding pen and no
deferred docs sweep. These milestones exist only to catch what
slipped. Each is a full five-surface pass (README, AGENTS.md, spec,
patchnotes, roadmap) plus a `doc-drift-auditor` dispatch, and any
drift it finds is fixed in the same session.

- [x] **M1, fires at the end of Phase 9** (engine + CLI arc
      complete): all five surfaces re-read against the shipped
      engine and CLI verbs; spec §5 phase references re-checked;
      README's CLI usage section verified against the real verbs and
      exit codes.
- [x] **M2, fires at the end of Phase 19** (app arc complete): same
      pass over the GUI surface; README gains real screenshots and
      keyboard-flow docs; AGENTS.md's decisions and the ledger
      reconciled; every parity row touched by Phases 10-19
      re-verified.
- [ ] **M3 = Phase 24**: the 1.0 audit is the final catch-up;
      nothing ships 1.0 with a stale claim anywhere.

---

## Release batching (2026-11-17, decided with Brandon)

Phases land in version bumps by arc, the engine-arc precedent
(v0.2.0 = Phases 1-3) continued to 1.0. The batches are targets, not
promises: a phase may cross a batch boundary when dependency forces
it, and a release cuts when its arc is green, never by calendar.
Patch level (0.x.y) is reserved for within-arc fixes; the flag and
verb surface turns additive at 1.0 (spec §7). The milestone passes
ride the release that completes their arc: M1 ships with v0.5.0, M2
with v0.11.0, M3 is v1.0.0 itself. On 2026-12-27 Brandon split the
last three batches into five and added the design pass that leads them.

| Version | Phases | The story |
|---|---|---|
| v0.1.0 | 0 | the skeleton (catch-up tag, cut with v0.2.0) |
| v0.2.0 | 1-3 | the engine arc: read side, query language, the search machinery (shipped 2026-11-17) |
| v0.3.0 | 4-5 | notes become writable: upstream filename rules, atomic saves, external-change reconcile, then tags/metadata blocks and the link graph (shipped 2026-11-17) |
| v0.4.0 | 6-7 | render boundary + export core: comrak behind the core trait (the first sanctioned dependency, in a frontend crate), export verbs, round-trip proofs; the engine is feature-complete after this (shipped 2026-11-20) |
| v0.5.0 | 8-9 | the CLI arc: verbs, `--json` shapes, exit codes, config, saved searches, completions; the first runnable artifact; **M1 fires here** (shipped 2026-11-20) |
| v0.6.0 | 10-11 | the app rises: GTK4 window, live list over a watched folder, and the search-field state machine, the phase the project exists for (shipped 2026-11-20) |
| v0.7.0 | 12-14 | Editable pane, guarded autosave, and Markdown editing shortcuts (shipped 2026-12-27) |
| v0.8.0 | 15-16 | Live preview, offline rendering assets, and collections (shipped 2026-12-27) |
| v0.9.0 | 16A | the typeset page: a design pass over the window, list, editor, and preview, with the bugs it uncovered (shipped 2026-12-27) |
| v0.10.0 | 17 | tags UI, bookmarks, row editing, backlinks before a rename, the Trash (shipped 2026-12-27) |
| v0.11.0 | 18-19 | the URL scheme, page import, preferences + theming, "Linked from"; **M2 fires here** (shipped 2026-12-28) |
| v0.12.0 | 20-21 | hardening (sync-safety, perf gates into CI) + importers (shipped 2026-12-28) |
| v0.13.0 | 22-23 | the encryption gate answered (defer past 1.0) + packaging (desktop, metainfo, Flatpak, `release.yml`) (shipped 2026-12-28) |
| v0.13.1 | - | fixes from the audit of v0.10.0 (#10-#14, #17, #21-#23, #25) (shipped 2026-12-28) |
| v0.14.0 | - | CLI help, working zsh completion, build and CLI docs (#15, #18-#20) (shipped 2026-12-28) |
| v0.14.1 | - | Confirmed web imports from links and one-line note titles (#27, #33) (shipped 2026-12-29) |
| v0.14.2 | - | Store, metadata, title and tag matching, and settings fixes (#26, #28, #37, #38) (shipped 2026-12-29) |
| v0.14.3 | - | Preview, import, theme, and export hardening (#29, #31, #32, #40, #43, #49) (shipped 2026-12-29) |
| v0.14.4 | - | Trash recovery, collection settings, tag editing, and keyboard fixes (#30, #35, #39, #41, #44) (shipped 2026-12-29) |
| v0.14.5 | - | Input-method handling, empty-note formatting, and list saves (#34) (shipped 2026-12-29) |
| v0.14.6 | - | CLI option and diagnostic fixes, config and rename coverage, and documentation (#24, #36, #45, #46, #47, #48) (shipped 2026-12-29) |
| v0.14.7 | - | Window actions, collection switching, and file-watcher refactor (#50) (shipped 2026-12-29) |
| v0.15.0 | - | Read-only CLI link reports, option terminator, and verb-level short help (#42, #51) (shipped 2026-12-29) |
| v0.16.0 | - | Read-only draft review and keyboard navigation between search matches (#16, #52) (shipped 2026-12-29) |
| v1.0.0 | 24 | the parity audit and the contract-is-the-promise release; **M3** |

Two flow facts already settled by the engine arc: tags and GitHub
Releases exist since v0.2.0 (the v0.1.0 catch-up tag anchored at the
pre-engine commit), so Phase 23's checklist item is about the install
tree, not the release mechanics; and every release follows the house
flow (docs carried per phase, doc-drift + release-auditor before the
cut, verbatim tag messages).

---

## Decision ledger (running)

| Decision | Phase | Status |
|---|---|---|
| Sync scope: files-first, no cloud; Simplenote importer only | 21 | decided 2026-11-17 with Brandon (spec §4) |
| Tag matching: nvALT prefix default, strict flag | 2 | decided (roadmap) |
| Diacritic folding: on | 2 | decided (roadmap) |
| Trash: `trash` crate in the app crate, engine keeps a delete boundary | 4 | The engine uses an injected sink. The app shipped freedesktop Trash in v0.10.0 and added the Flatpak portal path in v0.14.4 (crates §3). |
| Link rewriting on rename | 4, 5 | Shipped in v0.3.0. v0.6.4 (2026-12-27) limits rewrites to links with a unique old and new target. Ambiguous transclusions stay literal. (#9) |
| `Title:` metadata overrides displayed title, first line is filename source | 5 | decided (2026-11-17, confirmed in spec row 53; the fallback is the row-3 rule, which for a metadata-titled note yields nvALT's literal `Title: Foo`, pinned as the compatibility fixture per formats §1.7) |
| Renderer: comrak behind core trait (1.0.0 on 2026-11-17) | 6 | decided (2026-11-20, crates §1: pinned `=1.0.0`, MSRV 1.89 inside stable CI; alternatives recorded: pulldown-cmark 0.13.6, libMultiMarkdown FFI). Wikilinks un-parsed by the renderer so needs-wiki detection fires (Apex parity); math dollars on. The CLI renderer shipped with export in v0.4.0. The app added preview in Phase 15 with raw HTML scrubbed. |
| List widget: GtkListView + SingleSelection, MultiSelection since v0.10.0 (house §Q3; no ColumnView anywhere in house) | 10 | decided (roadmap, house evidence) |
| File watching: notify 8.x + debouncer-full in app crate, reconcile keys on path + re-stat | 10 | decided (2026-11-20, crates §2: notify 8.2.2, not the 9.0 rc; debouncer-full 0.7 merges Create+Rename atomic saves; v8's single pending From can mispair interleaved renames and the Phase 4 reconcile absorbs that, reconcile stays the truth) |
| vir-gtk dependency shape: git dep on main, Cargo.lock pins the revision | 10 | decided (2026-11-20: vir-gtk is unpublished, its README pins this consumption model itself: "consumers track main while their Cargo.lock pins the exact revision"; upgrades are explicit cargo update -p vir-gtk events) |
| Autosave: on, debounced 350 ms | 12 | Shipped in v0.7.0. Save against the editor snapshot and keep a draft when the file changes externally. |
| Highlighting: sourceview engine + Quire-style guarded passes, cap enforced before pass | 13 | Replaced in v0.9.0 by our own scanner and tags, because the page needs hanging marks and headings the language engine cannot express. The cap stays. |
| Paragraph-move: bind Ctrl-Cmd (ALT) AND Ctrl-Opt (ULTRA alias); headings: nvUltra's ungated Opt-Cmd-]/[ | 14 | decided (contract §4C) |
| Keyboard translation: mac ⌘→Ctrl, ⌥→Alt, ⌃⌘X→Ctrl+Alt+X; collision pass (preview → Ctrl+Alt+P; paragraph-move convergence; line-shift unbound) | 14 | Shipped for editor commands in v0.7.0. Ctrl+Alt+P opens the preview since v0.8.0. |
| Text-index units: `char`s in-engine (caps and slices in chars, not bytes or UTF-16 units); bytes only at disk/comrak boundaries | 1 | decided (Phase 1 confirms: the title cap and its space window count chars, `note::NoteTitle`) |
| Window event handling | 11 | The window applies `field::Action` for search, receives `shelf::Ask` from the picker, and handles `watch::FolderMoved` from the watcher (crosswalk §4). |
| Concurrent local writes: advisory directory locking for CLI append, atomic no-replace publication for create | 4, 8 | decided in v0.6.3 (#4), widened in v0.12.0: every save takes the lock for its directory and verifies what it swapped out, and appends retry. The folder stays free of lockfiles. |
| Write coalescing for the Windows port | 4 | Keep `WriteCoalescer` and `CoalesceFire` for the Windows port's 2.7 s debounce and 15 s cadence (crosswalk §10). Linux uses the 350 ms policy in Phase 12. The CLI writes synchronously. |
| Undo contracts: undo dirties the file; group nesting during undo; per-note stacks with stored closures | 12 | decided (crosswalk §9, upstream behavior) |
| Modifier-hold popovers | 12 | Dropped in v0.7.0. Word count has a visible display and a keyboard toggle. |
| GlobalPrefs fan-out: typed setting-key subscriptions with excludingSender echo suppression | 19 | replaced in v0.11.0: one typed `Prefs` value is compared with the last one and the window redresses once, so there is no echo to suppress |
| Settings writes: whole file vs changed keys | 19 | decided in v0.11.0: changed keys over the current file, so the CLI, a hand edit, and the app do not undo each other |
| Theme colors that cannot be read | 19 | decided in v0.11.0: moved toward the text color until they meet 4.5:1 (7:1 for text) |
| Debug pane, spell check, list font | 19 | dropped in v0.11.0: the journal has the messages, libspelling would be a new dependency, and rows are set to fit |
| Note Graph window (nvALT 3.1) | 19 | cut in v0.11.0: "Linked from" answers the question on the page |
| Preview updates | 15 | v0.8.0 keeps the WebKit page loaded and replaces its content with source-anchor restoration. |
| Preview math: KaTeX or MathJax | 15 | v0.8.0 bundles KaTeX and its fonts for offline use. |
| Cmd-[0-9] namespace: bookmarks [ALT]; saved searches take Shift-Cmd-[0-9] [CP] | 17 | decided 2026-12-27 with Brandon: Ctrl+1 to 9 opens bookmarks, Ctrl+Shift+0 to 9 runs saved searches |
| Cmd-click create dedup: bind-or-refuse (upstream duplicates) | 18 | decided 2026-12-27 with Brandon: a link opens the note that exists and creates only when there is none |
| HTML→Markdown: dom_smoothie + htmd (app crate side) | 21 | decided 2026-12-27 with Brandon: `dom_smoothie` 0.20 + `htmd` 0.8, with `serde_json` for the Simplenote archive |
| Zip reading for the Simplenote archive | 21 | decided in v0.12.0: one file is found by hand and inflated by GIO, so no zip crate |
| Styled paste (upstream preference) | 21 | decided in v0.12.0: Ctrl+V is always text, Ctrl+Shift+V writes Markdown |
| Encryption | 22 | decided 2026-12-27 with Brandon: deferred past 1.0 (age + keyring named if reopened) |
| Config parsing: hand-written TOML subset in core, no serde | 8 | decided (crosswalk §11, dependency-free contract) |
| Global activation hotkey: XDG GlobalShortcuts portal vs drop | 19 | decided 2026-12-27 with Brandon: dropped; the desktop binds a key to the launcher and the running window comes forward |
| Faux bold/italic (NSStrokeWidth/NSObliqueness): synthesized Pango tag vs drop to CSS class | 13 | decided in v0.9.0: neither; the bundled face has real bold and italic |
| Page typeface | 16A | decided 2026-12-27 with Brandon: Source Serif 4 (SIL OFL), bundled, for the page, the preview, and note titles |
| Editor caret | 19 | The app theme sets the editor's CSS `caret-color` through the palette in `assets/app.css`. |
| CLI exit taxonomy reading: 0 success incl. empty reports; 1 trouble (runtime failures + failed resolutions where a target was required); 2 usage. Data rows are not findings (the house "findings" leg is for verdict verbs; the pinned surface has none, so `list` on a full folder exits 0) | 8 | decided (2026-11-20, spec §6) |
| `--sort` sets ascending intent (the upstream reversed default applies only to the unnamed column); `--reverse` flips either | 8 | decided (2026-11-20) |
| Unset saved-search slot: usage error, not the empty query (empty would print every note; nvUltra's empty hotkey slot does nothing) | 9 | decided (2026-11-20) |
| Flags come after the verb (`commonplace-cli list --dir X`); pre-verb flags stay reserved so the parser never guesses verb-vs-flag | 8 | decided (2026-11-20, README documents it) |
