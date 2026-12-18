//! The library is kept up to date in memory: deleting, restoring, moving and undoing never list
//! the whole folder again, and the result is always the same as reading the disk from scratch.
mod common;
use common::{fixture, touch, Fixture};
use galeria_core::application::organizer::Destination;
use galeria_core::domain::naming::Kind;

const FILES: &[&str] = &[
    "2024/03 - Marzo/IMG_20240305_101010.jpg",
    "2024/03 - Marzo/IMG_20240306_101010.jpg",
    "2024/03 - Marzo/VID_20240307_101010.mp4",
    "2024/07 - Roma (Julio)/IMG_20240702_101010.jpg",
    "2023/12 - Diciembre/IMG_20231224_200000.jpg",
    "Favoritas/foto.jpg",
    "IMG_20220101_000000.jpg",
];

/// What is in memory now must equal a full read of the disk (which then counts as one more read).
fn check_against_disk(f: &Fixture, step: &str) {
    let in_memory = f.view();
    let reads = f.disk_reads();
    f.s.library.rescan(false).unwrap();
    assert_eq!(in_memory, f.view(), "after {step}, memory and disk disagree");
    // undo the count of this check's own read
    f.disk.lists.store(reads, std::sync::atomic::Ordering::SeqCst);
}

#[test]
fn no_operation_lists_the_whole_library_again() {
    let f = fixture(FILES);
    assert_eq!(f.disk_reads(), 1, "the first read");
    let a = f.id("2024/03 - Marzo/IMG_20240305_101010.jpg");
    let b = f.id("2024/03 - Marzo/IMG_20240306_101010.jpg");
    let v = f.id("2024/03 - Marzo/VID_20240307_101010.mp4");

    f.s.trash.move_to_trash(&[a.clone()]).unwrap();
    check_against_disk(&f, "sending to the trash");
    f.s.trash.restore(&f.trash_ids()).unwrap();
    check_against_disk(&f, "restoring");

    let r = f.s.organizer.move_items(&[a.clone(), b.clone()], Destination::New { name: "Viaje".into(), kind: Kind::Event }).unwrap();
    assert_eq!(r.category.as_ref().map(|c| c.1.as_str()), Some("Viaje"));
    check_against_disk(&f, "moving to a new event");
    f.s.organizer.undo(r.undo).unwrap();
    check_against_disk(&f, "undoing");

    let roma = f.s.library.read(|l| l.categories.iter().find(|c| c.name == "Roma").map(|c| c.id.clone())).unwrap();
    f.s.organizer.move_items(&[v.clone()], Destination::Category(roma)).unwrap();
    check_against_disk(&f, "moving to an existing category");

    let moved: Vec<String> = f.s.library.read(|l| l.categories.iter().find(|c| c.name == "Roma").unwrap().items.iter().map(|i| i.id.clone()).collect());
    f.s.organizer.move_items(&moved, Destination::Timeline).unwrap();
    check_against_disk(&f, "taking out of a category");

    f.s.organizer.move_items(&[f.id("IMG_20220101_000000.jpg")], Destination::New { name: "Mejores".into(), kind: Kind::Collection }).unwrap();
    check_against_disk(&f, "moving to a new collection");

    assert_eq!(f.disk_reads(), 1, "still only the first read");
}

#[test]
fn files_added_outside_the_app_appear_when_reading_the_disk_again() {
    let f = fixture(FILES);
    touch(&f.root.join("2024").join("03 - Marzo").join("IMG_20240320_101010.jpg"));
    let before = f.s.library.read(|l| l.items.len());
    // a deletion does not read the whole folder, so the new file is not there yet
    f.s.trash.move_to_trash(&[f.id("Favoritas/foto.jpg")]).unwrap();
    assert_eq!(f.s.library.read(|l| l.items.len()), before - 1);
    // "Volver a leer el disco"
    f.s.library.rescan(false).unwrap();
    assert_eq!(f.s.library.read(|l| l.items.len()), before);
    assert_eq!(f.disk_reads(), 2);
}

