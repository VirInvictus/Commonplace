<img src="logo.svg" width="96" alt="">

# Commonplace

**Search-becomes-creation notes for Linux.** Commonplace is a local-first, native GTK4 note-taking app inspired by Notational Velocity, nvALT and nvUltra. Find or create notes from one field, edit and preview Markdown, organize through tags and collections, and follow wiki links between ordinary files. A companion CLI supports search, capture, export and link analysis for scripts and other applications. Your notes stay in your own folder.

This is an ode to the bloggers: to the ones who kept commonplace books
before weblogs had a name, and to the ones who turned them into feeds.
Notational Velocity (Zachary Schneirov) was the tool a generation of
bloggers kept open all day. nvALT (Brett Terpstra) kept it alive and
grew it. nvUltra (Brett Terpstra and Fletcher Penney) carries the line
forward on the Mac. Commonplace carries it to Linux.

![A search for "heading" with its matches marked in the list and on the page](data/screenshots/dark.png)

## Status

The app and the CLI both run. The app has
the search field, a typeset editor, live preview, collections, tags,
bookmarks, links from other programs, importers, themes, and
preferences. The 1.0 milestone follows an audit against the
upstream apps. `spec.md` holds the behavior contract and `roadmap.md` the
plan.

## What it does

- One search field that finds notes as you type and creates them when
  nothing matches: the NV model, exactly.
- A page worth reading. Notes are set in Source Serif 4 on a centered
  column, with heading marks in the margin and wrapped list items
  aligned. Markdown stays visible and steps back. Light and dark
  follow the desktop, and the face, size, and colors are yours to
  change.
- Notes are plain files (`.txt`, `.md`) in a folder you own. The index
  is derived and rebuildable; delete it and nothing is lost.
- A CLI (`commonplace-cli`) with a machine surface, because the engine
  is GUI-free and testable headless.
- A GTK4 app (plain GTK4, no libadwaita) in the Kanagawa palettes,
  keyboard-first like the original. The editor writes directly
  to plain-text notes.
- Preview and export for Markdown/MultiMarkdown, in the nvALT/nvUltra
  tradition. The desktop preview supports offline math, diagrams,
  and code highlighting.
- `commonplace://` links that find a note, make one, or save a web
  page as Markdown.

Feature-level parity targets (NV core, nvALT, nvUltra) are pinned in
`spec.md` with the research citations behind them.

## The upstream line

