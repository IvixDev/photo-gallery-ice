//! Updating the app from the app itself: look for a newer version, download it, check it, put it
//! in place and restart. Nothing is asked of the network until the user asks for it.
use super::library::LibraryService;
use super::util::lock;
use super::Error;
use crate::domain::version::Version;
use crate::ports::{AppInstaller, Release, ReleaseSource};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    /// not looked yet
    Idle,
    UpToDate,
    Available,
    Downloading,
    /// in place: the app is about to close and open again
    Restarting,
    Failed(String),
}

#[derive(Debug, Clone)]
pub struct UpdateStatus {
    pub current: Version,
    pub phase: Phase,
    /// the newer version, when there is one
    pub release: Option<Release>,
    pub downloaded: u64,
}

struct State {
    phase: Phase,
    release: Option<Release>,
}

pub struct Updater {
    current: Version,
    source: Arc<dyn ReleaseSource>,
    installer: Arc<dyn AppInstaller>,
    library: Arc<LibraryService>,
    state: Mutex<State>,
    downloaded: AtomicU64,
}

fn busy(p: &Phase) -> bool {
    matches!(p, Phase::Downloading | Phase::Restarting)
}

impl Updater {
    pub fn new(current: Version, source: Arc<dyn ReleaseSource>, installer: Arc<dyn AppInstaller>, library: Arc<LibraryService>) -> Self {
        let state = Mutex::new(State { phase: Phase::Idle, release: None });
        Updater { current, source, installer, library, state, downloaded: AtomicU64::new(0) }
    }

    pub fn status(&self) -> UpdateStatus {
        let s = lock(&self.state);
        UpdateStatus { current: self.current, phase: s.phase.clone(), release: s.release.clone(), downloaded: self.downloaded.load(Ordering::Relaxed) }
    }

    /// Asks whether there is a newer version. An older or equal one is never offered.
    pub fn check(&self) -> UpdateStatus {
        if !busy(&lock(&self.state).phase) {
            let found = self.source.latest();
            let mut s = lock(&self.state);
            if !busy(&s.phase) {
                (s.phase, s.release) = match found {
                    Ok(Some(r)) if r.version > self.current => (Phase::Available, Some(r)),
                    Ok(_) => (Phase::UpToDate, None),
                    Err(e) => (Phase::Failed(e), None),
                };
            }
        }
        self.status()
    }

    /// Reserves the update (only one at a time) before `run`.
    pub fn begin(&self) -> Result<Release, Error> {
        let mut s = lock(&self.state);
        if busy(&s.phase) {
            return Err(Error::BadRequest("Ya se está actualizando".into()));
        }
        let Some(r) = s.release.clone() else { return Err(Error::BadRequest("No hay ninguna versión nueva".into())) };
        self.downloaded.store(0, Ordering::Relaxed);
        s.phase = Phase::Downloading;
        Ok(r)
    }

    /// Downloads, checks and installs the version reserved with `begin`, and starts it. If it
    /// returns true the app must close now; otherwise nothing has changed and `status` says why.
    pub fn run(&self, release: &Release) -> bool {
        let done = self.install(release);
        let mut s = lock(&self.state);
        s.phase = match &done {
            Ok(()) => Phase::Restarting,
            Err(e) => Phase::Failed(e.clone()),
        };
        done.is_ok()
    }

    fn install(&self, release: &Release) -> Result<(), String> {
        let to = self.installer.staging();
        let sha256 = self.source.download(release, &to, &|n| self.downloaded.store(n, Ordering::Relaxed)).inspect_err(|_| self.installer.clean_up())?;
        if !sha256.eq_ignore_ascii_case(&release.sha256) {
            self.installer.clean_up();
            return Err("El archivo descargado no coincide con el publicado, así que no se ha instalado.".into());
        }
        // wait for whoever is moving files, and let nobody start: the app is about to close
        let op = self.library.pause();
        self.installer.install()?;
        self.installer.relaunch()?;
        std::mem::forget(op);
        Ok(())
    }

    /// Once the app has started well, what the last update left behind can go.
    pub fn started(&self) {
        self.installer.clean_up();
    }
}
