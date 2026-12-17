// No console window in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Composition root: builds the adapters, hands them to the application, and starts either the
//! window (default) or just the server (`--server`).
use galeria_core::adapters::desktop::{self, fatal};
use galeria_core::adapters::fs_store::StdFileStore;
use galeria_core::adapters::http::{self, Http};
use galeria_core::adapters::settings_json::JsonSettingsStore;
use galeria_core::adapters::system::{DialogPicker, Explorer};
use galeria_core::adapters::thumbs::{video::find_ffmpeg, Thumbs};
use galeria_core::adapters::timezone::LocalTimeZone;
use galeria_core::application::access::Access;
use galeria_core::application::desktop::Desktop;
use galeria_core::application::gallery::Gallery;
use galeria_core::ports::SettingsStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The folder the executable is in.
fn app_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)).unwrap_or_else(|| PathBuf::from("."))
}

/// The trash lives next to the app; if that folder can't be written (e.g. Program Files),
/// next to config.json instead.
fn trash_dir(app_dir: &Path, config_dir: &Path, name: &str) -> PathBuf {
    let next_to_app = app_dir.join(name);
    if std::fs::create_dir_all(&next_to_app).is_ok() {
        return next_to_app;
    }
    config_dir.join(name)
}

fn main() {
    let app_dir = app_dir();
    let store = Arc::new(JsonSettingsStore::locate(&app_dir));
    let settings = store.load().unwrap_or_else(|e| fatal(&format!("No se pudo leer la configuración: {e}")));
    let trash = trash_dir(&app_dir, &store.dir(), &settings.trash_name);
    let ffmpeg = find_ffmpeg(std::env::var_os("PATH"), &app_dir, std::env::current_dir().ok().as_deref());
    let thumbs = Arc::new(Thumbs::new(&settings.data_dir, ffmpeg));
    let gallery = Arc::new(Gallery::new(Arc::new(StdFileStore), Arc::new(LocalTimeZone::new()), store, thumbs, settings, trash));
    let desk = Arc::new(Desktop::new(Arc::new(Explorer)));
    let ctx = Http::new(gallery, Arc::new(Access::new()), desk);

    // Server only, no window: galeria.exe --server
    if std::env::args().any(|a| a == "--server") {
        ctx.desktop.set_picker(Arc::new(DialogPicker));
        let rt = tokio::runtime::Runtime::new().unwrap_or_else(|e| fatal(&e.to_string()));
        rt.block_on(async {
            let (listener, port) = http::bind(ctx.gallery.settings().port).await.unwrap_or_else(|e| fatal(&e.to_string()));
            ctx.set_port(port);
            eprintln!("[galeria] listening on http://127.0.0.1:{port}");
            http::serve(ctx, listener).await;
        });
        return;
    }
    desktop::run(ctx);
}