#[test]
fn a_move_can_only_be_undone_in_its_own_library() {
    let f = fixture(FILES);
    let a = f.id("2024/03 - Marzo/IMG_20240305_101010.jpg");
    let r = f.s.organizer.move_items(&[a], Destination::New { name: "Fuera".into(), kind: Kind::Collection }).unwrap();
    let other = f.root.parent().unwrap().join("Otra");
    touch(&other.join("x.jpg"));
    f.s.library.set_root(other).unwrap();
    assert!(f.s.organizer.undo(r.undo).is_err());
    assert!(f.root.join("Fuera").join("IMG_20240305_101010.jpg").exists(), "nothing moved");
}

#[test]
fn a_deletion_during_a_slow_read_of_the_disk_is_not_undone() {
    use std::sync::atomic::Ordering;
    let f = fixture(FILES);
    let id = f.id("Favoritas/foto.jpg");
    f.disk.delay_ms.store(300, Ordering::SeqCst);
    let library = f.s.library.clone();
    let scan = std::thread::spawn(move || library.rescan(false).unwrap());
    while f.disk_reads() < 2 {
        std::thread::yield_now();
    }
    // the disk has been listed (with the photo), but the listing has not arrived yet
    f.s.trash.move_to_trash(&[id.clone()]).unwrap();
    scan.join().unwrap();
    assert!(!f.s.library.read(|l| l.items.contains_key(&id)), "the old listing must not bring it back");
    f.disk.delay_ms.store(0, Ordering::SeqCst);
    check_against_disk(&f, "deleting during a read");
}

#[test]
fn simultaneous_moves_of_files_with_the_same_name_lose_nothing() {
    let files: Vec<String> = (1..=24).map(|d| format!("Origen {d}/foto.jpg")).collect();
    let mut all: Vec<&str> = files.iter().map(String::as_str).collect();
    all.push("2024/03 - Marzo/IMG_20240305_101010.jpg");
    let f = fixture(&all);
    let ids: Vec<String> = files.iter().map(|r| f.id(r)).collect();
    let threads: Vec<_> = ids
        .into_iter()
        .map(|id| {
            let o = f.s.organizer.clone();
            std::thread::spawn(move || o.move_items(&[id], Destination::New { name: "Juntas".into(), kind: Kind::Collection }).unwrap().moved)
        })
        .collect();
    assert_eq!(threads.into_iter().map(|t| t.join().unwrap()).sum::<usize>(), 24);
    let dir = f.root.join("Juntas");
    let contents: std::collections::HashSet<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    assert_eq!(contents.len(), 24, "every file is there with its own content");
    check_against_disk(&f, "24 moves at once");
}

#[test]
fn the_trash_never_offers_anything_but_photos_and_videos() {
    let f = fixture(FILES);
    touch(&f.trash.join("programa.exe"));
    std::fs::write(f.trash.join(".trash.json"), r#"[{"trashRel":"programa.exe","originalRel":"programa.exe","deletedAt":1}]"#).unwrap();
    f.s.library.rescan(false).unwrap();
    assert!(f.trash_ids().is_empty());
    assert!(f.trash.join("programa.exe").exists(), "and the file itself is left alone");
}

#[test]
fn a_damaged_trash_index_is_set_aside_not_overwritten() {
    let f = fixture(FILES);
    std::fs::create_dir_all(&f.trash).unwrap();
    std::fs::write(f.trash.join(".trash.json"), "[{ cut short").unwrap();
    f.s.trash.move_to_trash(&[f.id("Favoritas/foto.jpg")]).unwrap();
    assert_eq!(std::fs::read_to_string(f.trash.join(".trash.json.damaged")).unwrap(), "[{ cut short");
    assert_eq!(f.trash_ids().len(), 1);
}

#[test]
fn an_unreadable_trash_index_stops_the_deletion() {
    let f = fixture(FILES);
    // not text: it can't be read as an index
    std::fs::create_dir_all(f.trash.join(".trash.json")).unwrap();
    let id = f.id("Favoritas/foto.jpg");
    assert!(f.s.trash.move_to_trash(&[id.clone()]).is_err());
    assert!(f.s.library.read(|l| l.items.contains_key(&id)), "the photo stays where it was");
    assert!(f.root.join("Favoritas").join("foto.jpg").exists());
}
