//! Recherche publique en lecture seule. La WebView n’a accès à aucun client HTTP.
use crate::App;
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use ed25519_dalek::{Signature, VerifyingKey};
use parking_lot::Mutex;
use reqwest::{Client, StatusCode, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    time::Duration,
};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

const KEY: &str = "38Q+bzxn+o9fLbUCwVHbapN08O0f8E2XTrexULWqQeU=";
const SIGNATURES: &str = "Filiroh-Signatures.json";
const MAX_PACKAGE: u64 = 256 * 1024 * 1024;
const BAD_PACKAGE: &str = "Mise à jour à retélécharger. Le fichier est absent ou endommagé.";
const INVALID_SIGNATURE: &str = "Signature de la mise à jour invalide. Installation bloquée.";

const RELEASES: &str = "https://api.github.com/repos/doniprod/Filiroh/releases?per_page=30";
const MAX_BYTES: usize = 1024 * 1024;
const UNREACHABLE: &str = "GitHub est inaccessible. Vérifiez votre connexion et réessayez.";

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize, Clone)]
struct Asset {
    name: String,
    state: String,
    size: u64,
    digest: Option<String>,
}

fn stable_version(tag: &str) -> Option<Version> {
    if tag.len() > 64 {
        return None;
    }
    let version = Version::parse(tag.strip_prefix('v').unwrap_or(tag)).ok()?;
    (version.pre.is_empty() && version.build.is_empty()).then_some(version)
}

/// Reconstruire l’adresse depuis un numéro validé, sans suivre de lien fourni
/// par une publication, un correspondant ou la page locale.
pub fn release_url(tag: &str) -> Result<String> {
    ensure!(stable_version(tag).is_some(), "Numéro de version invalide.");
    Ok(format!(
        "https://github.com/doniprod/Filiroh/releases/tag/{tag}"
    ))
}

#[derive(Clone, Copy)]
enum Platform {
    Windows,
    Android,
}

impl Platform {
    fn package(self, assets: &[Asset], version: &Version) -> Option<Asset> {
        let (base, extension) = match self {
            Self::Windows => ("Filiroh-Windows-x64", "zip"),
            Self::Android => ("Filiroh-Android", "apk"),
        };
        let plain = format!("{base}.{extension}");
        let numbered = format!("{base}-{version}.{extension}");
        assets
            .iter()
            .find(|a| {
                a.state == "uploaded"
                    && a.size != 0
                    && (a.name.eq_ignore_ascii_case(&plain)
                        || a.name.eq_ignore_ascii_case(&numbered))
            })
            .cloned()
    }
}

#[derive(Clone)]
struct Offer {
    tag: String,
    version: Version,
    package: Asset,
}

fn latest(body: &[u8], platform: Platform) -> Result<Option<Offer>> {
    let releases: Vec<Release> = serde_json::from_slice(body)
        .context("Réponse de GitHub illisible. Réessayez plus tard.")?;
    let latest = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = stable_version(&r.tag_name)?;
            let package = platform.package(&r.assets, &version)?;
            Some(Offer {
                version,
                tag: r.tag_name,
                package,
            })
        })
        .max_by(|a, b| a.version.cmp(&b.version));
    Ok(latest)
}

fn status(offer: Option<&Offer>, installed: &Version, ready: bool) -> Value {
    let Some(offer) = offer else {
        return json!({"status":"empty", "version":null, "tag":null});
    };
    json!({
        "status": if &offer.version > installed { "available" } else { "current" },
        "version": offer.version.to_string(), "tag": offer.tag,
        "size": offer.package.size, "ready":ready
    })
}

fn client(download: bool) -> Result<Client> {
    // Même fournisseur Rustls qu’Iroh, sans changer la configuration globale.
    let tls = iroh::tls::CaTlsConfig::embedded().client_config(iroh::tls::default_provider())?;
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .redirect(if download {
            Policy::custom(|attempt| {
                let url = attempt.url();
                if attempt.previous().len() <= 3 && allowed_redirect(url) {
                    attempt.follow()
                } else {
                    attempt.stop()
                }
            })
        } else {
            Policy::none()
        })
        .user_agent("Filiroh")
        .connect_timeout(Duration::from_secs(if download { 10 } else { 4 }))
        .read_timeout(Duration::from_secs(40))
        .timeout(Duration::from_secs(if download { 25 * 60 } else { 8 }))
        .build()?)
}

