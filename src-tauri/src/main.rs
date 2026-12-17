// No console window in release builds
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod library;
mod server;
mod thumbs;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

const NAME: &str = "Galería de Fotos";

fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn fatal(msg: &str) -> ! {
    eprintln!("{msg}");
    #[cfg(windows)]
    {
        // a visible message even without a console
        let _ = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", &format!("Add-Type -AssemblyName PresentationFramework; [System.Windows.MessageBox]::Show('{}', '{}')", msg.replace('\'', "''"), NAME)])
            .status();
    }
    std::process::exit(1);
}

fn main() {
    let cfg = config::load().unwrap_or_else(|e| fatal(&format!("No se pudo leer la configuración: {e}")));
    let st = server::AppState::new(cfg);

    // Server only, no window: galeria.exe --server
    if std::env::args().any(|a| a == "--server") {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (listener, port) = server::bind(st.cfg().port).await.unwrap_or_else(|e| fatal(&e.to_string()));
            *st.port.lock().unwrap() = port;
            eprintln!("[galeria] listening on http://127.0.0.1:{port}");
            server::serve(st, listener).await;
        });
        return;
    }

    tauri::Builder::default()
        // If it is already running, a second launch just shows the window
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .setup(move |app| {
            let (listener, port) = tauri::async_runtime::block_on(server::bind(st.cfg().port))
                .unwrap_or_else(|e| fatal(&format!("No se pudo arrancar el servidor: {e}")));
            *st.port.lock().unwrap() = port;

            // F11 (full screen) comes from the page through the server
            let h = app.handle().clone();
            *st.window_cmd.lock().unwrap() = Some(Box::new(move |cmd: &str| {
                if cmd == "fullscreen" {
                    if let Some(w) = h.get_webview_window("main") {
                        let on = w.is_fullscreen().unwrap_or(false);
                        let _ = w.set_fullscreen(!on);
                    }
                }
            }));
            tauri::async_runtime::spawn(server::serve(st.clone(), listener));

            let url = format!("http://127.0.0.1:{port}/").parse().unwrap();
            let win = WebviewWindowBuilder::new(app, "main", WebviewUrl::External(url))
                .title(NAME)
                .inner_size(1400.0, 900.0)
                .min_inner_size(420.0, 500.0)
                .maximized(true)
                .build()?;

            // Windows folder picker, on top of the app's window
            let w3 = win.clone();
            *st.pick_folder.lock().unwrap() = Some(Box::new(move || {
                rfd::FileDialog::new().set_title("Elige la carpeta de tus fotos y vídeos").set_parent(&w3).pick_folder()
            }));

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
            let st_tray = st.clone();
            TrayIconBuilder::with_id("tray")
                .icon(app.default_window_icon().cloned().expect("app icon"))
                .tooltip(NAME)
                .menu(&menu)
                .show_menu_on_left_click(false)
                .on_menu_event(move |app, ev| match ev.id().as_ref() {
                    "open" => show_main(app),
                    "trash" => {
                        let cfg = st_tray.cfg();
                        if !cfg.has_library() {
                            return show_main(app);
                        }
                        let trash_dir = cfg.trash_dir.clone();
                        let _ = std::fs::create_dir_all(&trash_dir);
                        let _ = std::process::Command::new("explorer.exe").arg(&trash_dir).spawn();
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
