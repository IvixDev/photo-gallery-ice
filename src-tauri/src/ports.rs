//! Ports: what the application needs from the outside world, as traits.
//! The adapters (`crate::adapters`) implement them; tests can swap them for fakes.
use crate::application::settings::Settings;
use crate::domain::catalog::FileEntry;
use crate::domain::model::Item;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;

pub use crate::domain::time::TimeZone;

pub type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

/// The disk: listing the library and moving files. Never deletes a file.
pub trait FileStore: Send + Sync {
    /// Every photo and video under `root` (hidden and system files left out), sorted by path.
    fn list_media(&self, root: &Path) -> Result<Vec<FileEntry>, String>;
    /// Names of the folders directly inside `dir`.
    fn subdirs(&self, dir: &Path) -> Vec<String>;
    fn exists(&self, path: &Path) -> bool;
    fn is_dir(&self, path: &Path) -> bool;
    /// Size and modification time (ms) of a file.
    fn file_info(&self, path: &Path) -> Option<(u64, i64)>;
    /// Moves a file, creating the folders it needs; fails rather than overwrite anything.
    fn move_file(&self, from: &Path, to: &Path) -> Result<(), String>;
    /// Removes a folder only if it is empty.
    fn remove_dir_if_empty(&self, dir: &Path) -> bool;
    fn create_dir_all(&self, dir: &Path) -> Result<(), String>;
    fn read_text(&self, path: &Path) -> Option<String>;
    /// Writes a small file so that it is never left half-written.
    fn write_atomic(&self, path: &Path, data: &[u8]) -> Result<(), String>;
    /// Removes a small file the app itself wrote (an old index).
    fn remove_file(&self, path: &Path) -> bool;
}

/// Where the settings are kept (config.json).
pub trait SettingsStore: Send + Sync {
    fn load(&self) -> Result<Settings, String>;
    fn save_library_root(&self, root: &Path) -> Result<(), String>;
    fn save_lan_access(&self, on: bool) -> Result<(), String>;
}

/// Thumbnails and reduced versions for phones, generated on demand and cached.
pub trait Thumbnailer: Send + Sync {
    fn thumbnail(&self, item: Arc<Item>) -> BoxFuture<Result<PathBuf, String>>;
    fn preview(&self, item: Arc<Item>) -> BoxFuture<Result<PathBuf, String>>;
    /// Prepares thumbnails in the background while nothing else is asked for.
    fn prefetch(&self, items: Vec<Arc<Item>>);
    fn status(&self) -> serde_json::Value;
}

/// The operating system's file browser.
pub trait SystemShell: Send + Sync {
    fn open(&self, path: &Path);
    fn reveal(&self, path: &Path);
}

/// The native folder picker.
pub trait FolderPicker: Send + Sync {
    fn pick(&self) -> Option<PathBuf>;
}

/// The app's own window.
pub trait WindowControl: Send + Sync {
    fn toggle_fullscreen(&self);
}
