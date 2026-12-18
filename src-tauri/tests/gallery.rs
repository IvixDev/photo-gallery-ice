//! The use cases against a real temporary folder: trash, restore, moves and undo.
mod common;
use common::{fixture, touch};
use galeria_core::application::organizer::Destination;
use galeria_core::application::Error;
use galeria_core::domain::naming::Kind;
use std::sync::Arc;

const A: &str = "2024/03 - Marzo/IMG_20240305_101010.jpg";
const B: &str = "2024/03 - Marzo/IMG_20240306_101010.jpg";

#[test]
fn trash_is_inside_the_library_and_restore_puts_files_back() {
    let f = fixture(&[A, B]);
    let r = f.s.trash.move_to_trash(&[f.id(A)]).unwrap();
    assert_eq!((r.moved.len(), r.errors.len(), r.trash_count), (1, 0, 1));
    assert!(!f.root.join(A).exists());
    assert_eq!(f.trash, f.root.join("Papelera"));
    assert!(f.trash.join("2024").join("03 - Marzo").join("IMG_20240305_101010.jpg").exists());
    assert!(!f.app_trash.exists(), "nothing is created next to the app");
    assert_eq!(f.index().len(), 1);
    // the trash never shows up in the timeline or as a category
    f.s.library.rescan(false).unwrap();
    assert_eq!(f.s.library.read(|l| (l.items.len(), l.categories.len(), l.trash.len())), (1, 0, 1));

    let r = f.s.trash.restore(&f.trash_ids()).unwrap();
    assert_eq!((r.restored.len(), r.errors.len(), r.trash_count), (1, 0, 0));
    assert!(f.root.join(A).exists());
    assert_eq!(f.index().len(), 0);
    assert_eq!(f.files_in_trash(), 0);
    assert!(!f.trash.join("2024").exists(), "empty folders in the trash are removed");
    assert_eq!(f.s.library.read(|l| l.items.len()), 2);
}

#[test]
fn each_library_has_its_own_trash() {
    let f = fixture(&[A]);
    f.s.trash.move_to_trash(&[f.id(A)]).unwrap();
    let other = f.root.parent().unwrap().join("Otra");
    common::touch(&other.join("otra.jpg"));
    f.s.library.set_root(other.clone()).unwrap();
    assert_eq!(f.trash_ids().len(), 0);
    assert_eq!(f.s.trash.dir(), Some(other.join("Papelera")));
    f.s.library.set_root(f.root.clone()).unwrap();
    assert_eq!(f.trash_ids().len(), 1);
    f.s.trash.restore(&f.trash_ids()).unwrap();
    assert!(f.root.join(A).exists());
}

#[test]
fn deleting_the_same_name_twice_keeps_both() {
    let f = fixture(&[A]);
    f.s.trash.move_to_trash(&[f.id(A)]).unwrap();
    touch(&f.root.join(A));
    f.s.library.rescan(false).unwrap();
    f.s.trash.move_to_trash(&[f.id(A)]).unwrap();
    assert_eq!(f.files_in_trash(), 2);
    assert_eq!(f.index().len(), 2);
    let r = f.s.trash.restore(&f.trash_ids()).unwrap();
    assert_eq!(r.restored.len(), 2);
    let month = f.root.join("2024").join("03 - Marzo");
    assert!(month.join("IMG_20240305_101010.jpg").exists());
    assert!(month.join("IMG_20240305_101010 (2).jpg").exists());
}

