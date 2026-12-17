//! The app's settings (stored in config.json by an adapter).
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Clone, Debug)]
pub struct Settings {
    /// photo library folder (empty until it is chosen on first run)
    pub root: PathBuf,
    /// where thumbnails and previews are cached
    pub data_dir: PathBuf,
    pub port: u16,
    /// categories shown only in the collapsed "Ocultas" section (normalised names)
    pub hidden: HashSet<String>,
    /// other devices on the network may connect (off until turned on in "Ver en otro dispositivo")
    pub lan_access: bool,
    /// name of the trash folder (next to the app; older versions kept it inside the library)
    pub trash_name: String,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            root: PathBuf::new(),
            data_dir: PathBuf::from("data"),
            port: 3737,
            hidden: HashSet::new(),
            lan_access: false,
            trash_name: "Papelera".into(),
        }
    }
}
