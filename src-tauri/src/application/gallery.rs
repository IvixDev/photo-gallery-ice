//! The gallery's use cases: read the library, send to the trash and restore, move between
//! categories and undo. Everything goes through the ports, so it can be tested with a temporary folder.
//!
//! Each library has its own trash: a `Papelera` folder inside the chosen folder (left out of the
//! timeline and categories). Its index (`.trash.json`) records where each file came from.
use super::settings::Settings;
use crate::domain::catalog::{self, make_item, year_month, FileEntry};
use crate::domain::model::{safe_relative, trash_id, Item, Library, TrashEntry};
use crate::domain::naming::{event_folder_name, month_folder_name, parse_subfolder, validate_category_name, year_prefix, Kind};
use crate::domain::time::{now_ms, TimeZone};
use crate::ports::{BoxFuture, FileStore, SettingsStore, Thumbnailer};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

const INDEX: &str = ".trash.json";
/// Index name used by versions before 1.1.
const OLD_INDEX: &str = ".papelera.json";
/// How many moves can be undone.
const UNDO_DEPTH: u64 = 20;

/// A problem caused by the request (shown to the user as is) or by the disk.
#[derive(Debug, PartialEq)]
pub enum Error {
    BadRequest(String),
    Failed(String),
}

pub type Failures = Vec<(String, String)>;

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

/// Where items are moved to.
pub enum Destination {
    /// back to the timeline: their year and month folder
    Timeline,
    /// an existing category
    Category(String),
    /// a new category
    New { name: String, kind: Kind },
}

pub struct MoveOutcome {
    pub moved: usize,
    pub errors: Failures,
    pub undo: u64,
    /// the destination category (id, name), when there is one
    pub category: Option<(String, String)>,
}

#[derive(Default)]
struct UndoLog {
    last: u64,
    batches: HashMap<u64, Vec<(PathBuf, PathBuf)>>,
}

pub struct Gallery {
    fs: Arc<dyn FileStore>,
    tz: Arc<dyn TimeZone>,
    store: Arc<dyn SettingsStore>,
    thumbs: Arc<dyn Thumbnailer>,
    settings: RwLock<Arc<Settings>>,
    /// trash folders used by older versions outside the library (1.2.0 kept one next to the app)
    legacy_trash: Vec<PathBuf>,
    lib: RwLock<Library>,
    scan_lock: Mutex<()>,
    /// serialises every change to the trash (the PC and a phone may act at once)
    trash_lock: Mutex<()>,
    undo: Mutex<UndoLog>,
}

// Locks that survive a panic elsewhere instead of bringing the app down.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}
fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

fn rel_of(base: &Path, full: &Path) -> String {
    full.strip_prefix(base).unwrap_or(full).to_string_lossy().to_string()
}

fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    n(a) == n(b)
}

/// The trash of a library.
fn trash_of(s: &Settings) -> Option<PathBuf> {
    (!s.root.as_os_str().is_empty()).then(|| s.root.join(&s.trash_name))
}

impl Gallery {
    pub fn new(
        fs: Arc<dyn FileStore>,
        tz: Arc<dyn TimeZone>,
        store: Arc<dyn SettingsStore>,
        thumbs: Arc<dyn Thumbnailer>,
        settings: Settings,
        legacy_trash: Vec<PathBuf>,
    ) -> Self {
        Gallery {
            fs,
            tz,
            store,
            thumbs,
            settings: RwLock::new(Arc::new(settings)),
            legacy_trash,
            lib: RwLock::new(Library::default()),
            scan_lock: Mutex::new(()),
            trash_lock: Mutex::new(()),
            undo: Mutex::new(UndoLog::default()),
        }
    }

    pub fn settings(&self) -> Arc<Settings> {
        read(&self.settings).clone()
    }

    /// The current library's trash folder (none until a folder is chosen).
    pub fn trash_dir(&self) -> Option<PathBuf> {
        trash_of(&self.settings())
    }

