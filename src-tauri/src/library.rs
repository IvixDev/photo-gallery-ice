//! Library: disk scan, timeline, categories and trash.
use crate::config::Config;
use chrono::{Local, TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::UNIX_EPOCH;

const IMAGE_EXT: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "avif"];
const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "webm", "mkv", "avi", "3gp", "wmv"];
/// Month names as they appear in folder names ("03 - Marzo"): the library convention is Spanish.
const MONTHS: &[&str] = &[
    "enero", "febrero", "marzo", "abril", "mayo", "junio", "julio", "agosto", "septiembre", "octubre",
    "noviembre", "diciembre",
];

/// Folder for items without a reliable date, inside a year folder.
const UNDATED: &str = "Sin fecha";

pub const KIND_COLLECTION: &str = "collection";
pub const KIND_EVENT: &str = "event";

#[derive(Debug)]
pub struct Item {
    pub id: String,
    pub full: PathBuf,
    pub rel: String,
    pub name: String,
    pub is_video: bool,
    pub size: u64,
    pub taken: i64,
    pub thumb_key: String,
    pub category: Option<String>,
    pub original_rel: Option<String>,
    pub deleted_at: Option<i64>,
}

pub struct Group {
    pub key: String,
    pub year: i32,
    pub month: u32,
    pub items: Vec<Arc<Item>>,
}

pub struct Category {
    pub id: String,
    pub kind: &'static str, // KIND_COLLECTION | KIND_EVENT
    pub name: String,
    pub note: String,
    pub year: i32,
    pub month: u32,
    /// folder on disk that holds its files
    pub dir: PathBuf,
    pub items: Vec<Arc<Item>>,
}

#[derive(Default)]
pub struct Library {
    pub items: HashMap<String, Arc<Item>>,
    pub trash: HashMap<String, Arc<Item>>,
    pub timeline: Vec<Group>,
    pub categories: Vec<Category>,
    pub scanned_at: i64,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct TrashEntry {
    pub trash_rel: String,
    pub original_rel: String,
    pub deleted_at: i64,
}

// ------------------------------------------------------------------ helpers

/// lowercase and without accents (so "Café" matches "cafe")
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

pub fn hash_id(s: &str) -> String {
    let mut h = Sha1::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..14].to_string()
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn ext_of(name: &str) -> String {
    Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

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

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// Date from the file name: "2024-04-09 19.47.16", "IMG_20240409_194716", "20240409_194716",
/// "IMG-20240409-WA0001" (WhatsApp)...
pub fn date_from_name(name: &str) -> Option<i64> {
    static R1: OnceLock<Regex> = OnceLock::new();
    static R2: OnceLock<Regex> = OnceLock::new();
    static R3: OnceLock<Regex> = OnceLock::new();
    let r1 = re(&R1, r"(\d{4})-(\d{2})-(\d{2})[ _T](\d{2})[.:\-](\d{2})[.:\-](\d{2})");
    let r2 = re(&R2, r"(?i)(?:IMG|VID|PXL|Screenshot)[_-](\d{4})(\d{2})(\d{2})[_-](\d{2})(\d{2})(\d{2})");
    let r3 = re(&R3, r"(\d{4})-(\d{2})-(\d{2})");
    static R4: OnceLock<Regex> = OnceLock::new();
    static R5: OnceLock<Regex> = OnceLock::new();
    let r4 = re(&R4, r"^(\d{4})(\d{2})(\d{2})_(\d{2})(\d{2})(\d{2})");
    let r5 = re(&R5, r"(?i)(?:IMG|VID|AUD)-(\d{4})(\d{2})(\d{2})-WA");
    let v: Vec<u32> = if let Some(c) = r1.captures(name).or_else(|| r2.captures(name)).or_else(|| r4.captures(name)) {
        (1..=6).map(|i| c[i].parse().unwrap_or(0)).collect()
    } else if let Some(c) = r5.captures(name).or_else(|| r3.captures(name)) {
        vec![c[1].parse().unwrap_or(0), c[2].parse().unwrap_or(0), c[3].parse().unwrap_or(0), 12, 0, 0]
    } else {
        return None;
    };
    let (y, mo, d) = (v[0] as i32, v[1], v[2]);
    if !(1990..=2100).contains(&y) || !(1..=12).contains(&mo) || !(1..=31).contains(&d) {
        return None;
    }
    Local.with_ymd_and_hms(y, mo, d, v[3].min(23), v[4].min(59), v[5].min(59)).earliest().map(|t| t.timestamp_millis())
}

struct SubInfo {
    month: u32,
    label: String,
    note: String,
    is_month: bool,
}

fn split_parens(s: &str) -> (String, String) {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"^(.*?)\s*\(([^)]*)\)\s*$");
    match r.captures(s) {
        Some(c) => (c[1].to_string(), c[2].to_string()),
        None => (s.to_string(), String::new()),
    }
}

/// "07 - Viaje a Roma (Julio)" -> month 7, "Viaje a Roma", "Julio", not a month folder
fn parse_subfolder(name: &str) -> SubInfo {
    static R: OnceLock<Regex> = OnceLock::new();
    let r = re(&R, r"^(\d{1,2})\s*-\s*(.+)$");
    let Some(c) = r.captures(name) else {
        let label = if norm(name) == norm(UNDATED) { UNDATED.to_string() } else { name.to_string() };
        return SubInfo { month: 0, label, note: String::new(), is_month: false };
    };
    let m: u32 = c[1].parse().unwrap_or(0);
    let (label, note) = split_parens(c[2].trim());
    let is_month = MONTHS.contains(&norm(&label).as_str());
    SubInfo { month: if (1..=12).contains(&m) { m } else { 0 }, label, note, is_month }
}

fn skip_name(n: &str) -> bool {
    n.starts_with('.') || n.eq_ignore_ascii_case("desktop.ini") || n.eq_ignore_ascii_case("Thumbs.db")
}

/// Every photo/video file under `dir`, with its size and modification time.
fn walk(dir: &Path, out: &mut Vec<(PathBuf, fs::Metadata)>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if skip_name(&name) {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            walk(&e.path(), out);
        } else if ft.is_file() && media_kind(&name).is_some() {
            if let Ok(md) = e.metadata() {
                out.push((e.path(), md));
            }
        }
    }
}

