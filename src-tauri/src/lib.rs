//! Galería de Fotos: a self-hosted Google Photos-style gallery for the photos on your PC.
//!
//! Hexagonal architecture (ports and adapters):
//!
//! ```text
//!   adapters::http, adapters::desktop      (inbound: web server, window and tray)
//!                  │
//!                  ▼
//!   application  (LibraryService, TrashService, Organizer over LibraryState; Access, Desktop, Updater)
//!                  │ uses
//!                  ▼
//!   domain       (pure rules: dates, folder names, catalog)      ports (traits)
//!                                                                    ▲ implemented by
//!   adapters::fs_store, settings_json, thumbs, timezone, system  ────┤
//!   adapters::github, self_update  ───────────────────────────────┘  (outbound)
//! ```
//!
//! The domain and the application never touch the disk, the network or the window directly,
//! so they can be tested with fakes or a temporary folder. `main.rs` wires everything together.
pub mod adapters;
pub mod application;
pub mod domain;
pub mod ports;
