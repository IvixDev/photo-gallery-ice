//! Trash service: send to the trash and restore. Nothing is ever deleted for good.
//!
//! Each library has its own trash: a `Papelera` folder inside the chosen folder (left out of the
//! timeline and categories). Its index (`.trash.json`) records where each file came from, and it
//! is written before any file moves, so a file is never in the trash without that record.
use super::settings::Settings;
use super::state::LibraryState;
use super::util::{prune_empty, rel_of, same_dir, unique_path};
use super::Failures;
use crate::domain::catalog::{make_item, FileEntry};
use crate::domain::model::{safe_relative, trash_id, Item, TrashEntry};
use crate::domain::naming::media_kind;
use crate::domain::time::now_ms;
use crate::ports::FileStore;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const INDEX: &str = ".trash.json";
/// Index name used by versions before 1.1.
const OLD_INDEX: &str = ".papelera.json";
const DAMAGED_INDEX: &str = ".trash.json.damaged";

pub struct TrashOutcome {
    pub moved: Vec<String>,
    pub trash_ids: Vec<String>,
    pub errors: Failures,
    pub trash_count: usize,
}

pub struct RestoreOutcome {
    pub restored: Vec<String>,
    pub errors: Failures,
    pub trash_count: usize,
}

pub struct TrashService {
    state: Arc<LibraryState>,
    fs: Arc<dyn FileStore>,
    /// trash folders used by older versions outside the library (1.2.0 kept one next to the app)
    legacy: Vec<PathBuf>,
}

/// The trash of a library.
fn trash_of(s: &Settings) -> Option<PathBuf> {
    (!s.root.as_os_str().is_empty()).then(|| s.root.join(&s.trash_name))
}

impl TrashService {
    pub fn new(state: Arc<LibraryState>, fs: Arc<dyn FileStore>, legacy: Vec<PathBuf>) -> Self {
        TrashService { state, fs, legacy }
    }

    /// The current library's trash folder (none until a folder is chosen).
    pub fn dir(&self) -> Option<PathBuf> {
        trash_of(&self.state.settings())
    }

    /// The trash folder, created if needed, to show it in the file browser.
    pub fn folder_to_open(&self) -> Option<PathBuf> {
        let dir = self.dir().filter(|_| self.state.has_library())?;
        let _ = self.fs.create_dir_all(&dir);
        Some(dir)
    }

    /// The records of a trash folder. An index that exists but can't be read is an error, never an
    /// empty trash: writing over it would lose where every file came from. A damaged one is set
    /// aside (`.trash.json.damaged`) and a new one starts.
    fn read_index(&self, dir: &Path) -> Result<Vec<TrashEntry>, String> {
        let Some(file) = [INDEX, OLD_INDEX].map(|n| dir.join(n)).into_iter().find(|f| self.fs.exists(f)) else { return Ok(vec![]) };
        let text = self.fs.read_text(&file).ok_or("No se ha podido leer el índice de la papelera. Inténtalo otra vez.")?;
        match serde_json::from_str(&text) {
            Ok(entries) => Ok(entries),
            Err(e) => {
                let aside = unique_path(&*self.fs, &dir.join(DAMAGED_INDEX), &mut HashSet::new());
                eprintln!("[galeria] the trash index is damaged ({e}); kept as {}", aside.display());
                self.fs.move_file(&file, &aside)?;
                Ok(vec![])
            }
        }
    }

    fn write_index(&self, dir: &Path, entries: &[TrashEntry]) -> Result<(), String> {
        self.fs.create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
        self.fs.write_atomic(&dir.join(INDEX), json.as_bytes())?;
        self.fs.remove_file(&dir.join(OLD_INDEX));
        Ok(())
    }

    /// Reads the trash index again (only the trash, not the library) and drops records of files
    /// that are no longer there or are not valid. The caller holds `LibraryState::exclusive`.
    pub(super) fn reload(&self) {
        self.state.set_trash(self.load());
    }

    fn load(&self) -> HashMap<String, Arc<Item>> {
        let mut out = HashMap::new();
        let Some(trash) = self.dir().filter(|_| self.state.has_library()) else { return out };
        let index = match self.read_index(&trash) {
            Ok(i) => i,
            Err(e) => {
                eprintln!("[galeria] {e}");
                return out;
            }
        };
        let mut keep = Vec::new();
        for e in &index {
            let (Some(rel), Some(_)) = (safe_relative(&e.trash_rel), safe_relative(&e.original_rel)) else {
                eprintln!("[galeria] ignored a trash entry with an invalid path");
                continue;
            };
            let full = trash.join(rel);
            let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            // only photos and videos: a tampered index must not offer a program to open
            if media_kind(&name).is_none() {
                continue;
            }
            let Some((size, mtime_ms)) = self.fs.file_info(&full) else { continue };
            let entry = FileEntry { full, rel: e.trash_rel.clone(), parts: vec![name], size, mtime_ms };
            let mut it = make_item(&entry, None, self.state.tz());
            it.id = trash_id(&e.trash_rel);
            it.original_rel = Some(e.original_rel.clone());
            it.deleted_at = Some(e.deleted_at);
            out.insert(it.id.clone(), Arc::new(it));
            keep.push(e.clone());
        }
        if keep.len() != index.len() {
            let _ = self.write_index(&trash, &keep);
        }
        out
    }

    fn count(&self) -> usize {
        self.state.read(|l| l.trash.len())
    }