fn mtime_ms(md: &fs::Metadata) -> i64 {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| ((d.as_nanos() + 500_000) / 1_000_000) as i64)
        .unwrap_or(0)
}

fn rel_of(base: &Path, full: &Path) -> String {
    full.strip_prefix(base).unwrap_or(full).to_string_lossy().to_string()
}

fn make_item(root: &Path, full: PathBuf, md: &fs::Metadata, category: Option<String>) -> Item {
    let rel = rel_of(root, &full);
    let name = full.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let mtime = mtime_ms(md);
    let taken = date_from_name(&name).unwrap_or(mtime);
    Item {
        id: hash_id(&rel),
        thumb_key: hash_id(&format!("{}|{}|{}", name, md.len(), mtime)),
        is_video: media_kind(&name) == Some(true),
        size: md.len(),
        taken,
        full,
        rel,
        name,
        category,
        original_rel: None,
        deleted_at: None,
    }
}

fn year_of(ms: i64) -> (i32, u32) {
    use chrono::Datelike;
    match Local.timestamp_millis_opt(ms).earliest() {
        Some(d) => (d.year(), d.month()),
        None => (0, 0),
    }
}

// ------------------------------------------------------------------ scan

pub fn scan(cfg: &Config) -> Result<Library, String> {
    let root = &cfg.root;
    let top = fs::read_dir(root).map_err(|e| format!("No se puede leer {}: {e}", root.display()))?;
    static YEAR: OnceLock<Regex> = OnceLock::new();
    let year_re = re(&YEAR, r"^(\d{4})\b");

    let mut lib = Library::default();
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut cats: Vec<Category> = Vec::new();

    let mut tops: Vec<_> = top.flatten().collect();
    tops.sort_by_key(|e| e.file_name());
    for d in tops {
        let dname = d.file_name().to_string_lossy().to_string();
        let Ok(ft) = d.file_type() else { continue };
        if !ft.is_dir() {
            // a loose photo or video in the root: into the timeline, by its date
            if ft.is_file() && !skip_name(&dname) && media_kind(&dname).is_some() {
                if let Ok(md) = d.metadata() {
                    let it = Arc::new(make_item(root, d.path(), &md, None));
                    let (y, m) = year_of(it.taken);
                    lib.items.insert(it.id.clone(), it.clone());
                    let key = format!("{y}-{m:02}");
                    groups.entry(key.clone()).or_insert_with(|| Group { key, year: y, month: m, items: vec![] }).items.push(it);
                }
            }
            continue;
        }
        if dname.starts_with('.') || dname == cfg.trash_name {
            continue;
        }
        let top_full = d.path();

        if let Some(c) = year_re.captures(&dname) {
            // Year folder: "MM - Month", events "MM - Event (Month)" and "Sin fecha" (undated)
            let year: i32 = c[1].parse().unwrap_or(0);
            let Ok(sub) = fs::read_dir(&top_full) else { continue };
            for s in sub.flatten() {
                let sname = s.file_name().to_string_lossy().to_string();
                if skip_name(&sname) {
                    continue;
                }
                let Ok(ft) = s.file_type() else { continue };
                let mut files = Vec::new();
                let info = if ft.is_dir() {
                    walk(&s.path(), &mut files);
                    Some(parse_subfolder(&sname))
                } else if ft.is_file() && media_kind(&sname).is_some() {
                    if let Ok(md) = s.metadata() {
                        files.push((s.path(), md));
                    }
                    None
                } else {
                    continue;
                };
                if files.is_empty() {
                    continue;
                }
                // Event: goes to Categories and NOT to the timeline
                if let Some(inf) = info.as_ref().filter(|i| !i.is_month && i.label != UNDATED) {
                    let id = hash_id(&format!("cat:{}", rel_of(root, &s.path())));
                    let note = [inf.note.clone(), year.to_string()].iter().filter(|x| !x.is_empty()).cloned().collect::<Vec<_>>().join(" ");
                    let mut cat = Category { id: id.clone(), kind: KIND_EVENT, name: inf.label.clone(), note, year, month: inf.month, dir: s.path(), items: vec![] };
                    for (f, md) in files {
                        let it = Arc::new(make_item(root, f, &md, Some(id.clone())));
                        lib.items.insert(it.id.clone(), it.clone());
                        cat.items.push(it);
                    }
                    cats.push(cat);
                    continue;
                }
                for (f, md) in files {
                    let it = Arc::new(make_item(root, f, &md, None));
                    let month = match &info {
                        Some(i) => i.month,
                        None => {
                            // loose in the year folder: the month of its date
                            let (y, m) = year_of(it.taken);
                            if y == year { m } else { 0 }
                        }
                    };
                    lib.items.insert(it.id.clone(), it.clone());
                    let key = format!("{year}-{month:02}");
                    groups.entry(key.clone()).or_insert_with(|| Group { key, year, month, items: vec![] }).items.push(it);
                }
            }
        } else {
            // Separate collection (a root folder that is not a year): only in Categories
            let mut files = Vec::new();
            walk(&top_full, &mut files);
            if files.is_empty() {
                continue;
            }
            let (label, note) = split_parens(&dname);
            let id = hash_id(&format!("cat:{dname}"));
            let mut cat = Category { id: id.clone(), kind: KIND_COLLECTION, name: label, note, year: 9999, month: 0, dir: top_full.clone(), items: vec![] };
            for (f, md) in files {
                let it = Arc::new(make_item(root, f, &md, Some(id.clone())));
                lib.items.insert(it.id.clone(), it.clone());
                cat.items.push(it);
            }
            cats.push(cat);
        }
    }

    // A folder that is not organised by year (e.g. "Pictures" with subfolders): the timeline
    // would be empty, so in that case it shows everything by date (and the folders still
    // appear in Categories too).
    if groups.is_empty() {
        for c in &cats {
            for it in &c.items {
                let (y, m) = year_of(it.taken);
                let key = format!("{y}-{m:02}");
                groups.entry(key.clone()).or_insert_with(|| Group { key, year: y, month: m, items: vec![] }).items.push(it.clone());
            }
        }
    }

    let by_taken_desc = |a: &Arc<Item>, b: &Arc<Item>| b.taken.cmp(&a.taken).then_with(|| b.name.cmp(&a.name));
    let mut timeline: Vec<Group> = groups.into_values().collect();
    // undated (month 0) at the end of its year
    let mkey = |m: u32| if m == 0 { 0.5 } else { m as f64 };
    timeline.sort_by(|a, b| b.year.cmp(&a.year).then(mkey(b.month).partial_cmp(&mkey(a.month)).unwrap()));
    for g in &mut timeline {
        g.items.sort_by(by_taken_desc);
    }
    cats.retain(|c| !c.items.is_empty());
    cats.sort_by(|a, b| {
        (a.kind != KIND_COLLECTION)
            .cmp(&(b.kind != KIND_COLLECTION))
            .then(b.year.cmp(&a.year))
            .then(b.month.cmp(&a.month))
            .then(norm(&a.name).cmp(&norm(&b.name)))
    });
    for c in &mut cats {
        c.items.sort_by(by_taken_desc);
    }
    lib.timeline = timeline;
    lib.categories = cats;
    lib.scanned_at = now_ms();
    Ok(lib)
}

