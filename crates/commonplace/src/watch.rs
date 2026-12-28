//! File watching (spec row 72): `notify` 8.x behind
//! `notify-debouncer-full`, app-crate-only. The watcher decides WHEN
//! to reconcile, never WHAT changed: every coalesced event batch maps
//! to one "the folder may have moved" signal, and the Phase 4
//! reconcile pass (path + re-stat keying) is the truth that runs on
//! it. The module is GTK-free so the watch behavior tests headless.

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use notify::RecursiveMode;
use notify_debouncer_full::notify::RecommendedWatcher;
use notify_debouncer_full::{Debouncer, RecommendedCache, new_debouncer};

/// The coalesced signal a consumer acts on. Events carry no payload
/// on purpose: the reconcile rescans and diffs by path, so an event
/// batch is only ever "look again".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FolderMoved;

/// The handle: dropping it stops watching. The debouncer must stay
/// alive for the watcher to run (notify's watch is bound to it).
pub struct WatchHandle {
    debouncer: Debouncer<RecommendedWatcher, RecommendedCache>,
    folder: PathBuf,
    root: Option<Identity>,
}

/// Which folder this is, whatever its name. The creation time tells
/// apart two that got the same number one after the other.
type Identity = (u64, u64, Option<SystemTime>);

fn identity(folder: &Path) -> Option<Identity> {
    let about = fs::metadata(folder).ok()?;
    Some((about.dev(), about.ino(), about.created().ok()))
}

impl WatchHandle {
    /// Watch the folder that has the name now, when it is not the one
    /// it was. The watch goes with the old folder when a sync or a
    /// restore puts another in its place. Call this on every signal,
    /// before reading the folder.
    pub fn follow(&mut self) {
        let now = identity(&self.folder);
        if now.is_none() || now == self.root {
            return;
        }
        let _ = self.debouncer.unwatch(&self.folder);
        if self
            .debouncer
            .watch(&self.folder, RecursiveMode::Recursive)
            .is_ok()
        {
            self.root = now;
        }
    }
}

/// Watch `folder` recursively; every debounced event batch (files
/// created, written, renamed, removed) sends [`FolderMoved`] to `tx`.
/// The debounce window coalesces the Create+Rename pairs that
/// atomic-rename saves arrive as (crates §2), so one logical save is
/// one signal.
pub fn spawn(
    folder: &Path,
    debounce: Duration,
    on_move: impl Fn(FolderMoved) + Send + 'static,
) -> Result<WatchHandle, notify::Error> {
    let mut debouncer: Debouncer<RecommendedWatcher, RecommendedCache> = new_debouncer(
        debounce,
        None,
        move |result: notify_debouncer_full::DebounceEventResult| {
            if let Ok(events) = result
                && events.iter().any(|event| !event.event.kind.is_access())
            {
                on_move(FolderMoved);
            }
        },
    )?;
    let root = identity(folder);
    debouncer.watch(folder, RecursiveMode::Recursive)?;
    // The parent says when the folder itself goes or comes back
    // (upstream's FSEvents root watcher, map §1.1), and `follow` moves
    // the watch.
    let _ = debouncer.watch(
        Path::new(folder.parent().unwrap_or(folder)),
        RecursiveMode::NonRecursive,
    );
    Ok(WatchHandle {
        debouncer,
        folder: folder.to_owned(),
        root,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::mpsc;
    use std::time::Instant;

    fn scratch(tag: &str) -> PathBuf {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "commonplace-watch-{}-{}-{}",
            tag,
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn recv_signal(rx: &mpsc::Receiver<FolderMoved>, timeout: Duration) -> bool {
        let deadline = Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return false;
            }
            match rx.recv_timeout(remaining.min(Duration::from_millis(100))) {
                Ok(FolderMoved) => return true,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    #[test]
    fn external_write_signals_reconcile() {
        let dir = scratch("write");
        let (tx, rx) = mpsc::channel();
        let _handle = spawn(&dir, Duration::from_millis(100), move |moved| {
            let _ = tx.send(moved);
        })
        .unwrap();

        // Give inotify a beat to arm, then write like an external
        // editor would: temp file + rename (the atomic-save shape).
        std::thread::sleep(Duration::from_millis(150));
        let tmp = dir.join(".tmp-note");
        fs::write(&tmp, "content\n").unwrap();
        fs::rename(&tmp, dir.join("Note.md")).unwrap();

        assert!(
            recv_signal(&rx, Duration::from_secs(5)),
            "the write signaled"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn external_rename_and_remove_signal_reconcile() {
        let dir = scratch("rename");
        fs::write(dir.join("A.md"), "a\n").unwrap();
        let (tx, rx) = mpsc::channel();
        let _handle = spawn(&dir, Duration::from_millis(100), move |moved| {
            let _ = tx.send(moved);
        })
        .unwrap();
        std::thread::sleep(Duration::from_millis(150));

        fs::rename(dir.join("A.md"), dir.join("B.md")).unwrap();
        assert!(
            recv_signal(&rx, Duration::from_secs(5)),
            "the rename signaled"
        );

        fs::remove_file(dir.join("B.md")).unwrap();
        assert!(
            recv_signal(&rx, Duration::from_secs(5)),
            "the remove signaled"
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A folder replaced by another of the same name is watched too,
    /// also when the name was free for a while (#17).
    #[test]
    fn the_watch_follows_a_replaced_folder() {
        let parent = scratch("replace");
        let notes = parent.join("notes");
        fs::create_dir(&notes).unwrap();
        let (tx, rx) = mpsc::channel();
        let mut handle = spawn(&notes, Duration::from_millis(60), move |moved| {
            let _ = tx.send(moved);
        })
        .unwrap();
        let quiet = |rx: &mpsc::Receiver<FolderMoved>, handle: &mut WatchHandle| {
            while rx.recv_timeout(Duration::from_millis(300)).is_ok() {
                handle.follow();
            }
        };
        for (round, pause) in [(0, 0), (1, 200)] {
            fs::rename(&notes, parent.join(format!("old-{round}"))).unwrap();
            std::thread::sleep(Duration::from_millis(pause));
            fs::create_dir(&notes).unwrap();
            assert!(
                recv_signal(&rx, Duration::from_secs(5)),
                "the swap signaled"
            );
            handle.follow();
            quiet(&rx, &mut handle);
            fs::write(notes.join("Second.md"), "x").unwrap();
            assert!(
                recv_signal(&rx, Duration::from_secs(5)),
                "round {round}: a write in the new folder signaled"
            );
            quiet(&rx, &mut handle);
        }
        fs::remove_dir_all(&parent).unwrap();
    }
}
