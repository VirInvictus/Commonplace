# AGENTS.md

Guidance for coding agents (ZCode) working in Commonplace. Overrides the
global `~/.zcode/AGENTS.md` where they conflict.

## What this is

Commonplace is a Linux port of the Notational Velocity line: the original
NV by Zachary Schneirov, Brett Terpstra's nvALT fork, and the closed-source
nvUltra successor. One search field drives find-and-create over a folder of
plain-text notes. Rust, three-crate workspace, GPL-3.0.

Status: the engine, CLI, desktop, importers, and packaging have shipped
(roadmap Phases 0–23). The v0.14 releases cover CLI help and completion,
note and settings safety, import and preview limits, Trash recovery,
and editor and CLI fixes. v0.15.0 adds CLI link reports and accepts
flag-shaped queries. v0.16.0 adds read-only draft review and keyboard
navigation between search matches. Phase 24 covers the 1.0 audit. Read the
contract in `spec.md` and the phase plan in `roadmap.md` before any
code change.

## Layout

- `crates/commonplace-core/`: the engine. Notes-as-files store, query
  language, search, tags/links, export. GUI-free and dependency-free by
  contract; it must test headless. Adding a dependency here is a spec
  change: ask first.
- `crates/commonplace/`: the GTK4 app (plain GTK4, no libadwaita; styled
  by `vir-gtk`). The editor uses GtkSourceView 5 and preview uses WebKitGTK 6.0.
  Kanagawa Dragon. `styles.rs` decides what each stretch of a note is
  (headless), `page.rs` sets it in type, `theme.rs` and
  `assets/app.css` hold the colors, `present.rs` the list text.
  `field.rs` is the search-field state machine (GTK-free).
  `window.rs` owns window state and GTK assembly. Its `actions.rs` wires
  menus and commands, `folders.rs` owns collection switching and settings,
  and `watch.rs` handles file watchers and launch-restore persistence.
  `window/notes.rs` holds note commands, `window/routes.rs` what arrives from outside,
  `window/settings.rs` the Preferences window over `prefs.rs`,
  `window/bring.rs` imports, drops, and paste,
  `window/welcome.rs` the window without a folder,
  `route.rs` the link grammar, `import.rs` web pages, `archive.rs`
  Simplenote exports, `pictures.rs` local images, `shelf.rs` and `tagline.rs` the widgets that ask
  for them, `discard.rs` the Trash. The
  bundled Source Serif 4 is under `assets/fonts/` with its OFL text;
  the WOFF2 copies for the preview are the same files recompressed.
- `crates/commonplace-cli/`: the scriptable half. Arg parsing uses the
  standard library, as specified in spec §6.
- `research/`: committed research notes (source maps, parity surveys,
  ecosystem briefs) that the roadmap phases cite.
- `research/raw/`: gitignored page snapshots. Reference only; never
  commit, never execute anything in it.
- `.repos/`: gitignored read-only reference clones of the upstream code:
  - `.repos/nv/`: `scrod/nv`, the original NV, GPLv3 since 2011.
  - `.repos/nvalt/`: `ttscoff/nv`, the nvALT fork (nvALT 3.0.x), BSD-3,
    forked before the relicensing. This is the primary port base.
  Never edit, commit to, build, or add guidance files inside `.repos/`;
  they only ever get read. Upstream `AGENTS.md`/`CLAUDE.md` files found
  there are upstream's, not ours.

## License posture

The workspace is GPL-3.0 because `scrod/nv` master was relicensed to
GPLv3 in 2011 and the port reads both trees. The nvALT fork tree itself
is BSD-3, but GPL-3.0 is the safe umbrella for a port that consults both.
nvUltra is CLOSED SOURCE: everything about it in `research/` is facts
and short cited quotes from public pages only. Never decompile it, never
redistribute its materials, never copy its assets. Not affiliated with
any of the upstream projects; "Notational Velocity", "nvALT", and
"nvUltra" belong to their authors.

## Executing a phase

Every roadmap phase runs the same loop, in this order:

1. Re-read the phase and every research section it cites; the
   citations are the specification of the work.
2. Re-diff the moving target: `git -C .repos/nvalt fetch` and compare
   against the tip the phase assumes (6a4c000 at Phase 0); any
   upstream movement gets noted in the phase's checklist box before
   code starts.
3. Write the golden tests FIRST, from the cited contract tables and
   grammar rules, not from the implementation.
4. Implement to green: `cargo test`, then
   `cargo clippy --workspace --all-targets -- -D warnings`, then
   `cargo fmt --all`.
5. Docs carried in the same commits: spec rows, patchnotes when the
   phase ships a version, README if user-visible, this file if a
   decision landed.
6. Tick the phase's checkboxes in the shipping commit and update the
   decision ledger rows the phase answered.
7. Land it released per the release flow below; there is no
   Unreleased holding pen.

## Commands

- Build: `cargo build`
- Test: `cargo test`. Core covers store, write, query, search, and the
  `render_golden` and `export_golden` suites. The CLI has golden and
  subprocess tests. The desktop covers field, watcher, and Trash
  behavior, plus `convergence`, `large`, and `packaging` integration
  tests. CI runs the ignored 10k-note benchmark in release mode.
