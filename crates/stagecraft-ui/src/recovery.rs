//! Autosave and crash recovery. While the document has unsaved changes the app writes a copy
//! every [`INTERVAL`] to `<data dir>/StageCraft/recovery/<pid>.stagecraft`, with
//! `<pid>.json` naming the file it is a copy of. The copy goes on a worker thread (the
//! document is a persistent map, so the clone is cheap). Saving, a new or opened document
//! without changes, and a normal quit remove the copy; what is left belongs to an instance
//! that ended without quitting, and the next launch offers to restore it (`doc.open
//! {restore: true}`: the document gets its old file back and counts as unsaved). Each
//! instance holds an exclusive lock on `<pid>.lock` while it runs, so a copy whose lock can
//! be taken was left by an instance that is gone (no network, no process table; the system
//! drops the lock when a process ends, however it ends).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use stagecraft_core::Engine;

/// How often unsaved changes are copied.
pub const INTERVAL: Duration = Duration::from_secs(60);

/// What `<pid>.json` says about the copy next to it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The document's own file; `None` = untitled.
    pub file: Option<PathBuf>,
    /// Unix seconds of the copy.
    pub saved: u64,
}

/// A copy a previous instance left behind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub copy: PathBuf,
    pub entry: Entry,
}

impl Found {
    /// Remove the copy and its note.
    pub fn discard(&self) {
        let _ = std::fs::remove_file(&self.copy);
        let _ = std::fs::remove_file(self.copy.with_extension("json"));
    }
}

pub fn dir() -> PathBuf {
    stagecraft_control::discovery::base_dir().join("recovery")
}

/// This instance's autosave.
pub struct Autosave {
    dir: PathBuf,
    pid: u32,
    /// The journal length and file of the last copy; `None` = no copy on disk.
    written: Option<(usize, Option<PathBuf>)>,
    last: Instant,
    /// `<pid>.lock`, locked while this instance runs.
    _lock: Option<std::fs::File>,
}

impl Autosave {
    pub fn new(dir: PathBuf) -> Self {
        let pid = std::process::id();
        let lock = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::File::create(dir.join(format!("{pid}.lock"))))
            .and_then(|f| f.try_lock().map(|_| f).map_err(std::io::Error::other));
        if let Err(e) = &lock {
            eprintln!("stagecraft: autosave lock: {e}");
        }
        Self { dir, pid, written: None, last: Instant::now(), _lock: lock.ok() }
    }

    fn copy_path(&self) -> PathBuf {
        self.dir.join(format!("{}.stagecraft", self.pid))
    }

    /// Call every frame: copies the document when it has changed for a while, removes the copy
    /// once nothing is unsaved. Returns when to look again.
    pub fn tick(&mut self, engine: &Engine, now: Instant) -> Option<Duration> {
        if !engine.dirty() {
            if self.written.take().is_some() {
                self.remove();
            }
            self.last = now;
            return None;
        }
        let state = (engine.journal().len(), engine.path().cloned());
        let due = self.last + INTERVAL;
        if self.written.as_ref() == Some(&state) {
            return None;
        }
        if now < due {
            return Some(due - now);
        }
        self.last = now;
        self.written = Some(state.clone());
        let doc = engine.doc().clone();
        let (dir, copy) = (self.dir.clone(), self.copy_path());
        let entry = Entry { file: state.1, saved: unix_now() };
        std::thread::spawn(move || {
            if let Err(e) = write(&dir, &copy, &doc, &entry) {
                eprintln!("stagecraft: autosave: {e}");
            }
        });
        None
    }

    /// Remove this instance's copy (saved, or quitting normally).
    pub fn remove(&self) {
        Found { copy: self.copy_path(), entry: Entry { file: None, saved: 0 } }.discard();
    }
}

impl Drop for Autosave {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(self.dir.join(format!("{}.lock", self.pid)));
    }
}

fn write(dir: &Path, copy: &Path, doc: &stagecraft_core::Document, entry: &Entry) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    stagecraft_core::file::save_with(doc, copy, None).map_err(|e| e.message)?;
    let json = serde_json::to_vec_pretty(entry).map_err(|e| e.to_string())?;
    stagecraft_core::file::write_atomic(&copy.with_extension("json"), &json).map_err(|e| e.message)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether the instance that wrote `copy` still runs: it holds the lock next to it.
fn owner_runs(copy: &Path) -> bool {
    let Ok(f) = std::fs::File::open(copy.with_extension("lock")) else { return false };
    match f.try_lock() {
        Ok(()) => false,
        Err(std::fs::TryLockError::WouldBlock) => true,
        Err(std::fs::TryLockError::Error(_)) => false,
    }
}

/// Copies in `dir` whose instance has ended, newest first. Call before this instance's
/// [`Autosave::new`]: a reused process id would otherwise look alive.
pub fn left_behind(dir: &Path) -> Vec<Found> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Found> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "stagecraft"))
        .filter(|p| !owner_runs(p))
        .filter_map(|copy| {
            let entry =
                std::fs::read(copy.with_extension("json")).ok().and_then(|b| serde_json::from_slice(&b).ok())?;
            Some(Found { copy, entry })
        })
        .collect();
    out.sort_by_key(|f| std::cmp::Reverse(f.entry.saved));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_dirty_document_is_copied_and_the_copy_goes_when_saved() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("recovery");
        let mut auto = Autosave::new(dir.clone());
        let mut e = Engine::new();
        let t0 = Instant::now();
        assert_eq!(auto.tick(&e, t0), None, "nothing unsaved");
        e.execute("layer.create", json!({ "name": "Changed" })).unwrap();
        assert!(auto.tick(&e, t0).is_some(), "waits for the interval");
        assert_eq!(auto.tick(&e, t0 + INTERVAL), None);
        // The worker writes; wait for it.
        let copy = dir.join(format!("{}.stagecraft", std::process::id()));
        for _ in 0..200 {
            if copy.with_extension("json").exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(left_behind(&dir).is_empty(), "the copy of an instance that runs stays");
        // Another process would take the lock once this one ends; here, a file handle of
        // our own that is not the holder's shows the same.
        let lock = dir.join(format!("{}.lock", std::process::id()));
        let held = std::fs::File::open(&lock).unwrap();
        assert!(held.try_lock().is_err(), "held while the autosave lives");
        drop(held);
        let written = auto.written.clone();
        drop(auto);
        assert!(!lock.exists());
        let found = left_behind(&dir);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].entry.file, None);
        let mut auto = Autosave::new(tmp.path().join("other"));
        auto.written = written;
        auto.dir = dir.clone();

        let mut restored = Engine::new();
        let path = tmp.path().join("plan.stagecraft");
        restored.execute("doc.open", json!({ "path": found[0].copy, "restore": true, "file": path })).unwrap();
        assert!(restored.dirty());
        assert_eq!(restored.path(), Some(&path));
        assert!(restored.doc().layers.values().any(|l| l.name == "Changed"));

        e.execute("doc.save", json!({ "path": path })).unwrap();
        auto.tick(&e, t0 + INTERVAL * 2);
        assert!(!copy.exists(), "saved: the copy is gone");
    }
}
