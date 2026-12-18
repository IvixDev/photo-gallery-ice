//! Inbound adapter: the app's window and tray icon (Tauri). The window is just another client
//! of the local server, like a phone.
use super::http::{self, Ctx};
use crate::ports::{FolderPicker, WindowControl};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

pub const NAME: &str = "Galería de Fotos";

/// Shows a message and quits (a visible message even without a console).
pub fn fatal(msg: &str) -> ! {
    eprintln!("{msg}");
    rfd::MessageDialog::new().set_title(NAME).set_description(msg).set_level(rfd::MessageLevel::Error).show();
    std::process::exit(1);
}

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The folder picker, on top of the app's window.
struct WindowPicker(WebviewWindow);
impl FolderPicker for WindowPicker {
    fn pick(&self) -> Option<PathBuf> {
        rfd::FileDialog::new().set_title("Elige la carpeta de tus fotos y vídeos").set_parent(&self.0).pick_folder()
    }
}

/// F11 comes from the page through the server.
struct Window(AppHandle);
impl WindowControl for Window {
    fn toggle_fullscreen(&self) {
        if let Some(w) = self.0.get_webview_window("main") {
            let on = w.is_fullscreen().unwrap_or(false);
            let _ = w.set_fullscreen(!on);
        }
    }
}

pub fn run(ctx: Ctx) {
    tauri::Builder::default()
        // If it is already running, a second launch just shows the window
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .setup(move |app| {
            let (listener, port) = tauri::async_runtime::block_on(http::bind(ctx.gallery.settings().port))
                .unwrap_or_else(|e| fatal(&format!("No se pudo arrancar el servidor: {e}")));
            ctx.set_port(port);
            ctx.desktop.set_window(Arc::new(Window(app.handle().clone())));
            tauri::async_runtime::spawn(http::serve(ctx.clone(), listener));

            let url = format!("http://127.0.0.1:{port}/").parse().expect("a valid URL");
            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title(NAME)
                .inner_size(1400.0, 900.0)
                .min_inner_size(420.0, 500.0)
                .maximized(true)
                .build()?;
            ctx.desktop.set_picker(Arc::new(WindowPicker(win.clone())));

            // Closing the window hides it: the app stays in the tray for phones
            let w2 = win.clone();
            win.on_window_event(move |e| {
                if let WindowEvent::CloseRequested { api, .. } = e {
                    api.prevent_close();
                    let _ = w2.hide();
                }
            });

            let open = MenuItem::with_id(app, "open", format!("Abrir {NAME}"), true, None::<&str>)?;
            let trash = MenuItem::with_id(app, "trash", "Abrir carpeta de la papelera", true, None::<&str>)?;
            let sep = PredefinedMenuItem::separator(app)?;
            let quit = MenuItem::with_id(app, "quit", "Salir", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&open, &trash, &sep, &quit])?;
            let ctx_tray = ctx.clone();
            TrayIconBuilder::with_id("tray")
                .icon(app.default_window_icon().cloned().expect("app icon"))
                .tooltip(NAME)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, ev| match ev.id().as_ref() {
                    "open" => show_main(app),
                    "trash" => {
                        if let Some(dir) = ctx_tray.gallery.trash_dir().filter(|_| ctx_tray.gallery.has_library()) {
                            let _ = std::fs::create_dir_all(&dir);
                            ctx_tray.desktop.open(&dir);
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .on_tray_icon_event(|tray, ev| {
                    if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = ev {
                        show_main(tray.app_handle());
                    }
                })
                .build(app)?;
            Ok(())
        })
        .run(tauri::generate_context!())
        .unwrap_or_else(|e| fatal(&format!("Error al abrir la ventana: {e}")));
}
