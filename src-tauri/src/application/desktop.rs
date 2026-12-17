//! What only the PC can do: open files in File Explorer, pick a folder, full screen.
//! The window and the picker are attached once the window exists.
use crate::ports::{FolderPicker, SystemShell, WindowControl};
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

pub struct Desktop {
    shell: Arc<dyn SystemShell>,
    picker: RwLock<Option<Arc<dyn FolderPicker>>>,
    window: RwLock<Option<Arc<dyn WindowControl>>>,
}

impl Desktop {
    pub fn new(shell: Arc<dyn SystemShell>) -> Self {
        Desktop { shell, picker: RwLock::new(None), window: RwLock::new(None) }
    }

    pub fn set_picker(&self, p: Arc<dyn FolderPicker>) {
        *self.picker.write().unwrap_or_else(|e| e.into_inner()) = Some(p);
    }

    pub fn set_window(&self, w: Arc<dyn WindowControl>) {
        *self.window.write().unwrap_or_else(|e| e.into_inner()) = Some(w);
    }

    /// Blocks until the user picks a folder or cancels.
    pub fn pick_folder(&self) -> Option<PathBuf> {
        let p = self.picker.read().unwrap_or_else(|e| e.into_inner()).clone();
        p.and_then(|p| p.pick())
    }

    pub fn toggle_fullscreen(&self) {
        if let Some(w) = self.window.read().unwrap_or_else(|e| e.into_inner()).clone() {
            w.toggle_fullscreen();
        }
    }

    pub fn open(&self, path: &Path) {
        self.shell.open(path);
    }

    pub fn reveal(&self, path: &Path) {
        self.shell.reveal(path);
    }
}
