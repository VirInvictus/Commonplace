//! The folder under several hands at once: the app's store behind its
//! watcher, the CLI, and programs that know nothing of either. When
//! the writing stops, everyone agrees and nothing reported as written
//! is missing (spec invariants 3 and 4).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use commonplace_app::watch;
use commonplace_cli::args;
use commonplace_cli::verbs::{Env, Exit, run_in};
use commonplace_core::links::{LinkTarget, LinkTargets};
use commonplace_core::store::{Store, load_folder};

struct Folder(PathBuf);

impl Folder {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "commonplace-converge-{tag}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(path.join("notes")).unwrap();
        fs::write(
            path.join("config.toml"),
            format!("notes_dir = \"{}\"\n", path.join("notes").display()),
        )
        .unwrap();
        Self(path)
    }

    fn notes(&self) -> PathBuf {
        self.0.join("notes")
    }

    fn cli(&self, argv: &[&str]) -> Exit {
        let argv: Vec<String> = argv.iter().map(|arg| (*arg).to_owned()).collect();
        let env = Env {
            config_path: self.0.join("config.toml"),
            home: self.0.clone(),
        };
        run_in(&env, &args::parse(&argv).unwrap()).exit
    }

    /// Every entry in the folder, hidden ones included.
    fn entries(&self) -> BTreeSet<String> {
        fs::read_dir(self.notes())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn contents(store: &Store) -> BTreeSet<(PathBuf, String)> {
    store
        .notes()
        .iter()
        .map(|note| (note.path.clone(), note.body.as_str().to_owned()))
        .collect()
}

/// How the editor saves: against what it last saw, and again on top of
/// what is there now if someone else was first.
fn save_line(store: &mut Store, folder: &Path, path: &Path, line: &str) {
    loop {
        let seen = store.find_by_path(path).unwrap().clone();
        let body = format!("{}{line}\n", seen.body.as_str());
        if store.save_note_if_unchanged(&seen, &body).is_ok() {
            return;
        }
        store.reconcile(folder).unwrap();
    }
}

#[test]
fn everyone_agrees_once_the_writing_stops() {
    const ROUNDS: usize = 40;
    let folder = Folder::new("rounds");
    let notes = folder.notes();
    let shared = notes.join("Shared.md");
    fs::write(&shared, "Shared\n").unwrap();

    let (moved, signals) = mpsc::channel();
    let _watch = watch::spawn(&notes, Duration::from_millis(40), move |_| {
        let _ = moved.send(());
    })
    .unwrap();
    let mut app = load_folder(&notes).unwrap().store;

    std::thread::scope(|scope| {
        scope.spawn(|| {
            for round in 0..ROUNDS {
                let line = format!("cli {round}");
                assert_eq!(folder.cli(&["append", "Shared", "--text", &line]), Exit::Ok);
                if round % 10 == 0 {
                    assert_eq!(folder.cli(&["new", &format!("From cli {round}")]), Exit::Ok);
                }
            }
        });
        scope.spawn(|| {
            // A sync client or another editor: whole files, put in
            // place by rename or written over, and some taken away.
            for round in 0..ROUNDS {
                let path = notes.join(format!("Outside {}.md", round % 5));
                if round % 2 == 0 {
                    let staged = notes.join(".outside.tmp");
                    fs::write(&staged, format!("Outside\nversion {round}\n")).unwrap();
                    fs::rename(&staged, &path).unwrap();
                } else {
                    fs::write(&path, format!("Outside\nversion {round}\n")).unwrap();
                }
                if round % 7 == 6 {
                    fs::remove_file(&path).unwrap();
                }
                std::thread::sleep(Duration::from_millis(3));
            }
        });
        for round in 0..ROUNDS {
            save_line(&mut app, &notes, &shared, &format!("app {round}"));
            while signals.try_recv().is_ok() {
                app.reconcile(&notes).unwrap();
            }
        }
    });

    // From here on, only the watcher tells the app to look again.
    let truth = contents(&load_folder(&notes).unwrap().store);
    let patience = Instant::now() + Duration::from_secs(10);
    while contents(&app) != truth {
        let left = patience.saturating_duration_since(Instant::now());
        signals
            .recv_timeout(left)
            .expect("the watcher reports the last change");
        app.reconcile(&notes).unwrap();
    }

    let text = fs::read_to_string(&shared).unwrap();
    for writer in ["app", "cli"] {
        let lines: Vec<String> = text
            .lines()
            .filter(|line| line.starts_with(writer))
            .map(str::to_owned)
            .collect();
        let wanted: Vec<String> = (0..ROUNDS).map(|n| format!("{writer} {n}")).collect();
        assert_eq!(lines, wanted, "each line once and in order");
    }
    for name in folder.entries() {
        assert!(name.ends_with(".md") && !name.starts_with('.'), "{name}");
    }
}

#[test]
fn a_conflict_copy_comes_and_goes_without_harm() {
    let folder = Folder::new("conflict");
    let notes = folder.notes();
    let agenda = notes.join("Agenda.md");
    let copy = notes.join("Agenda.sync-conflict-20261228-101500-ABCDEF7.md");
    fs::write(&agenda, "Agenda\nmine\n").unwrap();
    fs::write(notes.join("Index.md"), "Index\nsee [[Agenda]]\n").unwrap();
    let mut store = load_folder(&notes).unwrap().store;
    let open = store.find_by_path(&agenda).unwrap().clone();

    // Syncthing sets the losing side beside the note while it is open.
    fs::write(&copy, "Agenda\ntheirs\n").unwrap();
    let report = store.reconcile(&notes).unwrap();
    assert_eq!(report.added, std::slice::from_ref(&copy));
    assert!(report.updated.is_empty(), "the open note is untouched");
    assert_eq!(store.len(), 3);

    // Links still mean the note, and saving it leaves the copy alone.
    let linked = |store: &Store| match LinkTargets::build(store.notes()).resolve("Agenda") {
        LinkTarget::Unique(index) => store.notes()[index].path.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(linked(&store), agenda);
    store
        .save_note_if_unchanged(&open, "Agenda\nmine, and theirs\n")
        .unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "Agenda\ntheirs\n");

    // A rename follows the note and never touches the copy.
    store.rename_note(&agenda, "Plan").unwrap();
    assert_eq!(fs::read_to_string(&copy).unwrap(), "Agenda\ntheirs\n");
    assert!(
        fs::read_to_string(notes.join("Index.md"))
            .unwrap()
            .contains("[[Plan]]")
    );

    // Without the note, the copy is what is left to link to.
    assert_eq!(linked(&store), copy);
    fs::remove_file(&copy).unwrap();
    let report = store.reconcile(&notes).unwrap();
    assert_eq!(report.removed, [copy]);
    assert_eq!(store.len(), 2);
}

/// Nothing but notes: no lock files, sidecars, or index, whatever is
/// done to the folder (Zettlr's `.ztr-directory` is the counterexample).
#[test]
fn no_command_leaves_anything_beside_the_notes() {
    let folder = Folder::new("audit");
    let out = folder.0.join("out");
    let out = out.to_str().unwrap();
    for argv in [
        &["new", "First", "--body", "one #tag"][..],
        &["new", "Second", "--body", "see [[First]]"],
        &["append", "First", "--text", "two"],
        &["search", "#tag"],
        &["list"],
        &["open", "First"],
        &["cat", "First"],
        &["render", "First"],
        &["tags"],
        &["export", "--out", out],
        &["config", "--set", "saved.1", "#tag"],
        &["search", "--saved", "1"],
        &["scheme", "make", "--title", "Third", "--txt", "three"],
    ] {
        assert_eq!(folder.cli(argv), Exit::Ok, "{argv:?}");
    }
    let mut store = load_folder(&folder.notes()).unwrap().store;
    let first = folder.notes().join("First.md");
    store.edit_tags(&first, &["more".into()], &[]).unwrap();
    store.rename_note(&first, "Fourth").unwrap();
    store
        .delete_note(&folder.notes().join("Third.md"), |path| {
            fs::remove_file(path)
        })
        .unwrap();
    let wanted = ["Fourth.md", "Second.md"].map(str::to_owned);
    assert_eq!(folder.entries(), BTreeSet::from(wanted));
}
