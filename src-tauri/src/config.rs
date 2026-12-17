//! Configuración.
//!
//! Dónde se guarda `config.json`:
//! - en la ruta de la variable `GALERIA_CONFIG`, si existe;
//! - junto al ejecutable, si ya hay uno ahí (modo portable);
//! - si no, en `%LOCALAPPDATA%\GaleriaDeFotos` (lo normal al descargar la app).
use base64::Engine;
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Clone)]
pub struct Config {
    pub app_dir: PathBuf,
    /// el propio config.json
    pub file: PathBuf,
    /// carpeta de las fotos (vacía hasta que se elige al iniciar por primera vez)
    pub root: PathBuf,
    pub trash_dir: PathBuf,
    pub trash_name: String,
    pub data_dir: PathBuf,
    pub port: u16,
    pub token: String,
    pub hidden: HashSet<String>,
}

impl Config {
    /// ¿Hay una carpeta de fotos elegida y existe?
    pub fn has_library(&self) -> bool {
        !self.root.as_os_str().is_empty() && self.root.is_dir()
    }

    /// La misma configuración con otra carpeta de fotos (y la guarda en config.json).
    pub fn with_root(&self, root: PathBuf) -> Result<Config, String> {
        let mut map = read_map(&self.file);
        map.insert("libraryRoot".into(), Value::String(root.to_string_lossy().to_string()));
        write_map(&self.file, &map)?;
        let mut c = self.clone();
        c.trash_dir = root.join(&c.trash_name);
        c.root = root;
        Ok(c)
    }
}

/// Carpeta de la aplicación: la del ejecutable.
pub fn app_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("."))
}

fn config_file(app_dir: &Path) -> PathBuf {
    if let Some(p) = std::env::var_os("GALERIA_CONFIG") {
        return PathBuf::from(p);
    }
    let portable = app_dir.join("config.json");
    if portable.exists() {
        return portable;
    }
    match std::env::var_os("LOCALAPPDATA") {
        Some(base) => PathBuf::from(base).join("GaleriaDeFotos").join("config.json"),
        None => portable,
    }
}

fn read_map(file: &Path) -> Map<String, Value> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn write_map(file: &Path, map: &Map<String, Value>) -> Result<(), String> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    std::fs::write(file, serde_json::to_string_pretty(map).unwrap_or_default()).map_err(|e| e.to_string())
}

pub fn load() -> Result<Config, String> {
    let app_dir = app_dir();
    let file = config_file(&app_dir);
    let base = file.parent().map(Path::to_path_buf).unwrap_or_else(|| app_dir.clone());
    let mut cfg = read_map(&file);

    let defaults = json!({
        "libraryRoot": "",
        "trashFolderName": "Papelera",
        "dataDir": base.join("data").to_string_lossy(),
        "port": 3737,
        "hiddenCategories": [],
    });
    for (k, v) in defaults.as_object().unwrap() {
        if !cfg.contains_key(k) || cfg[k].is_null() {
            cfg.insert(k.clone(), v.clone());
        }
    }
    // clave privada para entrar desde el móvil u otros dispositivos
    if !cfg.get("token").map(|t| t.is_string()).unwrap_or(false) {
        let mut b = [0u8; 12];
        getrandom::getrandom(&mut b).map_err(|e| e.to_string())?;
        let t = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b);
        cfg.insert("token".into(), Value::String(t));
    }
    let _ = write_map(&file, &cfg);

    let s = |k: &str| cfg.get(k).and_then(Value::as_str).unwrap_or_default().to_string();
    let root = PathBuf::from(s("libraryRoot"));
    let trash_name = s("trashFolderName");
    let hidden = cfg
        .get("hiddenCategories")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(crate::library::norm).collect())
        .unwrap_or_default();

    Ok(Config {
        trash_dir: root.join(&trash_name),
        root,
        trash_name,
        data_dir: PathBuf::from(s("dataDir")),
        port: cfg.get("port").and_then(Value::as_u64).unwrap_or(3737) as u16,
        token: s("token"),
        hidden,
        app_dir,
        file,
    })
}