#[test]
fn reads_the_trash_left_by_version_1_1() {
    let f = fixture(&[B]);
    // the trash as 1.1 left it: inside the library, with the old index name
    touch(&f.trash.join("2024").join("03 - Marzo").join("IMG_20240305_101010.jpg"));
    let rel = std::path::Path::new("2024").join("03 - Marzo").join("IMG_20240305_101010.jpg").to_string_lossy().to_string();
    let idx = serde_json::json!([{ "trashRel": rel, "originalRel": rel, "deletedAt": 5 }]);
    std::fs::write(f.trash.join(".papelera.json"), idx.to_string()).unwrap();
    f.s.library.rescan(false).unwrap();
    assert_eq!(f.trash_ids().len(), 1);
    assert_eq!(f.s.library.read(|l| l.items.len()), 1, "not in the timeline");
    f.s.trash.restore(&f.trash_ids()).unwrap();
    assert!(f.root.join(A).exists());
    assert!(!f.trash.join(".papelera.json").exists(), "rewritten with the current name");
}

#[test]
fn moves_the_app_trash_of_1_2_0_into_each_library() {
    let f = fixture(&[B]);
    let other = f.root.parent().unwrap().join("Otra");
    common::touch(&other.join("otra.jpg"));
    // 1.2.0: one trash next to the app, each entry recording its library
    touch(&f.app_trash.join("2024").join("a.jpg"));
    touch(&f.app_trash.join("b.jpg"));
    let rel = std::path::Path::new("2024").join("a.jpg").to_string_lossy().to_string();
    let idx = serde_json::json!([
        { "trashRel": rel, "originalRel": rel, "deletedAt": 7, "library": f.root.to_string_lossy() },
        { "trashRel": "b.jpg", "originalRel": "b.jpg", "deletedAt": 8, "library": other.to_string_lossy() },
        { "trashRel": "gone.jpg", "originalRel": "gone.jpg", "deletedAt": 9, "library": f.root.to_string_lossy() },
    ]);
    std::fs::write(f.app_trash.join(".trash.json"), idx.to_string()).unwrap();

    f.s.library.rescan(false).unwrap();
    assert!(f.trash.join("2024").join("a.jpg").exists());
    assert_eq!(f.index().len(), 1);
    assert_eq!(f.index()[0]["deletedAt"], 7);
    assert!(f.app_trash.join("b.jpg").exists(), "another library's file waits");

    f.s.library.set_root(other.clone()).unwrap();
    assert!(other.join("Papelera").join("b.jpg").exists());
    assert!(!f.app_trash.exists(), "emptied and removed");
    f.s.trash.restore(&f.trash_ids()).unwrap();
    assert!(other.join("b.jpg").exists());
}

#[test]
fn files_in_the_trash_folder_never_show_in_the_library() {
    let f = fixture(&[A, "Papelera/foto.jpg"]);
    assert_eq!(f.s.library.read(|l| (l.items.len(), l.categories.len(), l.trash.len())), (1, 0, 0));
    assert!(f.root.join("Papelera").join("foto.jpg").exists());
}

#[test]
fn unsafe_paths_in_the_trash_index_are_ignored() {
    let f = fixture(&[A]);
    touch(&f.trash.join("evil.jpg"));
    let idx = serde_json::json!([
        { "trashRel": "evil.jpg", "originalRel": "..\\..\\..\\Windows\\evil.jpg", "deletedAt": 1 },
        { "trashRel": "..\\..\\Fotos\\2024\\03 - Marzo\\IMG_20240305_101010.jpg", "originalRel": "x.jpg", "deletedAt": 1 },
        { "trashRel": "evil.jpg", "originalRel": "C:\\Windows\\evil.jpg", "deletedAt": 1 },
    ]);
    std::fs::create_dir_all(&f.trash).unwrap();
    std::fs::write(f.trash.join(".trash.json"), idx.to_string()).unwrap();
    f.s.library.rescan(false).unwrap();
    assert_eq!(f.trash_ids().len(), 0, "none of them is offered for restoring");
    assert!(f.trash.join("evil.jpg").exists(), "the file itself is not touched");
    assert!(f.root.join(A).exists());
}

