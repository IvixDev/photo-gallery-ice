//! The application layer: the use cases, written only against the domain and the ports.
//!
//! Three services share one `LibraryState` (the library in memory):
//! - `LibraryService`: reading the chosen folder, settings, thumbnails;
//! - `TrashService`: sending to the trash and restoring;
//! - `Organizer`: moving between categories and the timeline, and undo.
//!
//! Apart from them: `Access` (who gets in), `Desktop` (the PC's own actions) and `Updater`.
pub mod access;
pub mod desktop;
pub mod library;
pub mod organizer;
pub mod settings;
pub mod state;
pub mod trash;
pub mod updater;
mod util;

use crate::ports::{FileStore, SettingsStore, Thumbnailer, TimeZone};
use library::LibraryService;
use organizer::Organizer;
use settings::Settings;
use state::LibraryState;
use std::path::PathBuf;
use std::sync::Arc;
use trash::TrashService;

/// A problem caused by the request (shown to the user as is) or by the disk.
#[derive(Debug, PartialEq)]
pub enum Error {
    BadRequest(String),
    Failed(String),
}

/// (item id, what went wrong)
pub type Failures = Vec<(String, String)>;

/// The three services, wired to the same library.
#[derive(Clone)]
pub struct Services {
    pub library: Arc<LibraryService>,
    pub trash: Arc<TrashService>,
    pub organizer: Arc<Organizer>,
}

impl Services {
    pub fn new(
        fs: Arc<dyn FileStore>,
        tz: Arc<dyn TimeZone>,
        store: Arc<dyn SettingsStore>,
        thumbs: Arc<dyn Thumbnailer>,
        settings: Settings,
        legacy_trash: Vec<PathBuf>,
    ) -> Self {
        let state = Arc::new(LibraryState::new(fs.clone(), tz, settings));
        let trash = Arc::new(TrashService::new(state.clone(), fs.clone(), legacy_trash));
        let organizer = Arc::new(Organizer::new(state.clone(), fs.clone()));
        let library = Arc::new(LibraryService::new(state, fs, store, thumbs, trash.clone()));
        Services { library, trash, organizer }
    }
}
