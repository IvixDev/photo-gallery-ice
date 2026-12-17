//! `FileStore` on the real disk (std::fs).
use crate::domain::catalog::FileEntry;
use crate::domain::naming::{media_kind, skip_name};
use crate::ports::FileStore;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

pub struct StdFileStore;

fn mtime_ms(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| ((d.as_nanos() + 500_000) / 1_000_000) as i64)
        .unwrap_or(0)
}

fn walk(root: &Path, dir: &Path, parts: &mut Vec<String>, out: &mut Vec<FileEntry>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = rd.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().to_string();
        if skip_name(&name) {
            continue;
        }
        // links and junctions are not followed (is_dir/is_file are false for them)
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            parts.push(name);
            walk(root, &e.path(), parts, out);
            parts.pop();
        } else if ft.is_file() && media_kind(&name).is_some() {
            if let Ok(md) = e.metadata() {
                let full = e.path();
                let mut p = parts.clone();
                p.push(name);
                out.push(FileEntry { rel: full.strip_prefix(root).unwrap_or(&full).to_string_lossy().to_string(), full, parts: p, size: md.len(), mtime_ms: mtime_ms(&md) });
            }
        }
    }
}

/// Writes a file so that it is never left half-written: a temporary file first, then a rename over the old one.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    let res = (|| {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res.map_err(|e| e.to_string())
}

impl FileStore for StdFileStore {
    fn list_media(&self, root: &Path) -> Result<Vec<FileEntry>, String> {
        fs::read_dir(root).map_err(|e| format!("No se puede leer {}: {e}", root.display()))?;
        let mut out = Vec::new();
        walk(root, root, &mut Vec::new(), &mut out);
        Ok(out)
    }

    fn subdirs(&self, dir: &Path) -> Vec<String> {
        fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect()
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }

    fn file_info(&self, path: &Path) -> Option<(u64, i64)> {
        let md = fs::metadata(path).ok().filter(|m| m.is_file())?;
        Some((md.len(), mtime_ms(&md)))
    }

    fn move_file(&self, from: &Path, to: &Path) -> Result<(), String> {
        if to.exists() {
            return Err(format!("Ya existe {}", to.display()));
        }
        if let Some(p) = to.parent() {
            fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        // another drive: copy, check, then remove the original (or undo the copy)
        let len = fs::copy(from, to).map_err(|e| e.to_string())?;
        let original = fs::metadata(from).map(|m| m.len()).unwrap_or(u64::MAX);
        if len != original {
            let _ = fs::remove_file(to);
            return Err("La copia no ha salido completa".into());
        }
        if let Err(e) = fs::remove_file(from) {
            let _ = fs::remove_file(to);
            return Err(e.to_string());
        }
        Ok(())
    }

    fn remove_dir_if_empty(&self, dir: &Path) -> bool {
        // remove_dir only removes empty folders
        fs::remove_dir(dir).is_ok()
    }

    fn create_dir_all(&self, dir: &Path) -> Result<(), String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())
    }

    fn read_text(&self, path: &Path) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.trim_start_matches('\u{feff}').to_string())
    }

    fn write_atomic(&self, path: &Path, data: &[u8]) -> Result<(), String> {
        write_atomic(path, data)
    }

    fn remove_file(&self, path: &Path) -> bool {
        fs::remove_file(path).is_ok()
    }
}
