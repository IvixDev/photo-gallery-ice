//! The JSON the web page receives.
use crate::application::settings::Settings;
use crate::domain::model::{Item, Library};
use crate::domain::naming::norm;
use serde_json::{json, Value};

/// [id, 1 if video, taken]
pub fn compact(it: &Item) -> Value {
    json!([it.id, if it.is_video { 1 } else { 0 }, it.taken])
}

pub fn library(lib: &Library, s: &Settings, local: bool) -> Value {
    json!({
        "total": lib.items.len(),
        "scannedAt": lib.scanned_at,
        "local": local,
        "timeline": lib.timeline.iter().map(|g| json!({
            "key": g.key, "year": g.year, "month": g.month,
            "items": g.items.iter().map(|i| compact(i)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "categories": lib.categories.iter().map(|c| json!({
            "id": c.id, "kind": c.kind.as_str(), "name": c.name, "note": c.note, "year": c.year, "month": c.month,
            "count": c.items.len(), "cover": c.items[0].id, "hidden": s.hidden.contains(&norm(&c.name)),
        })).collect::<Vec<_>>(),
        "trashCount": lib.trash.len(),
        "root": if local { Some(s.root.to_string_lossy().to_string()) } else { None },
    })
}
