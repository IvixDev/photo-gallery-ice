//! Inbound adapter: the HTTP server used by the app's own window and by phones on the home
//! network. It only translates requests into calls to the application layer.
mod api;
pub mod dto;
mod files;
mod remote;
pub mod security;
mod update;

use crate::application::access::Access;
use crate::application::desktop::Desktop;
use crate::application::library::LibraryService;
use crate::application::organizer::Organizer;
use crate::application::trash::TrashService;
use crate::application::updater::Updater;
use crate::application::Services;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{middleware, Router};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::Arc;
use tower_http::compression::CompressionLayer;

pub struct Http {
    pub library: Arc<LibraryService>,
    pub trash: Arc<TrashService>,
    pub organizer: Arc<Organizer>,
    pub access: Arc<Access>,
    pub desktop: Arc<Desktop>,
    pub updater: Arc<Updater>,
    port: AtomicU16,
    /// stops the network listener (present while it is running)
    lan_stop: tokio::sync::Mutex<Option<Arc<tokio::sync::Notify>>>,
}

pub type Ctx = Arc<Http>;

impl Http {
    pub fn new(services: Services, access: Arc<Access>, desktop: Arc<Desktop>, updater: Arc<Updater>) -> Ctx {
        let Services { library, trash, organizer } = services;
        Arc::new(Http { library, trash, organizer, access, desktop, updater, port: AtomicU16::new(0), lan_stop: tokio::sync::Mutex::new(None) })
    }

    pub fn port(&self) -> u16 {
        self.port.load(Ordering::SeqCst)
    }

    pub fn set_port(&self, p: u16) {
        self.port.store(p, Ordering::SeqCst)
    }
}

/// Runs blocking work (disk) off the async threads.
async fn blocking<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T, Response> {
    tokio::task::spawn_blocking(f).await.map_err(api::err500)
}

pub fn router(ctx: Ctx) -> Router {
    let api = Router::new()
        .route("/library", get(api::library))
        .route("/category/{id}", get(api::category))
        .route("/rescan", post(api::rescan))
        .route("/item/{id}", get(api::item))
        .route("/trash", get(api::trash_list).post(api::trash))
        .route("/trash/restore", post(api::restore))
        .route("/move", post(api::move_items))
        .route("/move/undo", post(api::move_undo))
        .route("/open", post(api::open))
        .route("/window", post(api::window))
        .route("/setup/folder", post(api::setup_folder))
        .route("/remote", get(remote::remote))
        .route("/lan", post(remote::lan))
        .route("/key/new", post(remote::new_key))
        .route("/status", get(api::status))
        .route("/update", get(update::status))
        .route("/update/check", post(update::check))
        .route("/update/install", post(update::install))
        .layer(CompressionLayer::new());
    Router::new()
        .nest("/api", api)
        .route("/thumb/{id}", get(files::thumb))
        .route("/media/{id}", get(files::media))
        .route("/view/{id}", get(files::view))
        .fallback(files::asset)
        .layer(middleware::from_fn_with_state(ctx.clone(), security::auth))
        .layer(middleware::from_fn(security::guard))
        .with_state(ctx)
}

/// Opens the port on this PC only (if it is busy, tries the next ones). The network comes later, with `set_lan`.
pub async fn bind(port: u16) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    let mut last = None;
    for p in port..port.saturating_add(10) {
        // Windows lets 127.0.0.1 share a port with a program listening on every address, so check that too
        // (bind without listen: no firewall prompt)
        let free = tokio::net::TcpSocket::new_v4().and_then(|s| s.bind(SocketAddr::from(([0, 0, 0, 0], p)))).is_ok();
        if !free {
            continue;
        }
        match tokio::net::TcpListener::bind(("127.0.0.1", p)).await {
            Ok(l) => return Ok((l, p)),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::new(std::io::ErrorKind::AddrInUse, "no free port")))
}

/// Starts or stops listening on the network.
pub async fn set_lan(ctx: &Ctx, on: bool) -> Result<(), String> {
    let mut stop = ctx.lan_stop.lock().await;
    if on && stop.is_none() {
        let port = ctx.port();
        // every address but 127.0.0.1, which already has its own listener
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await.map_err(|e| e.to_string())?;
        let notify = Arc::new(tokio::sync::Notify::new());
        let n2 = notify.clone();
        let app = router(ctx.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).with_graceful_shutdown(async move { n2.notified().await }).await;
        });
        *stop = Some(notify);
        eprintln!("[galeria] other devices can connect on port {port}");
    } else if !on {
        if let Some(n) = stop.take() {
            n.notify_one();
            eprintln!("[galeria] network access off");
        }
    }
    ctx.access.set_lan_on(on);
    Ok(())
}

pub async fn serve(ctx: Ctx, listener: tokio::net::TcpListener) {
    let app = router(ctx.clone());
    {
        let u = ctx.updater.clone();
        tokio::task::spawn_blocking(move || u.started());
        let g = ctx.library.clone();
        tokio::task::spawn_blocking(move || {
            let _ = g.rescan(true);
        });
    }
    if ctx.library.settings().lan_access {
        if let Err(e) = set_lan(&ctx, true).await {
            eprintln!("[galeria] could not open network access: {e}");
        }
    }
    if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
        eprintln!("[galeria] the server stopped: {e}");
    }
}

