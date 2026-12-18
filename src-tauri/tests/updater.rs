//! Updating the app: what is offered, what is refused, and that a bad download changes nothing.
mod common;
use common::{fixture, Fixture};
use galeria_core::adapters::github::GitHubReleases;
use galeria_core::application::updater::{Phase, Updater};
use galeria_core::domain::version::Version;
use galeria_core::ports::{AppInstaller, Release, ReleaseSource};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// GitHub, on this PC: the latest release and its file, `(announced, served)`.
struct FakeGitHub {
    base: String,
}

impl FakeGitHub {
    fn new(tag: &str, announced: &[u8], served: &[u8]) -> Self {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let latest = serde_json::json!({
            "tag_name": tag, "html_url": format!("{base}/tag/{tag}"),
            "assets": [{ "name": "Galeria-de-Fotos.exe", "size": announced.len(), "digest": format!("sha256:{}", hex::encode(Sha256::digest(announced))),
                         "browser_download_url": format!("{base}/download/app.exe") }],
        });
        let (latest, file) = (latest.to_string().into_bytes(), served.to_vec());
        std::thread::spawn(move || {
            for s in listener.incoming() {
                let mut s = s.unwrap();
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let body = if buf[..n].starts_with(b"GET /latest ") { &latest } else { &file };
                let _ = write!(s, "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n", body.len());
                let _ = s.write_all(body);
            }
        });
        FakeGitHub { base }
    }
}

/// Notes what it is asked to do instead of touching a real executable.
struct FakeInstaller {
    dir: tempfile::TempDir,
    calls: Mutex<Vec<&'static str>>,
}
impl AppInstaller for FakeInstaller {
    fn staging(&self) -> PathBuf {
        self.dir.path().join("app.exe.new")
    }
    fn install(&self) -> Result<(), String> {
        self.calls.lock().unwrap().push("install");
        Ok(())
    }
    fn relaunch(&self) -> Result<(), String> {
        self.calls.lock().unwrap().push("relaunch");
        Ok(())
    }
    fn clean_up(&self) {
        let _ = std::fs::remove_file(self.staging());
    }
}

struct Setup {
    f: Fixture,
    i: Arc<FakeInstaller>,
    u: Updater,
}

fn setup(source: Arc<dyn ReleaseSource>) -> Setup {
    let f = fixture(&["2024/a.jpg"]);
    let i = Arc::new(FakeInstaller { dir: tempfile::tempdir().unwrap(), calls: Mutex::default() });
    let u = Updater::new(Version(1, 3, 0), source, i.clone(), f.s.library.clone());
    Setup { f, i, u }
}

fn on_github(tag: &str, announced: &[u8], served: &[u8]) -> Setup {
    setup(Arc::new(GitHubReleases::local(&FakeGitHub::new(tag, announced, served).base)))
}

#[test]
fn a_newer_version_is_downloaded_checked_and_installed() {
    let app = vec![7u8; 300_000];
    let s = on_github("v1.4.0", &app, &app);
    assert_eq!(s.u.status().phase, Phase::Idle);
    assert!(s.u.begin().is_err(), "nothing to install before looking");
    let st = s.u.check();
    assert_eq!((st.phase, st.release.unwrap().version), (Phase::Available, Version(1, 4, 0)));
    let r = s.u.begin().unwrap();
    assert!(s.u.begin().is_err(), "only one update at a time");
    assert_eq!(s.u.check().phase, Phase::Downloading, "looking again does not disturb it");
    assert!(s.u.run(&r));
    assert_eq!(*s.i.calls.lock().unwrap(), ["install", "relaunch"]);
    assert_eq!(std::fs::read(s.i.staging()).unwrap(), app);
    let st = s.u.status();
    assert_eq!((st.phase, st.downloaded), (Phase::Restarting, 300_000));
}

#[test]
fn the_same_or_an_older_version_is_never_offered() {
    for tag in ["v1.3.0", "v1.2.9", "v0.9.0"] {
        let s = on_github(tag, b"MZ", b"MZ");
        let st = s.u.check();
        assert_eq!((st.phase, st.release), (Phase::UpToDate, None), "{tag}");
        assert!(s.u.begin().is_err());
    }
}

#[test]
fn a_download_that_is_not_the_published_file_is_thrown_away() {
    for served in [&b"MZ changed"[..], b"MZ short", b"MZ much longer than it should be"] {
        let s = on_github("v1.4.0", b"MZ correct", served);
        s.u.check();
        let r = s.u.begin().unwrap();
        assert!(!s.u.run(&r));
        assert!(matches!(s.u.status().phase, Phase::Failed(_)));
        assert!(s.i.calls.lock().unwrap().is_empty(), "nothing installed");
        assert!(!s.i.staging().exists(), "and nothing left behind");
        // photos can be moved and the update tried again
        assert!(s.f.s.library.rescan(false).is_ok());
        assert!(s.u.begin().is_ok());
    }
}

#[test]
fn without_internet_it_says_so() {
    struct Offline;
    impl ReleaseSource for Offline {
        fn latest(&self) -> Result<Option<Release>, String> {
            Err("sin conexión".into())
        }
        fn download(&self, _: &Release, _: &Path, _: &dyn Fn(u64)) -> Result<String, String> {
            unreachable!()
        }
    }
    let s = setup(Arc::new(Offline));
    assert_eq!(s.u.check().phase, Phase::Failed("sin conexión".into()));
}

#[test]
fn it_waits_for_files_being_moved() {
    let s = on_github("v1.4.0", b"MZ app", b"MZ app");
    s.u.check();
    let r = s.u.begin().unwrap();
    let moving = s.f.s.library.pause();
    std::thread::scope(|t| {
        let run = t.spawn(|| s.u.run(&r));
        std::thread::sleep(std::time::Duration::from_millis(400));
        assert!(s.i.calls.lock().unwrap().is_empty(), "the app must not close half-way through a move");
        drop(moving);
        assert!(run.join().unwrap());
    });
}
