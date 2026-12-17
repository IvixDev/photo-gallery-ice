//! Who gets in and what each request may do.
//!
//! - `guard` (every request): only names that can't point elsewhere are accepted as Host
//!   (blocks DNS rebinding), changes must come from the app's own pages (blocks cross-site
//!   requests), and every response carries security headers.
//! - `auth`: the PC itself always gets in; other devices only while network access is on, and
//!   with the current key (from the QR code, then kept in a cookie).
use super::Ctx;
use axum::extract::connect_info::MockConnectInfo;
use axum::extract::{ConnectInfo, Request, State};
use axum::http::{header, HeaderValue, Method, StatusCode};
use axum::middleware::Next;
use axum::response::{Html, IntoResponse, Redirect, Response};
use std::net::SocketAddr;

/// Was the request made from this PC?
pub fn is_local(req: &Request) -> bool {
    let ext = req.extensions();
    // the real address, or the one a test gives (MockConnectInfo), as axum's own extractor does
    let addr = ext.get::<ConnectInfo<SocketAddr>>().map(|c| c.0).or_else(|| ext.get::<MockConnectInfo<SocketAddr>>().map(|m| m.0));
    addr.map(|a| a.ip().to_canonical().is_loopback()).unwrap_or(false)
}

/// localhost, an IP address or this PC's own name. Any other Host means a page reached us
/// through a domain it controls.
pub fn host_allowed(host: Option<&str>, computer_name: Option<&str>) -> bool {
    let Some(host) = host else { return false };
    let name = if let Some(rest) = host.strip_prefix('[') {
        // [IPv6]:port
        return rest.split_once(']').map(|(ip, _)| ip.parse::<std::net::Ipv6Addr>().is_ok()).unwrap_or(false);
    } else {
        host.rsplit_once(':').map(|(h, _)| h).unwrap_or(host)
    };
    let name = name.trim_end_matches('.').to_ascii_lowercase();
    if name == "localhost" || name.parse::<std::net::Ipv4Addr>().is_ok() {
        return true;
    }
    match computer_name {
        Some(pc) => {
            let pc = pc.to_ascii_lowercase();
            !pc.is_empty() && (name == pc || name == format!("{pc}.local"))
        }
        None => false,
    }
}

/// JSON only (other sites can't send it without asking first) and, when the browser says
/// where the request comes from, from this same address.
pub fn same_origin_write(content_type: Option<&str>, fetch_site: Option<&str>, origin: Option<&str>, host: Option<&str>) -> bool {
    let json = content_type.map(|v| v.trim().to_ascii_lowercase().starts_with("application/json")).unwrap_or(false);
    if !json {
        return false;
    }
    if let Some(site) = fetch_site {
        if site != "same-origin" && site != "none" {
            return false;
        }
    }
    if let Some(origin) = origin {
        if !origin.eq_ignore_ascii_case(&format!("http://{}", host.unwrap_or(""))) {
            return false;
        }
    }
    true
}

/// For the app's pages: nothing from elsewhere, no inline code, no framing.
const APP_CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'self'; frame-ancestors 'none'";
/// For the small built-in notice pages (no scripts, inline styles only).
pub const NOTICE_CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const OTHER_HEADERS: [(&str, &str); 4] = [
    ("x-frame-options", "DENY"),
    ("x-content-type-options", "nosniff"),
    ("referrer-policy", "no-referrer"),
    ("cross-origin-resource-policy", "same-origin"),
];

fn header_str<'a>(req: &'a Request, name: impl axum::http::header::AsHeaderName) -> Option<&'a str> {
    req.headers().get(name).and_then(|v| v.to_str().ok())
}

pub async fn guard(req: Request, next: Next) -> Response {
    let host = header_str(&req, header::HOST);
    let pc = std::env::var("COMPUTERNAME").ok();
    let mut res = if !host_allowed(host, pc.as_deref()) {
        (StatusCode::MISDIRECTED_REQUEST, "unknown host").into_response()
    } else if req.method() != Method::GET
        && req.method() != Method::HEAD
        && !same_origin_write(header_str(&req, header::CONTENT_TYPE), header_str(&req, "sec-fetch-site"), header_str(&req, header::ORIGIN), host)
    {
        (StatusCode::FORBIDDEN, "cross-site request").into_response()
    } else {
        next.run(req).await
    };
    let h = res.headers_mut();
    if !h.contains_key(header::CONTENT_SECURITY_POLICY) {
        h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(APP_CSP));
    }
    for (k, v) in OTHER_HEADERS {
        h.insert(k, HeaderValue::from_static(v));
    }
    res
}