fn allowed_redirect(url: &reqwest::Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && matches!(
            url.host_str(),
            Some("release-assets.githubusercontent.com" | "objects.githubusercontent.com")
        )
}

async fn check() -> Result<Option<Offer>> {
    let mut response = client(false)
        .context("Impossible de préparer la connexion à GitHub.")?
        .get(RELEASES)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context(UNREACHABLE)?;
    match response.status() {
        StatusCode::OK => (),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => {
            bail!("GitHub limite les vérifications. Réessayez plus tard.")
        }
        _ => bail!("Vérification indisponible sur GitHub. Réessayez plus tard."),
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.context(UNREACHABLE)? {
        ensure!(
            chunk.len() <= MAX_BYTES - body.len(),
            "Réponse de GitHub trop volumineuse."
        );
        body.extend_from_slice(&chunk);
    }
    let platform = if cfg!(target_os = "android") {
        Platform::Android
    } else {
        Platform::Windows
    };
    latest(&body, platform)
}

fn installed() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("version Cargo")
}

#[derive(Default)]
pub(super) struct Manager {
    offer: Mutex<Option<Offer>>,
    transfer: Mutex<Option<Arc<Download>>>,
    operation: tokio::sync::Mutex<()>,
}

struct Download {
    tag: String,
    total: u64,
    received: AtomicU64,
    cancel: CancellationToken,
}

impl Manager {
    fn pending(&self, tag: &str) -> Result<Offer> {
        self.offer
            .lock()
            .as_ref()
            .filter(|o| o.tag == tag && o.version > installed())
            .cloned()
            .context("Version indisponible. Relancez la recherche de mises à jour.")
    }

    pub(super) fn progress(&self, tag: &str, cancel: bool) -> Result<Value> {
        let current = self.transfer.lock();
        let download = current
            .as_ref()
            .filter(|d| d.tag == tag)
            .context("Aucun téléchargement de mise à jour en cours.")?;
        if cancel {
            download.cancel.cancel();
        }
        Ok(json!({"downloaded":download.received.load(Relaxed), "total":download.total}))
    }
}

fn hex_digest(hash: Sha256) -> String {
    let mut result = String::with_capacity(64);
    for byte in hash.finalize() {
        std::fmt::Write::write_fmt(&mut result, format_args!("{byte:02x}")).unwrap();
    }
    result
}

fn update_dir(profile: &Path) -> PathBuf {
    profile.join("MisesAJour")
}

fn open_dir(profile: &Path) -> Result<PathBuf> {
    let dir = update_dir(profile);
    if !dir.exists() {
        fs::create_dir(&dir)?;
    }
    ensure!(
        dir.symlink_metadata()?.file_type().is_dir() && dir.canonicalize()? == dir,
        "Dossier de mise à jour non valide."
    );
    Ok(dir)
}

fn package_path(dir: &Path, version: &Version) -> PathBuf {
    let suffix = if cfg!(target_os = "android") {
        "apk"
    } else {
        "zip"
    };
    dir.join(format!("Filiroh-{version}.{suffix}"))
}