    /// Has a library folder been chosen, and does it exist?
    pub fn has_library(&self) -> bool {
        let s = self.settings();
        !s.root.as_os_str().is_empty() && self.fs.is_dir(&s.root)
    }

    /// Reads the library under its lock.
    pub fn read<R>(&self, f: impl FnOnce(&Library) -> R) -> R {
        f(&read(&self.lib))
    }

    pub fn lookup(&self, id: &str) -> Option<Arc<Item>> {
        read(&self.lib).lookup(id)
    }

    // ------------------------------------------------------------------ reading the library

    /// Reads the disk and the trash again (or only if nothing has been read yet).
    pub fn rescan(&self, only_if_empty: bool) -> Result<(), String> {
        let _scan = lock(&self.scan_lock);
        if only_if_empty && read(&self.lib).scanned_at != 0 {
            return Ok(());
        }
        let s = self.settings();
        let t0 = std::time::Instant::now();
        let mut lib = if self.has_library() {
            self.migrate_app_trash(&s);
            let mut entries = self.fs.list_media(&s.root)?;
            // the thumbnail cache, if it happens to be inside the library (the trash is left out by catalog::build)
            entries.retain(|e| !e.full.starts_with(&s.data_dir));
            catalog::build(&s.root, entries, &s.trash_name, &*self.tz)
        } else {
            Library::default()
        };
        lib.trash = self.load_trash();
        self.thumbs.prefetch(lib.all_items());
        lib.scanned_at = now_ms();
        eprintln!("[galeria] scanned {} files in {} ms", lib.items.len(), t0.elapsed().as_millis());
        *write(&self.lib) = lib;
        Ok(())
    }

    pub fn thumbnail(&self, id: &str) -> Option<BoxFuture<Result<PathBuf, String>>> {
        self.lookup(id).map(|it| self.thumbs.thumbnail(it))
    }

    pub fn preview(&self, id: &str) -> Option<BoxFuture<Result<PathBuf, String>>> {
        self.lookup(id).map(|it| self.thumbs.preview(it))
    }

    pub fn thumbnail_status(&self) -> serde_json::Value {
        self.thumbs.status()
    }

    // ------------------------------------------------------------------ settings

    /// Switches to another library folder (and remembers it).
    pub fn set_root(&self, root: PathBuf) -> Result<usize, Error> {
        if !self.fs.is_dir(&root) {
            return Err(Error::BadRequest("Esa carpeta no existe".into()));
        }
        self.store.save_library_root(&root).map_err(|e| Error::Failed(format!("No se pudo guardar la configuración: {e}")))?;
        let mut s = (*self.settings()).clone();
        s.root = root;
        *write(&self.settings) = Arc::new(s);
        lock(&self.undo).batches.clear();
        self.rescan(false).map_err(Error::Failed)?;
        Ok(read(&self.lib).items.len())
    }

    pub fn set_lan_access(&self, on: bool) -> Result<(), String> {
        self.store.save_lan_access(on)?;
        let mut s = (*self.settings()).clone();
        s.lan_access = on;
        *write(&self.settings) = Arc::new(s);
        Ok(())
    }

    // ------------------------------------------------------------------ trash

