//! The library's naming conventions: which files are photos or videos, how year, month and
//! event folders are named, dates in file names, and which names a new category may have.
use super::time::DateTime;
use regex::Regex;
use std::path::Path;
use std::sync::OnceLock;

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "avif"];
const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "3gp", "wmv"];

/// Month names as they appear in folder names ("03 - Marzo"): the library convention is Spanish.
pub const MONTHS: [&str; 12] = [
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre", "noviembre",
    "diciembre",
];

/// Folder for items without a reliable date, inside a year folder.
pub const UNDATED: &str = "Sin fecha";

/// The two kinds of category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// a folder of its own in the root, with no date (e.g. "Favoritas")
    Collection,
    /// a dated folder inside its year ("07 - Viaje a Roma (Julio)")
    Event,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Collection => "collection",
            Kind::Event => "event",
        }
    }
    pub fn parse(s: &str) -> Kind {
        if s == "collection" { Kind::Collection } else { Kind::Event }
    }
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("valid regex"))
}

/// Lowercase and without accents (so "Café" matches "cafe").
pub fn norm(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'ä' | 'â' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// First letter in uppercase.
pub fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn ext_of(name: &str) -> String {
    Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Some(false) for a photo, Some(true) for a video, None for anything else.
pub fn media_kind(name: &str) -> Option<bool> {
    let e = ext_of(name);
    if IMAGE_EXT.contains(&e.as_str()) {
        Some(false)
    } else if VIDEO_EXT.contains(&e.as_str()) {
        Some(true)
    } else {
        None
    }
}

/// Hidden and system files that are never part of the library.
pub fn skip_name(n: &str) -> bool {
    n.starts_with('.') || n.eq_ignore_ascii_case("desktop.ini") || n.eq_ignore_ascii_case("Thumbs.db")
}

/// The year of a year folder: "2024" or "2024 (anything)".
pub fn year_prefix(name: &str) -> Option<i32> {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, r"^(\d{4})\b").captures(name).and_then(|c| c[1].parse().ok())
}

/// "Viaje (Julio)" -> ("Viaje", "Julio")
pub fn split_parens(s: &str) -> (String, String) {
    static R: OnceLock<Regex> = OnceLock::new();
    match re(&R, r"^(.*?)\s*\(([^)]*)\)\s*$").captures(s) {
        Some(c) => (c[1].to_string(), c[2].to_string()),
        None => (s.to_string(), String::new()),
    }
}

/// What a folder inside a year folder is.
#[derive(Debug, PartialEq)]
pub struct SubInfo {
    pub month: u32,
    pub label: String,
    pub note: String,
    pub is_month: bool,
}

impl SubInfo {
    /// An event (goes to Categories), as opposed to a month or the undated folder (the timeline).
    pub fn is_event(&self) -> bool {
        !self.is_month && self.label != UNDATED
    }
}

/// "07 - Viaje a Roma (Julio)" -> month 7, "Viaje a Roma", "Julio", not a month folder
pub fn parse_subfolder(name: &str) -> SubInfo {
    static R: OnceLock<Regex> = OnceLock::new();
    let Some(c) = re(&R, r"^(\d{1,2})\s*-\s*(.+)$").captures(name) else {
        let label = if norm(name) == norm(UNDATED) { UNDATED.to_string() } else { name.to_string() };
        return SubInfo { month: 0, label, note: String::new(), is_month: false };
    };
    let m: u32 = c[1].parse().unwrap_or(0);
    let (label, note) = split_parens(c[2].trim());
    let is_month = MONTHS.contains(&norm(&label).as_str());
    SubInfo { month: if (1..=12).contains(&m) { m } else { 0 }, label, note, is_month }
}

fn month_name(m: u32) -> String {
    cap(MONTHS[(m.clamp(1, 12) - 1) as usize])
}

/// "03 - Marzo"
pub fn month_folder_name(month: u32) -> String {
    format!("{:02} - {}", month.clamp(1, 12), month_name(month))
}

/// "07 - Viaje (Julio)" or "07 - Viaje (Julio-Agosto)" for an event spanning several months.
pub fn event_folder_name(name: &str, first_month: u32, last_month: u32) -> String {
    let note = if last_month == first_month {
        month_name(first_month)
    } else {
        format!("{}-{}", month_name(first_month), month_name(last_month))
    };
    format!("{:02} - {} ({})", first_month.clamp(1, 12), name, note)
}

/// Checks the name of a new category; returns it trimmed.
pub fn validate_category_name(name: &str, kind: Kind, trash_name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Escribe un nombre".into());
    }
    if name.chars().count() > 80 {
        return Err("El nombre es demasiado largo".into());
    }
    if name.chars().any(|c| "<>:\"/\\|?*()".contains(c) || c.is_control()) || name.starts_with('.') || name.ends_with('.') {
        return Err("El nombre no puede llevar \\ / : * ? \" < > | ( ) ni empezar o acabar en punto".into());
    }
    // names Windows reserves for devices
    let base = name.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
    let reserved = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
        || ((base.starts_with("COM") || base.starts_with("LPT")) && base.len() == 4 && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        return Err("Windows no permite ese nombre".into());
    }
    match kind {
        Kind::Collection => {
            if year_prefix(name).is_some() {
                return Err("Una colección no puede empezar por un año".into());
            }
            if norm(name) == norm(trash_name) {
                return Err("Ese nombre es el de la papelera".into());
            }
        }
        Kind::Event => {
            if MONTHS.contains(&norm(name).as_str()) || norm(name) == norm(UNDATED) {
                return Err("Un evento no puede llamarse como un mes".into());
            }
        }
    }
    Ok(name.to_string())
}

