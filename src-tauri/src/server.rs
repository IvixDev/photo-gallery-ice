//! Web server: used by the app's own window and by phones over the home network.
use crate::config::Config;
use crate::library::{self, Library};
use crate::thumbs::Thumbs;
use axum::{
    body::Body,
    extract::{ConnectInfo, Path as UrlPath, Request, State},
    http::{header, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Json, Router,
};
use base64::Engine;
use rust_embed::RustEmbed;
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use tower::ServiceExt;
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeFile;

#[derive(RustEmbed)]
#[folder = "../public/"]
struct Assets;

pub type WindowCmd = Box<dyn Fn(&str) + Send + Sync>;

pub type FolderPicker = Box<dyn Fn() -> Option<PathBuf> + Send + Sync>;

pub struct AppState {
    /// replaced as a whole when another library folder is chosen
    cfg: RwLock<Arc<Config>>,
    /// opens the Windows folder picker (on top of the app's window, if there is one)
    pub pick_folder: Mutex<Option<FolderPicker>>,
    pub lib: RwLock<Library>,
    scan_lock: tokio::sync::Mutex<()>,
    pub thumbs: Thumbs,
    pub port: Mutex<u16>,
    pub window_cmd: Mutex<Option<WindowCmd>>,
    /// latest moves between categories (for Undo): number -> (from, to)
    moves: Mutex<(u64, HashMap<u64, Vec<(PathBuf, PathBuf)>>)>,
    /// other devices may connect right now
    lan_on: AtomicBool,
    /// stops the network listener (present while it is running)
    lan_stop: tokio::sync::Mutex<Option<Arc<tokio::sync::Notify>>>,
}

pub type St = Arc<AppState>;

impl AppState {
    pub fn new(cfg: Config) -> St {
        let thumbs = Thumbs::new(&cfg.data_dir, find_ffmpeg(&cfg.app_dir));
        Arc::new(AppState {
            cfg: RwLock::new(Arc::new(cfg)),
            pick_folder: Mutex::new(None),
            lib: RwLock::new(Library::default()),
            scan_lock: tokio::sync::Mutex::new(()),
            thumbs,
            port: Mutex::new(0),
            window_cmd: Mutex::new(None),
            moves: Mutex::new((0, HashMap::new())),
            lan_on: AtomicBool::new(false),
            lan_stop: tokio::sync::Mutex::new(None),
        })
    }
}

impl AppState {
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap().clone()
    }
}

/// ffmpeg.exe (optional, for video thumbnails): next to the executable or on the PATH.
fn find_ffmpeg(app_dir: &Path) -> Option<PathBuf> {
    let local = app_dir.join("ffmpeg.exe");
    if local.exists() {
        return Some(local);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).find(|f| f.exists()))
}

/// Reads the disk and the trash again.
pub async fn rescan(st: &St, only_if_empty: bool) -> Result<(), String> {
    let _g = st.scan_lock.lock().await;
    if only_if_empty && st.lib.read().unwrap().scanned_at != 0 {
        return Ok(());
    }
    let cfg = st.cfg();
    if !cfg.has_library() {
        // no folder chosen yet (or it no longer exists): empty library
        let mut lib = Library::default();
        lib.scanned_at = library::now_ms();
        *st.lib.write().unwrap() = lib;
        return Ok(());
    }
    let t0 = std::time::Instant::now();
    let mut lib = tokio::task::spawn_blocking(move || {
        let mut l = library::scan(&cfg)?;
        l.trash = library::load_trash(&cfg);
        Ok::<_, String>(l)
    })
    .await
    .map_err(|e| e.to_string())??;
    // background thumbnails: timeline and collections, newest to oldest
    let mut bg = Vec::new();
    for g in &lib.timeline {
        bg.extend(g.items.iter().cloned());
    }
    for c in &lib.categories {
        bg.extend(c.items.iter().cloned());
    }
    st.thumbs.set_background(bg);
    lib.scanned_at = library::now_ms();
    eprintln!("[galeria] scanned {} files in {} ms", lib.items.len(), t0.elapsed().as_millis());
    *st.lib.write().unwrap() = lib;
    Ok(())
}

