//! Builds the library (timeline and categories) from the list of files on disk.
//! Pure: the listing comes from the `FileStore` port and local time from the `TimeZone` port.
use super::model::{hash_id, Category, Group, Item, Library};
use super::naming::{date_from_name, media_kind, norm, parse_subfolder, split_parens, year_prefix, Kind};
use super::time::{from_local, to_local, TimeZone};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A photo or video found under the library folder.
#[derive(Debug, Clone)]
pub struct FileEntry {
    pub full: PathBuf,
    /// path inside the library, as the OS writes it (the item's id comes from it)
    pub rel: String,
    /// the same path split into folder names, ending in the file name
    pub parts: Vec<String>,
    pub size: u64,
    pub mtime_ms: i64,
}

/// An item from a file: its date comes from its name or, failing that, its modification time.
pub fn make_item(entry: &FileEntry, category: Option<String>, tz: &dyn TimeZone) -> Item {
    let name = entry.parts.last().cloned().unwrap_or_default();
    let taken = date_from_name(&name).map(|d| from_local(tz, &d)).unwrap_or(entry.mtime_ms);
    Item {
        id: hash_id(&entry.rel),
        thumb_key: hash_id(&format!("{}|{}|{}", name, entry.size, entry.mtime_ms)),
        is_video: media_kind(&name) == Some(true),
        size: entry.size,
        taken,
        full: entry.full.clone(),
        rel: entry.rel.clone(),
        name,
        category,
        original_rel: None,
        deleted_at: None,
    }
}

/// Local year and month of an instant.
pub fn year_month(tz: &dyn TimeZone, ms: i64) -> (i32, u32) {
    let d = to_local(tz, ms);
    (d.year, d.month)
}

fn rel_join(a: &str, b: &str) -> String {
    Path::new(a).join(b).to_string_lossy().to_string()
}

