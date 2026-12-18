//! The web server's security, request by request (no network: the router is called directly).
mod common;
use axum::body::Body;
use axum::extract::connect_info::MockConnectInfo;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use common::fixture;
use galeria_core::adapters::http::{router, Ctx, Http};
use galeria_core::adapters::github::GitHubReleases;
use galeria_core::adapters::self_update::ExeInstaller;
use galeria_core::adapters::system::Explorer;
use galeria_core::application::access::Access;
use galeria_core::application::desktop::Desktop;
use galeria_core::application::updater::Updater;
use galeria_core::domain::version::Version;
use std::net::SocketAddr;
use std::sync::Arc;
use tower::ServiceExt;

const PC: &str = "127.0.0.1:50000";
const PHONE: &str = "192.168.1.50:50000";

struct Server {
    _f: common::Fixture,
    ctx: Ctx,
}

fn server() -> Server {
    let f = fixture(&["2024/03 - Marzo/IMG_20240305_101010.jpg"]);
    // never the internet nor a real executable
    let installer = ExeInstaller::new(f.root.join("app.exe"), []);
    let updater = Updater::new(Version(1, 3, 0), Arc::new(GitHubReleases::local("http://127.0.0.1:9")), Arc::new(installer), f.s.library.clone());
    let ctx = Http::new(f.s.clone(), Arc::new(Access::new()), Arc::new(Desktop::new(Arc::new(Explorer))), Arc::new(updater));
    ctx.set_port(3737);
    Server { _f: f, ctx }
}

impl Server {
    fn app(&self, from: &str) -> Router {
        router(self.ctx.clone()).layer(MockConnectInfo(from.parse::<SocketAddr>().unwrap()))
    }

    async fn send(&self, from: &str, req: Request<Body>) -> axum::response::Response {
        self.app(from).oneshot(req).await.unwrap()
    }
}

fn get(uri: &str, host: &str) -> Request<Body> {
    Request::get(uri).header(header::HOST, host).body(Body::empty()).unwrap()
}

fn post(uri: &str, host: &str, content_type: &str, body: &str) -> Request<Body> {
    Request::post(uri).header(header::HOST, host).header(header::CONTENT_TYPE, content_type).body(Body::from(body.to_string())).unwrap()
}

async fn text(res: axum::response::Response) -> String {
    String::from_utf8(axum::body::to_bytes(res.into_body(), 1 << 22).await.unwrap().to_vec()).unwrap()
}

