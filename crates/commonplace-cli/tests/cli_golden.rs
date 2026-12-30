//! End-to-end CLI verb tests (spec §6): every verb through the real
//! parser and the real engine over a temp notes folder, pinning the
//! exit-code table and the `--json` envelope shapes.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

use commonplace_cli::args;
use commonplace_cli::verbs::{Env, Exit, run_in};

/// A scratch notes folder plus a scratch config, both removed on drop.
/// The config path is forced through `COMMONPLACE_CONFIG` so the tests
/// never touch the developer's real config.
struct Sandbox {
    notes: PathBuf,
    config: PathBuf,
    env: Env,
}

impl Sandbox {
    fn new(tag: &str) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let unique = format!(
            "commonplace-cli-golden-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        );
        let notes = std::env::temp_dir().join(format!("{unique}-notes"));
        fs::create_dir_all(&notes).unwrap();
        let config = std::env::temp_dir().join(format!("{unique}-config.toml"));
        let env = Env {
            config_path: config.clone(),
            home: notes.parent().unwrap().to_path_buf(),
        };
        // The sandbox config points at the sandbox notes folder.
        fs::write(&config, format!("notes_dir = \"{}\"\n", notes.display())).unwrap();
        Sandbox { notes, config, env }
    }

    fn write_note(&self, name: &str, contents: &str) {
        fs::write(self.notes.join(name), contents).unwrap();
    }

    fn run(&self, argv: &[&str]) -> (Exit, String, Vec<String>) {
        let owned: Vec<String> = argv.iter().map(|s| s.to_string()).collect();
        let invocation = match args::parse(&owned) {
            Ok(inv) => inv,
            Err(e) => {
                // The binary maps parse errors to usage exit 2.
                return (Exit::Usage, String::new(), vec![format!("{e}")]);
            }
        };
        let output = run_in(&self.env.clone(), &invocation);
        (output.exit, output.stdout.clone(), output.stderr.clone())
    }

    fn command(&self) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_commonplace-cli"));
        command.env("COMMONPLACE_CONFIG", &self.config);
        command
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.notes);
        let _ = fs::remove_file(&self.config);
        let stem = self
            .notes
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        for suffix in [
            "export-out",
            "export-html",
            "export-json",
            "home",
            "unread-out",
            "filtered-some",
            "filtered-full",
        ] {
            let _ = fs::remove_dir_all(std::env::temp_dir().join(format!("{stem}-{suffix}")));
        }
    }
}

impl Sandbox {
    /// A uniquely-named scratch dir outside the notes folder, cleaned
    /// with the sandbox (the temp parent is shared by every sandbox).
    fn scratch(&self, suffix: &str) -> PathBuf {
        let unique = self
            .notes
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let path = std::env::temp_dir().join(format!("{unique}-{suffix}"));
        fs::create_dir_all(&path).unwrap();
        path
    }
}

fn seeded(tag: &str) -> Sandbox {
    let sandbox = Sandbox::new(tag);
    sandbox.write_note("Alpha.md", "Alpha\n\nalpha body\n");
    sandbox.write_note("Beta.md", "Beta\n\nbeta body #project\n");
    sandbox.write_note("Gamma.md", "Gamma\n\ngamma body\n");
    sandbox
}

// -- the exit-code table (spec §6) ---------------------------------------------

