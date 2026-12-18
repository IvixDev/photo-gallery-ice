//! Adapters: the outside world.
//! - Inbound (they call the application): `http` (the web server) and `desktop` (window and tray).
//! - Outbound (they implement the ports): `fs_store`, `settings_json`, `thumbs`, `timezone`, `system`,
//!   `github` (new versions) and `self_update` (replacing the executable).
pub mod desktop;
pub mod fs_store;
pub mod github;
pub mod http;
pub mod self_update;
pub mod settings_json;
pub mod system;
pub mod thumbs;
pub mod timezone;