// Seuls le cache de la version déjà installée et les temporaires appartenant
// au moteur sont retirés. Les téléchargements de l'utilisateur restent intacts.
pub(super) fn cleanup(profile: &Path) {
    if !update_dir(profile).is_dir() {
        return;
    }
    let Ok(dir) = open_dir(profile) else {
        return;
    };
    let current = package_path(&dir, &installed());
    let _ = fs::remove_file(current.with_extension("sig"));
    let _ = fs::remove_file(current);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with(".filiroh-update-") && name.ends_with(".part") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

impl Offer {
    fn asset_url(&self, name: &str) -> String {
        // Nom issu de la liste fermée de Platform::package, tag SemVer validé.
        format!(
            "https://github.com/doniprod/Filiroh/releases/download/{}/{name}",
            self.tag
        )
    }

    fn digest(&self) -> Result<&str> {
        self.package
            .digest
            .as_deref()
            .and_then(|d| d.strip_prefix("sha256:"))
            .filter(|d| d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit()))
            .context("Empreinte de la mise à jour absente ou incorrecte.")
    }

    // Même format que SignerMisesAJour.cjs. La signature lie le fichier à la
    // plateforme, au numéro de version et à la taille publiés.
    fn message(&self) -> Result<String> {
        Ok(format!(
            "Filiroh-v1\n{}\n{}\n{}\n{}\n",
            self.tag,
            self.package.name,
            self.package.size,
            self.digest()?
        ))
    }

    fn verify(&self, signature: &[u8], key: &VerifyingKey) -> Result<()> {
        let signature =
            Signature::from_slice(signature).map_err(|_| anyhow::anyhow!(INVALID_SIGNATURE))?;
        key.verify_strict(self.message()?.as_bytes(), &signature)
            .map_err(|_| anyhow::anyhow!(INVALID_SIGNATURE))
    }

    fn verified_file(&self, profile: &Path, key: &VerifyingKey) -> Result<File> {
        let dir = open_dir(profile)?;
        let path = package_path(&dir, &self.version);
        let proof = path.with_extension("sig");
        ensure!(
            proof.symlink_metadata()?.is_file() && proof.metadata()?.len() == 64,
            BAD_PACKAGE
        );
        self.verify(&fs::read(proof)?, key)?;
        ensure!(path.symlink_metadata()?.is_file(), BAD_PACKAGE);
        let mut opts = File::options();
        opts.read(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(1); // aucune modification pendant l'extraction
        }
        let mut file = opts.open(&path)?;
        ensure!(
            file.metadata()?.len() == self.package.size && self.package.size <= MAX_PACKAGE,
            BAD_PACKAGE
        );
        let mut hash = Sha256::new();
        let mut block = vec![0; 128 * 1024];
        loop {
            let n = file.read(&mut block)?;
            if n == 0 {
                break;
            }
            hash.update(&block[..n]);
        }
        ensure!(hex_digest(hash) == self.digest()?, BAD_PACKAGE);
        file.rewind()?;
        Ok(file)
    }

    async fn signature(&self, client: &Client) -> Result<Vec<u8>> {
        let mut response = client
            .get(self.asset_url(SIGNATURES))
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .context(UNREACHABLE)?;
        ensure!(
            response.status() == StatusCode::OK,
            "La signature de cette version n’est pas disponible. Réessayez plus tard."
        );
        let mut data = Vec::new();
        while let Some(chunk) = response.chunk().await.context(UNREACHABLE)? {
            ensure!(data.len() + chunk.len() <= 8192, INVALID_SIGNATURE);
            data.extend_from_slice(&chunk);
        }
        let document: Value = serde_json::from_slice(&data).context(INVALID_SIGNATURE)?;
        let encoded = document
            .get(&self.package.name)
            .and_then(Value::as_str)
            .context(INVALID_SIGNATURE)?;
        STANDARD.decode(encoded).context(INVALID_SIGNATURE)
    }

    async fn fetch(&self, profile: &Path, active: &Download) -> Result<()> {
        ensure!(
            self.package.size > 0 && self.package.size <= MAX_PACKAGE,
            "Taille de mise à jour non prise en charge."
        );
        let client = client(true).context(UNREACHABLE)?;
        let signature = self.signature(&client).await?;
        self.verify(&signature, &public_key()?)?;
        let response = client
            .get(self.asset_url(&self.package.name))
            .send()
            .await
            .context(UNREACHABLE)?;
        self.save(profile, active, &signature, response).await
    }

    async fn save(
        &self,
        profile: &Path,
        active: &Download,
        signature: &[u8],
        mut response: reqwest::Response,
    ) -> Result<()> {
        ensure!(
            response.status() == StatusCode::OK,
            "Téléchargement de la mise à jour indisponible."
        );
        ensure!(
            response
                .content_length()
                .is_none_or(|n| n == self.package.size),
            BAD_PACKAGE
        );
        let dir = open_dir(profile).context("Impossible de créer le dossier de mise à jour.")?;
        let dest = package_path(&dir, &self.version);
        let tmp = tempfile::Builder::new()
            .prefix(".filiroh-update-")
            .suffix(".part")
            .tempfile_in(&dir)
            .context("Impossible de créer le fichier de mise à jour.")?;
        let (file, tmp) = tmp.into_parts();
        let mut out =
            tokio::io::BufWriter::with_capacity(256 * 1024, tokio::fs::File::from_std(file));
        let mut hash = Sha256::new();
        let mut bytes = 0;
        const DISK: &str = "Échec d’écriture de la mise à jour. Vérifiez l’espace disque.";
        while let Some(chunk) = response.chunk().await.context(UNREACHABLE)? {
            bytes += chunk.len() as u64;
            ensure!(bytes <= self.package.size, BAD_PACKAGE);
            hash.update(&chunk);
            out.write_all(&chunk).await.context(DISK)?;
            active.received.store(bytes, Relaxed);
        }
        ensure!(
            bytes == self.package.size && hex_digest(hash) == self.digest()?,
            BAD_PACKAGE
        );
        out.flush().await.context(DISK)?;
        out.get_ref().sync_all().await.context(DISK)?;
        drop(out);
        let mut proof = tempfile::NamedTempFile::new_in(&dir).context(DISK)?;
        proof.write_all(signature).context(DISK)?;
        proof.persist(dest.with_extension("sig")).context(DISK)?;
        tmp.persist(dest).context(DISK)?;
        Ok(())
    }
}