// ------------------------------------------------------------------ access

fn is_local(req: &Request) -> bool {
    req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip().to_canonical().is_loopback()).unwrap_or(false)
}

fn cookie(req: &Request, name: &str) -> Option<String> {
    let c = req.headers().get(header::COOKIE)?.to_str().ok()?;
    c.split(';').find_map(|p| {
        let (k, v) = p.trim().split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

fn query_param(req: &Request, name: &str) -> Option<String> {
    req.uri().query()?.split('&').find_map(|p| {
        let (k, v) = p.split_once('=')?;
        (k == name).then(|| v.to_string())
    })
}

/// Only names that cannot point somewhere else: localhost, IP addresses and this PC's own name.
/// Any other Host means a page reached us through a domain it controls (DNS rebinding).
fn host_allowed(req: &Request) -> bool {
    let Some(host) = req.headers().get(header::HOST).and_then(|h| h.to_str().ok()) else { return false };
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [IPv6]:port
        match rest.split_once(']') {
            Some((ip, _)) => return ip.parse::<std::net::Ipv6Addr>().is_ok(),
            None => return false,
        }
    } else {
        host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host)
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    match std::env::var("COMPUTERNAME") {
        Ok(pc) => {
            let pc = pc.to_ascii_lowercase();
            name == pc || name == format!("{pc}.local")
        }
        Err(_) => false,
    }
}

/// Changes must come from the app's own pages: JSON only (other sites cannot send it without asking first)
/// and, when the browser says where the request comes from, from this same address.
fn same_origin_write(req: &Request) -> bool {
    let h = req.headers();
    let json = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(|v| v.trim().to_ascii_lowercase().starts_with("application/json")).unwrap_or(false);
    if !json {
        return false;
    }
    if let Some(site) = h.get("sec-fetch-site").and_then(|v| v.to_str().ok()) {
        if site != "same-origin" && site != "none" {
            return false;
        }
    }
    if let Some(origin) = h.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        let host = h.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
        if !origin.eq_ignore_ascii_case(&format!("http://{host}")) {
            return false;
        }
    }
    true
}

const SECURITY_HEADERS: [(&str, &str); 5] = [
    ("content-security-policy", "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'"),
    ("x-frame-options", "DENY"),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-resource-policy", "same-origin"),
];

/// Runs before everything else: rejects foreign Host names and cross-site writes, and adds security headers.
async fn guard(req: Request, next: Next) -> Response {
    let mut res = if !host_allowed(&req) {
        (StatusCode::MISDIRECTED_REQUEST, "unknown host").into_response()
    } else if req.method() != axum::http::Method::GET && req.method() != axum::http::Method::HEAD && !same_origin_write(&req) {
        (StatusCode::FORBIDDEN, "cross-site request").into_response()
    } else {
        next.run(req).await
    };
    for (k, v) in SECURITY_HEADERS {
        res.headers_mut().insert(k, HeaderValue::from_static(v));
    }
    res
}

const LAN_OFF: &str = r#"<!doctype html><meta charset="utf-8"><meta name=viewport content="width=device-width,initial-scale=1">
<body style="background:#111;color:#eee;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0;text-align:center;padding:24px">
<div><h2>Galería de Fotos</h2><p>El acceso desde otros dispositivos está desactivado.<br>Actívalo en el PC, en <b>Ver en otro dispositivo</b>.</p></div>"#;

const NO_ACCESS: &str = r#"<!doctype html><meta charset="utf-8"><meta name=viewport content="width=device-width,initial-scale=1">
<body style="background:#111;color:#eee;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0;text-align:center;padding:24px">
<div><h2>Galería de Fotos</h2><p>Para entrar desde este dispositivo, abre la Galería en el PC,<br>pulsa <b>Ver en otro dispositivo</b> y escanea el código QR.</p></div>"#;

/// The PC itself always gets in; other devices need the key from the QR code.
async fn auth(State(st): State<St>, req: Request, next: Next) -> Response {
    if is_local(&req) {
        return next.run(req).await;
    }
    if !st.lan_on.load(Ordering::SeqCst) {
        return (StatusCode::FORBIDDEN, Html(LAN_OFF)).into_response();
    }
    let cfg = st.cfg();
    let token = &cfg.token;
    if query_param(&req, "k").as_deref() == Some(token.as_str()) {
        let set = format!("gk={token}; Path=/; Max-Age=31536000; SameSite=Lax; HttpOnly");
        let mut res = if req.method() == axum::http::Method::GET && req.uri().path() == "/" {
            Redirect::to("/").into_response()
        } else {
            next.run(req).await
        };
        res.headers_mut().insert(header::SET_COOKIE, HeaderValue::from_str(&set).unwrap());
        return res;
    }
    if cookie(&req, "gk").as_deref() == Some(token.as_str()) {
        return next.run(req).await;
    }
    (StatusCode::UNAUTHORIZED, Html(NO_ACCESS)).into_response()
}

// ------------------------------------------------------------------ response helpers

fn err500(e: impl ToString) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response()
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

async fn send_file(path: &Path, req: Request, cache: &'static str) -> Response {
    // ServeFile can't fail (its error is Infallible); failures arrive as 404/500
    let res = match ServeFile::new(path).oneshot(req).await {
        Ok(r) => r,
        Err(never) => match never {},
    };
    let mut res = res.map(Body::new);
    if res.status().is_success() || res.status() == StatusCode::PARTIAL_CONTENT {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    }
    res
}

fn compact(it: &library::Item) -> Value {
    json!([it.id, if it.is_video { 1 } else { 0 }, it.taken])
}

fn ids_from(body: &Value) -> Vec<String> {
    body.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default()
}

// ------------------------------------------------------------------ routes

async fn api_library(State(st): State<St>, req: Request) -> Response {
    if let Err(e) = rescan(&st, true).await {
        return err500(e);
    }
    let local = is_local(&req);
    let lib = st.lib.read().unwrap();
    let cfg = st.cfg();
    if !cfg.has_library() {
        return Json(json!({ "setup": true, "local": local, "missing": (!cfg.root.as_os_str().is_empty()).then(|| cfg.root.to_string_lossy().to_string()) })).into_response();
    }
    let hidden = &cfg.hidden;
    Json(json!({
        "total": lib.items.len(),
        "scannedAt": lib.scanned_at,
        "local": local,
        "timeline": lib.timeline.iter().map(|g| json!({
            "key": g.key, "year": g.year, "month": g.month,
            "items": g.items.iter().map(|i| compact(i)).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "categories": lib.categories.iter().map(|c| json!({
            "id": c.id, "kind": c.kind, "name": c.name, "note": c.note, "year": c.year, "month": c.month,
            "count": c.items.len(), "cover": c.items[0].id, "hidden": hidden.contains(&library::norm(&c.name)),
        })).collect::<Vec<_>>(),
        "trashCount": lib.trash.len(),
        "root": if local { Some(cfg.root.to_string_lossy().to_string()) } else { None },
    }))
    .into_response()
}

async fn api_category(State(st): State<St>, UrlPath(id): UrlPath<String>) -> Response {
    let _ = rescan(&st, true).await;
    let lib = st.lib.read().unwrap();
    match lib.categories.iter().find(|c| c.id == id) {
        Some(c) => Json(json!({
            "id": c.id, "kind": c.kind, "name": c.name, "note": c.note,
            "items": c.items.iter().map(|i| compact(i)).collect::<Vec<_>>(),
        }))
        .into_response(),
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response(),
    }
}

async fn api_rescan(State(st): State<St>) -> Response {
    match rescan(&st, false).await {
        Ok(()) => Json(json!({ "ok": true, "total": st.lib.read().unwrap().items.len() })).into_response(),
        Err(e) => err500(e),
    }
}

async fn api_item(State(st): State<St>, UrlPath(id): UrlPath<String>) -> Response {
    let lib = st.lib.read().unwrap();
    let Some(it) = lib.lookup(&id) else { return not_found() };
    let rel = it.original_rel.as_deref().unwrap_or(&it.rel);
    let folder = Path::new(rel).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
    let cat = it.category.as_ref().and_then(|cid| lib.categories.iter().find(|c| &c.id == cid));
    Json(json!({
        "id": it.id, "name": it.name, "type": if it.is_video { "video" } else { "image" },
        "size": it.size, "taken": it.taken, "folder": folder,
        "category": cat.map(|c| json!({ "id": c.id, "name": c.name })),
        "deletedAt": it.deleted_at,
    }))
    .into_response()
}

async fn thumb(State(st): State<St>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(it) = st.lib.read().unwrap().lookup(&id) else { return not_found() };
    match st.thumbs.get(it).await {
        Ok(p) => send_file(&p, req, "public, max-age=31536000, immutable").await,
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, [(header::CACHE_CONTROL, "no-store")]).into_response(),
    }
}

async fn media(State(st): State<St>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(it) = st.lib.read().unwrap().lookup(&id) else { return not_found() };
    send_file(&it.full, req, "max-age=86400").await
}

/// Full-screen view: the original on the PC, a 2048 px version on other devices.
async fn view(State(st): State<St>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(it) = st.lib.read().unwrap().lookup(&id) else { return not_found() };
    let gif = it.name.to_lowercase().ends_with(".gif");
    if is_local(&req) || it.is_video || gif {
        return Redirect::to(&format!("/media/{id}")).into_response();
    }
    match st.thumbs.preview(it).await {
        Ok(p) => send_file(&p, req, "public, max-age=31536000, immutable").await,
        Err(_) => Redirect::to(&format!("/media/{id}")).into_response(),
    }
}

async fn api_trash_list(State(st): State<St>, req: Request) -> Response {
    let _ = rescan(&st, true).await;
    let local = is_local(&req);
    let lib = st.lib.read().unwrap();
    let mut list: Vec<_> = lib.trash.values().cloned().collect();
    list.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(b.taken.cmp(&a.taken)));
    Json(json!({
        "items": list.iter().map(|i| json!([i.id, if i.is_video { 1 } else { 0 }, i.taken, i.deleted_at])).collect::<Vec<_>>(),
        "folder": if local { Some(st.cfg().trash_dir.to_string_lossy().to_string()) } else { None },
    }))
    .into_response()
}

async fn api_trash(State(st): State<St>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let items: Vec<_> = {
        let lib = st.lib.read().unwrap();
        ids.iter().filter_map(|id| lib.items.get(id).cloned()).collect()
    };
    let st2 = st.clone();
    let r = match tokio::task::spawn_blocking(move || library::move_to_trash(&st2.cfg(), items)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return err500(e),
        Err(e) => return err500(e),
    };
    let trash = {
        let st3 = st.clone();
        tokio::task::spawn_blocking(move || library::load_trash(&st3.cfg())).await.unwrap_or_default()
    };
    let count = {
        let mut lib = st.lib.write().unwrap();
        lib.remove(&r.done);
        lib.trash = trash;
        lib.trash.len()
    };
    Json(json!({
        "moved": r.done, "trashIds": r.trash_ids,
        "errors": r.errors.iter().map(|(id, e)| json!({ "id": id, "error": e })).collect::<Vec<_>>(),
        "trashCount": count,
    }))
    .into_response()
}

async fn api_restore(State(st): State<St>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let items: Vec<_> = {
        let lib = st.lib.read().unwrap();
        ids.iter().filter_map(|id| lib.trash.get(id).cloned()).collect()
    };
    let st2 = st.clone();
    let r = match tokio::task::spawn_blocking(move || library::restore_from_trash(&st2.cfg(), items)).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return err500(e),
        Err(e) => return err500(e),
    };
    if let Err(e) = rescan(&st, false).await {
        return err500(e);
    }
    let count = st.lib.read().unwrap().trash.len();
    Json(json!({
        "restored": r.done,
        "errors": r.errors.iter().map(|(id, e)| json!({ "id": id, "error": e })).collect::<Vec<_>>(),
        "trashCount": count,
    }))
    .into_response()
}

fn bad_request(msg: impl ToString) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg.to_string() }))).into_response()
}

