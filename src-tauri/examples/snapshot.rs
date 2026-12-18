//! Prints the library JSON for a folder, read-only (used to check that a change keeps every
//! file in the same place): cargo run --release --example snapshot -- <folder> [hidden category...]
use galeria_core::adapters::fs_store::StdFileStore;
use galeria_core::adapters::http::dto;
use galeria_core::adapters::timezone::LocalTimeZone;
use galeria_core::application::settings::Settings;
use galeria_core::domain::{catalog, naming::norm};
use galeria_core::ports::FileStore;
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let root = PathBuf::from(args.next().expect("a folder"));
    let s = Settings { root: root.clone(), hidden: args.map(|a| norm(&a)).collect(), ..Settings::default() };
    let entries = StdFileStore.list_media(&root).expect("readable folder");
    let tz = LocalTimeZone::new();
    let lib = catalog::build(&root, &entries, &s.trash_name, &tz);
    // how long a rebuild in memory takes (what every deletion, restore or move costs)
    let t = std::time::Instant::now();
    let again = catalog::build(&root, &entries, &s.trash_name, &tz);
    eprintln!("{} files, rebuilt in memory in {} ms", again.items.len(), t.elapsed().as_millis());
    println!("{}", dto::library(&lib, &s, true));
}
