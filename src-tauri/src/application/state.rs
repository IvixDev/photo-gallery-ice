//! The library as it is in memory, shared by the three services.
//!
//! It keeps the list of files found on disk. The disk is read in full only when asked to
//! (`replace`, at startup or with "Volver a leer el disco"); after a deletion, a restore or a move
//! only the files involved are looked at (`apply`) and the timeline and categories are rebuilt
//! in memory.
use super::settings::Settings;
use super::util::{lock, read, write};
use crate::domain::catalog::{self, FileEntry};
use crate::domain::model::{Item, Library};
use crate::domain::naming::media_kind;
use crate::domain::time::{now_ms, TimeZone};
use crate::ports::FileStore;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock};

#[derive(Default)]
struct Inner {
    /// every photo and video of the library, by full path (lowercase: Windows ignores case)
    files: BTreeMap<String, FileEntry>,
    lib: Library,
}

pub struct LibraryState {
    fs: Arc<dyn FileStore>,
    tz: Arc<dyn TimeZone>,
    settings: RwLock<Arc<Settings>>,
    inner: RwLock<Inner>,
    ops: Mutex<()>,
}

fn key(p: &Path) -> String {
    p.to_string_lossy().to_lowercase()
}

impl LibraryState {
    pub fn new(fs: Arc<dyn FileStore>, tz: Arc<dyn TimeZone>, settings: Settings) -> Self {
        LibraryState { fs, tz, settings: RwLock::new(Arc::new(settings)), inner: RwLock::new(Inner::default()), ops: Mutex::new(()) }
    }

    pub fn settings(&self) -> Arc<Settings> {
        read(&self.settings).clone()
    }

    pub fn update_settings(&self, change: impl FnOnce(&mut Settings)) {
        let mut current = write(&self.settings);
        let mut s = (**current).clone();
        change(&mut s);
        *current = Arc::new(s);
    }

    /// Whoever reads the whole disk or moves files holds this from start to end, one at a time
    /// (the PC and a phone may act at once). Otherwise a listing taken before a deletion could
    /// overwrite it in memory, or two moves could pick the same free name. Not re-entrant.
    pub fn exclusive(&self) -> MutexGuard<'_, ()> {
        lock(&self.ops)
    }

    pub fn tz(&self) -> &dyn TimeZone {
        &*self.tz
    }

    /// Has a library folder been chosen, and does it exist?
    pub fn has_library(&self) -> bool {
        let s = self.settings();
        !s.root.as_os_str().is_empty() && self.fs.is_dir(&s.root)
    }

    /// Reads the library under its lock.
    pub fn read<R>(&self, f: impl FnOnce(&Library) -> R) -> R {
        f(&read(&self.inner).lib)
    }

    pub fn lookup(&self, id: &str) -> Option<Arc<Item>> {
        read(&self.inner).lib.lookup(id)
    }

    /// The library items with these ids (unknown ids are skipped).
    pub fn items(&self, ids: &[String]) -> Vec<Arc<Item>> {
        let inner = read(&self.inner);
        ids.iter().filter_map(|id| inner.lib.items.get(id).cloned()).collect()
    }

    /// The trash items with these ids.
    pub fn trash_items(&self, ids: &[String]) -> Vec<Arc<Item>> {
        let inner = read(&self.inner);
        ids.iter().filter_map(|id| inner.lib.trash.get(id).cloned()).collect()
    }

    /// A whole new listing of the disk.
    pub fn replace(&self, entries: Vec<FileEntry>) {
        let s = self.settings();
        let mut inner = write(&self.inner);
        inner.files = entries.into_iter().map(|e| (key(&e.full), e)).collect();
        self.rebuild(&s, &mut inner);
        inner.lib.scanned_at = now_ms();
    }

    /// Some files left the library (`gone`) and others arrived (`added`): only those are looked
    /// at on disk, and the timeline and categories are rebuilt in memory.
    pub fn apply(&self, gone: &[PathBuf], added: &[PathBuf]) {
        let s = self.settings();
        let mut inner = write(&self.inner);
        for p in gone {
            inner.files.remove(&key(p));
        }
        for p in added {
            if let Some(e) = self.entry_for(&s.root, p) {
                inner.files.insert(key(p), e);
            }
        }
        self.rebuild(&s, &mut inner);
    }

    pub fn set_trash(&self, trash: HashMap<String, Arc<Item>>) {
        write(&self.inner).lib.trash = trash;
    }

    fn entry_for(&self, root: &Path, full: &Path) -> Option<FileEntry> {
        let rel = full.strip_prefix(root).ok()?;
        let name = full.file_name()?.to_string_lossy().to_string();
        media_kind(&name)?;
        let (size, mtime_ms) = self.fs.file_info(full)?;
        let parts = rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
        Some(FileEntry { full: full.to_path_buf(), rel: rel.to_string_lossy().to_string(), parts, size, mtime_ms })
    }

    fn rebuild(&self, s: &Settings, inner: &mut Inner) {
        let mut lib = catalog::build(&s.root, inner.files.values(), &s.trash_name, &*self.tz);
        lib.trash = std::mem::take(&mut inner.lib.trash);
        lib.scanned_at = inner.lib.scanned_at;
        inner.lib = lib;
    }
}