/// Date in the file name: "2024-04-09 19.47.16", "IMG_20240409_194716", "20240409_194716",
/// "IMG-20240409-WA0001" (WhatsApp)... As local wall-clock time.
pub fn date_from_name(name: &str) -> Option<DateTime> {
    static R1: OnceLock<Regex> = OnceLock::new();
    static R2: OnceLock<Regex> = OnceLock::new();
    static R3: OnceLock<Regex> = OnceLock::new();
    static R4: OnceLock<Regex> = OnceLock::new();
    static R5: OnceLock<Regex> = OnceLock::new();
    let r1 = re(&R1, r"(\d{4})-(\d{2})-(\d{2})[ _T](\d{2})[.:\-](\d{2})[.:\-](\d{2})");
    let r2 = re(&R2, r"(?i)(?:IMG|VID|PXL|Screenshot)[_-](\d{4})(\d{2})(\d{2})[_-](\d{2})(\d{2})(\d{2})");
    let r3 = re(&R3, r"(\d{4})-(\d{2})-(\d{2})");
    let r4 = re(&R4, r"^(\d{4})(\d{2})(\d{2})_(\d{2})(\d{2})(\d{2})");
    let r5 = re(&R5, r"(?i)(?:IMG|VID|AUD)-(\d{4})(\d{2})(\d{2})-WA");
    let v: Vec<u32> = if let Some(c) = r1.captures(name).or_else(|| r2.captures(name)).or_else(|| r4.captures(name)) {
        (1..=6).map(|i| c[i].parse().unwrap_or(0)).collect()
    } else if let Some(c) = r5.captures(name).or_else(|| r3.captures(name)) {
        // only the day: noon, so time zones never move it to another day
        vec![c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0), c[3].parse().unwrap_or(0), 12, 0, 0]
    } else {
        return None;
    };
    let y = v[0] as i32;
    if !(1990..=2100).contains(&y) {
        return None;
    }
    DateTime::new(y, v[1], v[2], v[3].min(23), v[4].min(59), v[5].min(59))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> Option<DateTime> {
        DateTime::new(y, mo, d, h, mi, s)
    }

    #[test]
    fn dates_in_file_names() {
        assert_eq!(date_from_name("2024-04-09 19.47.16.jpg"), dt(2024, 4, 9, 19, 47, 16));
        assert_eq!(date_from_name("IMG_20240409_194716.jpg"), dt(2024, 4, 9, 19, 47, 16));
        assert_eq!(date_from_name("PXL_20231231_235959123.mp4"), dt(2023, 12, 31, 23, 59, 59));
        assert_eq!(date_from_name("20240409_194716.jpg"), dt(2024, 4, 9, 19, 47, 16));
        assert_eq!(date_from_name("IMG-20240409-WA0001.jpg"), dt(2024, 4, 9, 12, 0, 0));
        assert_eq!(date_from_name("Captura 2022-01-05.png"), dt(2022, 1, 5, 12, 0, 0));
        assert_eq!(date_from_name("Screenshot_20220105-080910.png"), dt(2022, 1, 5, 8, 9, 10));
    }

    #[test]
    fn rejects_impossible_dates_in_names() {
        assert_eq!(date_from_name("IMG_20230230_120000.jpg"), None); // 30 February
        assert_eq!(date_from_name("IMG_19800101_120000.jpg"), None); // before 1990
        assert_eq!(date_from_name("holiday.jpg"), None);
        assert_eq!(date_from_name("IMG_20241301_120000.jpg"), None); // month 13
    }

    #[test]
    fn subfolders() {
        assert_eq!(parse_subfolder("03 - Marzo"), SubInfo { month: 3, label: "Marzo".into(), note: "".into(), is_month: true });
        let e = parse_subfolder("07 - Viaje a Roma (Julio)");
        assert_eq!((e.month, e.label.as_str(), e.note.as_str(), e.is_month), (7, "Viaje a Roma", "Julio", false));
        assert!(e.is_event());
        assert!(!parse_subfolder("Sin fecha").is_event());
        assert!(!parse_subfolder("sin FECHA").is_event());
        assert!(parse_subfolder("Varios").is_event());
        assert_eq!(parse_subfolder("13 - Algo").month, 0);
    }

    #[test]
    fn folder_names() {
        assert_eq!(month_folder_name(3), "03 - Marzo");
        assert_eq!(event_folder_name("Roma", 7, 7), "07 - Roma (Julio)");
        assert_eq!(event_folder_name("Ruta", 7, 8), "07 - Ruta (Julio-Agosto)");
        assert_eq!(year_prefix("2024"), Some(2024));
        assert_eq!(year_prefix("2024 (Fotos)"), Some(2024));
        assert_eq!(year_prefix("20245"), None);
        assert_eq!(year_prefix("Favoritas"), None);
    }

    #[test]
    fn media_files() {
        assert_eq!(media_kind("a.JPG"), Some(false));
        assert_eq!(media_kind("a.mov"), Some(true));
        assert_eq!(media_kind("a.txt"), None);
        assert!(skip_name(".trash.json"));
        assert!(skip_name("Thumbs.db"));
        assert!(!skip_name("foto.jpg"));
    }

    #[test]
    fn category_names() {
        assert_eq!(validate_category_name("  Roma  ", Kind::Event, "Papelera"), Ok("Roma".into()));
        assert!(validate_category_name("", Kind::Event, "Papelera").is_err());
        assert!(validate_category_name("Marzo", Kind::Event, "Papelera").is_err());
        assert!(validate_category_name("sin fecha", Kind::Event, "Papelera").is_err());
        assert!(validate_category_name("2024 algo", Kind::Collection, "Papelera").is_err());
        assert!(validate_category_name("papelera", Kind::Collection, "Papelera").is_err());
        for bad in ["a/b", "a\\b", "..", ".oculta", "fin.", "a:b", "x(y)", "CON", "com1", "LPT9.txt"] {
            assert!(validate_category_name(bad, Kind::Collection, "Papelera").is_err(), "{bad}");
        }
        assert!(validate_category_name(&"x".repeat(81), Kind::Collection, "Papelera").is_err());
        assert!(validate_category_name("Console", Kind::Collection, "Papelera").is_ok());
    }

    #[test]
    fn normalises_names() {
        assert_eq!(norm(" Café Ñu "), "cafe nu");
        assert_eq!(cap("julio"), "Julio");
    }
}
