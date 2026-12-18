//! Shared helpers for the integration tests: fakes for the ports that aren't under test,
//! and a temporary library on disk.
#![allow(dead_code)]
use galeria_core::adapters::fs_store::StdFileStore;
use galeria_core::application::Services;
use galeria_core::domain::catalog::FileEntry;
use galeria_core::ports::FileStore;
use std::sync::atomic::{AtomicUsize, Ordering};
use galeria_core::application::settings::Settings;
use galeria_core::domain::time::FixedOffset;
use galeria_core::ports::{BoxFuture, SettingsStore, Thumbnailer};
use galeria_core::domain::model::Item;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub struct NoThumbs;
impl Thumbnailer for NoThumbs {
    fn thumbnail(&self, _: Arc<Item>) -> BoxFuture<Result<PathBuf, String>> {
        Box::pin(async { Err("no thumbnails in tests".into()) })
    }
    fn preview(&self, _: Arc<Item>) -> BoxFuture<Result<PathBuf, String>> {
        Box::pin(async { Err("no previews in tests".into()) })
    }
    fn prefetch(&self, _: Vec<Arc<Item>>) {}
    fn status(&self) -> serde_json::Value {
        serde_json::json!({})
    }
}

/// The real disk, counting how many times the whole library is listed.
#[derive(Default)]
pub struct CountingStore {
    pub lists: AtomicUsize,
    /// how long a listing takes to come back after reading the disk (a slow drive)
    pub delay_ms: AtomicUsize,
}
impl FileStore for CountingStore {
    fn list_media(&self, root: &Path) -> Result<Vec<FileEntry>, String> {
        let found = StdFileStore.list_media(root);
        self.lists.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(std::time::Duration::from_millis(self.delay_ms.load(Ordering::SeqCst) as u64));
        found
    }
    fn subdirs(&self, dir: &Path) -> Vec<String> { StdFileStore.subdirs(dir) }
    fn exists(&self, path: &Path) -> bool { StdFileStore.exists(path) }
    fn is_dir(&self, path: &Path) -> bool { StdFileStore.is_dir(path) }
    fn file_info(&self, path: &Path) -> Option<(u64, i64)> { StdFileStore.file_info(path) }
    fn move_file(&self, from: &Path, to: &Path) -> Result<(), String> { StdFileStore.move_file(from, to) }
    fn remove_dir_if_empty(&self, dir: &Path) -> bool { StdFileStore.remove_dir_if_empty(dir) }
    fn create_dir_all(&self, dir: &Path) -> Result<(), String> { StdFileStore.create_dir_all(dir) }
    fn read_text(&self, path: &Path) -> Option<String> { StdFileStore.read_text(path) }
    fn write_atomic(&self, path: &Path, data: &[u8]) -> Result<(), String> { StdFileStore.write_atomic(path, data) }
    fn remove_file(&self, path: &Path) -> bool { StdFileStore.remove_file(path) }
}

#[derive(Default)]
pub struct MemSettings(pub Mutex<Settings>);
impl SettingsStore for MemSettings {
    fn load(&self) -> Result<Settings, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save_library_root(&self, root: &Path) -> Result<(), String> {
        self.0.lock().unwrap().root = root.to_path_buf();
        Ok(())
    }
    fn save_lan_access(&self, on: bool) -> Result<(), String> {
        self.0.lock().unwrap().lan_access = on;
        Ok(())
    }
}

/// A library folder (with its trash inside) and an app folder, both temporary.
pub struct Fixture {
    pub _tmp: tempfile::TempDir,
    pub root: PathBuf,
    pub trash: PathBuf,
    /// where version 1.2.0 kept the trash
    pub app_trash: PathBuf,
    pub s: Services,
    pub disk: Arc<CountingStore>,
}

pub fn touch(path: &Path) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, path.to_string_lossy().as_bytes()).unwrap();
}

pub fn fixture(files: &[&str]) -> Fixture {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("Fotos");
    let app = tmp.path().join("App");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&app).unwrap();
    for f in files {
        touch(&root.join(f));
    }
    let settings = Settings { root: root.clone(), data_dir: app.join("data"), ..Settings::default() };
    let trash = root.join("Papelera");
    let app_trash = app.join("Papelera");
    let disk = Arc::new(CountingStore::default());
    let s = Services::new(
        disk.clone(),
        Arc::new(FixedOffset(0)),
        Arc::new(MemSettings(Mutex::new(settings.clone()))),
        Arc::new(NoThumbs),
        settings,
        vec![app_trash.clone()],
    );
    s.library.rescan(false).unwrap();
    Fixture { _tmp: tmp, root, trash, app_trash, s, disk }
}

impl Fixture {
    /// Id of the library item at this path ("2024/03 - Marzo/a.jpg").
    pub fn id(&self, rel: &str) -> String {
        let full = rel.split('/').fold(self.root.clone(), |p, c| p.join(c));
        self.s.library.read(|lib| lib.items.values().find(|i| i.full == full).map(|i| i.id.clone())).unwrap_or_else(|| panic!("no item {rel}"))
    }

    pub fn trash_ids(&self) -> Vec<String> {
        self.s.library.read(|lib| lib.trash.keys().cloned().collect())
    }

    pub fn index(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.trash.join(".trash.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    /// How many times the whole library has been listed from disk.
    pub fn disk_reads(&self) -> usize {
        self.disk.lists.load(Ordering::SeqCst)
    }

    /// The library as the page sees it: months and categories with their items, and the trash.
    pub fn view(&self) -> String {
        self.s.library.read(|l| {
            let months: Vec<String> = l.timeline.iter().map(|g| format!("{}:{}", g.key, g.items.iter().map(|i| format!("{}@{}", i.id, i.taken)).collect::<Vec<_>>().join(","))).collect();
            let cats: Vec<String> = l.categories.iter().map(|c| format!("{}|{}|{}|{}", c.id, c.name, c.note, c.items.iter().map(|i| i.id.clone()).collect::<Vec<_>>().join(","))).collect();
            let mut trash: Vec<&String> = l.trash.keys().collect();
            trash.sort();
            format!("{months:?}\n{cats:?}\n{trash:?}\n{}", l.items.len())
        })
    }

    pub fn files_in_trash(&self) -> usize {
        fn count(d: &Path) -> usize {
            std::fs::read_dir(d).map(|rd| rd.flatten().map(|e| if e.path().is_dir() { count(&e.path()) } else if e.file_name().to_string_lossy().starts_with('.') { 0 } else { 1 }).sum()).unwrap_or(0)
        }
        count(&self.trash)
    }
}