/// Move to a category, to a new category, or out of a category (back to the timeline).
/// { ids, target: "timeline" | category id }  or  { ids, newName, newKind: "event" | "collection" }
async fn api_move(State(st): State<St>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let target = body.get("target").and_then(Value::as_str).unwrap_or("").to_string();
    let new_name = body.get("newName").and_then(Value::as_str).map(String::from);
    let new_kind = if body.get("newKind").and_then(Value::as_str) == Some(library::KIND_COLLECTION) { library::KIND_COLLECTION } else { library::KIND_EVENT };
    let (items, dest) = {
        let lib = st.lib.read().unwrap();
        let items: Vec<_> = ids.iter().filter_map(|id| lib.items.get(id).cloned()).collect();
        let dest = if new_name.is_some() {
            None
        } else if target == "timeline" {
            Some(library::Dest::Timeline)
        } else if let Some(c) = lib.categories.iter().find(|c| c.id == target) {
            Some(library::Dest::Dir(c.dir.clone()))
        } else {
            return bad_request("Esa categoría ya no existe");
        };
        (items, dest)
    };
    if items.is_empty() {
        return bad_request("No hay nada que mover");
    }
    let st2 = st.clone();
    let res = tokio::task::spawn_blocking(move || {
        let dest = match dest {
            Some(d) => d,
            None => library::Dest::Dir(library::new_category_dir(&st2.cfg(), new_name.as_deref().unwrap_or(""), new_kind, &items)?),
        };
        let dir = match &dest {
            library::Dest::Dir(d) => Some(d.clone()),
            library::Dest::Timeline => None,
        };
        Ok::<_, String>((library::move_items(&st2.cfg(), items, &dest), dir))
    })
    .await;
    let (batch, dir) = match res {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => return bad_request(e),
        Err(e) => return err500(e),
    };
    let undo = {
        let mut m = st.moves.lock().unwrap();
        m.0 += 1;
        let n = m.0;
        m.1.retain(|k, _| *k + 20 > n);
        m.1.insert(n, batch.pairs.clone());
        n
    };
    if let Err(e) = rescan(&st, false).await {
        return err500(e);
    }
    let category = dir.and_then(|d| {
        let lib = st.lib.read().unwrap();
        lib.categories.iter().find(|c| c.dir == d).map(|c| json!({ "id": c.id, "name": c.name }))
    });
    Json(json!({
        "moved": batch.done.len(),
        "errors": batch.errors.iter().map(|(id, e)| json!({ "id": id, "error": e })).collect::<Vec<_>>(),
        "undo": undo,
        "category": category,
    }))
    .into_response()
}

