//! Thumbnails, originals (with range requests for video) and the web page itself.
use super::security::is_local;
use super::Ctx;
use axum::body::Body;
use axum::extract::{Path as UrlPath, Request, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use rust_embed::RustEmbed;
use std::path::Path;
use tower::ServiceExt;
use tower_http::services::ServeFile;

#[derive(RustEmbed)]
#[folder = "../public/"]
struct Assets;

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

pub async fn thumb(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(job) = ctx.gallery.thumbnail(&id) else { return not_found() };
    match job.await {
        Ok(p) => send_file(&p, req, "public, max-age=31536000, immutable").await,
        Err(_) => (StatusCode::INTERNAL_SERVER_ERROR, [(header::CACHE_CONTROL, "no-store")]).into_response(),
    }
}

pub async fn media(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(it) = ctx.gallery.lookup(&id) else { return not_found() };
    send_file(&it.full, req, "max-age=86400").await
}

/// Full-screen view: the original on the PC, a 2048 px version on other devices.
pub async fn view(State(ctx): State<Ctx>, UrlPath(id): UrlPath<String>, req: Request) -> Response {
    let Some(it) = ctx.gallery.lookup(&id) else { return not_found() };
    let gif = it.name.to_lowercase().ends_with(".gif");
    if is_local(&req) || it.is_video || gif {
        return Redirect::to(&format!("/media/{id}")).into_response();
    }
    let Some(job) = ctx.gallery.preview(&id) else { return not_found() };
    match job.await {
        Ok(p) => send_file(&p, req, "public, max-age=31536000, immutable").await,
        Err(_) => Redirect::to(&format!("/media/{id}")).into_response(),
    }
}

/// The web UI (embedded in the executable).
pub async fn asset(req: Request) -> Response {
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
