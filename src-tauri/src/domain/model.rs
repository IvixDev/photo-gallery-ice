//! What the gallery is made of: items (photos and videos), months of the timeline,
//! categories, the trash index, and the library that holds them.
use super::naming::Kind;
use serde::{Deserialize, Serialize};
use sha1::{Digest, Sha1};
use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// A photo or video on disk.
#[derive(Debug)]
pub struct Item {
    /// stable id: a hash of its path inside the library (or inside the trash, prefixed with "t")
    pub id: String,
    pub full: PathBuf,
    /// path inside the library (or the trash)
    pub rel: String,
    pub name: String,
    pub is_video: bool,
    pub size: u64,
    /// when it was taken (ms since 1970): from its name, or its modification time
    pub taken: i64,
    /// changes when the file changes, so cached thumbnails are never stale
    pub thumb_key: String,
    pub category: Option<String>,
    /// in the trash: where it came from
    pub original_rel: Option<String>,
    pub deleted_at: Option<i64>,
}

/// A month of the timeline (month 0: undated).
pub struct Group {
    pub key: String,
    pub year: i32,
    pub month: u32,
    pub items: Vec<Arc<Item>>,
}

pub struct Category {
    pub id: String,
    pub kind: Kind,
    pub name: String,
    pub note: String,
    pub year: i32,
    pub month: u32,
    /// folder on disk that holds its files
    pub dir: PathBuf,
    pub items: Vec<Arc<Item>>,
}

/// Where a file in the trash came from.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TrashEntry {
    /// path inside the trash folder
    pub trash_rel: String,
    /// path inside its library
    pub original_rel: String,
    pub deleted_at: i64,
    /// the library it was deleted from: only in the shared trash of version 1.2.0 (read to migrate it)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<String>,
}

#[derive(Default)]
pub struct Library {
    pub items: HashMap<String, Arc<Item>>,
    pub trash: HashMap<String, Arc<Item>>,
    pub timeline: Vec<Group>,
    pub categories: Vec<Category>,
    pub scanned_at: i64,
}

impl Library {
    /// Drops items from the index (after moving them to the trash), without rescanning.
    pub fn remove(&mut self, ids: &[String]) {
        for id in ids {
            self.items.remove(id);
        }
        let gone: HashSet<&String> = ids.iter().collect();
        for g in &mut self.timeline {
            g.items.retain(|i| !gone.contains(&i.id));
        }
        self.timeline.retain(|g| !g.items.is_empty());
        for c in &mut self.categories {
            c.items.retain(|i| !gone.contains(&i.id));
        }
        self.categories.retain(|c| !c.items.is_empty());
    }

    /// An item of the library or of the trash.
    pub fn lookup(&self, id: &str) -> Option<Arc<Item>> {
        self.items.get(id).or_else(|| self.trash.get(id)).cloned()
    }

    /// Every item of the timeline and the categories, newest months first (for background thumbnails).
    pub fn all_items(&self) -> Vec<Arc<Item>> {
        self.timeline.iter().flat_map(|g| g.items.iter()).chain(self.categories.iter().flat_map(|c| c.items.iter())).cloned().collect()
    }
}

/// Short stable id of a text.
pub fn hash_id(s: &str) -> String {
    let mut h = Sha1::new();
    h.update(s.as_bytes());
    hex::encode(h.finalize())[..14].to_string()
}

/// Id of an item in the trash.
pub fn trash_id(trash_rel: &str) -> String {
    format!("t{}", hash_id(trash_rel))
}

/// A path that stays inside the folder it is joined to: relative, with ordinary names only
/// (no drive, no root, no "..", no "."). Anything else read from an index on disk is refused.
pub fn safe_relative(rel: &str) -> Option<PathBuf> {
    if rel.is_empty() {
        return None;
    }
    let p = Path::new(rel);
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::Normal(n) => out.push(n),
            _ => return None,
        }
    }
    // "a:b" is a drive-relative or alternate-data-stream path on Windows
    if rel.contains(':') {
        return None;
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_relative_paths() {
        assert_eq!(safe_relative("2024\\03 - Marzo\\a.jpg"), Some(PathBuf::from("2024").join("03 - Marzo").join("a.jpg")));
        assert_eq!(safe_relative("a.jpg"), Some(PathBuf::from("a.jpg")));
        for bad in ["", "..\\a.jpg", "2024\\..\\..\\a.jpg", "C:\\Windows\\a.jpg", "\\a.jpg", "/a.jpg", "C:a.jpg", "a.jpg:stream", ".\\a.jpg"] {
            assert_eq!(safe_relative(bad), None, "{bad}");
        }
    }

    #[test]
    fn trash_index_reads_old_and_new_entries() {
        let old: TrashEntry = serde_json::from_str(r#"{"trashRel":"a.jpg","originalRel":"a.jpg","deletedAt":1}"#).unwrap();
        assert_eq!(old.library, None);
        let new = TrashEntry { library: Some("D:\\Fotos".into()), ..old.clone() };
        let json = serde_json::to_string(&new).unwrap();
        assert!(json.contains("\"library\""));
        assert!(!serde_json::to_string(&old).unwrap().contains("library"));
    }

    #[test]
    fn ids_are_stable() {
        assert_eq!(hash_id("2024\\a.jpg").len(), 14);
        assert_eq!(hash_id("x"), hash_id("x"));
        assert_ne!(hash_id("x"), hash_id("y"));
        assert!(trash_id("x").starts_with('t'));
    }
}