// ------------------------------------------------------------------ trash

/// Index of the trash (where each file came from), inside the trash folder.
fn manifest_path(cfg: &Config) -> PathBuf {
    cfg.trash_dir.join(".trash.json")
}

/// Name used by earlier versions: still read, so an existing trash keeps working.
fn legacy_manifest_path(cfg: &Config) -> PathBuf {
    cfg.trash_dir.join(".papelera.json")
}

pub fn read_manifest(cfg: &Config) -> Vec<TrashEntry> {
    let path = manifest_path(cfg);
    let path = if path.exists() { path } else { legacy_manifest_path(cfg) };
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

/// Serialises every read-modify-write of the trash index (the PC and a phone may act at once).
static TRASH_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn trash_lock() -> std::sync::MutexGuard<'static, ()> {
    TRASH_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes a file so that it is never left half-written: a temporary file first, then a rename over the old one.
pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::io::Write;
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

fn write_manifest(cfg: &Config, m: &[TrashEntry]) -> Result<(), String> {
    fs::create_dir_all(&cfg.trash_dir).map_err(|e| e.to_string())?;
    write_atomic(&manifest_path(cfg), serde_json::to_string_pretty(m).unwrap().as_bytes())?;
    let _ = fs::remove_file(legacy_manifest_path(cfg));
    Ok(())
}

/// Reads the trash (and drops from the index anything no longer in the folder).
pub fn load_trash(cfg: &Config) -> HashMap<String, Arc<Item>> {
    let _lock = trash_lock();
    let manifest = read_manifest(cfg);
    let mut out = HashMap::new();
    let mut keep = Vec::new();
    for e in manifest.iter() {
        let full = cfg.trash_dir.join(&e.trash_rel);
        if let Ok(md) = fs::metadata(&full) {
            let mut it = make_item(&cfg.trash_dir, full, &md, None);
            it.id = format!("t{}", hash_id(&e.trash_rel));
            it.original_rel = Some(e.original_rel.clone());
            it.deleted_at = Some(e.deleted_at);
            out.insert(it.id.clone(), Arc::new(it));
            keep.push(e.clone());
        }
    }
    if keep.len() != manifest.len() {
        let _ = write_manifest(cfg, &keep);
    }
    out
}

fn unique_path(p: &Path) -> PathBuf {
    if !p.exists() {
        return p.to_path_buf();
    }
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new("."));
    let mut n = 2;
    loop {
        let c = dir.join(format!("{stem} ({n}){ext}"));
        if !c.exists() {
            return c;
        }
        n += 1;
    }
}