fn public_key() -> Result<VerifyingKey> {
    let raw = STANDARD.decode(KEY)?;
    let bytes = <[u8; 32]>::try_from(raw.as_slice())?;
    VerifyingKey::from_bytes(&bytes).map_err(|_| anyhow::anyhow!(INVALID_SIGNATURE))
}

const BUSY: &str = "Une opération de mise à jour est déjà en cours.";
impl App {
    pub(super) async fn check_updates(&self) -> Result<Value> {
        let manager = &self.0.updates;
        let _guard = manager.operation.try_lock().context(BUSY)?;
        let offer = check().await?;
        let current = installed();
        let ready = if let Some(latest) = offer.clone().filter(|o| o.version > current) {
            let profile = self.0.profile.clone();
            tokio::task::spawn_blocking(move || {
                let path = package_path(&update_dir(&profile), &latest.version);
                path.exists()
                    && public_key()
                        .and_then(|key| latest.verified_file(&profile, &key))
                        .is_ok()
            })
            .await?
        } else {
            false
        };
        let result = status(offer.as_ref(), &current, ready);
        *manager.offer.lock() = offer;
        Ok(result)
    }

    pub(super) async fn download_update(&self, tag: &str) -> Result<Value> {
        let manager = &self.0.updates;
        let _guard = manager.operation.try_lock().context(BUSY)?;
        let offer = manager.pending(tag)?;
        let active = Arc::new(Download {
            tag: tag.to_owned(),
            total: offer.package.size,
            received: AtomicU64::default(),
            cancel: CancellationToken::new(),
        });
        *manager.transfer.lock() = Some(active.clone());
        let result = tokio::select! {
            biased;
            _=active.cancel.cancelled()=>Err(anyhow::anyhow!("Téléchargement annulé.")),
            result=offer.fetch(&self.0.profile,&active)=>result,
        };
        *manager.transfer.lock() = None;
        result?;
        Ok(Value::Null)
    }

    pub fn transfers_active(&self) -> bool {
        !self.0.jobs.lock().is_empty()
    }

    pub fn verified_update(&self, tag: &str) -> Result<File> {
        let manager = &self.0.updates;
        let _guard = manager.operation.try_lock().context(BUSY)?;
        ensure!(
            !self.transfers_active(),
            "Attendez la fin des transferts ou mettez-les en pause avant d’installer."
        );
        manager
            .pending(tag)?
            .verified_file(&self.0.profile, &public_key()?)
            .context(BAD_PACKAGE)
    }

