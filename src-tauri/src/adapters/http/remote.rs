//! "Ver en otro dispositivo": network access on and off, the key and its QR codes. PC only.
use super::api::{bad_request, err500};
use super::security::is_local;
use super::{set_lan, Ctx};
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Json;
use base64::Engine;
use serde_json::{json, Value};

/// This PC's addresses on the home network (Wi-Fi or cable), home routers' first.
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

pub async fn remote(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !ctx.access.lan_on() {
        return Json(json!({ "lan": false, "urls": [] })).into_response();
    }
    let port = ctx.port();
    let token = ctx.access.token();
    let urls: Vec<Value> = lan_addresses()
        .into_iter()
        .map(|(name, ip)| {
            let url = format!("http://{ip}:{port}/?k={token}");
            let svg = qrcode::QrCode::new(url.as_bytes())
                .map(|q| q.render::<qrcode::render::svg::Color>().min_dimensions(260, 260).quiet_zone(true).build())
                .unwrap_or_default();
            let qr = format!("data:image/svg+xml;base64,{}", base64::engine::general_purpose::STANDARD.encode(svg));
            json!({ "name": name, "address": ip, "url": url, "qr": qr })
        })
        .collect();
    Json(json!({ "lan": true, "urls": urls })).into_response()
}

async fn body_json(req: Request) -> Value {
    match axum::body::to_bytes(req.into_body(), 1 << 16).await {
        Ok(b) => serde_json::from_slice(&b).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

/// Turns access from other devices on or off (remembered for next time).
pub async fn lan(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(on) = body_json(req).await.get("on").and_then(Value::as_bool) else { return bad_request("missing on") };
    if let Err(e) = set_lan(&ctx, on).await {
        return err500(format!("No se pudo abrir la conexión de red: {e}"));
    }
    if let Err(e) = ctx.library.set_lan_access(on) {
        return err500(format!("No se pudo guardar la configuración: {e}"));
    }
    Json(json!({ "lan": on })).into_response()
}

/// A new key: every other device has to scan the new code.
pub async fn new_key(State(ctx): State<Ctx>, req: Request) -> Response {
    if !is_local(&req) {
        return StatusCode::FORBIDDEN.into_response();
    }
    ctx.access.rotate();
    Json(json!({ "ok": true })).into_response()
}