async fn api_move_undo(State(st): State<St>, Json(body): Json<Value>) -> Response {
    let Some(n) = body.get("undo").and_then(Value::as_u64) else { return bad_request("missing undo") };
    let Some(pairs) = st.moves.lock().unwrap().1.remove(&n) else { return bad_request("Ya no se puede deshacer") };
    let st2 = st.clone();
    let (done, errors) = tokio::task::spawn_blocking(move || library::undo_moves(&st2.cfg(), &pairs)).await.unwrap_or((0, vec!["error".into()]));
    if let Err(e) = rescan(&st, false).await {
        return err500(e);
    }
    Json(json!({ "restored": done, "errors": errors })).into_response()
}

fn explorer(arg: String) {
    let mut cmd = std::process::Command::new("explorer.exe");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.raw_arg(arg);
    }
    let _ = cmd.spawn();
}

/// PC only: open the trash folder, open a file, or show it in File Explorer.
async fn api_open(State(st): State<St>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body: Value = match axum::body::to_bytes(req.into_body(), 1 << 20).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    if body.get("what").and_then(Value::as_str) == Some("trash") {
        let trash = st.cfg().trash_dir.clone();
        let _ = std::fs::create_dir_all(&trash);
        explorer(format!("\"{}\"", trash.display()));
        return Json(json!({ "ok": true })).into_response();
    }
    let lib = st.lib.read().unwrap();
    if let Some(it) = body.get("id").and_then(Value::as_str).and_then(|id| lib.lookup(id)) {
        explorer(format!("\"{}\"", it.full.display()));
    } else if let Some(it) = body.get("reveal").and_then(Value::as_str).and_then(|id| lib.lookup(id)) {
        explorer(format!("/select,\"{}\"", it.full.display()));
    } else {
        return not_found();
    }
    Json(json!({ "ok": true })).into_response()
}