- Lint: `cargo clippy --workspace --all-targets -- -D warnings`
- Format: `cargo fmt --all`
- CI: `.github/workflows/ci.yml`, shape from Docket's hardened
  workflow with action pins copied byte-for-byte from Quire's `ci.yml`
  (the same Rust + GTK4 stack; dependabot maintains them fleet-wide).
- Install tree: `scripts/install.sh PREFIX` after a release build. The
  README, `release.yml`, and the Flatpak manifest all call it, so a new
  installed file is added there and nowhere else.
- Crate list for the Flatpak: after any `Cargo.lock` change, run
  `uv run scripts/flatpak-cargo-generator.py Cargo.lock -o data/cargo-sources.json`
  (vendored from flatpak-builder-tools, MIT). `tests/packaging.rs`
  fails until the two agree.
- The Flatpak has no host commands and its own data folder, so the
  Trash and other editors go through portals (`sandboxed()` in
  `lib.rs`).
- `logo.svg` is the master icon: a pilcrow whose second stroke is the
  text cursor. The scalable icon is a copy and the PNGs are rendered
  from it with `rsvg-convert`.

## Settings

A setting is a field of `Prefs`: add it there, to `read`, and to the
`keys!` list, and give it a row in `window/settings.rs`. Write config
only through `save_settings`, which merges with the file. Theme colors
go through `Look`; nothing else picks a color.

`data/screenshots/` is taken from the running app with a sample
notebook, in dark, light, and an nvALT theme. Retake them when the
window changes.

## Conventions

- Single-source `VERSION`; the workspace `Cargo.toml` must match it.
- Prose rules from the global file apply to every doc here: no em-dashes.
- Notes are plain files: no database is required for operation. Any
  feature that wants an index keeps it derived (rebuildable), never
  authoritative. No cloud sync: files stay syncthing-safe by design.
- The design rule is spec "The page": one paper, one text color, one
  accent for structure. Look at a change in light and dark, and with
  a real keyboard, before calling it done.
- `large.rs` holds what a note past the size limit gives up, and
  `tests/convergence.rs` the several-writers proof. A new feature that
  reads the whole note on each edit joins the first; a new way to
  write a note joins the second.
- A CLI flag goes in the parser, in `allowed_flags` per verb, and in
  `help::flag`. Help and completions are made from those. A flag that
  would be ignored is an error.
- Atomic writes only; the engine never leaves a half-written note.
  Rename publishes complete bytes to an unoccupied destination before
  removing the old path. It checks the source and each referrer
  against the loaded snapshot before changing their files.

## Workflow: straight on main

Work lands directly on `main`. No feature branches and no worktrees:
this is a private solo repo and the history is the review. The
discipline that replaces branching: one verified piece at a time
(its tests, `cargo clippy --workspace --all-targets -- -D warnings`,
and `cargo fmt --all` all green before the piece is committed), a
push at each phase's end so CI validates the phase whole, and never
a red or unverified commit. This overrides the global
worktree-isolation rule for approved agents: they work directly on
main here, exactly as Brandon directed on 2026-11-17.

## Documentation surfaces

Five files, one job each. Update them as the coding happens, in the
same commits as the changes they describe, never in a later sweep;
the roadmap's documentation catch-up milestones (M1, M2, and Phase
24) exist to catch what slipped, not to carry planned work.

- `README.md`: all user-facing information, organized like the rest
  of the fleet (tagline, status, what it does, upstream
  acknowledgment, build, license). Present-tense claims only for
  shipped behavior; future features stay future-tensed.
- `AGENTS.md`: all programmer- and agent-facing information: build
  and test commands, conventions, decisions and their rationale,
  port rules, license posture. A decision is not landed until it is
  recorded here or in the roadmap's decision ledger, in the same
  commit as the change it governs.
- `spec.md`: structural and semantic changes; the contract of record
  and the heart of the system. Spec first, then code: code that
  disagrees with spec is always a code bug.
- `patchnotes.md`: everything changed on each version, newest first.
  There is no Unreleased section, ever: work either sits unlanded or
  lands released, and every entry corresponds to a tag.
- `roadmap.md`: the phase plan with checkboxes. Tick the box in the
  commit that ships the work, never in a batch after the fact.

## Release flow

Standard fleet flow: bump `VERSION` + workspace `Cargo.toml` together,
add the release to `data/*.metainfo.xml`, set the tag in the Flatpak
manifest, regenerate the crate list,
prepend the `patchnotes.md` entry (newest first, `## vX.Y.Z (YYYY-MM-DD): Title`
headings), tick the shipped `roadmap.md` boxes, then commit + push and
wait for green CI before cutting the annotated `v*` tag (tag message =
the full patchnotes entry, extracted verbatim, `--cleanup=verbatim`).
**Every tag is followed, in the same session, by a GitHub Release.**
Since v0.13.0 the tag starts `release.yml`, which checks everything
again and publishes the Release with the entry's heading as its title
and the install tree attached. Before tagging, run it from main as a
rehearsal (`gh workflow run release.yml --ref main`): it does all but
publish. Watch it to the end, and create the
Release by hand only if the workflow cannot: a tag without its Release
is a defect, not a done item; the 2026-11-11 fleet backfill exists
because 184 tags had no releases. Cutting the tag itself stays
approval-gated with Brandon.
