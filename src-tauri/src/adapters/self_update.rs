//! `AppInstaller` on Windows. A running executable can't be overwritten, but it can be renamed:
//! Galeria.exe becomes Galeria.exe.old, the download takes its name, and the new one starts and
//! removes the old one. If anything fails half-way, the old one gets its name back.
use crate::ports::AppInstaller;
use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Tells the new executable to wait for the old one to close.
pub const AFTER_UPDATE: &str = "--after-update";

pub struct ExeInstaller {
    exe: PathBuf,
    args: Vec<OsString>,
}

fn with_suffix(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// A rename that insists for a couple of seconds: an antivirus may still be reading a new file.
fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    for _ in 0..10 {
        if fs::rename(from, to).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    fs::rename(from, to)
}

impl ExeInstaller {
    /// `exe`: this executable's path, taken at startup (the file may be renamed later).
    /// `args`: what it was started with, to start the new one the same way.
    pub fn new(exe: PathBuf, args: impl IntoIterator<Item = OsString>) -> Self {
        ExeInstaller { exe, args: args.into_iter().filter(|a| a != AFTER_UPDATE).collect() }
    }

    fn old(&self) -> PathBuf {
        with_suffix(&self.exe, ".old")
    }
}

impl AppInstaller for ExeInstaller {
    fn staging(&self) -> PathBuf {
        with_suffix(&self.exe, ".new")
    }

    fn install(&self) -> Result<(), String> {
        let (new, old) = (self.staging(), self.old());
        let mut head = [0u8; 2];
        let program = fs::File::open(&new).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"MZ";
        if !program {
            let _ = fs::remove_file(&new);
            return Err("El archivo descargado no es un programa de Windows.".into());
        }
        let _ = fs::remove_file(&old);
        rename(&self.exe, &old).map_err(|e| format!("No se ha podido cambiar el programa: {e}"))?;
        if let Err(e) = rename(&new, &self.exe) {
            let _ = rename(&old, &self.exe);
            let _ = fs::remove_file(&new);
            return Err(format!("No se ha podido cambiar el programa: {e}"));
        }
        Ok(())
    }

    fn relaunch(&self) -> Result<(), String> {
        // the new one waits for its input to end, which Windows does when this process is gone
        match Command::new(&self.exe).args(&self.args).arg(AFTER_UPDATE).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
            Ok(child) => {
                std::mem::forget(child.stdin);
                Ok(())
            }
            Err(e) => {
                // it can't start: go back to the one that works
                let bad = self.staging();
                if rename(&self.exe, &bad).is_ok() {
                    let _ = rename(&self.old(), &self.exe);
                    let _ = fs::remove_file(&bad);
                }
                Err(format!("La versión nueva no arranca, así que se mantiene la actual: {e}"))
            }
        }
    }

    fn clean_up(&self) {
        let _ = fs::remove_file(self.staging());
        let _ = fs::remove_file(self.old());
    }
}

/// In the new executable: waits (30 s at most) until the old one has closed and let go of the port.
pub fn wait_for_the_old_one() {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        let _ = tx.send(());
    });
    let _ = rx.recv_timeout(Duration::from_secs(30));
    std::thread::sleep(Duration::from_millis(300));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> (tempfile::TempDir, ExeInstaller) {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("Galeria.exe");
        fs::write(&exe, "MZ old").unwrap();
        (d, ExeInstaller::new(exe, []))
    }

    #[test]
    fn swaps_and_cleans_up() {
        let (_d, i) = app();
        fs::write(i.staging(), "MZ new").unwrap();
        i.install().unwrap();
        assert_eq!(fs::read_to_string(&i.exe).unwrap(), "MZ new");
        assert_eq!(fs::read_to_string(i.old()).unwrap(), "MZ old", "kept until the new one starts");
        i.clean_up();
        assert!(!i.old().exists() && !i.staging().exists() && i.exe.exists());
    }

    #[test]
    fn what_is_not_a_program_is_not_installed() {
        let (_d, i) = app();
        fs::write(i.staging(), "<html>").unwrap();
        assert!(i.install().is_err());
        assert_eq!(fs::read_to_string(&i.exe).unwrap(), "MZ old");
        assert!(!i.staging().exists());
    }

    #[test]
    fn one_that_does_not_start_is_rolled_back() {
        let (_d, i) = app();
        fs::write(i.staging(), "MZ but not really").unwrap();
        i.install().unwrap();
        assert!(i.relaunch().is_err());
        assert_eq!(fs::read_to_string(&i.exe).unwrap(), "MZ old");
        assert!(!i.old().exists() && !i.staging().exists());
    }

    #[cfg(windows)]
    #[test]
    fn works_while_the_executable_is_running() {
        let d = tempfile::tempdir().unwrap();
        let exe = d.path().join("app.exe");
        let sys = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32").join("PING.EXE");
        fs::copy(&sys, &exe).unwrap();
        let mut running = Command::new(&exe).args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let i = ExeInstaller::new(exe.clone(), []);
        fs::write(i.staging(), "MZ new").unwrap();
        let res = i.install();
        let _ = running.kill();
        let _ = running.wait();
        res.unwrap();
        assert_eq!(fs::read_to_string(&exe).unwrap(), "MZ new");
    }
}