/// PC only: choose the library folder (on first run, or to change it).
/// With { path } that path is used; otherwise the Windows folder picker opens.
async fn api_setup_folder(State(st): State<St>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body: Value = match axum::body::to_bytes(req.into_body(), 1 << 16).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let chosen = match body.get("path").and_then(Value::as_str) {
        Some(p) => Some(PathBuf::from(p)),
        None => {
            let st2 = st.clone();
            tokio::task::spawn_blocking(move || {
                let picker = st2.pick_folder.lock().unwrap();
                match picker.as_ref() {
                    Some(f) => f(),
                    None => rfd::FileDialog::new().set_title("Elige la carpeta de tus fotos y vídeos").pick_folder(),
                }
            })
            .await
            .unwrap_or(None)
        }
    };
    let Some(root) = chosen else { return Json(json!({ "cancelled": true })).into_response() };
    if !root.is_dir() {
        return bad_request("Esa carpeta no existe");
    }
    let cfg = match st.cfg().with_root(root) {
        Ok(c) => c,
        Err(e) => return err500(format!("No se pudo guardar la configuración: {e}")),
    };
    *st.cfg.write().unwrap() = Arc::new(cfg);
    st.moves.lock().unwrap().1.clear();
    if let Err(e) = rescan(&st, false).await {
        return err500(e);
    }
    let cfg = st.cfg();
    Json(json!({ "ok": true, "root": cfg.root.to_string_lossy(), "total": st.lib.read().unwrap().items.len() })).into_response()
}

