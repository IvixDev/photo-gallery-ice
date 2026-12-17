//! `SettingsStore` in a config.json file.
//!
//! Where config.json lives:
//! - at the path in the `GALERIA_CONFIG` environment variable, if set;
//! - next to the executable, if there is already one there (portable mode);
//! - otherwise in `%LOCALAPPDATA%\GaleriaDeFotos` (the usual case after downloading the app).
use super::fs_store::write_atomic;
use crate::application::settings::Settings;
use crate::domain::naming::norm;
use crate::ports::SettingsStore;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub struct JsonSettingsStore {
    file: PathBuf,
    /// read-modify-write of the file, one at a time
    lock: Mutex<()>,
}

impl JsonSettingsStore {
    pub fn at(file: PathBuf) -> Self {
        JsonSettingsStore { file, lock: Mutex::new(()) }
    }

    pub fn locate(app_dir: &Path) -> Self {
        if let Some(p) = std::env::var_os("GALERIA_CONFIG") {
            return Self::at(PathBuf::from(p));
        }
        let portable = app_dir.join("config.json");
        if portable.exists() {
            return Self::at(portable);
        }
        match std::env::var_os("LOCALAPPDATA") {
            Some(base) => Self::at(PathBuf::from(base).join("GaleriaDeFotos").join("config.json")),
            None => Self::at(portable),
        }
    }

    /// The folder config.json is in.
    pub fn dir(&self) -> PathBuf {
        self.file.parent().map(Path::to_path_buf).unwrap_or_default()
    }

    fn read_map(&self) -> Map<String, Value> {
        std::fs::read_to_string(&self.file)
            .ok()
            .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
            .unwrap_or_default()
    }

    fn write_map(&self, map: &Map<String, Value>) -> Result<(), String> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        write_atomic(&self.file, serde_json::to_string_pretty(map).unwrap_or_default().as_bytes())
    }

    fn set(&self, key: &str, value: Value) -> Result<(), String> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut map = self.read_map();
        map.insert(key.into(), value);
        self.write_map(&map)
    }
}

impl SettingsStore for JsonSettingsStore {
    fn load(&self) -> Result<Settings, String> {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut cfg = self.read_map();
        let defaults = json!({
            "libraryRoot": "",
            "trashFolderName": "Papelera",
            "dataDir": self.dir().join("data").to_string_lossy(),
            "port": 3737,
            "hiddenCategories": [],
            "lanAccess": false,
        });
        for (k, v) in defaults.as_object().expect("an object") {
            if !cfg.contains_key(k) || cfg[k].is_null() {
                cfg.insert(k.clone(), v.clone());
            }
        }
        // older versions kept a fixed key here; it is now new every time the app starts
        cfg.remove("token");
        let _ = self.write_map(&cfg);

        let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
        let trash_name = Some(s("trashFolderName")).filter(|n| !n.trim().is_empty() && !n.contains(['/', '\\', ':'])).unwrap_or_else(|| "Papelera".into());
        Ok(Settings {
            root: PathBuf::from(s("libraryRoot")),
            data_dir: PathBuf::from(s("dataDir")),
            port: cfg.get("port").and_then(Value::as_u64).filter(|p| (1024..=65000).contains(p)).unwrap_or(3737) as u16,
            hidden: cfg.get("hiddenCategories").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(norm).collect()).unwrap_or_default(),
            lan_access: cfg.get("lanAccess").and_then(Value::as_bool).unwrap_or(false),
            trash_name,
        })
    }

    fn save_library_root(&self, root: &Path) -> Result<(), String> {
        self.set("libraryRoot", Value::String(root.to_string_lossy().to_string()))
    }

    fn save_lan_access(&self, on: bool) -> Result<(), String> {
        self.set("lanAccess", Value::Bool(on))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_defaults_and_drops_the_old_key() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.json");
        std::fs::write(&file, "\u{feff}{\"libraryRoot\":\"D:\\\\Fotos\",\"token\":\"secret\",\"hiddenCategories\":[\"Café\"],\"extra\":1}").unwrap();
        let store = JsonSettingsStore::at(file.clone());
        let s = store.load().unwrap();
        assert_eq!(s.root, PathBuf::from("D:\\Fotos"));
        assert!(s.hidden.contains("cafe"));
        assert!(!s.lan_access);
        assert_eq!(s.port, 3737);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("secret") && !text.contains("token"));
        assert!(text.contains("\"extra\""), "unknown keys are kept");
        store.save_lan_access(true).unwrap();
        store.save_library_root(Path::new("E:\\Otra")).unwrap();
        let s = store.load().unwrap();
        assert!(s.lan_access);
        assert_eq!(s.root, PathBuf::from("E:\\Otra"));
    }
}