fn notice(status: StatusCode, body: &'static str) -> Response {
    (status, [(header::CONTENT_SECURITY_POLICY, NOTICE_CSP)], Html(body)).into_response()
}

const NO_ACCESS: &str = r#"<!doctype html><meta charset="utf-8"><meta name=viewport content="width=device-width,initial-scale=1"><title>Galería de Fotos</title>
<body style="background:#111;color:#eee;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0;text-align:center;padding:24px">
<div><h2>Galería de Fotos</h2><p>Para entrar desde este dispositivo, abre la Galería en el PC,<br>pulsa <b>Ver en otro dispositivo</b> y escanea el código QR.</p><p style="color:#999;font-size:14px">La clave cambia cada vez que se abre la Galería en el PC.</p></div>"#;

const LAN_OFF: &str = r#"<!doctype html><meta charset="utf-8"><meta name=viewport content="width=device-width,initial-scale=1"><title>Galería de Fotos</title>
<body style="background:#111;color:#eee;font:16px system-ui;display:grid;place-items:center;height:100vh;margin:0;text-align:center;padding:24px">
<div><h2>Galería de Fotos</h2><p>El acceso desde otros dispositivos está desactivado.<br>Actívalo en el PC, en <b>Ver en otro dispositivo</b>.</p></div>"#;

fn cookie(req: &Request, name: &str) -> Option<String> {
    header_str(req, header::COOKIE)?.split(';').find_map(|p| {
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

pub async fn auth(State(ctx): State<Ctx>, req: Request, next: Next) -> Response {
    if is_local(&req) {
        return next.run(req).await;
    }
    if !ctx.access.lan_on() {
        return notice(StatusCode::FORBIDDEN, LAN_OFF);
    }
    if let Some(k) = query_param(&req, "k").filter(|k| ctx.access.accepts(k)) {
        let set = format!("gk={k}; Path=/; Max-Age=31536000; SameSite=Lax; HttpOnly");
        // the key leaves the address bar at once
        let mut res = if req.method() == Method::GET && req.uri().path() == "/" { Redirect::to("/").into_response() } else { next.run(req).await };
        if let Ok(v) = HeaderValue::from_str(&set) {
            res.headers_mut().insert(header::SET_COOKIE, v);
        }
        return res;
    }
    if cookie(&req, "gk").map(|c| ctx.access.accepts(&c)).unwrap_or(false) {
        return next.run(req).await;
    }
    notice(StatusCode::UNAUTHORIZED, NO_ACCESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts() {
        for ok in ["127.0.0.1:3737", "localhost:3737", "LOCALHOST", "192.168.1.24:3737", "[::1]:3737", "ice-desktop:3737", "ICE-DESKTOP.local:3737", "localhost."] {
            assert!(host_allowed(Some(ok), Some("ICE-DESKTOP")), "{ok}");
        }
        for bad in ["evil.example", "evil.example:3737", "127.0.0.1.nip.io:3737", "localhost.evil.com", "[evil]:80", "", "ice-desktop.evil.com"] {
            assert!(!host_allowed(Some(bad), Some("ICE-DESKTOP")), "{bad}");
        }
        assert!(!host_allowed(None, Some("PC")));
        assert!(!host_allowed(Some("pc"), None));
    }

    #[test]
    fn writes() {
        let j = Some("application/json");
        assert!(same_origin_write(j, None, None, Some("127.0.0.1:3737")));
        assert!(same_origin_write(Some("application/json; charset=utf-8"), Some("same-origin"), Some("http://127.0.0.1:3737"), Some("127.0.0.1:3737")));
        assert!(!same_origin_write(Some("text/plain"), None, None, Some("h")));
        assert!(!same_origin_write(None, None, None, Some("h")));
        assert!(!same_origin_write(j, Some("cross-site"), None, Some("h")));
        assert!(!same_origin_write(j, Some("same-site"), None, Some("h")));
        assert!(!same_origin_write(j, None, Some("https://evil.example"), Some("127.0.0.1:3737")));
        assert!(!same_origin_write(j, None, Some("http://127.0.0.1:3738"), Some("127.0.0.1:3737")));
    }
}
