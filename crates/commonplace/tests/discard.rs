//! The trash, for real, in a data folder of its own. One test, so
//! nothing else reads the environment while it changes.

use std::fs;

use commonplace_app::discard::Discarded;

#[test]
fn a_note_goes_to_the_trash_and_comes_back() {
    let root = std::env::temp_dir().join(format!("commonplace-trash-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let notes = root.join("notes");
    fs::create_dir_all(&notes).unwrap();
    fs::create_dir_all(root.join("data")).unwrap();
    // SAFETY: this test is the only thread that touches the environment.
    unsafe {
        std::env::set_var("HOME", &root);
        std::env::set_var("XDG_DATA_HOME", root.join("data"));
    }
    let (one, two) = (notes.join("One.md"), notes.join("Two.md"));
    fs::write(&one, "first").unwrap();
    fs::write(&two, "second").unwrap();

    let mut gone = Discarded::default();
    gone.take(&one).unwrap();
    gone.take(&two).unwrap();
    assert!(!one.exists() && !two.exists());
    assert!(gone.can_restore());

    let mut back = gone.restore().unwrap();
    back.sort();
    assert_eq!(back, [one.clone(), two.clone()]);
    assert_eq!(fs::read_to_string(&one).unwrap(), "first");
    assert_eq!(fs::read_to_string(&two).unwrap(), "second");

    // A new note in the old place is never written over.
    let three = notes.join("Three.md");
    fs::write(&three, "third").unwrap();
    let mut gone = Discarded::default();
    for path in [&one, &two, &three] {
        gone.take(path).unwrap();
    }
    fs::write(&two, "newer").unwrap();
    let result = gone.restore_available();
    assert_eq!(result.restored, [one.clone(), three.clone()]);
    assert_eq!(result.blocked[0].0, two);
    assert!(result.remaining.can_restore());
    assert_eq!(fs::read_to_string(&two).unwrap(), "newer");
    assert_eq!(fs::read_to_string(&three).unwrap(), "third");
    fs::remove_file(&two).unwrap();
    assert_eq!(
        result.remaining.restore().unwrap(),
        std::slice::from_ref(&two)
    );
    assert_eq!(fs::read_to_string(&two).unwrap(), "second");

    fs::remove_dir_all(&root).unwrap();
}