fn move_file(src: &Path, dst: &Path) -> Result<(), String> {
    if let Some(p) = dst.parent() {
        fs::create_dir_all(p).map_err(|e| e.to_string())?;
    }
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    // another drive: copy, then remove the original
    fs::copy(src, dst).map_err(|e| e.to_string())?;
    fs::remove_file(src).map_err(|e| e.to_string())
}

pub struct MoveResult {
    pub done: Vec<String>,
    pub trash_ids: Vec<String>,
    pub errors: Vec<(String, String)>,
}

pub fn move_to_trash(cfg: &Config, items: Vec<Arc<Item>>) -> Result<MoveResult, String> {
    let _lock = trash_lock();
    let mut manifest = read_manifest(cfg);
    let mut r = MoveResult { done: vec![], trash_ids: vec![], errors: vec![] };
    for it in items {
        let dst = unique_path(&cfg.trash_dir.join(&it.rel));
        match move_file(&it.full, &dst) {
            Ok(()) => {
                let trash_rel = rel_of(&cfg.trash_dir, &dst);
                r.trash_ids.push(format!("t{}", hash_id(&trash_rel)));
                manifest.push(TrashEntry { trash_rel, original_rel: it.rel.clone(), deleted_at: now_ms() });
                r.done.push(it.id.clone());
            }
            Err(e) => r.errors.push((it.id.clone(), e)),
        }
    }
    write_manifest(cfg, &manifest)?;
    Ok(r)
}

