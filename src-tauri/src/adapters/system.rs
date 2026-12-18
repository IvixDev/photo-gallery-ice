//! `SystemShell` with Windows File Explorer, and the native folder picker.
use crate::ports::{FolderPicker, SystemShell};
use std::path::{Path, PathBuf};

/// File Explorer, by its full path (never an explorer.exe found elsewhere).
pub struct Explorer;

fn explorer(arg: String) {
    let exe = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("C:\\Windows")).join("explorer.exe");
    let mut cmd = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer needs the quotes exactly like this ("/select,"path""), so the argument goes in raw
        cmd.raw_arg(arg);
    }
    #[cfg(not(windows))]
    cmd.arg(arg);
    let _ = cmd.spawn();
}

/// Paths with a quote can't be passed safely to Explorer (Windows doesn't allow them in names anyway).
fn quoted(p: &Path) -> Option<String> {
    let s = p.display().to_string();
    (!s.contains('"')).then(|| format!("\"{s}\""))
}

impl SystemShell for Explorer {
    fn open(&self, path: &Path) {
        if let Some(q) = quoted(path) {
            explorer(q);
        }
    }

    fn reveal(&self, path: &Path) {
        if let Some(q) = quoted(path) {
            explorer(format!("/select,{q}"));
        }
    }

    /// Explorer hands web pages to the default browser.
    fn browse(&self, url: &str) {
        if url.starts_with("https://") && !url.contains(['"', ' ']) {
            explorer(format!("\"{url}\""));
        }
    }
}

/// The Windows folder picker on its own (server-only mode, without a window).
pub struct DialogPicker;

impl FolderPicker for DialogPicker {
    fn pick(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title("Elige la carpeta de tus fotos y vídeos").pick_folder()
    }
}
