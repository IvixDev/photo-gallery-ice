//! Organizer service: move photos to a category (existing or new), back to the timeline, and undo.
//! Files really move on disk, inside the library; nothing is overwritten.
use super::state::LibraryState;
use super::util::{lock, prune_empty, same_dir, unique_path};
use super::{Error, Failures};
use crate::domain::catalog::year_month;
use crate::domain::model::Item;
use crate::domain::naming::{event_folder_name, month_folder_name, parse_subfolder, validate_category_name, year_prefix, Kind};
use crate::ports::FileStore;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// How many moves can be undone.
const UNDO_DEPTH: u64 = 20;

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

struct Batch {
    root: PathBuf,
    /// (where it was, where it went)
    pairs: Vec<(PathBuf, PathBuf)>,
}

#[derive(Default)]
struct UndoLog {
    last: u64,
    batches: HashMap<u64, Batch>,
}

pub struct Organizer {
    state: Arc<LibraryState>,
    fs: Arc<dyn FileStore>,
    undo: Mutex<UndoLog>,
}

impl Organizer {
    pub fn new(state: Arc<LibraryState>, fs: Arc<dyn FileStore>) -> Self {
        Organizer { state, fs, undo: Mutex::new(UndoLog::default()) }
    }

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
        let (y, m) = year_month(self.state.tz(), taken);
        self.month_dir(&self.year_dir(root, y), m)
    }

    /// Folder for a new category. An event goes inside the year of its oldest photo,
    /// "MM - Name (Month)"; a collection is a folder of its own in the root.
    fn new_category_dir(&self, root: &Path, trash_name: &str, name: &str, kind: Kind, items: &[Arc<Item>]) -> Result<PathBuf, String> {
        let name = validate_category_name(name, kind, trash_name)?;
        if kind == Kind::Collection {
            return Ok(root.join(name));
        }
        let tz = self.state.tz();
        let first = items.iter().min_by_key(|i| i.taken).ok_or("No hay nada que mover")?;
        let (y, m0) = year_month(tz, first.taken);
        let m1 = items.iter().map(|i| year_month(tz, i.taken)).filter(|(yy, _)| *yy == y).map(|(_, m)| m).max().unwrap_or(m0);
        Ok(self.year_dir(root, y).join(event_folder_name(&name, m0, m1)))
    }

    pub fn move_items(&self, ids: &[String], dest: Destination) -> Result<MoveOutcome, Error> {
        let _op = self.state.exclusive();
        let s = self.state.settings();
        let items = self.state.items(ids);
        let existing = match &dest {
            Destination::Category(id) => match self.state.read(|lib| lib.categories.iter().find(|c| &c.id == id).map(|c| c.dir.clone())) {
                Some(dir) => Some(dir),
                None => return Err(Error::BadRequest("Esa categoría ya no existe".into())),
            },
            _ => None,
        };
        if items.is_empty() {
            return Err(Error::BadRequest("No hay nada que mover".into()));
        }
        let dir = match (&dest, existing) {
            (Destination::New { name, kind }, _) => Some(self.new_category_dir(&s.root, &s.trash_name, name, *kind, &items).map_err(Error::BadRequest)?),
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
            let dst = unique_path(&*self.fs, &target.join(&it.name), &mut planned);
            match self.fs.move_file(&it.full, &dst) {
                Ok(()) => {
                    prune_empty(&*self.fs, &s.root, it.full.parent(), true);
                    pairs.push((it.full.clone(), dst));
                    moved += 1;
                }
                Err(e) => errors.push((it.id.clone(), e)),
            }
        }
        let (gone, added): (Vec<PathBuf>, Vec<PathBuf>) = pairs.iter().cloned().unzip();
        self.state.apply(&gone, &added);
        let undo = {
            let mut log = lock(&self.undo);
            log.last += 1;
            let n = log.last;
            log.batches.retain(|k, _| *k + UNDO_DEPTH > n);
            log.batches.insert(n, Batch { root: s.root.clone(), pairs });
            n
        };
        let category = dir.and_then(|d| self.state.read(|lib| lib.categories.iter().find(|c| same_dir(&c.dir, &d)).map(|c| (c.id.clone(), c.name.clone()))));
        Ok(MoveOutcome { moved, errors, undo, category })
    }

    /// Undoes a move: every file goes back to where it was.
    pub fn undo(&self, n: u64) -> Result<(usize, Vec<String>), Error> {
        let _op = self.state.exclusive();
        let root = self.state.settings().root.clone();
        let batch = {
            let mut log = lock(&self.undo);
            match log.batches.remove(&n) {
                // a move made in another library can't be undone from this one
                Some(b) if same_dir(&b.root, &root) => b,
                _ => return Err(Error::BadRequest("Ya no se puede deshacer".into())),
            }
        };
        let mut done = 0;
        let mut errors = vec![];
        let mut planned = HashSet::new();
        let (mut gone, mut added) = (vec![], vec![]);
        for (from, to) in batch.pairs.iter().rev() {
            let back = unique_path(&*self.fs, from, &mut planned);
            match self.fs.move_file(to, &back) {
                Ok(()) => {
                    prune_empty(&*self.fs, &root, to.parent(), true);
                    gone.push(to.clone());
                    added.push(back);
                    done += 1;
                }
                Err(e) => errors.push(e),
            }
        }
        self.state.apply(&gone, &added);
        Ok((done, errors))
    }
}
