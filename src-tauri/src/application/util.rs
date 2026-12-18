//! Small helpers shared by the services: poison-safe locks and file-name rules.
use crate::ports::FileStore;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, RwLock, RwLockReadGuard, RwLockWriteGuard};

// Locks that survive a panic elsewhere instead of bringing the app down.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}
pub fn read<T>(l: &RwLock<T>) -> RwLockReadGuard<'_, T> {
    l.read().unwrap_or_else(|e| e.into_inner())
}
pub fn write<T>(l: &RwLock<T>) -> RwLockWriteGuard<'_, T> {
    l.write().unwrap_or_else(|e| e.into_inner())
}

pub fn rel_of(base: &Path, full: &Path) -> String {
    full.strip_prefix(base).unwrap_or(full).to_string_lossy().to_string()
}

/// The same folder (Windows ignores case and a trailing slash).
pub fn same_dir(a: &Path, b: &Path) -> bool {
    let n = |p: &Path| p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    n(a) == n(b)
}

/// A free name: "a.jpg", else "a (2).jpg", "a (3).jpg"... (also avoiding names already planned).
pub fn unique_path(fs: &dyn FileStore, p: &Path, planned: &mut HashSet<PathBuf>) -> PathBuf {
    let free = |c: &Path, planned: &HashSet<PathBuf>| !fs.exists(c) && !planned.contains(c);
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
pub fn prune_empty(fs: &dyn FileStore, stop: &Path, from: Option<&Path>, keep_top_level: bool) {
    let mut dir = from.map(Path::to_path_buf);
    while let Some(d) = dir {
        if !d.starts_with(stop) || d == stop || (keep_top_level && d.parent() == Some(stop)) || !fs.remove_dir_if_empty(&d) {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
}