pub fn restore_from_trash(cfg: &Config, items: Vec<Arc<Item>>) -> Result<MoveResult, String> {
    let _lock = trash_lock();
    let mut manifest = read_manifest(cfg);
    let mut r = MoveResult { done: vec![], trash_ids: vec![], errors: vec![] };
    for it in items {
        let Some(orig) = &it.original_rel else { continue };
        let dst = unique_path(&cfg.root.join(orig));
        match move_file(&it.full, &dst) {
            Ok(()) => {
                let rel = rel_of(&cfg.trash_dir, &it.full);
                manifest.retain(|e| e.trash_rel != rel);
                r.done.push(it.id.clone());
                // remove folders left empty inside the trash
                let mut dir = it.full.parent().map(Path::to_path_buf);
                while let Some(d) = dir {
                    if d == cfg.trash_dir || !d.starts_with(&cfg.trash_dir) || fs::remove_dir(&d).is_err() {
                        break;
                    }
                    dir = d.parent().map(Path::to_path_buf);
                }
            }
            Err(e) => r.errors.push((it.id.clone(), e)),
        }
    }
    write_manifest(cfg, &manifest)?;
    Ok(r)
}

// ------------------------------------------------------------------ moving between categories

/// Where items go: to the timeline (their year and month folder) or to a category's folder.
pub enum Dest {
    Timeline,
    Dir(PathBuf),
}

pub struct MoveBatch {
    /// (where it was, where it is now), so the move can be undone
    pub pairs: Vec<(PathBuf, PathBuf)>,
    pub done: Vec<String>,
    pub errors: Vec<(String, String)>,
}

fn cap(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

/// The year folder in the root ("2024" or "2024 (anything)"); "2024" if there is none.
fn year_dir(root: &Path, year: i32) -> PathBuf {
    static YEAR: OnceLock<Regex> = OnceLock::new();
    let r = re(&YEAR, r"^(\d{4})\b");
    let mut found: Vec<PathBuf> = fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false))
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_string();
            r.captures(&n).and_then(|c| c[1].parse::<i32>().ok()) == Some(year)
        })
        .map(|e| e.path())
        .collect();
    found.sort();
    found.into_iter().next().unwrap_or_else(|| root.join(year.to_string()))
}

/// The month folder inside the year ("03 - Marzo"); created with that name if missing.
fn month_dir(ydir: &Path, month: u32) -> PathBuf {
    if let Ok(rd) = fs::read_dir(ydir) {
        for e in rd.flatten() {
            if !e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                continue;
            }
            let info = parse_subfolder(&e.file_name().to_string_lossy());
            if info.is_month && info.month == month {
                return e.path();
            }
        }
    }
    let m = month.clamp(1, 12);
    ydir.join(format!("{:02} - {}", m, cap(MONTHS[(m - 1) as usize])))
}

/// Where a photo goes back to in the timeline: its year and month, by its date.
pub fn timeline_dir(root: &Path, taken: i64) -> PathBuf {
    let (y, m) = year_of(taken);
    month_dir(&year_dir(root, y), m)
}

