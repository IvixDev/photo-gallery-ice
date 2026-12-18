//! Shared helpers for the integration tests: fakes for the ports that aren't under test,
//! and a temporary library on disk.
#![allow(dead_code)]
use galeria_core::adapters::fs_store::StdFileStore;
use galeria_core::application::gallery::Gallery;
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
    pub gallery: Arc<Gallery>,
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
    let gallery = Arc::new(Gallery::new(
        Arc::new(StdFileStore),
        Arc::new(FixedOffset(0)),
        Arc::new(MemSettings(Mutex::new(settings.clone()))),
        Arc::new(NoThumbs),
        settings,
        vec![app_trash.clone()],
    ));
    gallery.rescan(false).unwrap();
    Fixture { _tmp: tmp, root, trash, app_trash, gallery }
}

impl Fixture {
    /// Id of the library item at this path ("2024/03 - Marzo/a.jpg").
    pub fn id(&self, rel: &str) -> String {
        let full = rel.split('/').fold(self.root.clone(), |p, c| p.join(c));
        self.gallery.read(|lib| lib.items.values().find(|i| i.full == full).map(|i| i.id.clone())).unwrap_or_else(|| panic!("no item {rel}"))
    }

    pub fn trash_ids(&self) -> Vec<String> {
        self.gallery.read(|lib| lib.trash.keys().cloned().collect())
    }

    pub fn index(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.trash.join(".trash.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }

    pub fn files_in_trash(&self) -> usize {
        fn count(d: &Path) -> usize {
            std::fs::read_dir(d).map(|rd| rd.flatten().map(|e| if e.path().is_dir() { count(&e.path()) } else if e.file_name().to_string_lossy().starts_with('.') { 0 } else { 1 }).sum()).unwrap_or(0)
        }
        count(&self.trash)
    }
}