/// PC only: window actions (full screen with F11).
async fn api_window(State(st): State<St>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body: Value = match axum::body::to_bytes(req.into_body(), 1 << 16).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    if let (Some(a), Some(f)) = (body.get("action").and_then(Value::as_str), st.window_cmd.lock().unwrap().as_ref()) {
        f(a);
    }
    Json(json!({ "ok": true })).into_response()
}

fn lan_addresses() -> Vec<(String, String)> {
    let skip = ["vethernet", "virtual", "vmware", "vbox", "hyper-v", "wsl", "loopback", "bluetooth"];
    let mut out: Vec<(String, String)> = if_addrs::get_if_addrs()
        .unwrap_or_default()
        .into_iter()
        .filter(|i| !i.is_loopback() && i.ip().is_ipv4())
        .filter(|i| {
            let n = i.name.to_lowercase();
            !skip.iter().any(|s| n.contains(s))
        })
        .map(|i| (i.name.clone(), i.ip().to_string()))
        .collect();
    out.sort_by_key(|(_, ip)| !ip.starts_with("192.168."));
    out.dedup_by(|a, b| a.1 == b.1);
    out
}

async fn api_remote(State(st): State<St>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let on = st.lan_on.load(Ordering::SeqCst);
    if !on {
        return Json(json!({ "lan": false, "urls": [] })).into_response();
    }
    let port = *st.port.lock().unwrap();
    let urls: Vec<Value> = lan_addresses()
        .into_iter()
        .map(|(name, ip)| {
            let url = format!("http://{ip}:{port}/?k={}", st.cfg().token);
            let svg = qrcode::QrCode::new(url.as_bytes())
                .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(260, 260).quiet_zone(true).build())
                .unwrap_or_default();
            let qr = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg));
            json!({ "name": name, "address": ip, "url": url, "qr": qr })
        })
        .collect();
    Json(json!({ "lan": true, "urls": urls })).into_response()
}