/// Folder for a new category.
/// Event: inside the year of the oldest photo, "MM - Name (Month)" or "(Month-Month)".
/// Collection: a separate folder in the root.
pub fn new_category_dir(cfg: &Config, name: &str, kind: &str, items: &[Arc<Item>]) -> Result<PathBuf, String> {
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
    if kind == KIND_COLLECTION {
        static YEAR: OnceLock<Regex> = OnceLock::new();
        if re(&YEAR, r"^\d{4}\b").is_match(name) {
            return Err("Una colección no puede empezar por un año".into());
        }
        if norm(name) == norm(&cfg.trash_name) {
            return Err("Ese nombre es el de la papelera".into());
        }
        return Ok(cfg.root.join(name));
    }
    if MONTHS.contains(&norm(name).as_str()) || norm(name) == norm(UNDATED) {
        return Err("Un evento no puede llamarse como un mes".into());
    }
    let first = items.iter().min_by_key(|i| i.taken).ok_or("No hay nada que mover")?;
    let (y, m0) = year_of(first.taken);
    let m1 = items.iter().map(|i| year_of(i.taken)).filter(|(yy, _)| *yy == y).map(|(_, m)| m).max().unwrap_or(m0);
    let note = if m1 == m0 {
        cap(MONTHS[(m0 - 1) as usize])
    } else {
        format!("{}-{}", cap(MONTHS[(m0 - 1) as usize]), cap(MONTHS[(m1 - 1) as usize]))
    };
    Ok(year_dir(&cfg.root, y).join(format!("{:02} - {} ({})", m0, name, note)))
}

/// Removes folders left empty (never the root nor top-level folders).
fn prune_empty(root: &Path, from: Option<&Path>) {
    let mut dir = from.map(Path::to_path_buf);
    while let Some(d) = dir {
        if !d.starts_with(root) || d == root || d.parent() == Some(root) || fs::remove_dir(&d).is_err() {
            break;
        }
        dir = d.parent().map(Path::to_path_buf);
    }
}

pub fn move_items(cfg: &Config, items: Vec<Arc<Item>>, dest: &Dest) -> MoveBatch {
    let mut b = MoveBatch { pairs: vec![], done: vec![], errors: vec![] };
    for it in items {
        let dir = match dest {
            Dest::Timeline => timeline_dir(&cfg.root, it.taken),
            Dest::Dir(d) => d.clone(),
        };
        // already in that folder: nothing to do
        if it.full.parent().map(|p| p.to_string_lossy().to_lowercase()) == Some(dir.to_string_lossy().to_lowercase()) {
            b.done.push(it.id.clone());
            continue;
        }
        let dst = unique_path(&dir.join(&it.name));
        match move_file(&it.full, &dst) {
            Ok(()) => {
                prune_empty(&cfg.root, it.full.parent());
                b.pairs.push((it.full.clone(), dst));
                b.done.push(it.id.clone());
            }
            Err(e) => b.errors.push((it.id.clone(), e)),
        }
    }
    b
}

/// Undoes a move: every file goes back to where it was.
pub fn undo_moves(cfg: &Config, pairs: &[(PathBuf, PathBuf)]) -> (usize, Vec<String>) {
    let mut n = 0;
    let mut errors = vec![];
    for (from, to) in pairs.iter().rev() {
        match move_file(to, &unique_path(from)) {
            Ok(()) => {
                prune_empty(&cfg.root, to.parent());
                n += 1;
            }
            Err(e) => errors.push(e),
        }
    }
    (n, errors)
}

impl Library {
    /// Drops from the index what was moved to the trash (without rescanning).
    pub fn remove(&mut self, ids: &[String]) {
        for id in ids {
            self.items.remove(id);
        }
        let gone: std::collections::HashSet<&String> = ids.iter().collect();
        for g in &mut self.timeline {
            g.items.retain(|i| !gone.contains(&i.id));
        }
        self.timeline.retain(|g| !g.items.is_empty());
        for c in &mut self.categories {
            c.items.retain(|i| !gone.contains(&i.id));
        }
        self.categories.retain(|c| !c.items.is_empty());
    }

    pub fn lookup(&self, id: &str) -> Option<Arc<Item>> {
        self.items.get(id).or_else(|| self.trash.get(id)).cloned()
    }
}
