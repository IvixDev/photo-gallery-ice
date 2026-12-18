// No console window in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! Composition root: builds the adapters, hands them to the application, and starts either the
//! window (default) or just the server (`--server`).
use galeria_core::adapters::desktop::{self, fatal};
use galeria_core::adapters::fs_store::StdFileStore;
use galeria_core::adapters::http::{self, Http};
use galeria_core::adapters::github::GitHubReleases;
use galeria_core::adapters::self_update::{self, ExeInstaller};
use galeria_core::adapters::settings_json::JsonSettingsStore;
use galeria_core::adapters::system::{DialogPicker, Explorer};
use galeria_core::adapters::thumbs::{video::find_ffmpeg, Thumbs};
use galeria_core::adapters::timezone::LocalTimeZone;
use galeria_core::application::access::Access;
use galeria_core::application::desktop::Desktop;
use galeria_core::application::updater::Updater;
use galeria_core::application::Services;
use galeria_core::domain::version::Version;
use galeria_core::ports::SettingsStore;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Where new versions come from. Only a build made for a test (GALERIA_UPDATE_TEST set while
/// compiling) looks at a server on this PC instead of GitHub; it can't be changed afterwards.
fn releases() -> GitHubReleases {
    match option_env!("GALERIA_UPDATE_TEST") {
        Some(base) => GitHubReleases::local(base),
        None => GitHubReleases::official(),
    }
}

fn main() {
    if std::env::args().any(|a| a == self_update::AFTER_UPDATE) {
        self_update::wait_for_the_old_one();
    }
    let exe = std::env::current_exe().unwrap_or_else(|e| fatal(&e.to_string()));
    // the folder the executable is in
    let app_dir = exe.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
    let store = Arc::new(JsonSettingsStore::locate(&app_dir));
    let settings = store.load().unwrap_or_else(|e| fatal(&format!("No se pudo leer la configuración: {e}")));
    // where version 1.2.0 kept the trash (next to the app, or next to config.json): emptied into each library's own
    let legacy_trash = vec![app_dir.join(&settings.trash_name), store.dir().join(&settings.trash_name)];
    let ffmpeg = find_ffmpeg(std::env::var_os("PATH"), &app_dir, std::env::current_dir().ok().as_deref());
    let thumbs = Arc::new(Thumbs::new(&settings.data_dir, ffmpeg));
    let services = Services::new(Arc::new(StdFileStore), Arc::new(LocalTimeZone::new()), store, thumbs, settings, legacy_trash);
    let desk = Arc::new(Desktop::new(Arc::new(Explorer)));
    let version = Version::parse(env!("CARGO_PKG_VERSION")).expect("the app's own version");
    let installer = Arc::new(ExeInstaller::new(exe, std::env::args_os().skip(1)));
    let updater = Arc::new(Updater::new(version, Arc::new(releases()), installer, services.library.clone()));
    let ctx = Http::new(services, Arc::new(Access::new()), desk, updater);

    // Server only, no window: galeria.exe --server
    if std::env::args().any(|a| a == "--server") {
        ctx.desktop.set_picker(Arc::new(DialogPicker));
        let rt = tokio::runtime::Runtime::new().unwrap_or_else(|e| fatal(&e.to_string()));
        rt.block_on(async {
            let (listener, port) = http::bind(ctx.library.settings().port).await.unwrap_or_else(|e| fatal(&e.to_string()));
            ctx.set_port(port);
            eprintln!("[galeria] listening on http://127.0.0.1:{port}");
            http::serve(ctx, listener).await;
        });
        return;
    }
    desktop::run(ctx);
}