    fn read_index(&self, dir: &Path) -> Vec<TrashEntry> {
        let text = self.fs.read_text(&dir.join(INDEX)).or_else(|| self.fs.read_text(&dir.join(OLD_INDEX)));
        text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    fn write_index(&self, dir: &Path, entries: &[TrashEntry]) -> Result<(), String> {
        self.fs.create_dir_all(dir)?;
        let json = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
        self.fs.write_atomic(&dir.join(INDEX), json.as_bytes())?;
        self.fs.remove_file(&dir.join(OLD_INDEX));
        Ok(())
    }

    /// A free name: "a.jpg", else "a (2).jpg", "a (3).jpg"... (also avoiding names already planned).
    fn unique_path(&self, p: &Path, planned: &mut HashSet<PathBuf>) -> PathBuf {
        let free = |c: &Path, planned: &HashSet<PathBuf>| !self.fs.exists(c) && !planned.contains(c);
        let out = if free(p, planned) {
            p.to_path_buf()
        } else {
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            let dir = p.parent().unwrap_or(Path::new("."));
            (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|c| free(c, planned)).expect("a free name")
        };
        planned.insert(out.clone());
        out
    }

    /// Removes folders left empty, from `from` up to (not including) `stop`; never above it.
    fn prune_empty(&self, stop: &Path, from: Option<&Path>, keep_top_level: bool) {
        let mut dir = from.map(Path::to_path_buf);
        while let Some(d) = dir {
            if !d.starts_with(stop) || d == stop || (keep_top_level && d.parent() == Some(stop)) || !self.fs.remove_dir_if_empty(&d) {
                break;
            }
            dir = d.parent().map(Path::to_path_buf);
        }
    }

    /// The trash as items (and drops from the index anything no longer in the folder or not valid).
    pub fn load_trash(&self) -> HashMap<String, Arc<Item>> {
        let _t = lock(&self.trash_lock);
        let mut out = HashMap::new();
        let Some(trash) = self.trash_dir().filter(|_| self.has_library()) else { return out };
        let index = self.read_index(&trash);
        let mut keep = Vec::new();
        for e in &index {
            let (Some(rel), Some(_)) = (safe_relative(&e.trash_rel), safe_relative(&e.original_rel)) else {
                eprintln!("[galeria] ignored a trash entry with an invalid path");
                continue;
            };
            let full = trash.join(rel);
            let Some((size, mtime_ms)) = self.fs.file_info(&full) else { continue };
            let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let entry = FileEntry { full, rel: e.trash_rel.clone(), parts: vec![name], size, mtime_ms };
            let mut it = make_item(&entry, None, &*self.tz);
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

    /// Moves items of the library to the trash. The index is written before the files move,
    /// so a file is never in the trash without a record of where it came from.
    pub fn move_to_trash(&self, ids: &[String]) -> Result<TrashOutcome, String> {
        let items: Vec<Arc<Item>> = {
            let lib = read(&self.lib);
            ids.iter().filter_map(|id| lib.items.get(id).cloned()).collect()
        };
        let mut out = TrashOutcome { moved: vec![], trash_ids: vec![], errors: vec![], trash_count: 0 };
        let Some(trash) = self.trash_dir() else { return Ok(out) };
        {
            let _t = lock(&self.trash_lock);
            let mut index = self.read_index(&trash);
            let mut planned = HashSet::new();
            let mut plan = Vec::new();
            for it in items {
                let Some(rel) = safe_relative(&it.rel) else {
                    out.errors.push((it.id.clone(), "Ruta no válida".into()));
                    continue;
                };
                let dst = self.unique_path(&trash.join(rel), &mut planned);
                let trash_rel = rel_of(&trash, &dst);
                index.push(TrashEntry { trash_rel: trash_rel.clone(), original_rel: it.rel.clone(), deleted_at: now_ms(), library: None });
                plan.push((it, dst, trash_rel));
            }
            if plan.is_empty() {
                return Ok(out);
            }
            self.write_index(&trash, &index)?;
            let mut failed = HashSet::new();
            for (it, dst, trash_rel) in plan {
                match self.fs.move_file(&it.full, &dst) {
                    Ok(()) => {
                        out.trash_ids.push(trash_id(&trash_rel));
                        out.moved.push(it.id.clone());
                    }
                    Err(e) => {
                        failed.insert(trash_rel);
                        out.errors.push((it.id.clone(), e));
                    }
                }
            }
            if !failed.is_empty() {
                index.retain(|e| !failed.contains(&e.trash_rel));
                self.write_index(&trash, &index)?;
            }
        }
        let in_trash = self.load_trash();
        let mut lib = write(&self.lib);
        lib.remove(&out.moved);
        lib.trash = in_trash;
        out.trash_count = lib.trash.len();
        Ok(out)
    }

    /// Puts items from the trash back where they were in the library.
    pub fn restore(&self, ids: &[String]) -> Result<RestoreOutcome, String> {
        let items: Vec<Arc<Item>> = {
            let lib = read(&self.lib);
            ids.iter().filter_map(|id| lib.trash.get(id).cloned()).collect()
        };
        let root = self.settings().root.clone();
        let mut out = RestoreOutcome { restored: vec![], errors: vec![], trash_count: 0 };
        let Some(trash) = self.trash_dir() else { return Ok(out) };
        {
            let _t = lock(&self.trash_lock);
            let mut index = self.read_index(&trash);
            let mut planned = HashSet::new();
            for it in items {
                let Some(pos) = index.iter().position(|e| trash_id(&e.trash_rel) == it.id) else { continue };
                let e = index[pos].clone();
                let Some(orig) = safe_relative(&e.original_rel) else {
                    out.errors.push((it.id.clone(), "Ruta no válida".into()));
                    continue;
                };
                let dst = self.unique_path(&root.join(orig), &mut planned);
                match self.fs.move_file(&it.full, &dst) {
                    Ok(()) => {
                        index.remove(pos);
                        out.restored.push(it.id.clone());
                        self.prune_empty(&trash, it.full.parent(), false);
                    }
                    Err(e) => out.errors.push((it.id.clone(), e)),
                }
            }
            self.write_index(&trash, &index)?;
        }
        self.rescan(false)?;
        out.trash_count = read(&self.lib).trash.len();
        Ok(out)
    }

    /// Version 1.2.0 kept one trash next to the app for every library. What came from the current
    /// library moves into its own trash; entries of other libraries wait until that library is opened.
    fn migrate_app_trash(&self, s: &Settings) {
        let Some(trash) = trash_of(s) else { return };
        for old in &self.legacy_trash {
            if same_dir(old, &trash) || !self.fs.exists(&old.join(INDEX)) {
                continue;
            }
            let _t = lock(&self.trash_lock);
            let mut index = self.read_index(&trash);
            let mut planned = HashSet::new();
            let mut plan = Vec::new();
            let mut left = Vec::new();
            for e in self.read_index(old) {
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
                let dst = self.unique_path(&trash.join(&rel), &mut planned);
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
                    self.prune_empty(old, src.parent(), false);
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

    // ------------------------------------------------------------------ moving between categories

    /// The year folder in the root ("2024" or "2024 (anything)"); "2024" if there is none.
    fn year_dir(&self, root: &Path, year: i32) -> PathBuf {
        let mut found: Vec<String> = self.fs.subdirs(root).into_iter().filter(|n| year_prefix(n) == Some(year)).collect();
        found.sort();
        root.join(found.into_iter().next().unwrap_or_else(|| year.to_string()))
    }

    /// The month folder inside the year ("03 - Marzo"); that name if there is none yet.
    fn month_dir(&self, ydir: &Path, month: u32) -> PathBuf {
        let mut names = self.fs.subdirs(ydir);
        names.sort();
        names
            .into_iter()
            .find(|n| {
                let i = parse_subfolder(n);
                i.is_month && i.month == month
            })
            .map(|n| ydir.join(n))
            .unwrap_or_else(|| ydir.join(month_folder_name(month)))
    }

    /// Where a photo goes back to in the timeline: its year and month, by its date.
    fn timeline_dir(&self, root: &Path, taken: i64) -> PathBuf {
        let (y, m) = year_month(&*self.tz, taken);
        self.month_dir(&self.year_dir(root, y), m)
    }

    /// Folder for a new category. An event goes inside the year of its oldest photo,
    /// "MM - Name (Month)"; a collection is a folder of its own in the root.
    fn new_category_dir(&self, s: &Settings, name: &str, kind: Kind, items: &[Arc<Item>]) -> Result<PathBuf, String> {
        let name = validate_category_name(name, kind, &s.trash_name)?;
        if kind == Kind::Collection {
            return Ok(s.root.join(name));
        }
        let first = items.iter().min_by_key(|i| i.taken).ok_or("No hay nada que mover")?;
        let (y, m0) = year_month(&*self.tz, first.taken);
        let m1 = items.iter().map(|i| year_month(&*self.tz, i.taken)).filter(|(yy, _)| *yy == y).map(|(_, m)| m).max().unwrap_or(m0);
        Ok(self.year_dir(&s.root, y).join(event_folder_name(&name, m0, m1)))
    }

    pub fn move_items(&self, ids: &[String], dest: Destination) -> Result<MoveOutcome, Error> {
        let s = self.settings();
        let (items, existing): (Vec<Arc<Item>>, Option<PathBuf>) = {
            let lib = read(&self.lib);
            let items = ids.iter().filter_map(|id| lib.items.get(id).cloned()).collect();
            let existing = match &dest {
                Destination::Category(id) => match lib.categories.iter().find(|c| &c.id == id) {
                    Some(c) => Some(c.dir.clone()),
                    None => return Err(Error::BadRequest("Esa categoría ya no existe".into())),
                },
                _ => None,
            };
            (items, existing)
        };
        if items.is_empty() {
            return Err(Error::BadRequest("No hay nada que mover".into()));
        }
        let dir = match (&dest, existing) {
            (Destination::New { name, kind }, _) => Some(self.new_category_dir(&s, name, *kind, &items).map_err(Error::BadRequest)?),
            (_, existing) => existing,
        };
        let mut pairs = Vec::new();
        let mut errors = Vec::new();
        let mut moved = 0;
        let mut planned = HashSet::new();
        for it in items {
            let target = match &dir {
                Some(d) => d.clone(),
                None => self.timeline_dir(&s.root, it.taken),
            };
            // already in that folder: nothing to do
            if it.full.parent().map(|p| same_dir(p, &target)).unwrap_or(false) {
                moved += 1;
                continue;
            }
            let dst = self.unique_path(&target.join(&it.name), &mut planned);
            match self.fs.move_file(&it.full, &dst) {
                Ok(()) => {
                    self.prune_empty(&s.root, it.full.parent(), true);
                    pairs.push((it.full.clone(), dst));
                    moved += 1;
                }
                Err(e) => errors.push((it.id.clone(), e)),
            }
        }
        let undo = {
            let mut log = lock(&self.undo);
            log.last += 1;
            let n = log.last;
            log.batches.retain(|k, _| *k + UNDO_DEPTH > n);
            log.batches.insert(n, pairs);
            n
        };
        self.rescan(false).map_err(Error::Failed)?;
        let category = dir.and_then(|d| self.read(|lib| lib.categories.iter().find(|c| same_dir(&c.dir, &d)).map(|c| (c.id.clone(), c.name.clone()))));
        Ok(MoveOutcome { moved, errors, undo, category })
    }

    /// Undoes a move: every file goes back to where it was.
    pub fn undo(&self, n: u64) -> Result<(usize, Vec<String>), Error> {
        let Some(pairs) = lock(&self.undo).batches.remove(&n) else {
            return Err(Error::BadRequest("Ya no se puede deshacer".into()));
        };
        let root = self.settings().root.clone();
        let mut done = 0;
        let mut errors = vec![];
        let mut planned = HashSet::new();
        for (from, to) in pairs.iter().rev() {
            match self.fs.move_file(to, &self.unique_path(from, &mut planned)) {
                Ok(()) => {
                    self.prune_empty(&root, to.parent(), true);
                    done += 1;
                }
                Err(e) => errors.push(e),
            }
        }
        self.rescan(false).map_err(Error::Failed)?;
        Ok((done, errors))
    }
}