    /// Moves items of the library to the trash.
    pub fn move_to_trash(&self, ids: &[String]) -> Result<TrashOutcome, String> {
        let _op = self.state.exclusive();
        let items = self.state.items(ids);
        let mut out = TrashOutcome { moved: vec![], trash_ids: vec![], errors: vec![], trash_count: 0 };
        let Some(trash) = self.dir() else { return Ok(out) };
        let mut index = self.read_index(&trash)?;
        let mut planned = HashSet::new();
        let mut plan = Vec::new();
        for it in items {
            let Some(rel) = safe_relative(&it.rel) else {
                out.errors.push((it.id.clone(), "Ruta no válida".into()));
                continue;
            };
            let dst = unique_path(&*self.fs, &trash.join(rel), &mut planned);
            let trash_rel = rel_of(&trash, &dst);
            index.push(TrashEntry { trash_rel: trash_rel.clone(), original_rel: it.rel.clone(), deleted_at: now_ms(), library: None });
            plan.push((it, dst, trash_rel));
        }
        if plan.is_empty() {
            out.trash_count = self.count();
            return Ok(out);
        }
        self.write_index(&trash, &index)?;
        let mut gone = Vec::new();
        for (it, dst, trash_rel) in plan {
            match self.fs.move_file(&it.full, &dst) {
                Ok(()) => {
                    out.trash_ids.push(trash_id(&trash_rel));
                    out.moved.push(it.id.clone());
                    gone.push(it.full.clone());
                }
                Err(e) => out.errors.push((it.id.clone(), e)),
            }
        }
        // what moved has moved: memory follows the disk (and `reload` drops the records of what didn't move)
        self.state.apply(&gone, &[]);
        self.reload();
        out.trash_count = self.count();
        Ok(out)
    }

    /// Puts items from the trash back where they were in the library.
    pub fn restore(&self, ids: &[String]) -> Result<RestoreOutcome, String> {
        let _op = self.state.exclusive();
        let items = self.state.trash_items(ids);
        let root = self.state.settings().root.clone();
        let mut out = RestoreOutcome { restored: vec![], errors: vec![], trash_count: 0 };
        let Some(trash) = self.dir() else { return Ok(out) };
        let mut index = self.read_index(&trash)?;
        let mut planned = HashSet::new();
        let mut added = Vec::new();
        for it in items {
            let Some(pos) = index.iter().position(|e| trash_id(&e.trash_rel) == it.id) else { continue };
            let Some(orig) = safe_relative(&index[pos].original_rel) else {
                out.errors.push((it.id.clone(), "Ruta no válida".into()));
                continue;
            };
            let dst = unique_path(&*self.fs, &root.join(orig), &mut planned);
            match self.fs.move_file(&it.full, &dst) {
                Ok(()) => {
                    index.remove(pos);
                    out.restored.push(it.id.clone());
                    added.push(dst);
                    prune_empty(&*self.fs, &trash, it.full.parent(), false);
                }
                Err(e) => out.errors.push((it.id.clone(), e)),
            }
        }
        // memory follows the disk even if the index can't be written (its stale records are dropped on reading)
        let saved = self.write_index(&trash, &index);
        self.state.apply(&[], &added);
        self.reload();
        saved?;
        out.trash_count = self.count();
        Ok(out)
    }

    /// Version 1.2.0 kept one trash next to the app for every library. What came from the current
    /// library moves into its own trash; entries of other libraries wait until that library is opened.
    /// The caller holds `LibraryState::exclusive`.
    pub(super) fn migrate_legacy(&self, s: &Settings) {
        let Some(trash) = trash_of(s) else { return };
        for old in &self.legacy {
            if same_dir(old, &trash) || !self.fs.exists(&old.join(INDEX)) {
                continue;
            }
            let (Ok(mut index), Ok(old_index)) = (self.read_index(&trash), self.read_index(old)) else { continue };
            let mut planned = HashSet::new();
            let mut plan = Vec::new();
            let mut left = Vec::new();
            for e in old_index {
                let mine = e.library.as_deref().is_some_and(|l| same_dir(Path::new(l), &s.root));
                let (Some(rel), Some(_)) = (safe_relative(&e.trash_rel), safe_relative(&e.original_rel)) else {
                    left.push(e);
                    continue;
                };
                let src = old.join(&rel);
                if !self.fs.exists(&src) {
                    continue; // nothing left to move: the record goes
                }
                if !mine {
                    left.push(e);
                    continue;
                }
                let dst = unique_path(&*self.fs, &trash.join(&rel), &mut planned);
                let trash_rel = rel_of(&trash, &dst);
                index.push(TrashEntry { trash_rel: trash_rel.clone(), original_rel: e.original_rel.clone(), deleted_at: e.deleted_at, library: None });
                plan.push((e, src, dst, trash_rel));
            }
            // the record is written in the new trash before any file moves
            if !plan.is_empty() && self.write_index(&trash, &index).is_err() {
                continue;
            }
            let (mut moved, mut failed) = (0, HashSet::new());
            for (e, src, dst, trash_rel) in plan {
                if self.fs.move_file(&src, &dst).is_ok() {
                    moved += 1;
                    prune_empty(&*self.fs, old, src.parent(), false);
                } else {
                    failed.insert(trash_rel);
                    left.push(e);
                }
            }
            if !failed.is_empty() {
                index.retain(|e| !failed.contains(&e.trash_rel));
                let _ = self.write_index(&trash, &index);
            }
            // the old index keeps only what stays there
            if left.is_empty() {
                self.fs.remove_file(&old.join(INDEX));
                self.fs.remove_dir_if_empty(old);
            } else if let Ok(json) = serde_json::to_string_pretty(&left) {
                let _ = self.fs.write_atomic(&old.join(INDEX), json.as_bytes());
            }
            if moved > 0 {
                eprintln!("[galeria] moved {moved} files from {} into {}", old.display(), trash.display());
            }
        }
    }
}
