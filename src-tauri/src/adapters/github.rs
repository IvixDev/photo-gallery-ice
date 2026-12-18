//! `ReleaseSource` on GitHub: the app's published releases. Only its own repository, only over
//! HTTPS (checked by Windows itself), and only with the SHA-256 GitHub gives for the file.
use crate::domain::version::Version;
use crate::ports::{Release, ReleaseSource};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::Agent;

const REPO: &str = "IvixDev/photo-gallery-ice";
const ASSET: &str = "Galeria-de-Fotos.exe";
/// The app is about 16 MB; anything far bigger is not the app.
const MAX_SIZE: u64 = 200 * 1024 * 1024;

pub struct GitHubReleases {
    api: String,
    /// what the address of the page and of the download must start with
    site: String,
    agent: Agent,
}

fn agent(https_only: bool) -> Agent {
    Agent::config_builder()
        .https_only(https_only)
        .user_agent("Galeria-de-Fotos")
        .timeout_connect(Some(Duration::from_secs(15)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(30 * 60)))
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
        .build()
        .into()
}

impl GitHubReleases {
    pub fn official() -> Self {
        GitHubReleases { api: format!("https://api.github.com/repos/{REPO}/releases/latest"), site: format!("https://github.com/{REPO}/releases/"), agent: agent(true) }
    }

    /// A stand-in server on this PC, for the tests.
    pub fn local(base: &str) -> Self {
        assert!(base.starts_with("http://127.0.0.1:"));
        GitHubReleases { api: format!("{base}/latest"), site: format!("{base}/"), agent: agent(false) }
    }

    /// Reads GitHub's answer. A release without our executable or its SHA-256 can't be installed.
    fn parse(&self, json: &str) -> Result<Option<Release>, String> {
        let odd = || "La respuesta de GitHub no es la esperada.".to_string();
        let v: Value = serde_json::from_str(json).map_err(|_| odd())?;
        let version = v["tag_name"].as_str().and_then(Version::parse).ok_or_else(odd)?;
        let Some(asset) = v["assets"].as_array().and_then(|a| a.iter().find(|a| a["name"] == ASSET)) else { return Ok(None) };
        let sha256 = asset["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit())).ok_or_else(odd)?;
        let size = asset["size"].as_u64().filter(|s| (1..=MAX_SIZE).contains(s)).ok_or_else(odd)?;
        let ours = |u: &Value| u.as_str().filter(|u| u.starts_with(&self.site)).map(String::from).ok_or_else(odd);
        Ok(Some(Release { version, page: ours(&v["html_url"])?, download: ours(&asset["browser_download_url"])?, size, sha256: sha256.to_lowercase() }))
    }
}

impl ReleaseSource for GitHubReleases {
    fn latest(&self) -> Result<Option<Release>, String> {
        let mut res = match self.agent.get(&self.api).header("accept", "application/vnd.github+json").call() {
            Ok(r) => r,
            Err(ureq::Error::StatusCode(404)) => return Ok(None),
            Err(ureq::Error::StatusCode(403 | 429)) => return Err("GitHub no admite más consultas por ahora. Prueba dentro de un rato.".into()),
            Err(e) => {
                eprintln!("[galeria] looking for updates: {e}");
                return Err("No se ha podido consultar GitHub. Comprueba la conexión a internet.".into());
            }
        };
        let text = res.body_mut().with_config().limit(4 << 20).read_to_string().map_err(|_| "La respuesta de GitHub no es la esperada.")?;
        self.parse(&text)
    }

    fn download(&self, r: &Release, to: &Path, progress: &dyn Fn(u64)) -> Result<String, String> {
        let cut = |e: String| {
            eprintln!("[galeria] downloading the update: {e}");
            "La descarga se ha interrumpido. Vuelve a intentarlo.".to_string()
        };
        let mut file = File::create(to).map_err(|e| format!("No se puede escribir en la carpeta de la app: {e}"))?;
        let mut res = self.agent.get(&r.download).call().map_err(|e| cut(e.to_string()))?;
        let mut body = res.body_mut().with_config().limit(r.size + 1).reader();
        let mut hash = Sha256::new();
        let mut buf = vec![0u8; 64 * 1024];
        let mut total = 0u64;
        loop {
            let n = body.read(&mut buf).map_err(|e| cut(e.to_string()))?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| format!("No se ha podido guardar la descarga: {e}"))?;
            total += n as u64;
            progress(total);
        }
        if total != r.size {
            return Err(cut(format!("{total} bytes of {}", r.size)));
        }
        file.sync_all().map_err(|e| e.to_string())?;
        Ok(hex::encode(hash.finalize()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn answer(change: impl FnOnce(&mut Value)) -> Result<Option<Release>, String> {
        let mut v = json!({
            "tag_name": "v1.4.0", "html_url": "https://github.com/IvixDev/photo-gallery-ice/releases/tag/v1.4.0",
            "assets": [
                { "name": "Galeria-de-Fotos.exe.sha256", "size": 87 },
                { "name": "Galeria-de-Fotos.exe", "size": 100, "digest": format!("sha256:{}", "AB".repeat(32)),
                  "browser_download_url": "https://github.com/IvixDev/photo-gallery-ice/releases/download/v1.4.0/Galeria-de-Fotos.exe" },
            ],
        });
        change(&mut v);
        GitHubReleases::official().parse(&v.to_string())
    }

    #[test]
    fn reads_a_release() {
        let r = answer(|_| {}).unwrap().unwrap();
        assert_eq!((r.version, r.size, r.sha256), (Version(1, 4, 0), 100, "ab".repeat(32)));
        assert_eq!(answer(|v| v["assets"] = json!([])), Ok(None));
    }

    #[test]
    fn refuses_what_it_cannot_trust() {
        assert!(answer(|v| v["assets"][1]["digest"] = Value::Null).is_err(), "no SHA-256");
        assert!(answer(|v| v["assets"][1]["digest"] = json!("sha256:abc")).is_err());
        assert!(answer(|v| v["assets"][1]["size"] = json!(10_000_000_000u64)).is_err());
        for url in ["https://evil.example/Galeria-de-Fotos.exe", "http://github.com/IvixDev/photo-gallery-ice/releases/x", "https://github.com/other/repo/releases/x"] {
            assert!(answer(|v| v["assets"][1]["browser_download_url"] = json!(url)).is_err(), "{url}");
            assert!(answer(|v| v["html_url"] = json!(url)).is_err(), "{url}");
        }
        assert!(answer(|v| v["tag_name"] = json!("nightly")).is_err());
        assert!(GitHubReleases::official().parse("<html>").is_err());
    }
}
