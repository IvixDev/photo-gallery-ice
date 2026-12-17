//! Servidor web: lo usa la ventana de la app y el móvil por la wifi.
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
    /// se cambia entera al elegir otra carpeta de fotos
    cfg: RwLock<Arc<Config>>,
    /// abre el selector de carpetas de Windows (encima de la ventana de la app, si la hay)
    pub pick_folder: Mutex<Option<FolderPicker>>,
    pub lib: RwLock<Library>,
    scan_lock: tokio::sync::Mutex<()>,
    pub thumbs: Thumbs,
    pub port: Mutex<u16>,
    pub window_cmd: Mutex<Option<WindowCmd>>,
    /// últimos movimientos entre categorías (para Deshacer): número -> (origen, destino)
    moves: Mutex<(u64, HashMap<u64, Vec<(PathBuf, PathBuf)>>)>,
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
        })
    }
}

impl AppState {
    pub fn cfg(&self) -> Arc<Config> {
        self.cfg.read().unwrap().clone()
    }
}

/// ffmpeg.exe (para las miniaturas de los vídeos): junto al ejecutable o en el PATH.
fn find_ffmpeg(app_dir: &Path) -> Option<PathBuf> {
    let local = app_dir.join("ffmpeg.exe");
    if local.exists() {
        return Some(local);
    }
    std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("ffmpeg.exe")).find(|f| f.exists()))
}

/// Vuelve a leer el disco y la papelera.
pub async fn rescan(st: &St, only_if_empty: bool) -> Result<(), String> {
    let _g = st.scan_lock.lock().await;
    if only_if_empty && st.lib.read().unwrap().scanned_at != 0 {
        return Ok(());
    }
    let cfg = st.cfg();
    if !cfg.has_library() {
        // todavía no hay carpeta elegida (o ya no existe): biblioteca vacía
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
    // miniaturas en segundo plano: cronología y colecciones, de lo más nuevo a lo más antiguo
    let mut bg = Vec::new();
    for g in &lib.timeline {
        bg.extend(g.items.iter().cloned());
    }
    for c in &lib.categories {
        bg.extend(c.items.iter().cloned());
    }
    st.thumbs.set_background(bg);
    lib.scanned_at = library::now_ms();
    eprintln!("[galeria] {} archivos escaneados en {} ms", lib.items.len(), t0.elapsed().as_millis());
    *st.lib.write().unwrap() = lib;
    Ok(())
}

// ------------------------------------------------------------------ acceso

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

const NO_ACCESS: &str = r#"<!doctype html><meta charset="utf-8"><meta name=viewport content="width=device-width,initial-scale=1">
<body style="background:#111;color:#eee;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0;text-align:center;padding:24px">
<div><h2>Galería de Fotos</h2><p>Para entrar desde este dispositivo, abre la Galería en el PC,<br>pulsa <b>Ver en el móvil</b> y escanea el código QR.</p></div>"#;

/// El propio PC entra siempre; los demás dispositivos, con la clave del QR.
async fn auth(State(st): State<St>, req: Request, next: Next) -> Response {
    if is_local(&req) {
        return next.run(req).await;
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

// ------------------------------------------------------------------ utilidades de respuesta

fn err500(e: impl ToString) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response()
}

fn not_found() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

async fn send_file(path: &Path, req: Request, cache: &'static str) -> Response {
    // ServeFile no puede fallar (su error es Infallible); los fallos llegan como 404/500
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

// ------------------------------------------------------------------ rutas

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
        None => (StatusCode::NOT_FOUND, Json(json!({ "error": "no existe" }))).into_response(),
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

/// Pantalla completa: en el PC el original; en el móvil una versión de 2048 px.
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

/// Mover a una categoría, a una categoría nueva o sacar de la categoría (a la cronología).
/// { ids, target: "timeline" | id de categoría }  o  { ids, newName, newKind: "evento" | "coleccion" }
async fn api_move(State(st): State<St>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let target = body.get("target").and_then(Value::as_str).unwrap_or("").to_string();
    let new_name = body.get("newName").and_then(Value::as_str).map(String::from);
    let new_kind = if body.get("newKind").and_then(Value::as_str) == Some("coleccion") { "coleccion" } else { "evento" };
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
    let Some(n) = body.get("undo").and_then(Value::as_u64) else { return bad_request("falta undo") };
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

/// Solo desde el PC: abrir la papelera, abrir un archivo o mostrarlo en el Explorador.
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

/// Solo desde el PC: elegir la carpeta de las fotos (al iniciar por primera vez o para cambiarla).
/// Con { path } usa esa ruta; si no, abre el selector de carpetas de Windows.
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

/// Solo desde el PC: acciones sobre la ventana (pantalla completa con F11).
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
    Json(json!({ "urls": urls })).into_response()
}

async fn api_status(State(st): State<St>) -> Response {
    Json(st.thumbs.status()).into_response()
}

/// Interfaz (va dentro del ejecutable).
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
        .route("/status", get(api_status))
        .layer(CompressionLayer::new());
    Router::new()
        .nest("/api", api)
        .route("/thumb/{id}", get(thumb))
        .route("/media/{id}", get(media))
        .route("/view/{id}", get(view))
        .fallback(static_file)
        .layer(middleware::from_fn_with_state(st.clone(), auth))
        .with_state(st)
}

/// Abre el puerto (si está ocupado, prueba los siguientes).
pub async fn bind(port: u16) -> std::io::Result<(tokio::net::TcpListener, u16)> {
    let mut last = None;
    for p in port..port + 10 {
        match tokio::net::TcpListener::bind(("0.0.0.0", p)).await {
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
    if let Err(e) = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>()).await {
        eprintln!("[galeria] el servidor se ha parado: {e}");
    }
}