/// Builds the library.
/// - Year folders ("2024"): month folders and loose files go to the timeline; event folders
///   ("07 - Viaje (Julio)") become categories.
/// - Any other folder in the root is a collection (a category of its own, with no date).
/// - `skip_top`: a folder in the root that is not part of the library (an old trash folder).
pub fn build(root: &Path, entries: Vec<FileEntry>, skip_top: &str, tz: &dyn TimeZone) -> Library {
    let mut lib = Library::default();
    let mut groups: HashMap<String, Group> = HashMap::new();
    let mut cats: Vec<Category> = Vec::new();
    let mut cat_index: HashMap<String, usize> = HashMap::new();

    let mut add_to_timeline = |lib: &mut Library, it: Item, year: i32, month: u32| {
        let it = Arc::new(it);
        lib.items.insert(it.id.clone(), it.clone());
        let key = format!("{year}-{month:02}");
        groups.entry(key.clone()).or_insert_with(|| Group { key, year, month, items: vec![] }).items.push(it);
    };

    for e in entries {
        let parts = &e.parts;
        if parts.len() == 1 {
            // a loose photo or video in the root: into the timeline, by its date
            let it = make_item(&e, None, tz);
            let (y, m) = year_month(tz, it.taken);
            add_to_timeline(&mut lib, it, y, m);
            continue;
        }
        let top = &parts[0];
        if top.starts_with('.') || top == skip_top {
            continue;
        }
        if let Some(year) = year_prefix(top) {
            if parts.len() == 2 {
                // loose in the year folder: the month of its date (undated if from another year)
                let it = make_item(&e, None, tz);
                let (y, m) = year_month(tz, it.taken);
                add_to_timeline(&mut lib, it, year, if y == year { m } else { 0 });
                continue;
            }
            let info = parse_subfolder(&parts[1]);
            if info.is_event() {
                let dir_rel = rel_join(top, &parts[1]);
                let id = hash_id(&format!("cat:{dir_rel}"));
                let idx = *cat_index.entry(id.clone()).or_insert_with(|| {
                    let note = [info.note.clone(), year.to_string()].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
                    cats.push(Category { id: id.clone(), kind: Kind::Event, name: info.label.clone(), note, year, month: info.month, dir: root.join(top).join(&parts[1]), items: vec![] });
                    cats.len() - 1
                });
                let it = Arc::new(make_item(&e, Some(id), tz));
                lib.items.insert(it.id.clone(), it.clone());
                cats[idx].items.push(it);
            } else {
                add_to_timeline(&mut lib, make_item(&e, None, tz), year, info.month);
            }
        } else {
            // a separate collection (a root folder that is not a year): only in Categories
            let id = hash_id(&format!("cat:{top}"));
            let idx = *cat_index.entry(id.clone()).or_insert_with(|| {
                let (label, note) = split_parens(top);
                cats.push(Category { id: id.clone(), kind: Kind::Collection, name: label, note, year: 9999, month: 0, dir: root.join(top), items: vec![] });
                cats.len() - 1
            });
            let it = Arc::new(make_item(&e, Some(id), tz));
            lib.items.insert(it.id.clone(), it.clone());
            cats[idx].items.push(it);
        }
    }

    // A folder that is not organised by year (e.g. "Pictures" with subfolders): the timeline
    // would be empty, so it shows everything by date (and the folders still appear in Categories).
    if groups.is_empty() {
        for c in &cats {
            for it in &c.items {
                let (y, m) = year_month(tz, it.taken);
                let key = format!("{y}-{m:02}");
                groups.entry(key.clone()).or_insert_with(|| Group { key, year: y, month: m, items: vec![] }).items.push(it.clone());
            }
        }
    }

    let by_taken_desc = |a: &Arc<Item>, b: &Arc<Item>| b.taken.cmp(&a.taken).then_with(|| b.name.cmp(&a.name)).then_with(|| b.rel.cmp(&a.rel));
    let mut timeline: Vec<Group> = groups.into_values().collect();
    // undated (month 0) at the end of its year
    let month_rank = |m: u32| if m == 0 { 0 } else { m * 2 };
    timeline.sort_by(|a, b| b.year.cmp(&a.year).then(month_rank(b.month).cmp(&month_rank(a.month))));
    for g in &mut timeline {
        g.items.sort_by(by_taken_desc);
    }
    cats.retain(|c| !c.items.is_empty());
    cats.sort_by(|a, b| {
        (a.kind != Kind::Collection)
            .cmp(&(b.kind != Kind::Collection))
            .then(b.year.cmp(&a.year))
            .then(b.month.cmp(&a.month))
            .then(norm(&a.name).cmp(&norm(&b.name)))
            .then(a.id.cmp(&b.id))
    });
    for c in &mut cats {
        c.items.sort_by(by_taken_desc);
    }
    lib.timeline = timeline;
    lib.categories = cats;
    lib
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::time::{DateTime, FixedOffset};

    fn entry(rel: &str, mtime: i64) -> FileEntry {
        let parts: Vec<String> = rel.split('/').map(String::from).collect();
        let os_rel = parts.iter().collect::<PathBuf>().to_string_lossy().to_string();
        FileEntry { full: Path::new("R:\\lib").join(&os_rel), rel: os_rel, parts, size: 10, mtime_ms: mtime }
    }

    fn ms(y: i32, m: u32, d: u32) -> i64 {
        DateTime::new(y, m, d, 12, 0, 0).unwrap().to_naive_ms()
    }

    #[test]
    fn classifies_folders() {
        let tz = FixedOffset(0);
        let lib = build(
            Path::new("R:\\lib"),
            vec![
                entry("2024/03 - Marzo/IMG_20240305_101010.jpg", 0),
                entry("2024/03 - Marzo/b.jpg", ms(2024, 3, 9)),
                entry("2024/07 - Roma (Julio)/r1.jpg", ms(2024, 7, 2)),
                entry("2024/07 - Roma (Julio)/sub/r2.mp4", ms(2024, 7, 3)),
                entry("2024/Sin fecha/old.jpg", ms(2001, 1, 1)),
                entry("2024/loose.jpg", ms(2024, 5, 1)),
                entry("2024/from-another-year.jpg", ms(2019, 5, 1)),
                entry("Favoritas (mías)/f.jpg", ms(2020, 1, 1)),
                entry("Papelera/x.jpg", ms(2020, 1, 1)),
                entry(".oculta/x.jpg", ms(2020, 1, 1)),
                entry("root.jpg", ms(2023, 12, 25)),
            ],
            "Papelera",
            &tz,
        );
        let keys: Vec<(&str, usize)> = lib.timeline.iter().map(|g| (g.key.as_str(), g.items.len())).collect();
        assert_eq!(keys, vec![("2024-05", 1), ("2024-03", 2), ("2024-00", 2), ("2023-12", 1)]);
        // the date in the name wins over the modification time
        assert_eq!(lib.timeline[1].items[1].taken, DateTime::new(2024, 3, 5, 10, 10, 10).unwrap().to_naive_ms());
        assert_eq!(lib.categories.len(), 2);
        let fav = &lib.categories[0];
        assert_eq!((fav.kind, fav.name.as_str(), fav.note.as_str(), fav.items.len()), (Kind::Collection, "Favoritas", "mías", 1));
        let roma = &lib.categories[1];
        assert_eq!((roma.kind, roma.name.as_str(), roma.note.as_str(), roma.month, roma.items.len()), (Kind::Event, "Roma", "Julio 2024", 7, 2));
        assert!(roma.items[0].is_video);
        assert_eq!(lib.items.len(), 9);
        assert!(lib.items.values().all(|i| !i.rel.starts_with("Papelera")));
    }

    #[test]
    fn library_without_years_shows_everything_by_date() {
        let tz = FixedOffset(0);
        let lib = build(Path::new("R:\\lib"), vec![entry("Viajes/a.jpg", ms(2022, 6, 1)), entry("Casa/b.jpg", ms(2021, 2, 1))], "Papelera", &tz);
        assert_eq!(lib.categories.len(), 2);
        let keys: Vec<&str> = lib.timeline.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["2022-06", "2021-02"]);
    }

    #[test]
    fn ids_depend_only_on_the_path() {
        let tz = FixedOffset(0);
        let a = build(Path::new("R:\\lib"), vec![entry("2024/03 - Marzo/a.jpg", 1)], "Papelera", &tz);
        let b = build(Path::new("R:\\lib"), vec![entry("2024/03 - Marzo/a.jpg", 2)], "Papelera", &tz);
        let ida: Vec<_> = a.items.keys().collect();
        let idb: Vec<_> = b.items.keys().collect();
        assert_eq!(ida, idb);
        // but the thumbnail key changes with the file
        assert_ne!(a.items.values().next().unwrap().thumb_key, b.items.values().next().unwrap().thumb_key);
    }

    #[test]
    fn remove_drops_empty_groups() {
        let tz = FixedOffset(0);
        let mut lib = build(Path::new("R:\\lib"), vec![entry("2024/03 - Marzo/a.jpg", ms(2024, 3, 1)), entry("Fav/b.jpg", 1)], "Papelera", &tz);
        let ids: Vec<String> = lib.items.keys().cloned().collect();
        lib.remove(&ids);
        assert!(lib.timeline.is_empty() && lib.categories.is_empty() && lib.items.is_empty());
    }
}