#[tokio::test]
async fn the_pc_gets_in_and_every_response_has_security_headers() {
    let s = server();
    let res = s.send(PC, get("/api/library", "127.0.0.1:3737")).await;
    assert_eq!(res.status(), StatusCode::OK);
    let h = res.headers();
    let csp = h[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(csp.contains("frame-ancestors 'none'") && !csp.contains("unsafe-inline"), "{csp}");
    assert_eq!(h["x-frame-options"], "DENY");
    assert_eq!(h["x-content-type-options"], "nosniff");
    assert_eq!(h["cross-origin-resource-policy"], "same-origin");
    assert!(text(res).await.contains("\"total\":1"));
}

#[tokio::test]
async fn foreign_host_names_are_refused() {
    let s = server();
    for host in ["evil.example:3737", "127.0.0.1.nip.io:3737", "localhost.evil.com"] {
        let res = s.send(PC, get("/api/remote", host)).await;
        assert_eq!(res.status(), StatusCode::MISDIRECTED_REQUEST, "{host}");
        assert!(res.headers().contains_key("x-frame-options"));
    }
    let res = s.send(PC, Request::get("/api/library").body(Body::empty()).unwrap()).await;
    assert_eq!(res.status(), StatusCode::MISDIRECTED_REQUEST, "no Host at all");
}

#[tokio::test]
async fn cross_site_writes_are_refused() {
    let s = server();
    let h = "127.0.0.1:3737";
    for (ct, body) in [("text/plain", r#"{"path":"C:\\Windows"}"#), ("application/x-www-form-urlencoded", "path=C:\\Windows")] {
        let res = s.send(PC, post("/api/setup/folder", h, ct, body)).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{ct}");
    }
    let mut req = post("/api/rescan", h, "application/json", "{}");
    req.headers_mut().insert(header::ORIGIN, "https://evil.example".parse().unwrap());
    assert_eq!(s.send(PC, req).await.status(), StatusCode::FORBIDDEN);
    let mut req = post("/api/rescan", h, "application/json", "{}");
    req.headers_mut().insert("sec-fetch-site", "cross-site".parse().unwrap());
    assert_eq!(s.send(PC, req).await.status(), StatusCode::FORBIDDEN);
    let mut req = post("/api/rescan", h, "application/json", "{}");
    req.headers_mut().insert(header::ORIGIN, "http://127.0.0.1:3737".parse().unwrap());
    req.headers_mut().insert("sec-fetch-site", "same-origin".parse().unwrap());
    assert_eq!(s.send(PC, req).await.status(), StatusCode::OK);
}

#[tokio::test]
async fn other_devices_need_network_access_and_the_current_key() {
    let s = server();
    let host = "192.168.1.24:3737";
    // network access off: nobody else gets in, not even with the key
    let key = s.ctx.access.token();
    let res = s.send(PHONE, get(&format!("/api/library?k={key}"), host)).await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    assert!(text(res).await.contains("desactivado"));

    s.ctx.access.set_lan_on(true);
    assert_eq!(s.send(PHONE, get("/api/library", host)).await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(s.send(PHONE, get("/api/library?k=wrong", host)).await.status(), StatusCode::UNAUTHORIZED);
    // the key from the QR code: in, and a cookie for next time (the page itself redirects to drop the key)
    let res = s.send(PHONE, get(&format!("/?k={key}"), host)).await;
    assert_eq!(res.status(), StatusCode::SEE_OTHER);
    let cookie = res.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_string();
    assert!(res.headers()[header::SET_COOKIE].to_str().unwrap().contains("HttpOnly"));
    let mut req = get("/api/library", host);
    req.headers_mut().insert(header::COOKIE, cookie.parse().unwrap());
    assert_eq!(s.send(PHONE, req).await.status(), StatusCode::OK);

    // a new key (or a restart of the app) leaves every device out
    s.ctx.access.rotate();
    let mut req = get("/api/library", host);
    req.headers_mut().insert(header::COOKIE, cookie.parse().unwrap());
    assert_eq!(s.send(PHONE, req).await.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn pc_only_actions_are_refused_to_other_devices() {
    let s = server();
    s.ctx.access.set_lan_on(true);
    let host = "192.168.1.24:3737";
    let key = s.ctx.access.token();
    for (path, body) in [("/api/lan", r#"{"on":false}"#), ("/api/key/new", "{}"), ("/api/open", r#"{"what":"trash"}"#), ("/api/setup/folder", r#"{"path":"C:\\"}"#), ("/api/window", "{}"), ("/api/update/check", "{}"), ("/api/update/install", "{}")] {
        let res = s.send(PHONE, post(&format!("{path}?k={key}"), host, "application/json", body)).await;
        assert_eq!(res.status(), StatusCode::FORBIDDEN, "{path}");
    }
    for path in ["/api/remote", "/api/update"] {
        assert_eq!(s.send(PHONE, get(&format!("{path}?k={key}"), host)).await.status(), StatusCode::FORBIDDEN, "{path}");
    }
    // and the library folder is not revealed to them
    let body = text(s.send(PHONE, get(&format!("/api/library?k={key}"), host)).await).await;
    assert!(body.contains("\"root\":null"), "{body}");
}

#[tokio::test]
async fn the_pc_can_change_the_key() {
    let s = server();
    let old = s.ctx.access.token();
    let res = s.send(PC, post("/api/key/new", "127.0.0.1:3737", "application/json", "{}")).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert_ne!(s.ctx.access.token(), old);
}

#[tokio::test]
async fn the_page_and_its_modules_are_served() {
    let s = server();
    let res = s.send(PC, get("/", "127.0.0.1:3737")).await;
    assert_eq!(res.status(), StatusCode::OK);
    let html = text(res).await;
    assert!(html.contains(r#"<script type="module" src="js/main.js">"#));
    assert!(!html.contains(" style="), "no inline styles (the CSP forbids them)");
    let res = s.send(PC, get("/js/main.js", "127.0.0.1:3737")).await;
    assert_eq!(res.status(), StatusCode::OK);
    assert!(res.headers()[header::CONTENT_TYPE].to_str().unwrap().contains("javascript"));
    assert_eq!(s.send(PC, get("/../config.json", "127.0.0.1:3737")).await.status(), StatusCode::NOT_FOUND);
}