- [Notational Velocity](https://github.com/scrod/nv): Zachary
  Schneirov's original (GPLv3 since 2011).
- [nvALT](https://github.com/ttscoff/nv): Brett Terpstra's fork
  (BSD-3; the primary port base).
- [nvUltra](https://nvultra.com): Terpstra + Fletcher Penney's
  closed-source successor; our parity target reads its public docs
  only.

Commonplace is not affiliated with or endorsed by any of them. The
names Notational Velocity, nvALT, and nvUltra belong to their authors.

## Installing

**From source.** The app needs GTK 4.14 or newer, GtkSourceView 5,
WebKitGTK 6.0, and Fontconfig, with their development packages. Rust
1.92 is the oldest version it has been built with.

```sh
# Fedora
sudo dnf install gcc pkgconf-pkg-config gtk4-devel \
  gtksourceview5-devel webkitgtk6.0-devel fontconfig-devel

# Ubuntu 24.04 and newer
sudo apt install build-essential pkg-config libgtk-4-dev \
  libgtksourceview-5-dev libwebkitgtk-6.0-dev libfontconfig-dev
```

Then, in a clone of this repository:

```sh
cargo build --release
scripts/install.sh ~/.local
update-desktop-database ~/.local/share/applications
```

That installs the app, `commonplace-cli` with its shell completions,
the icon, and the desktop file, which also registers the links
described below. `~/.local/bin` has to be on your `PATH`.

The CLI needs only Rust and a C compiler:

```sh
cargo build --release -p commonplace-cli
target/release/commonplace-cli --help
```

To try the app without touching your notes or settings, give it a
settings file and a folder of its own. Close a running Commonplace
first, since a second start only brings its window forward.

```sh
export COMMONPLACE_CONFIG=/tmp/commonplace-try.toml
mkdir -p /tmp/commonplace-try
cargo run -p commonplace-cli -- config --set notes_dir /tmp/commonplace-try
cargo run -p commonplace
```

**From a release.** Each [release](https://github.com/VirInvictus/Commonplace/releases)
since v0.13.0 has the same files as an archive for x86-64, built on
Fedora 44:

```sh
sudo tar --zstd -xf commonplace-v*-x86_64.tar.zst -C /
```

**As a Flatpak.** The manifest builds offline once its sources are
fetched:

```sh
flatpak-builder --user --install --force-clean build-dir \
  data/io.github.virinvictus.Commonplace.yml
```

The Flatpak can read your home folder, because notes are ordinary
files wherever you keep them. It keeps its own settings and themes
under `~/.var/app/io.github.virinvictus.Commonplace`, and the desktop
asks which program to use when you open a note elsewhere. Its CLI is
`flatpak run --command=commonplace-cli io.github.virinvictus.Commonplace`.

To work on it, use `cargo build` and `cargo test`. The engine crate
has no dependencies and tests headless, and the preview scripts and
page fonts are part of the app.

## Finding

The first start offers to make `~/Documents/Notes` or to use a folder
you have.

Type in the field. Matching words are marked in the list and on the
page, and the excerpt under each title moves to the match. When your
text begins a title, the rest of the title fills in. The note beside
the field shows what Return will do: edit the match or create a note.
Up and Down move through the list, and Escape starts over.
If the open page has matches and all are off-screen, Commonplace
shows the first one. Use F3 and Shift+F3 to jump to the next or
previous match. The page keeps its saved caret and scroll position
when you open it without a search.

The count and sort order sit above the list. Dates start with the
newest and titles with A. Ctrl+? lists the keyboard shortcuts.

## Editing

Press Return on a search result to edit it. Return on an unmatched
title creates a note. Ctrl+L returns to search. Edits save after a
short pause. If a file changed on disk, the editor keeps the draft.
Choose **Review draft** to see the disk file and your draft side
by side. **Refresh disk** reads the latest version and reports a
missing or unreadable file. **Save draft as a copy** remains available
after closing the review.

Use Ctrl+Z and Ctrl+Shift+Z for undo and redo. Undo history belongs to
each note during the session. Use Ctrl+Alt+T or click the checkbox to
toggle a task. Ctrl+Alt+L cycles list markers. F6 and F7 insert or jump
between reference links and footnotes. Ctrl+Shift+K toggles the word
count. Highlighting and word count pause past 300 × 1024 characters.

Ctrl+Shift+E opens the note in another editor: the command from
Preferences, or `$EDITOR`. If neither is set, choose a program. Commonplace reloads edits made by the external
editor when the note is clean.

Ctrl+click a `[[link]]`, or press Ctrl+Return inside it, to open the
note it names. Alt+Left goes back. If no note has that title, it goes
to the field and Return creates it. The line under the page names the
notes that link to the open one.

## Organizing

Select several notes with Shift or Ctrl held. These commands work on
the selection, and a right-click on a note lists them.

- **Tags** sit under the page. Ctrl+Shift+T adds one: Tab takes the
  suggestion, Return or a comma keeps what you typed. They are saved
  as a `Tags:` line at the top of the note. `#tags` in the text count
  too, and removing one there drops only its `#`.
- **Rename** with Ctrl+R or F2, in the note's row. Quote tags that
  contain commas. Links in other notes follow, and you see which ones
  before anything changes.
- **Move to the Trash** with Delete in the list or Ctrl+Shift+Backspace
  anywhere. **Undo** puts available notes back. If a note's original
  path is occupied, clear that path and use **Undo** again.

F9 shows the shelf, with bookmarks, saved searches, and all tags.
Ctrl+Shift+D bookmarks the open note with the search that found it, and
Ctrl+1 to 9 opens a bookmark. A search saved from the shelf runs with
Ctrl+Shift and its number, or with `commonplace-cli search --saved N`.
Click a tag to list its notes, or Ctrl+click to add it to the search.
A note created from a tag search gets that tag.

## Bringing notes in

**Import notes** in the menu (Ctrl+Shift+I) copies files into the
folder. Dropping them on the list does the same.

- **Simplenote**: the export `.zip`, or the `notes.json` inside it.
  Text, tags, and dates are kept, Markdown notes become `.md`, and
  pinned notes become bookmarks. Notes in Simplenote's trash stay
  behind.
- **Text and Markdown** files are copied as they are.
- **HTML** files become Markdown.

A note whose text is already in the folder is skipped, so importing the
same archive twice is harmless.

Ctrl+Shift+V pastes formatted text as Markdown, and Ctrl+V pastes the
plain text. Drop a file on the page to link it: a note becomes a
`[[link]]`, and a picture is copied beside the note and shown in the
preview. To save a web page, see [Links from other
programs](#links-from-other-programs).

## Preview and collections

Ctrl+Alt+P toggles the live preview. Double-click a rendered block to
scroll to its source. **Save as HTML** in the menu exports the whole note, including
from the sliced preview of a large note, with its fonts inside the
file. Ambiguous transclusions stay
literal and list their candidate paths. Pictures from the notes folder
show in the preview and are kept inside saved HTML. Pictures on the
web are not fetched.

![The editor and the live preview side by side in the light palette](data/screenshots/light.png)

The menu at the left of the bar switches between folders. **Add a
folder** adds a collection and **Folder settings** chooses allowed extensions and
the default for new notes. Enter a title such as `Research/Entry` to
create `Entry` in the `Research` subfolder. Each collection searches
its own folder. The CLI continues to use `notes_dir` or its per-call
`--dir` override.

## Preferences and themes

Ctrl+comma opens Preferences. Every change shows at once.

- **Page** has the colors and the type: light, dark, or the desktop's
  choice, a theme for each, the face, size, line height, and the
  number of letters in a line. The preview uses the same settings.
- **Notes** has the main folder, title completion, whole-name tag
  matching, what Return does in the list, and whether saved web pages
  keep only the article. The other editor's command appears here on
  native installs. In Flatpak, the desktop chooses the editor.
- **Writing** has paired brackets, list continuation, indentation, and
  which marks the bold, slant, and list keys type.

![The same window in nvALT's Paper theme](data/screenshots/paper.png)

Themes are nvALT `.theme` files (JSON). Import one in Preferences, from
a file or a web address, or put it in `~/.local/share/commonplace/themes`. The window takes its
colors from the theme's page, and an open window follows edits to the
file. Colors that would be hard to read on the theme's background are
adjusted. A theme can define light, dark, or both. Font sizes in a
theme are ignored, since those are settings.

The preview also takes a stylesheet or an HTML template of its own, at
the end of the Page settings. They live in
`~/.local/share/commonplace/preview-themes`. CSS can target
`#wrapper`. A template inserts the note at `{%content%}` and can use
`{%title%}` and `{%style%}`.

Settings are plain keys in the config file described below. Only
choices that differ from the defaults are written.

## Links from other programs

Commonplace answers `commonplace://` links, and `x-nvultra://` links
in the same shape. `nvalt://` and `nv://` links also work when passed
on the command line. A link opens in the window that is already
running.

| Link | What it does |
|---|---|
| `commonplace://find/black%20holes` | Open the note with this title, or search for the words |
| `commonplace://make?title=A&txt=B&tags=x,y` | Create a note. `html=` takes HTML instead of `txt=` |
| `commonplace://make?url=https%3A%2F%2F...` | Ask before saving a public web page as a Markdown note |
| `commonplace://markdownify?url=...&readability=0` | The same. `readability=0` keeps the whole page, and `1` only the article |
| `commonplace://add-theme?url=...` | Add a `.theme` file, or a `.css` file for the preview, after asking |

**Copy link** in a note's menu copies its `find` link. **Save a web
page** (Ctrl+Shift+U) asks for an address and starts with the one on
the clipboard. Use it to enter an address on your local network. Page
imports opened from links contact public addresses directly, and the
note credits the final address after any redirects. Titles supplied by
note creation links use one line and can name a relative subfolder.

The desktop hands these links over once Commonplace is
[installed](#installing).

There is no global hotkey. Bind a key to `commonplace` in the desktop
instead: a second launch brings the running window forward.

## CLI

`commonplace-cli` is the scriptable half. The verb comes first, flags
after the verb name. Exit codes: 0 success (empty results included),
1 trouble (runtime failures, failed resolutions), 2 usage.
`commonplace-cli --help` lists the verbs. Use `--help` or `-h` after a
verb or scheme action for its own help. Help works offline without a
notes folder. Use `--` before a query or title that begins with a flag,
as in `commonplace-cli search -- --help`.

```sh
# One field, one query; the empty query lists everything.
commonplace-cli search "alpha beta"
commonplace-cli search --saved 1                  # a config hotkey slot
commonplace-cli list --sort title
commonplace-cli open "alpha"                      # path of the note
commonplace-cli new "Fresh Note" --body "first line" --tags draft,desk
commonplace-cli append "fresh" --text "more"
commonplace-cli cat "alpha"
commonplace-cli render "alpha"                    # Markdown -> HTML
commonplace-cli tags
commonplace-cli links --orphans
commonplace-cli links --to "Fresh Note"
commonplace-cli export --format html --out ~/exports
commonplace-cli config --set notes_dir ~/Documents/Notes
commonplace-cli config --get notes_dir
commonplace-cli completions zsh                   # bash | zsh | fish

# A per-call notes-folder override rides the verb it belongs to:
commonplace-cli search --dir ~/other-notes "alpha"
```

`search`, `list`, and `export` look through whole notes. `open`, `cat`,
`render`, and `append` act on one note and take the beginning of its
title, in any case. A word from the text finds nothing there:

```sh
mkdir -p notes
commonplace-cli new --dir notes "First Draft" --body "about alpha"
commonplace-cli search --dir notes alpha   # First Draft	First Draft.md
commonplace-cli open --dir notes fir       # notes/First Draft.md
commonplace-cli open --dir notes alpha     # no note matches, exit code 1
```

Paths from `open`, `new`, and `append --json` begin with the notes
folder as it was given, so a relative `--dir` gives a relative path.
`search`, `list`, and `links` print paths inside the notes folder.

Use `links` to find broken and ambiguous wiki links and transclusions.
Choose `--broken` or `--ambiguous` for one of those reports, or
`--orphans` for notes that no other note definitely links to.
`--to TITLE` includes possible backlinks, `--from TITLE` shows outgoing
references, and `--mentions TITLE` finds the title in text outside
wiki links and transclusions. Give the exact title or filename stem
when choosing a note. Inspect a report with `--json` for scripts.

Every verb takes `--json` and prints exactly one envelope
(`{"verb":...,"ok":true,...}`) on success. Errors go to stderr.
The payload fields are defined in [the CLI contract](spec.md#6-machine-surfaces).

`new` takes `--body` and `append` takes `--text`. Either can read
content from `--stdin`. To pass a value that starts with `--`, use
`--body=--json` or `--text=--json`. For a config value with a leading
`--`, use `config --set KEY -- VALUE`.

The app and the CLI can write to the same folder at once. Saves take
turns, a save never replaces text it has not seen, and an append that
finds the note changed starts over on the new text. New notes that
would get the same filename get different ones.

If Syncthing sets aside a conflicting version of a note, it appears in
the list marked *conflict*. Links go on meaning the original. Merge
what you want to keep, then delete the copy.

`render` and HTML export expand `{{Title}}` when a single note has
that display title and no other note shares the name as a filename
stem. Matching uses the same case and accent folding as search.
Missing or ambiguous references stay visible as `{{Title}}`.

Config lives at `~/.config/commonplace/config.toml` (override the path
with `COMMONPLACE_CONFIG`; override the folder per call with `--dir`):

```toml
notes_dir = "~/Documents/Notes"

[saved_searches]
"1" = "project alpha"
"2" = "#reading"
```

The default notes folder is `~/Documents/Notes`. Saved searches use
the nvUltra hotkey slots (`0`-`9`) and are shared with the app. The
app writes only the keys it changed, so an edit made elsewhere while
it runs is kept.

## Reporting issues

Use the [issue tracker](https://github.com/VirInvictus/Commonplace/issues) for reproducible defects. Include the project version, relevant environment details and reproduction steps; remove credentials and private data from logs or examples.

## On the site

The [Commonplace entry](https://virinvictus.github.io/codex/commonplace/) in the Vir Invictus software catalogue.

## License

The bundled Source Serif 4 is Adobe's, under the
[SIL Open Font License](crates/commonplace/assets/fonts/SourceSerif4-LICENSE.md).
The offline preview bundles [KaTeX](crates/commonplace/assets/preview/LICENSE-KaTeX)
and [Mermaid](crates/commonplace/assets/preview/LICENSE-Mermaid) under the MIT
license, and [highlight.js](crates/commonplace/assets/preview/LICENSE-highlight)
under the BSD 3-Clause license.

GPL-3.0. See `LICENSE`. The choice is forced by the upstream trees the
port consults: `scrod/nv` master is GPLv3 (relicensed 2011), and the
nvALT tree, which forked from it before the relicensing, is BSD-3.
GPL-3.0 is the safe umbrella for a port that consults both.
