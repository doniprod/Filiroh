//! Recherche publique en lecture seule. La WebView n’a accès à aucun client HTTP.
use anyhow::{Context, Result, bail, ensure};
use reqwest::{Client, StatusCode, redirect::Policy};
use semver::Version;
use serde::Deserialize;
use serde_json::{Value, json};
use std::time::Duration;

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

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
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
    fn package(self, assets: &[Asset], version: &Version) -> bool {
        let (base, extension) = match self {
            Self::Windows => ("Filiroh-Windows-x64", "zip"),
            Self::Android => ("Filiroh-Android", "apk"),
        };
        let plain = format!("{base}.{extension}");
        let numbered = format!("{base}-{version}.{extension}");
        assets.iter().any(|a| {
            a.state == "uploaded"
                && a.size != 0
                && (a.name.eq_ignore_ascii_case(&plain) || a.name.eq_ignore_ascii_case(&numbered))
        })
    }
}

fn select(body: &[u8], platform: Platform, installed: &Version) -> Result<Value> {
    let releases: Vec<Release> = serde_json::from_slice(body)
        .context("Réponse de GitHub illisible. Réessayez plus tard.")?;
    let latest = releases
        .into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| {
            let version = stable_version(&r.tag_name)?;
            platform
                .package(&r.assets, &version)
                .then_some((version, r.tag_name))
        })
        .max_by(|a, b| a.0.cmp(&b.0));
    let Some((version, tag)) = latest else {
        return Ok(json!({"status":"empty", "version":null, "tag":null}));
    };
    Ok(json!({
        "status": if &version > installed { "available" } else { "current" },
        "version": version.to_string(), "tag": tag
    }))
}

fn client() -> Result<Client> {
    // Même fournisseur Rustls qu’Iroh, sans changer la configuration globale.
    let tls = iroh::tls::CaTlsConfig::embedded().client_config(iroh::tls::default_provider())?;
    Ok(Client::builder()
        .tls_backend_preconfigured(tls)
        .https_only(true)
        .redirect(Policy::none())
        .user_agent("Filiroh")
        .connect_timeout(Duration::from_secs(4))
        .timeout(Duration::from_secs(8))
        .build()?)
}

pub(super) async fn check() -> Result<Value> {
    let mut response = client()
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
    select(&body, platform, &Version::parse(env!("CARGO_PKG_VERSION"))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::App;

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
            json!({"status":"available", "tag":"v0.6.10", "version":"0.6.10"})
        );
        assert_eq!(
            select(&body, Platform::Android, &current)?,
            json!({"status":"available", "tag":"0.7.0", "version":"0.7.0"})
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
        let result = check().await?;
        println!("GitHub {result}");
        assert!(matches!(
            result["status"].as_str(),
            Some("available" | "current" | "empty")
        ));
        Ok(())
    }
}