#[test]
fn exit_code_table() {
    let sandbox = seeded("exit-codes");

    // 0: report verbs succeed, empty or not.
    let (exit, stdout, _) = sandbox.run(&["search", "alpha"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("Alpha"), "{stdout}");
    let (exit, _, _) = sandbox.run(&["search", "nomatch-xyz"]);
    assert_eq!(exit, Exit::Ok, "empty is a valid answer for search");
    let (exit, _, _) = sandbox.run(&["list"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, _, _) = sandbox.run(&["tags"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, stdout, _) = sandbox.run(&["cat", "alpha"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("alpha body"), "{stdout}");

    // 1: trouble - failed resolutions where a target was required.
    let (exit, _, stderr) = sandbox.run(&["open", "nomatch-xyz"]);
    assert_eq!(exit, Exit::Trouble);
    assert_eq!(stderr.len(), 1, "{stderr:?}");
    let (exit, _, _) = sandbox.run(&["cat", "nomatch-xyz"]);
    assert_eq!(exit, Exit::Trouble);
    let (exit, _, _) = sandbox.run(&["render", "nomatch-xyz"]);
    assert_eq!(exit, Exit::Trouble);
    let (exit, _, _) = sandbox.run(&["append", "nomatch-xyz", "--text", "x"]);
    assert_eq!(exit, Exit::Trouble);
    // ...and a missing notes folder is trouble for every verb.
    let (exit, _, _) = sandbox.run(&["list", "--dir", "/nonexistent-folder-xyz"]);
    assert_eq!(exit, Exit::Trouble);

    // 2: usage - unknown verbs, flags, and argument shapes.
    let (exit, _, stderr) = sandbox.run(&["frobnicate"]);
    assert_eq!(exit, Exit::Usage);
    assert_eq!(stderr.len(), 1, "{stderr:?}");
    let (exit, _, _) = sandbox.run(&["list", "--wat"]);
    assert_eq!(exit, Exit::Usage);
    let (exit, _, _) = sandbox.run(&["new", "   "]);
    assert_eq!(exit, Exit::Usage, "an empty title is usage");
    let (exit, _, _) = sandbox.run(&["completions", "tcsh"]);
    assert_eq!(exit, Exit::Usage);
    let (exit, _, _) = sandbox.run(&["config", "--get", "nope"]);
    assert_eq!(exit, Exit::Usage);
    let (exit, _, _) = sandbox.run(&["open"]);
    assert_eq!(exit, Exit::Usage);
}

#[test]
fn new_creates_and_cat_reads_back() {
    let sandbox = Sandbox::new("new-cat");
    let (exit, stdout, _) = sandbox.run(&["new", "Fresh Note", "--body", "first line\n\nbody\n"]);
    assert_eq!(exit, Exit::Ok);
    let created = PathBuf::from(stdout.trim());
    assert_eq!(created.parent().unwrap(), sandbox.notes);
    assert_eq!(
        fs::read_to_string(&created).unwrap(),
        "Fresh Note\nfirst line\n\nbody\n"
    );

    let (exit, stdout, _) = sandbox.run(&["cat", "fresh"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("first line"), "{stdout}");
}

#[test]
fn missing_option_values_do_not_write_notes_or_config() {
    let sandbox = seeded("missing-values");
    let path = sandbox.notes.join("Alpha.md");
    let original = fs::read(&path).unwrap();
    let config = fs::read(&sandbox.config).unwrap();
    for (argv, flag) in [
        (&["append", "Alpha", "--text", "--json"][..], "--text"),
        (&["new", "Missing", "--body", "--json"][..], "--body"),
        (&["config", "--set", "--json"][..], "--set"),
        (&["config", "--set", "saved.1", "--json"][..], "--set"),
        (&["new", "Missing", "--body"][..], "--body"),
    ] {
        let output = sandbox.command().args(argv).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{argv:?}: {output:?}");
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains(flag) && stderr.contains("needs a value"),
            "{stderr}"
        );
        assert_eq!(stderr.lines().count(), 1);
    }
    assert_eq!(fs::read(path).unwrap(), original);
    assert_eq!(fs::read(&sandbox.config).unwrap(), config);
    assert!(!sandbox.notes.join("Missing.md").exists());
}

#[test]
fn reversed_content_flags_do_not_write_notes() {
    let sandbox = seeded("reversed-content");
    let path = sandbox.notes.join("Alpha.md");
    let original = fs::read(&path).unwrap();
    for (argv, accepted) in [
        (&["new", "Missing", "--text", "body"][..], "--body"),
        (&["append", "Alpha", "--body", "body"][..], "--text"),
    ] {
        let output = sandbox.command().args(argv).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{argv:?}: {output:?}");
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8(output.stderr).unwrap().contains(accepted));
    }
    assert_eq!(fs::read(path).unwrap(), original);
    assert!(!sandbox.notes.join("Missing.md").exists());
}

#[test]
fn option_shaped_text_and_title_only_notes_can_be_written() {
    let sandbox = Sandbox::new("flag-shaped-text");
    let made = sandbox
        .command()
        .args(["new", "Literal", "--body=--json"])
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
    let mut append = sandbox
        .command()
        .args(["append", "Literal", "--stdin"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    append.stdin.take().unwrap().write_all(b"--body").unwrap();
    assert!(append.wait().unwrap().success());
    let title_only = sandbox
        .command()
        .args(["new", "Title only"])
        .output()
        .unwrap();
    assert!(title_only.status.success(), "{title_only:?}");
    assert_eq!(
        fs::read_to_string(sandbox.notes.join("Literal.md")).unwrap(),
        "Literal\n--json\n--body\n"
    );
    assert_eq!(
        fs::read_to_string(sandbox.notes.join("Title only.md")).unwrap(),
        "Title only\n"
    );
}

#[test]
fn successful_verbs_and_routes_emit_one_json_envelope() {
    let sandbox = seeded("all-json");
    let out = sandbox.scratch("export-json");
    let out = out.to_str().unwrap();
    for (args, payload) in [
        (&["search", "alpha"][..], "\"matches\":["),
        (&["list"][..], "\"matches\":["),
        (&["open", "alpha"][..], "\"path\":"),
        (&["new", "Literal", "--body", "a\"b\t☃"][..], "\"path\":"),
        (
            &["append", "Literal", "--text", "second line"][..],
            "\"path\":",
        ),
        (&["export", "--out", out][..], "\"written\":4"),
        (&["tags"][..], "\"tags\":["),
        (
            &["cat", "Literal"][..],
            "\"body\":\"Literal\\na\\\"b\\t☃\\nsecond line\\n\"",
        ),
        (&["render", "alpha"][..], "\"html\":"),
        (&["config"][..], "\"config\":"),
        (
            &["config", "--set", "saved.1", "alpha"][..],
            "\"action\":\"set\"",
        ),
        (&["config", "--get", "saved.1"][..], "\"value\":\"alpha\""),
        (
            &["config", "--unset", "saved.1"][..],
            "\"action\":\"unset\"",
        ),
        (&["config", "--get", "saved.1"][..], "\"value\":null"),
        (&["completions", "zsh"][..], "\"script\":"),
        (&["scheme", "find", "alpha"][..], "\"action\":\"find\""),
        (
            &["scheme", "make", "--title", "Made", "--txt", "content"][..],
            "\"action\":\"make\"",
        ),
    ] {
        let output = sandbox.command().args(args).arg("--json").output().unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 1, "{args:?}: {stdout}");
        assert!(
            stdout.starts_with(&format!("{{\"verb\":\"{}\",\"ok\":true,", args[0])),
            "{args:?}: {stdout}"
        );
        assert!(
            stdout.ends_with('}') && stdout.contains(payload),
            "{args:?}: {stdout}"
        );
    }
    let output = sandbox
        .command()
        .args(["cat", "missing", "--json"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert_eq!(String::from_utf8(output.stderr).unwrap().lines().count(), 1);
    assert!(sandbox.notes.join("Made.md").exists());
}

/// Feed both children more bytes than a pipe can buffer, then release
/// both end-of-input barriers. The old append path loaded its snapshot
/// before it read from the pipe, so both children saw the same body.
#[cfg(target_os = "linux")]
fn overlap_note_writes(sandbox: &Sandbox, verb: &str) -> Vec<std::process::Output> {
    use std::sync::mpsc;
    use std::time::Duration;

    let (ready, inputs) = mpsc::channel();
    let mut children = Vec::new();
    for marker in ["first writer", "second writer"] {
        let mut child = sandbox
            .command()
            .args([verb, "Shared", "--stdin", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        children.push(child);
        let ready = ready.clone();
        std::thread::spawn(move || {
            let payload = format!("{marker}\n{}\n", "x".repeat(2 * 1024 * 1024));
            let result = stdin.write_all(payload.as_bytes());
            let _ = ready.send((stdin, result));
        });
    }
    drop(ready);

    let mut open_inputs = Vec::new();
    for _ in 0..children.len() {
        match inputs.recv_timeout(Duration::from_secs(10)) {
            Ok((stdin, Ok(()))) => open_inputs.push(stdin),
            failure => {
                for mut child in children {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                panic!("{verb} did not read overlapping stdin inputs: {failure:?}");
            }
        }
    }
    drop(open_inputs);
    children
        .into_iter()
        .map(|child| child.wait_with_output().unwrap())
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
fn concurrent_cli_appends_preserve_both_successful_writes() {
    let sandbox = Sandbox::new("concurrent-appends");
    sandbox.write_note("Shared.md", "Shared\noriginal\n");
    for output in overlap_note_writes(&sandbox, "append") {
        assert!(output.status.success(), "{output:?}");
    }
    let body = fs::read_to_string(sandbox.notes.join("Shared.md")).unwrap();
    assert!(body.starts_with("Shared\noriginal\n"));
    for marker in ["first writer", "second writer"] {
        assert_eq!(
            body.lines().filter(|line| *line == marker).count(),
            1,
            "{marker}"
        );
    }
    assert_eq!(fs::read_dir(&sandbox.notes).unwrap().count(), 1);
}

#[cfg(target_os = "linux")]
#[test]
fn concurrent_cli_creates_preserve_both_notes_at_distinct_paths() {
    let sandbox = Sandbox::new("concurrent-creates");
    let outputs = overlap_note_writes(&sandbox, "new");
    for output in &outputs {
        assert!(output.status.success(), "{output:?}");
    }
    assert_ne!(outputs[0].stdout, outputs[1].stdout);
    let mut markers: Vec<_> = ["Shared.md", "Shared.1.md"]
        .map(|name| {
            let note = fs::read_to_string(sandbox.notes.join(name)).unwrap();
            assert!(note.starts_with("Shared\n"));
            note.lines().nth(1).unwrap().to_owned()
        })
        .into();
    markers.sort();
    assert_eq!(markers, ["first writer", "second writer"]);
    assert_eq!(fs::read_dir(&sandbox.notes).unwrap().count(), 2);
}

#[test]
fn search_json_envelope_is_pinned() {
    let sandbox = seeded("search-json");
    let (exit, stdout, _) = sandbox.run(&["search", "alpha", "--json"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(
        stdout.trim_end(),
        "{\"verb\":\"search\",\"ok\":true,\"count\":1,\"matches\":[{\"title\":\"Alpha\",\"path\":\"Alpha.md\"}]}"
    );
}

#[test]
fn tags_json_envelope_is_pinned() {
    let sandbox = seeded("tags-json");
    let (exit, stdout, _) = sandbox.run(&["tags", "--json"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(
        stdout.trim_end(),
        "{\"verb\":\"tags\",\"ok\":true,\"count\":1,\"tags\":[{\"tag\":\"project\",\"notes\":1}]}"
    );
}

#[test]
fn list_json_envelope_is_pinned() {
    let sandbox = seeded("list-json");
    let (exit, stdout, _) = sandbox.run(&["list", "--json"]);
    assert_eq!(exit, Exit::Ok);
    // Every note appears as a title/path record; the count pins.
    assert!(stdout.contains("\"verb\":\"list\""), "{stdout}");
    assert!(stdout.contains("\"ok\":true"), "{stdout}");
    assert!(stdout.contains("\"count\":3"), "{stdout}");
}

#[test]
fn config_verb_round_trip_and_defaults() {
    let sandbox = Sandbox::new("config-verb");

    // Bare config prints the effective file (the sandbox seeds
    // notes_dir, so the writer re-emits it).
    let (exit, stdout, _) = sandbox.run(&["config"]);
    assert_eq!(exit, Exit::Ok);
    assert!(
        stdout.contains(&format!("notes_dir = \"{}\"", sandbox.notes.display())),
        "{stdout}"
    );

    // --set notes_dir writes the file; --get reads it back.
    let dir_arg = format!("{}", sandbox.notes.display());
    let (exit, _, _) = sandbox.run(&["config", "--set", "notes_dir", &dir_arg]);
    assert_eq!(exit, Exit::Ok);
    assert!(sandbox.config.exists(), "the config file was written");
    let (exit, stdout, _) = sandbox.run(&["config", "--get", "notes_dir"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(stdout.trim_end(), sandbox.notes.display().to_string());

    // Foreign keys survive a set.
    let (exit, _, _) = sandbox.run(&["config", "--set", "saved.1", "#project"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, stdout, _) = sandbox.run(&["config", "--get", "saved.1"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(stdout.trim_end(), "#project");
    let (exit, _, _) = sandbox.run(&["config", "--set", "saved.1", "--", "--json", "--json"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, stdout, _) = sandbox.run(&["config", "--get", "saved.1"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(stdout, "--json\n");
    let written = fs::read_to_string(&sandbox.config).unwrap();
    assert!(written.contains("notes_dir"), "{written}");
    assert!(written.contains("[saved_searches]"), "{written}");

    // --unset removes the slot.
    let (exit, _, _) = sandbox.run(&["config", "--unset", "saved.1"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, stdout, _) = sandbox.run(&["config", "--get", "saved.1"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(stdout, "", "an unset slot reads empty");
}

#[test]
fn search_saved_slot_uses_the_config_store() {
    let sandbox = seeded("saved");
    let (exit, _, _) = sandbox.run(&["config", "--set", "saved.2", "gamma"]);
    assert_eq!(exit, Exit::Ok);
    let (exit, stdout, _) = sandbox.run(&["search", "--saved", "2"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("Gamma"), "{stdout}");
    let (exit, _, stderr) = sandbox.run(&["search", "--saved", "5"]);
    assert_eq!(exit, Exit::Usage, "an unset slot is a usage error");
    assert!(stderr[0].contains("slot 5"), "{stderr:?}");
}

#[test]
fn whole_tag_setting_applies_to_searches() {
    let sandbox = seeded("strict");
    sandbox.write_note("art.md", "Art\n\n#art\n");
    sandbox.write_note("craft.md", "Craft\n\n#artful\n");
    let found = |sandbox: &Sandbox| sandbox.run(&["search", "#art"]).1;
    assert!(found(&sandbox).contains("Craft"));
    let config = std::fs::read_to_string(&sandbox.config).unwrap_or_default();
    std::fs::write(&sandbox.config, format!("strict_tags = \"true\"\n{config}")).unwrap();
    let strict = found(&sandbox);
    assert!(
        strict.contains("Art") && !strict.contains("Craft"),
        "{strict}"
    );
}

#[test]
fn export_verb_writes_and_reports() {
    let sandbox = seeded("export");
    let out = sandbox.scratch("export-out");
    let out_arg = format!("{}", out.display());
    let (exit, stdout, _) = sandbox.run(&["export", "--out", &out_arg]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("wrote 3 notes"), "{stdout}");
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);

    let out_html = sandbox.scratch("export-html");
    let html_arg = format!("{}", out_html.display());
    let (exit, stdout, _) = sandbox.run(&["export", "--format", "html", "--out", &html_arg]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("wrote 3 notes"), "{stdout}");
    let html = fs::read_to_string(out_html.join("Alpha.html")).unwrap();
    assert!(html.contains("<title>Alpha</title>"), "{html}");

    // The JSON envelope pins (fresh dir: collisions accumulate).
    let out_json = sandbox.scratch("export-json");
    let json_arg = format!("{}", out_json.display());
    let (exit, stdout, _) = sandbox.run(&["export", "--out", &json_arg, "--json"]);
    assert_eq!(exit, Exit::Ok);
    assert!(
        stdout.contains("\"verb\":\"export\"")
            && stdout.contains("\"ok\":true")
            && stdout.contains("\"written\":3"),
        "{stdout}"
    );
}

#[test]
fn render_verb_outputs_html_through_comrak() {
    let sandbox = seeded("render");
    let (exit, stdout, _) = sandbox.run(&["render", "alpha"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("<p>alpha body</p>"), "{stdout}");
    assert!(!stdout.contains("{{"), "{stdout}");
}

#[test]
fn render_keeps_ambiguous_transclusions_literal() {
    let sandbox = Sandbox::new("render-ambiguous");
    sandbox.write_note("A.md", "Root\n\n{{Cafe}} / {{Missing}} / {{Known}}");
    sandbox.write_note("B.md", "Café\n\nfirst candidate");
    sandbox.write_note("C.md", "CAFE\n\nsecond candidate");
    sandbox.write_note("Known.md", "Known\n\nunique content");

    let output = sandbox.command().args(["render", "Root"]).output().unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let html = String::from_utf8(output.stdout).unwrap();
    assert!(html.contains("{{Cafe}} / {{Missing}}"), "{html}");
    assert!(html.contains("unique content"), "{html}");
    assert!(!html.contains("candidate"), "{html}");
}

#[test]
fn scheme_routes_resolve_and_create() {
    let sandbox = seeded("scheme");

    // find resolves like open.
    let (exit, stdout, _) = sandbox.run(&["scheme", "find", "alpha"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(
        stdout.trim_end(),
        sandbox.notes.join("Alpha.md").display().to_string()
    );

    // make creates with --title/--txt.
    let (exit, stdout, _) = sandbox.run(&["scheme", "make", "--title", "Made", "--txt", "content"]);
    assert_eq!(exit, Exit::Ok);
    assert!(PathBuf::from(stdout.trim()).exists(), "{stdout}");

    // make puts --tags in the note's metadata.
    let (exit, stdout, _) = sandbox.run(&[
        "scheme",
        "make",
        "--title",
        "Tagged",
        "--txt",
        "content",
        "--tags",
        "one, #two,,",
    ]);
    assert_eq!(exit, Exit::Ok);
    let made = fs::read_to_string(stdout.trim()).unwrap();
    assert!(made.starts_with("Tags: one, two\n"), "{made}");
    assert!(made.ends_with("Tagged\ncontent"), "{made}");

    let (exit, stdout, _) = sandbox.run(&["new", "Labelled", "--tags", "one"]);
    assert_eq!(exit, Exit::Ok);
    let made = fs::read_to_string(stdout.trim()).unwrap();
    assert!(made.starts_with("Tags: one\n"), "{made}");

    // Pages are the app's to convert, and the message says how.
    let (exit, _, stderr) = sandbox.run(&["scheme", "make", "--title", "X", "--html", "<p>y</p>"]);
    assert_eq!(exit, Exit::Trouble);
    assert!(stderr[0].contains("commonplace://"), "{stderr:?}");

    let (exit, _, stderr) = sandbox.run(&["scheme", "markdownify"]);
    assert_eq!(exit, Exit::Trouble);
    assert!(stderr[0].contains("commonplace://"), "{stderr:?}");

    // unknown action is usage.
    let (exit, _, _) = sandbox.run(&["scheme", "frob"]);
    assert_eq!(exit, Exit::Usage);
}

#[test]
fn completions_verb_emits_scripts() {
    let sandbox = Sandbox::new("completions");
    for shell in ["bash", "zsh", "fish"] {
        let (exit, stdout, _) = sandbox.run(&["completions", shell]);
        assert_eq!(exit, Exit::Ok);
        assert!(stdout.contains("search"), "{shell}: {stdout}");
    }
}

#[test]
fn resolution_hits_the_matching_note_not_the_first_note() {
    // Regression: selection() answers with a visible-list position;
    // resolving it as an arena index made every verb but `search`
    // silently target the first note in path order.
    let sandbox = seeded("resolution");
    let (exit, stdout, _) = sandbox.run(&["open", "beta"]);
    assert_eq!(exit, Exit::Ok);
    assert_eq!(
        stdout.trim_end(),
        sandbox.notes.join("Beta.md").display().to_string()
    );
    let (exit, stdout, _) = sandbox.run(&["cat", "beta"]);
    assert_eq!(exit, Exit::Ok);
    assert!(stdout.contains("beta body"), "{stdout}");
    let (exit, _, _) = sandbox.run(&["append", "beta", "--text", "extra line"]);
    assert_eq!(exit, Exit::Ok);
    let beta = fs::read_to_string(sandbox.notes.join("Beta.md")).unwrap();
    assert!(beta.ends_with("extra line\n"), "{beta}");
    let alpha = fs::read_to_string(sandbox.notes.join("Alpha.md")).unwrap();
    assert!(!alpha.contains("extra line"), "alpha untouched: {alpha}");
}

#[test]
fn sort_flags_change_list_order() {
    let sandbox = seeded("sort");
    let (exit, stdout, _) = sandbox.run(&["list", "--sort", "title"]);
    assert_eq!(exit, Exit::Ok);
    let titles: Vec<&str> = stdout
        .lines()
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(
        titles,
        vec!["Alpha", "Beta", "Gamma"],
        "title sort is folded byte order"
    );
    let (exit, stdout, _) = sandbox.run(&["list", "--sort", "title", "--reverse"]);
    assert_eq!(exit, Exit::Ok);
    let titles: Vec<&str> = stdout
        .lines()
        .map(|l| l.split('\t').next().unwrap())
        .collect();
    assert_eq!(titles, vec!["Gamma", "Beta", "Alpha"]);
}

/// A note that is not text loads as an empty placeholder, and nothing
/// may be written over it (#13).
#[test]
fn append_leaves_a_note_it_cannot_read_alone() {
    let sandbox = Sandbox::new("undecodable");
    let legacy = sandbox.notes.join("Legacy.txt");
    let bytes = b"\xff\xfeF\x00i\x00l\x00e\x00";
    fs::write(&legacy, bytes).unwrap();

    let (exit, stdout, stderr) =
        sandbox.run(&["append", "Untitled Note", "--text", "new text", "--json"]);
    assert_eq!(exit, Exit::Trouble);
    assert!(stdout.is_empty(), "{stdout}");
    assert!(
        stderr[0].contains("Legacy.txt") && stderr[0].contains("UTF-8"),
        "{stderr:?}"
    );
    assert_eq!(fs::read(&legacy).unwrap(), bytes);

    let sandbox = Sandbox::new("blank");
    fs::write(sandbox.notes.join("Blank.md"), "").unwrap();
    let (exit, _, stderr) = sandbox.run(&["append", "Untitled Note", "--text", "first"]);
    assert_eq!(exit, Exit::Ok, "{stderr:?}");
    assert_eq!(
        fs::read_to_string(sandbox.notes.join("Blank.md")).unwrap(),
        "first\n"
    );
}

/// A setting made in the CLI keeps everything it does not name, and a
/// file that does not parse is never replaced (#11).
#[test]
fn config_never_replaces_a_file_it_cannot_read() {
    let sandbox = Sandbox::new("broken-config");
    let broken = "notes_dir = \"/somewhere\nnot toml at all\n";
    fs::write(&sandbox.config, broken).unwrap();
    let (exit, _, stderr) = sandbox.run(&["config", "--set", "saved.1", "x"]);
    assert_eq!(exit, Exit::Trouble, "{stderr:?}");
    assert_eq!(fs::read_to_string(&sandbox.config).unwrap(), broken);
}

/// Help reads neither the settings nor the notes (#15).
#[test]
fn help_needs_no_settings_and_no_notes() {
    let sandbox = Sandbox::new("help");
    fs::write(&sandbox.config, "not a setting at all\n").unwrap();
    fs::remove_dir_all(&sandbox.notes).unwrap();
    let help = |argv: &[&str]| {
        let output = sandbox.command().args(argv).output().unwrap();
        assert_eq!(output.status.code(), Some(0), "{argv:?}: {output:?}");
        assert!(output.stderr.is_empty(), "{argv:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let verbs = [
        "search",
        "list",
        "open",
        "cat",
        "render",
        "new",
        "append",
        "export",
        "tags",
        "links",
        "config",
        "scheme",
        "completions",
    ];
    let top = help(&["--help"]);
    assert_eq!(top, help(&["-h"]));
    for verb in verbs {
        assert!(top.contains(&format!("\n  {verb} ")), "{verb}: {top}");
        let page = help(&[verb, "--help"]);
        assert!(
            page.contains(&format!("Usage: commonplace-cli {verb}")),
            "{page}"
        );
        assert_eq!(page, help(&[verb, "--json", "--help"]), "{verb}");
        assert_eq!(page, help(&[verb, "-h"]), "{verb}");
        for line in top.lines().chain(page.lines()) {
            assert!(line.chars().count() <= 80, "{line}");
        }
    }

    let search = help(&["search", "--help"]);
    for part in ["--saved SLOT", "no words of its own", "search --saved 1"] {
        assert!(search.contains(part), "{part}: {search}");
    }
    let make = help(&["scheme", "make", "--help"]);
    assert!(make.contains("--title TITLE"), "{make}");
    for action in ["find", "make", "markdownify"] {
        assert_eq!(
            help(&["scheme", action, "-h"]),
            help(&["scheme", action, "--help"])
        );
    }

    // A wrong call still fails, and says where the help is.
    for argv in [&["search", "--wat"][..], &["frobnicate"], &[]] {
        let output = sandbox.command().args(argv).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{argv:?}");
        let said = String::from_utf8(output.stderr).unwrap();
        assert!(
            said.contains("--help") && said.lines().count() == 1,
            "{said}"
        );
    }
    // Text that only looks like it is still text.
    let (exit, _, _) = Sandbox::new("help-text").run(&["new", "A", "--body=--help"]);
    assert_eq!(exit, Exit::Ok);
}

/// The path is the one the folder was given with, and a single note is
/// named by how its title begins (#18).
#[test]
fn a_relative_folder_gives_relative_paths() {
    let sandbox = Sandbox::new("relative");
    let notes = sandbox.scratch("home").join("notes");
    fs::create_dir_all(&notes).unwrap();
    fs::write(notes.join("First.md"), "First\n\nholds alpha here\n").unwrap();
    let run = |argv: &[&str]| {
        let mut command = sandbox.command();
        let output = command
            .args(argv)
            .current_dir(notes.parent().unwrap())
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
        )
    };
    assert_eq!(
        run(&["search", "--dir", "notes", "alpha"]),
        (0, "First\tFirst.md\n".into())
    );
    assert_eq!(run(&["open", "--dir", "notes", "alpha"]), (1, "".into()));
    assert_eq!(
        run(&["open", "--dir", "notes", "fir"]),
        (0, "notes/First.md\n".into())
    );
    assert_eq!(
        run(&["cat", "--dir", "notes", "fir"]).1,
        "First\n\nholds alpha here\n"
    );
}

/// A file that cannot be read is named on stderr, never among the
/// results.
#[test]
fn warnings_stay_out_of_the_results() {
    let sandbox = seeded("unread");
    fs::write(sandbox.notes.join("bad.txt"), b"\xff\xfe").unwrap();
    let out = sandbox.scratch("unread-out");
    let out = out.display().to_string();
    for argv in [
        &["search", "alpha"][..],
        &["list"],
        &["tags"],
        &["export", "--out", &out],
    ] {
        let (exit, stdout, stderr) = sandbox.run(argv);
        assert_eq!(exit, Exit::Ok);
        assert!(!stdout.contains("warning"), "{argv:?}: {stdout}");
        assert_eq!(stderr.len(), 1, "{argv:?}: {stderr:?}");
        assert!(stderr[0].contains("bad.txt"), "{argv:?}: {stderr:?}");
    }
}

/// A filtered export writes what a full one writes for those notes,
/// with references to notes the filter leaves out (#22).
#[test]
fn a_filtered_export_matches_the_full_one() {
    let sandbox = Sandbox::new("filtered");
    sandbox.write_note("a.md", "Picked\n\nneedle {{Other}}\n");
    sandbox.write_note("b.md", "Other\n\nfrom outside\n");
    sandbox.write_note("c.md", "Twin\n\nneedle one\n");
    sandbox.write_note("d.md", "Twin\n\nneedle two\n");
    let export = |suffix: &str, query: &[&str]| {
        let out = sandbox.scratch(suffix);
        let out_arg = out.display().to_string();
        let argv = [
            &["export", "--format", "html", "--out", &out_arg][..],
            query,
        ]
        .concat();
        let (exit, _, stderr) = sandbox.run(&argv);
        assert_eq!(exit, Exit::Ok, "{stderr:?}");
        let mut files: Vec<(String, String)> = fs::read_dir(&out)
            .unwrap()
            .map(|entry| entry.unwrap())
            .map(|entry| {
                (
                    entry.file_name().to_string_lossy().into_owned(),
                    fs::read_to_string(entry.path()).unwrap(),
                )
            })
            .collect();
        files.sort();
        files
    };
    let some = export("filtered-some", &["needle"]);
    let names: Vec<&str> = some.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["Picked.html", "Twin.1.html", "Twin.html"]);
    assert!(some[0].1.contains("from outside"), "{}", some[0].1);
    let full = export("filtered-full", &[]);
    let texts = |files: &[(String, String)]| {
        let mut texts: Vec<String> = files.iter().map(|(_, text)| text.clone()).collect();
        texts.sort();
        texts
    };
    let kept: Vec<_> = full
        .into_iter()
        .filter(|(name, _)| name != "Other.html")
        .collect();
    assert_eq!(texts(&some), texts(&kept));
}

#[test]
fn export_sort_flags_resolve_title_collisions_in_requested_order() {
    use std::time::{Duration, UNIX_EPOCH};

    let sandbox = Sandbox::new("export-order");
    let first = "Same\nfirst needle\n";
    let second = "Same\nsecond needle\n";
    sandbox.write_note("a.md", first);
    sandbox.write_note("b.md", second);
    for (name, seconds) in [("a.md", 2), ("b.md", 1)] {
        fs::File::open(sandbox.notes.join(name))
            .unwrap()
            .set_modified(UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }
    for (opts, expected) in [
        (&[][..], [first, second]),
        (&["--sort", "modified"], [second, first]),
        (&["--reverse"], [second, first]),
        (&["--sort", "modified", "--reverse"], [first, second]),
        (&["needle", "--sort", "modified"], [second, first]),
        (
            &["needle", "--sort", "modified", "--reverse"],
            [first, second],
        ),
    ] {
        let out = sandbox.scratch("export-out");
        let mut argv = vec!["export", "--out", out.to_str().unwrap()];
        argv.extend_from_slice(opts);
        let (exit, _, stderr) = sandbox.run(&argv);
        assert_eq!((exit, stderr), (Exit::Ok, Vec::new()), "{argv:?}");
        assert_eq!(
            fs::read_to_string(out.join("Same.md")).unwrap(),
            expected[0]
        );
        assert_eq!(
            fs::read_to_string(out.join("Same.1.md")).unwrap(),
            expected[1]
        );
        fs::remove_dir_all(out).unwrap();
    }
}

#[test]
fn single_note_warnings_stay_on_stderr_in_both_output_modes() {
    let sandbox = seeded("unread-single");
    fs::write(sandbox.notes.join("bad.txt"), b"\xff\xfe").unwrap();
    for argv in [
        &["open", "alpha"][..],
        &["new", "Created"],
        &["append", "alpha", "--text", "more"],
        &["cat", "alpha"],
        &["render", "alpha"],
        &["scheme", "find", "alpha"],
        &["scheme", "make", "--title", "Routed"],
    ] {
        for json in [false, true] {
            let mut cmd = sandbox.command();
            cmd.args(argv);
            if json {
                cmd.arg("--json");
            }
            let output = cmd.output().unwrap();
            assert_eq!(output.status.code(), Some(0), "{argv:?}: {output:?}");
            let stdout = String::from_utf8(output.stdout).unwrap();
            assert!(!stdout.contains("bad.txt"), "{argv:?}: {stdout}");
            assert_eq!(stdout.starts_with('{'), json, "{argv:?}: {stdout}");
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert_eq!(stderr.lines().count(), 1, "{argv:?}: {stderr}");
            assert!(
                stderr.starts_with("warning: ") && stderr.contains("bad.txt"),
                "{argv:?}: {stderr}"
            );
        }
    }
}

#[test]
fn usage_diagnostics_and_export_io_diagnostic() {
    let sandbox = seeded("diagnostics");
    let occupied = sandbox.notes.join("Alpha.md");
    let out_error = fs::create_dir_all(&occupied).unwrap_err();
    let out_diagnostic = format!(
        "export failed: cannot create output directory {}: {out_error}",
        occupied.display()
    );
    for (argv, code, diagnostic) in [
        (
            &["new", "A", "--body", "x", "--stdin"][..],
            2,
            "--stdin excludes --body/--text",
        ),
        (
            &["append", "A", "--text", "x", "--stdin"],
            2,
            "--stdin excludes --body/--text",
        ),
        (
            &["search", "--saved", "1", "extra"],
            2,
            "search: --saved excludes a typed query",
        ),
        (&["scheme", "make"], 2, "scheme make: --title is required"),
        (&["scheme", "find"], 2, "scheme find: a query is required"),
        (
            &["scheme", "find", "  "],
            2,
            "scheme find: a query is required",
        ),
        (
            &["export", "--format", "invalid"],
            2,
            "--format must be text or html, not `invalid`",
        ),
        (
            &["export", "--out", occupied.to_str().unwrap()],
            1,
            out_diagnostic.as_str(),
        ),
        (
            &["config", "--set", "saved.1", ""],
            2,
            "config: saved search queries cannot be empty (use --unset)",
        ),
        (
            &["config", "--set", "saved.1", "one\ntwo"],
            2,
            "config: saved search queries cannot contain newlines",
        ),
    ] {
        let output = sandbox.command().args(argv).output().unwrap();
        assert_eq!(output.status.code(), Some(code), "{argv:?}");
        assert!(output.stdout.is_empty(), "{argv:?}");
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            format!("{diagnostic}\n"),
            "{argv:?}"
        );
    }
}

#[test]
fn version_flags_work_without_reading_config() {
    let sandbox = Sandbox::new("version-flags");
    fs::write(&sandbox.config, "invalid config\n").unwrap();
    for flag in ["--version", "-V"] {
        let output = sandbox.command().arg(flag).output().unwrap();
        assert_eq!(output.status.code(), Some(0));
        assert!(output.stderr.is_empty());
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("commonplace-cli {}\n", commonplace_core::VERSION)
        );
    }
}

#[test]
fn a_configured_tilde_uses_the_injected_home() {
    let mut sandbox = seeded("configured-home");
    sandbox.env.home = sandbox.notes.clone();
    fs::write(&sandbox.config, "notes_dir = \"~\"\n").unwrap();
    let (exit, stdout, stderr) = sandbox.run(&["cat", "alpha"]);
    assert_eq!((exit, stderr), (Exit::Ok, Vec::new()));
    assert_eq!(stdout, "Alpha\n\nalpha body\n");
}

#[test]
fn binary_end_of_options_accepts_flag_shaped_titles_and_queries() {
    let sandbox = Sandbox::new("end-of-options");
    let run = |argv: &[&str]| {
        let result = sandbox.command().args(argv).output().unwrap();
        assert_eq!(result.status.code(), Some(0), "{argv:?}: {result:?}");
        assert!(result.stderr.is_empty());
        String::from_utf8(result.stdout).unwrap()
    };
    let path = run(&["new", "--body=options --foo and -h", "--", "--title"]);
    assert_eq!(path, run(&["open", "--", "--title"]));
    for query in ["--foo", "-h"] {
        assert_eq!(run(&["search", "--", query]), "--title\t--title.md\n");
    }
    run(&["config", "--set", "saved.1", "--", "--foo"]);
    assert_eq!(run(&["config", "--get", "saved.1"]), "--foo\n");
}

#[test]
fn link_reports_are_ordered_read_only_and_pin_their_json_payloads() {
    let sandbox = Sandbox::new("link-reports");
    let source =
        "Source\n{{Missing}} [[Twin]] {{Twin}} [[Café Notes]] [[Source]]\nA Cafe Notes mention.\n";
    sandbox.write_note("a.md", source);
    sandbox.write_note("b.md", "Twin");
    sandbox.write_note("c.md", "Twin");
    sandbox.write_note("d.md", "Café Notes");
    sandbox.write_note("e.md", "Isolated\n{{Café Notes}}");

    for (args, expected) in [
        (
            &["links"][..],
            concat!(
                "a.md\ttransclusion\tMissing\tbroken\n",
                "a.md\twiki\tTwin\tambiguous\tb.md\tc.md\n",
                "a.md\ttransclusion\tTwin\tambiguous\tb.md\tc.md\n",
            ),
        ),
        (
            &["links", "--broken"],
            "a.md\ttransclusion\tMissing\tbroken\n",
        ),
        (
            &["links", "--ambiguous"],
            concat!(
                "a.md\twiki\tTwin\tambiguous\tb.md\tc.md\n",
                "a.md\ttransclusion\tTwin\tambiguous\tb.md\tc.md\n",
            ),
        ),
        (
            &["links", "--orphans"],
            "Source\ta.md\nTwin\tb.md\nTwin\tc.md\nIsolated\te.md\n",
        ),
        (
            &["links", "--to", "cafe notes"],
            concat!(
                "a.md\twiki\tCafé Notes\tresolved\td.md\n",
                "e.md\ttransclusion\tCafé Notes\tresolved\td.md\n",
            ),
        ),
        (
            &["links", "--to", "b"],
            concat!(
                "a.md\twiki\tTwin\tambiguous\tb.md\tc.md\n",
                "a.md\ttransclusion\tTwin\tambiguous\tb.md\tc.md\n",
            ),
        ),
        (&["links", "--mentions", "d"], "Source\ta.md\n"),
        (
            &["links", "--from", "Isolated"],
            "e.md\ttransclusion\tCafé Notes\tresolved\td.md\n",
        ),
        (&["links", "--from", "Café Notes"], ""),
        (
            &["links", "--broken", "--json"],
            r#"{"verb":"links","ok":true,"report":"broken","count":1,"matches":[{"source":{"title":"Source","path":"a.md"},"kind":"transclusion","label":"Missing","status":"broken","targets":[]}]}"#,
        ),
        (
            &["links", "--from", "Source", "--json"],
            concat!(
                r#"{"verb":"links","ok":true,"report":"from","count":5,"matches":["#,
                r#"{"source":{"title":"Source","path":"a.md"},"kind":"transclusion","label":"Missing","status":"broken","targets":[]},"#,
                r#"{"source":{"title":"Source","path":"a.md"},"kind":"wiki","label":"Twin","status":"ambiguous","targets":[{"title":"Twin","path":"b.md"},{"title":"Twin","path":"c.md"}]},"#,
                r#"{"source":{"title":"Source","path":"a.md"},"kind":"transclusion","label":"Twin","status":"ambiguous","targets":[{"title":"Twin","path":"b.md"},{"title":"Twin","path":"c.md"}]},"#,
                r#"{"source":{"title":"Source","path":"a.md"},"kind":"wiki","label":"Café Notes","status":"resolved","targets":[{"title":"Café Notes","path":"d.md"}]},"#,
                r#"{"source":{"title":"Source","path":"a.md"},"kind":"wiki","label":"Source","status":"self","targets":[{"title":"Source","path":"a.md"}]}]}"#,
            ),
        ),
        (
            &["links", "--mentions", "d", "--json"],
            r#"{"verb":"links","ok":true,"report":"mentions","count":1,"matches":[{"title":"Source","path":"a.md"}]}"#,
        ),
    ] {
        let result = sandbox.command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(0), "{args:?}: {result:?}");
        assert!(result.stderr.is_empty());
        assert_eq!(
            String::from_utf8(result.stdout).unwrap(),
            expected,
            "{args:?}"
        );
    }
    assert_eq!(
        fs::read_to_string(sandbox.notes.join("a.md")).unwrap(),
        source
    );
    assert_eq!(fs::read_dir(&sandbox.notes).unwrap().count(), 5);
}

#[test]
fn link_reports_distinguish_usage_unresolved_targets_and_scan_warnings() {
    let sandbox = Sandbox::new("link-errors");
    sandbox.write_note("A.md", "Twin");
    sandbox.write_note("B.md", "Twin");
    fs::write(sandbox.notes.join("unread.md"), [0xff]).unwrap();
    for (args, code, expected) in [
        (&["links", "--json"][..], 0, "warning: "),
        (
            &["links", "--to", "gone", "--json"],
            1,
            "links: no note matches `gone`",
        ),
        (
            &["links", "--from", "Twin"],
            1,
            "links: `Twin` matches several notes.",
        ),
        (
            &["links", "--orphans", "--ambiguous"],
            2,
            "choose one report per call",
        ),
        (
            &["links", "--mentions", ""],
            2,
            "a note title or filename stem is required",
        ),
    ] {
        let result = sandbox.command().args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(code), "{args:?}: {result:?}");
        let stderr = String::from_utf8(result.stderr).unwrap();
        assert_eq!(stderr.lines().count(), 1);
        assert!(stderr.contains(expected), "{args:?}: {stderr}");
        if code == 0 {
            assert_eq!(
                String::from_utf8(result.stdout).unwrap(),
                "{\"verb\":\"links\",\"ok\":true,\"report\":\"problems\",\"count\":0,\"matches\":[]}"
            );
        } else {
            assert!(result.stdout.is_empty(), "{args:?}");
        }
    }
}