/// Starts or stops listening on the network. Only the PC's own address is open otherwise.
pub async fn set_lan(st: &St, on: bool) -> Result<(), String> {
    let mut stop = st.lan_stop.lock().await;
    if on && stop.is_none() {
        let port = *st.port.lock().unwrap();
        // every address but 127.0.0.1, which already has its own listener
        let listener = tokio::net::TcpListener::bind(("0.0.0.0", port)).await.map_err(|e| e.to_string())?;
        let notify = Arc::new(tokio::sync::Notify::new());
        let n2 = notify.clone();
        let app = router(st.clone());
        tokio::spawn(async move {
            let _ = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
                .with_graceful_shutdown(async move { n2.notified().await })
                .await;
        });
        *stop = Some(notify);
        eprintln!("[galeria] other devices can connect on port {port}");
    } else if !on {
        if let Some(n) = stop.take() {
            n.notify_one();
            eprintln!("[galeria] network access off");
        }
    }
    st.lan_on.store(on, Ordering::SeqCst);
    Ok(())
}

/// PC only: turn access from other devices on or off (remembered for next time).
async fn api_lan(State(st): State<St>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body: Value = match axum::body::to_bytes(req.into_body(), 1 << 16).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let Some(on) = body.get("on").and_then(Value::as_bool) else { return bad_request("missing on") };
    if let Err(e) = set_lan(&st, on).await {
        return err500(format!("No se pudo abrir la conexión de red: {e}"));
    }
    match st.cfg().with_lan_access(on) {
        Ok(c) => *st.cfg.write().unwrap() = Arc::new(c),
        Err(e) => return err500(format!("No se pudo guardar la configuración: {e}")),
    }
    Json(json!({ "lan": on })).into_response()
}

async fn api_status(State(st): State<St>) -> Response {
    Json(st.thumbs.status()).into_response()
}

/// The web UI (embedded in the executable).
async fn static_file(req: Request) -> Response {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Assets::get(path) {
        Some(f) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.as_ref().to_string()), (header::CACHE_CONTROL, "no-cache".to_string())], f.data.into_owned()).into_response()
        }
        None => not_found(),
    }
}

pub fn router(st: St) -> Router {
    let api = Router::new()
        .route("/library", get(api_library))
        .route("/category/{id}", get(api_category))
        .route("/rescan", post(api_rescan))
        .route("/item/{id}", get(api_item))
        .route("/trash", get(api_trash_list).post(api_trash))
        .route("/trash/restore", post(api_restore))
        .route("/move", post(api_move))
        .route("/move/undo", post(api_move_undo))
        .route("/open", post(api_open))
        .route("/window", post(api_window))
        .route("/setup/folder", post(api_setup_folder))
        .route("/remote", get(api_remote))
        .route("/lan", post(api_lan))
        .route("/status", get(api_status))
        .layer(CompressionLayer::new());
    Router::new()
        .nest("/api", api)
        .route("/thumb/{id}", get(thumb))
        .route("/media/{id}", get(media))
        .route("/view/{id}", get(view))
        .fallback(static_file)
        .layer(middleware::from_fn_with_state(st.clone(), auth))
        .layer(middleware::from_fn(guard))
        .with_state(st)
}

/// Opens the port on this PC only (if it is busy, tries the next ones). The network comes later, with set_lan.
pub async fn bind(port: u16) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    let mut last = None;
    for p in port..port + 10 {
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
    Err(last.unwrap())
}

pub async fn serve(st: St, listener: tokio::net::TcpListener) {
    let app = router(st.clone());
    tokio::spawn({
        let st = st.clone();
        async move {
            let _ = rescan(&st, true).await;
        }
    });
    if st.cfg().lan_access {
        if let Err(e) = set_lan(&st, true).await {
            eprintln!("[galeria] could not open network access: {e}");
        }
    }
    if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
        eprintln!("[galeria] the server stopped: {e}");
    }
}

