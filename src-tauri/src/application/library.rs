//! Library service: reading the chosen folder, the settings that go with it, and thumbnails.
use super::settings::Settings;
use super::state::LibraryState;
use super::trash::TrashService;
use super::Error;
use crate::domain::model::{Item, Library};
use crate::ports::{BoxFuture, FileStore, SettingsStore, Thumbnailer};
use std::path::PathBuf;
use std::sync::Arc;

pub struct LibraryService {
    state: Arc<LibraryState>,
    fs: Arc<dyn FileStore>,
    store: Arc<dyn SettingsStore>,
    thumbs: Arc<dyn Thumbnailer>,
    trash: Arc<TrashService>,
}

impl LibraryService {
    pub fn new(state: Arc<LibraryState>, fs: Arc<dyn FileStore>, store: Arc<dyn SettingsStore>, thumbs: Arc<dyn Thumbnailer>, trash: Arc<TrashService>) -> Self {
        LibraryService { state, fs, store, thumbs, trash }
    }

    /// Waits until nobody is moving files or reading the disk, and keeps it so until dropped.
    pub fn pause(&self) -> std::sync::MutexGuard<'_, ()> {
        self.state.exclusive()
    }

    pub fn settings(&self) -> Arc<Settings> {
        self.state.settings()
    }

    pub fn has_library(&self) -> bool {
        self.state.has_library()
    }

    pub fn read<R>(&self, f: impl FnOnce(&Library) -> R) -> R {
        self.state.read(f)
    }

    pub fn lookup(&self, id: &str) -> Option<Arc<Item>> {
        self.state.lookup(id)
    }

    /// Reads the whole folder from disk (or only if nothing has been read yet). Everything else
    /// keeps the library up to date in memory, so this is only needed at startup, after choosing
    /// another folder, or when asked to ("Volver a leer el disco").
    pub fn rescan(&self, only_if_empty: bool) -> Result<(), String> {
        let already_read = || only_if_empty && self.state.read(|l| l.scanned_at) != 0;
        if already_read() {
            return Ok(()); // without waiting for whoever is moving files
        }
        let _op = self.state.exclusive();
        if already_read() {
            return Ok(());
        }
        let s = self.settings();
        let t0 = std::time::Instant::now();
        if self.has_library() {
            self.trash.migrate_legacy(&s);
            let mut entries = self.fs.list_media(&s.root)?;
            // the thumbnail cache, if it happens to be inside the library (the trash is left out by the catalog)
            entries.retain(|e| !e.full.starts_with(&s.data_dir));
            self.state.replace(entries);
        } else {
            self.state.replace(vec![]);
        }
        self.trash.reload();
        self.thumbs.prefetch(self.state.read(|l| l.all_items()));
        eprintln!("[galeria] scanned {} files in {} ms", self.state.read(|l| l.items.len()), t0.elapsed().as_millis());
        Ok(())
    }

    /// Switches to another library folder (and remembers it).
    pub fn set_root(&self, root: PathBuf) -> Result<usize, Error> {
        if !self.fs.is_dir(&root) {
            return Err(Error::BadRequest("Esa carpeta no existe".into()));
        }
        self.store.save_library_root(&root).map_err(|e| Error::Failed(format!("No se pudo guardar la configuración: {e}")))?;
        {
            // not while files are being moved in the library we are leaving
            let _op = self.state.exclusive();
            self.state.update_settings(|s| s.root = root);
        }
        self.rescan(false).map_err(Error::Failed)?;
        Ok(self.state.read(|l| l.items.len()))
    }

    pub fn set_lan_access(&self, on: bool) -> Result<(), String> {
        self.store.save_lan_access(on)?;
        self.state.update_settings(|s| s.lan_access = on);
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
}
