//! /api/*: the library, the trash, moving between categories, and PC-only actions.
use super::security::is_local;
use super::{blocking, dto, Ctx};
use crate::application::organizer::Destination;
use crate::application::{Error, Failures};
use crate::domain::naming::Kind;
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};

pub fn err500(e: impl ToString) -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": e.to_string() }))).into_response()
}

pub fn bad_request(msg: impl ToString) -> Response {
    (StatusCode::BAD_REQUEST, Json(json!({ "error": msg.to_string() }))).into_response()
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": "not found" }))).into_response()
}

pub fn app_error(e: Error) -> Response {
    match e {
        Error::BadRequest(m) => bad_request(m),
        Error::Failed(m) => err500(m),
    }
}

fn failures(f: &Failures) -> Vec<Value> {
    f.iter().map(|(id, e)| json!({ "id": id, "error": e })).collect()
}

fn ids_from(body: &Value) -> Vec<String> {
    body.get("ids").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).take(100_000).collect()).unwrap_or_default()
}

/// The body of a request as JSON (the PC-only routes read it themselves, after checking the origin).
async fn json_body(req: Request) -> Value {
    match axum::body::to_bytes(req.into_body(), 1 << 16).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

async fn ensure_scanned(ctx: &Ctx) -> Result<(), Response> {
    let g = ctx.library.clone();
    blocking(move || g.rescan(true)).await?.map_err(err500)
}

pub async fn library(State(ctx): State<Ctx>, req: Request) -> Response {
    if let Err(r) = ensure_scanned(&ctx).await {
        return r;
    }
    let local = is_local(&req);
    let s = ctx.library.settings();
    if !ctx.library.has_library() {
        return Json(json!({ "setup": true, "local": local, "missing": (!s.root.as_os_str().is_empty()).then(|| s.root.to_string_lossy().to_string()) })).into_response();
    }
    Json(ctx.library.read(|lib| dto::library(lib, &s, local))).into_response()
}

pub async fn category(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>) -> Response {
    if let Err(r) = ensure_scanned(&ctx).await {
        return r;
    }
    ctx.library
        .read(|lib| {
            lib.categories.iter().find(|c| c.id == id).map(|c| {
                Json(json!({
                    "id": c.id, "kind": c.kind.as_str(), "name": c.name, "note": c.note,
                    "items": c.items.iter().map(|i| dto::compact(i)).collect::<Vec<_>>(),
                }))
                .into_response()
            })
        })
        .unwrap_or_else(not_found)
}

pub async fn rescan(State(ctx): State<Ctx>) -> Response {
    let g = ctx.library.clone();
    match blocking(move || g.rescan(false)).await {
        Ok(Ok(())) => Json(json!({ "ok": true, "total": ctx.library.read(|l| l.items.len()) })).into_response(),
        Ok(Err(e)) => err500(e),
        Err(r) => r,
    }
}

pub async fn item(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>) -> Response {
    ctx.library
        .read(|lib| {
            let it = lib.lookup(&id)?;
            let rel = it.original_rel.as_deref().unwrap_or(&it.rel);
            let folder = Path::new(rel).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let cat = it.category.as_ref().and_then(|cid| lib.categories.iter().find(|c| &c.id == cid));
            Some(
                Json(json!({
                    "id": it.id, "name": it.name, "type": if it.is_video { "video" } else { "image" },
                    "size": it.size, "taken": it.taken, "folder": folder,
                    "category": cat.map(|c| json!({ "id": c.id, "name": c.name })),
                    "deletedAt": it.deleted_at,
                }))
                .into_response(),
            )
        })
        .unwrap_or_else(not_found)
}

pub async fn trash_list(State(ctx): State<Ctx>, req: Request) -> Response {
    if let Err(r) = ensure_scanned(&ctx).await {
        return r;
    }
    let local = is_local(&req);
    let folder = ctx.trash.dir().filter(|_| local).map(|d| d.to_string_lossy().to_string());
    ctx.library.read(|lib| {
        let mut list: Vec<_> = lib.trash.values().cloned().collect();
        list.sort_by(|a, b| b.deleted_at.cmp(&a.deleted_at).then(b.taken.cmp(&a.taken)));
        Json(json!({
            "items": list.iter().map(|i| json!([i.id, if i.is_video { 1 } else { 0 }, i.taken, i.deleted_at])).collect::<Vec<_>>(),
            "folder": folder,
        }))
        .into_response()
    })
}

pub async fn trash(State(ctx): State<Ctx>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let g = ctx.trash.clone();
    match blocking(move || g.move_to_trash(&ids)).await {
        Ok(Ok(r)) => Json(json!({ "moved": r.moved, "trashIds": r.trash_ids, "errors": failures(&r.errors), "trashCount": r.trash_count })).into_response(),
        Ok(Err(e)) => err500(e),
        Err(r) => r,
    }
}

pub async fn restore(State(ctx): State<Ctx>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let g = ctx.trash.clone();
    match blocking(move || g.restore(&ids)).await {
        Ok(Ok(r)) => Json(json!({ "restored": r.restored, "errors": failures(&r.errors), "trashCount": r.trash_count })).into_response(),
        Ok(Err(e)) => err500(e),
        Err(r) => r,
    }
}

/// { ids, target: "timeline" | category id }  or  { ids, newName, newKind: "event" | "collection" }
pub async fn move_items(State(ctx): State<Ctx>, Json(body): Json<Value>) -> Response {
    let ids = ids_from(&body);
    let dest = match body.get("newName").and_then(Value::as_str) {
        Some(name) => Destination::New { name: name.to_string(), kind: Kind::parse(body.get("newKind").and_then(Value::as_str).unwrap_or("")) },
        None => match body.get("target").and_then(Value::as_str).unwrap_or("") {
            "timeline" => Destination::Timeline,
            id => Destination::Category(id.to_string()),
        },
    };
    let g = ctx.organizer.clone();
    match blocking(move || g.move_items(&ids, dest)).await {
        Ok(Ok(r)) => Json(json!({
            "moved": r.moved,
            "errors": failures(&r.errors),
            "undo": r.undo,
            "category": r.category.map(|(id, name)| json!({ "id": id, "name": name })),
        }))
        .into_response(),
        Ok(Err(e)) => app_error(e),
        Err(r) => r,
    }
}

pub async fn move_undo(State(ctx): State<Ctx>, Json(body): Json<Value>) -> Response {
    let Some(n) = body.get("undo").and_then(Value::as_u64) else { return bad_request("missing undo") };
    let g = ctx.organizer.clone();
    match blocking(move || g.undo(n)).await {
        Ok(Ok((done, errors))) => Json(json!({ "restored": done, "errors": errors })).into_response(),
        Ok(Err(e)) => app_error(e),
        Err(r) => r,
    }
}

/// PC only: open the trash folder, the new version's page, a file, or show it in File Explorer.
pub async fn open(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = json_body(req).await;
    if body.get("what").and_then(Value::as_str) == Some("trash") {
        let Some(dir) = ctx.trash.folder_to_open() else { return not_found() };
        ctx.desktop.open(&dir);
        return Json(json!({ "ok": true })).into_response();
    }
    if body.get("what").and_then(Value::as_str) == Some("release") {
        let Some(r) = ctx.updater.status().release else { return not_found() };
        ctx.desktop.browse(&r.page);
        return Json(json!({ "ok": true })).into_response();
    }
    let find = |k: &str| body.get(k).and_then(Value::as_str).and_then(|id| ctx.library.lookup(id));
    if let Some(it) = find("id") {
        ctx.desktop.open(&it.full);
    } else if let Some(it) = find("reveal") {
        ctx.desktop.reveal(&it.full);
    } else {
        return not_found();
    }
    Json(json!({ "ok": true })).into_response()
}

/// PC only: choose the library folder (on first run, or to change it).
/// With { path } that path is used; otherwise the Windows folder picker opens.
pub async fn setup_folder(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let body = json_body(req).await;
    let chosen = match body.get("path").and_then(Value::as_str) {
        Some(p) => Some(PathBuf::from(p)),
        None => {
            let d = ctx.desktop.clone();
            match blocking(move || d.pick_folder()).await {
                Ok(p) => p,
                Err(r) => return r,
            }
        }
    };
    let Some(root) = chosen else { return Json(json!({ "cancelled": true })).into_response() };
    let g = ctx.library.clone();
    match blocking(move || g.set_root(root)).await {
        Ok(Ok(total)) => Json(json!({ "ok": true, "root": ctx.library.settings().root.to_string_lossy(), "total": total })).into_response(),
        Ok(Err(e)) => app_error(e),
        Err(r) => r,
    }
}

/// PC only: window actions (full screen with F11).
pub async fn window(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if json_body(req).await.get("action").and_then(Value::as_str) == Some("fullscreen") {
        ctx.desktop.toggle_fullscreen();
    }
    Json(json!({ "ok": true })).into_response()
}

pub async fn status(State(ctx): State<Ctx>) -> Response {
    Json(ctx.library.thumbnail_status()).into_response()
}