    #[cfg(target_os = "android")]
    pub(super) fn android_update(&self, tag: &str) -> Result<Value> {
        let _file = self.verified_update(tag)?;
        let version = stable_version(tag).context(BAD_PACKAGE)?;
        Ok(json!(package_path(&update_dir(&self.0.profile), &version)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    fn example(data: &[u8]) -> Offer {
        let mut hash = Sha256::new();
        hash.update(data);
        Offer {
            tag: "v30.0.0".to_string(),
            version: Version::new(30, 0, 0),
            package: Asset {
                name: "Filiroh-Windows-x64.zip".to_string(),
                size: data.len() as u64,
                state: "uploaded".to_string(),
                digest: Some(format!("sha256:{}", hex_digest(hash))),
            },
        }
    }

    #[test]
    fn only_release_storage_can_receive_redirects() {
        assert!(allowed_redirect(
            &"https://release-assets.githubusercontent.com/file"
                .parse()
                .unwrap()
        ));
        for invalid in [
            "http://release-assets.githubusercontent.com/",
            "https://objects.githubusercontent.com:4567/",
            "https://objects.githubusercontent.com@example.com/",
            "https://release-assets.githubusercontent.com.fake.example.com/",
            "https://127.0.0.1/",
        ] {
            assert!(!allowed_redirect(&invalid.parse().unwrap()));
        }
    }

    #[test]
    fn signature_binds_tag_filename_size_and_digest() -> Result<()> {
        let key = SigningKey::from_bytes(&[18; 32]);
        let offer = example(b"update");
        let proof = key.sign(offer.message()?.as_bytes()).to_bytes();
        offer.verify(&proof, &key.verifying_key())?;
        assert!(offer.verify(&proof, &public_key()?).is_err());
        assert!(offer.verify(&proof[..59], &key.verifying_key()).is_err());
        for what in 0..4 {
            let mut other = offer.clone();
            match what {
                0 => other.tag = "v31.0.0".into(),
                1 => other.package.name = "Filiroh-Android.apk".into(),
                2 => other.package.size += 1,
                _ => other.package.digest = example(b"alter!").package.digest,
            }
            assert!(other.verify(&proof, &key.verifying_key()).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn staged_package_rechecked_before_install_and_corrupt_download_refused() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let profile = temp.path().canonicalize()?;
        let offer = example(b"update");
        let key = SigningKey::from_bytes(&[22; 32]);
        let proof = key.sign(offer.message()?.as_bytes()).to_bytes();
        let active = Download {
            tag: offer.tag.clone(),
            total: 6,
            received: AtomicU64::default(),
            cancel: CancellationToken::new(),
        };
        let response = |data: &'static str| reqwest::Response::from(http::Response::new(data));
        for invalid in ["edit!!", "short", "too long"] {
            assert!(
                offer
                    .save(&profile, &active, &proof, response(invalid))
                    .await
                    .is_err()
            );
            assert_eq!(fs::read_dir(update_dir(&profile))?.count(), 0);
        }
        offer
            .save(&profile, &active, &proof, response("update"))
            .await?;
        assert_eq!(active.received.load(Relaxed), 6);
        let path = package_path(&update_dir(&profile), &offer.version);
        let mut data = String::new();
        offer
            .verified_file(&profile, &key.verifying_key())?
            .read_to_string(&mut data)?;
        assert_eq!(data, "update");
        fs::write(&path, "alter!")?;
        assert!(offer.verified_file(&profile, &key.verifying_key()).is_err());
        fs::write(&path, "update")?;
        fs::write(path.with_extension("sig"), [0; 64])?;
        assert!(offer.verified_file(&profile, &key.verifying_key()).is_err());
        Ok(())
    }

    #[test]
    fn only_the_current_offer_can_be_downloaded_or_cancelled() {
        let manager = Manager::default();
        let mut offer = example(b"update");
        let tag = &offer.tag;
        assert!(manager.pending(tag).is_err());
        *manager.offer.lock() = Some(offer.clone());
        assert!(manager.pending(tag).is_ok());
        assert!(manager.pending("v1.0.0").is_err());
        offer.version = installed();
        *manager.offer.lock() = Some(offer.clone());
        assert!(manager.pending(tag).is_err());
        let task = Arc::new(Download {
            tag: tag.clone(),
            total: 6,
            received: AtomicU64::new(3),
            cancel: CancellationToken::new(),
        });
        *manager.transfer.lock() = Some(task.clone());
        assert!(manager.progress("wrong", true).is_err());
        assert!(!task.cancel.is_cancelled());
        assert_eq!(
            manager.progress(tag, false).unwrap(),
            json!({"downloaded":3,"total":6})
        );
        manager.progress(tag, true).unwrap();
        assert!(task.cancel.is_cancelled());
    }
    fn select(body: &[u8], platform: Platform, installed: &Version) -> Result<Value> {
        Ok(status(latest(body, platform)?.as_ref(), installed, false))
    }

    fn release(tag: &str, file: &str) -> Value {
        json!({
            "tag_name": tag, "prerelease": false, "draft": false,
            "assets": [{"name":file,"size":128,"state":"uploaded"}]
        })
    }

    #[test]
    fn newest_stable_package_per_platform() -> Result<()> {
        let current = Version::new(0, 6, 9);
        let windows = "Filiroh-Windows-x64.zip";
        let mut draft = release("2.0.0", windows);
        draft["draft"] = true.into();
        let mut preview = release("v1.0.0", "Filiroh-Android.apk");
        preview["prerelease"] = true.into();
        let body = serde_json::to_vec(&[
            release("0.7.0", "Filiroh-Android-0.7.0.apk"),
            release("v0.6.10", windows),
            release("v0.6.9", windows),
            release("v0.8.0-rc.1", windows),
            release("0.8.0", "Filiroh-Android-0.7.0.apk"),
            release("v3.0.0", "Filiroh-sources.zip"),
            preview,
            draft,
        ])?;
        assert_eq!(
            select(&body, Platform::Windows, &current)?,
            json!({"status":"available", "tag":"v0.6.10", "version":"0.6.10","ready":false,"size":128})
        );
        assert_eq!(
            select(&body, Platform::Android, &current)?,
            json!({"status":"available", "tag":"0.7.0", "version":"0.7.0","ready":false,"size":128})
        );
        for installed in [Version::new(0, 7, 0), Version::new(0, 7, 1)] {
            assert_eq!(
                select(&body, Platform::Android, &installed)?["status"],
                "current"
            );
        }
        Ok(())
    }

    #[test]
    fn missing_incomplete_or_invalid_releases() -> Result<()> {
        let current = Version::new(0, 6, 4);
        let mut pending = release("v1.0.0", "Filiroh-Android.apk");
        pending["assets"][0]["state"] = "new".into();
        let mut empty = release("v1.0.1", "Filiroh-Android.apk");
        empty["assets"][0]["size"] = 0.into();
        let body =
            serde_json::to_vec(&[pending, empty, release("v0.7.0", "Filiroh-Windows-x64.zip")])?;
        for data in [body.as_slice(), b"[]"] {
            assert_eq!(
                select(data, Platform::Android, &current)?,
                json!({"status":"empty", "version":null, "tag":null})
            );
        }
        assert!(select(b"{}", Platform::Windows, &current).is_err());
        assert!(select(b"<html>", Platform::Windows, &current).is_err());
        Ok(())
    }

    #[test]
    fn only_a_validated_release_can_be_opened() -> Result<()> {
        assert_eq!(
            release_url("v0.7.0")?,
            "https://github.com/doniprod/Filiroh/releases/tag/v0.7.0"
        );
        for tag in [
            "",
            "v2",
            "1.2.3+build",
            "1.2.3-rc",
            "vv1.2.3",
            "v1.2.3\n",
            "v1.0.0?x",
            "../1.0.0",
            "https://example.net",
        ] {
            assert!(release_url(tag).is_err(), "{tag}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn local_profile_skips_automatic_checks() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let app = App::open(dir.path().into(), dir.path().join("test")).await?;
        for manual in [Value::Null, json!(false), json!("true")] {
            let err = app
                .command(json!({"cmd":"check_updates","manual":manual}))
                .await
                .unwrap_err();
            assert!(err.to_string().contains("mode local"));
        }
        let url = app
            .command(json!({"cmd":"open_release", "tag":"1.0.0", "url":"https://example.net"}))
            .await?;
        assert_eq!(
            url,
            "https://github.com/doniprod/Filiroh/releases/tag/1.0.0"
        );
        app.shutdown().await;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "interroge le dépôt public Filiroh sur GitHub"]
    async fn live_github_releases() -> Result<()> {
        let result = status(check().await?.as_ref(), &installed(), false);
        println!("GitHub {result}");
        assert!(matches!(
            result["status"].as_str(),
            Some("available" | "current" | "empty")
        ));
        Ok(())
    }
}