#[test]
fn concurrent_deletes_keep_every_record() {
    let files: Vec<String> = (0..24).map(|i| format!("2024/03 - Marzo/IMG_202403{:02}_101010.jpg", i + 1)).collect();
    let refs: Vec<&str> = files.iter().map(String::as_str).collect();
    let f = fixture(&refs);
    let ids: Vec<String> = files.iter().map(|r| f.id(r)).collect();
    let threads: Vec<_> = ids
        .chunks(2)
        .map(|c| {
            let g = Arc::clone(&f.s.trash);
            let c = c.to_vec();
            std::thread::spawn(move || g.move_to_trash(&c).unwrap())
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(f.index().len(), 24);
    assert_eq!(f.files_in_trash(), 24);
    assert_eq!(f.trash_ids().len(), 24);
}

#[test]
fn moves_between_categories_and_undo() {
    let f = fixture(&[A, B]);
    let ids = vec![f.id(A), f.id(B)];
    // a new event goes inside its year, named after its month
    let r = f.s.organizer.move_items(&ids, Destination::New { name: "Viaje".into(), kind: Kind::Event }).unwrap();
    assert_eq!(r.moved, 2);
    assert_eq!(r.category.as_ref().unwrap().1, "Viaje");
    let event = f.root.join("2024").join("03 - Viaje (Marzo)");
    assert!(event.join("IMG_20240305_101010.jpg").exists());
    assert!(!f.root.join("2024").join("03 - Marzo").exists(), "the emptied month folder is removed");

    // undo puts them back
    f.s.organizer.undo(r.undo).unwrap();
    assert!(f.root.join(A).exists() && f.root.join(B).exists());
    assert!(matches!(f.s.organizer.undo(r.undo), Err(Error::BadRequest(_))), "only once");

    // a collection, then back to the timeline
    let ids = vec![f.id(A)];
    f.s.organizer.move_items(&ids, Destination::New { name: "Favoritas".into(), kind: Kind::Collection }).unwrap();
    assert!(f.root.join("Favoritas").join("IMG_20240305_101010.jpg").exists());
    let id = f.s.library.read(|l| l.items.values().next().map(|i| i.id.clone())).unwrap();
    let fav = f.s.library.read(|l| l.categories.iter().find(|c| c.name == "Favoritas").map(|c| c.id.clone())).unwrap();
    let all: Vec<String> = f.s.library.read(|l| l.categories.iter().find(|c| c.id == fav).unwrap().items.iter().map(|i| i.id.clone()).collect());
    assert!(!all.is_empty() && !id.is_empty());
    f.s.organizer.move_items(&all, Destination::Timeline).unwrap();
    assert!(f.root.join(A).exists());
    assert!(f.root.join("Favoritas").exists(), "top-level folders are never removed");
}

#[test]
fn invalid_moves_are_refused() {
    let f = fixture(&[A]);
    let ids = vec![f.id(A)];
    for (name, kind) in [("Marzo", Kind::Event), ("2024 algo", Kind::Collection), ("a/b", Kind::Event), ("", Kind::Event), ("Papelera", Kind::Collection)] {
        let r = f.s.organizer.move_items(&ids, Destination::New { name: name.into(), kind });
        assert!(matches!(r, Err(Error::BadRequest(_))), "{name}");
    }
    assert!(matches!(f.s.organizer.move_items(&ids, Destination::Category("nope".into())), Err(Error::BadRequest(_))));
    assert!(matches!(f.s.organizer.move_items(&[], Destination::Timeline), Err(Error::BadRequest(_))));
    assert!(f.root.join(A).exists());
}

#[test]
fn moving_never_overwrites() {
    use galeria_core::adapters::fs_store::StdFileStore;
    use galeria_core::ports::FileStore;
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (dir.path().join("a.jpg"), dir.path().join("b.jpg"));
    std::fs::write(&a, "a").unwrap();
    std::fs::write(&b, "b").unwrap();
    assert!(StdFileStore.move_file(&a, &b).is_err());
    assert_eq!(std::fs::read_to_string(&b).unwrap(), "b");
    assert!(a.exists());
}
