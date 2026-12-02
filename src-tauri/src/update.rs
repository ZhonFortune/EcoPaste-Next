use std::{sync::LazyLock, time::Duration};

use anyhow::Context;
use regex::Regex;
use reqwest::StatusCode;
use semver::Version;

use crate::core::Result;

const LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/ZhonFortune/EcoPaste-Next/releases/latest";
pub(crate) const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub current_version: String,
    pub update: Option<UpdateMetadata>,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMetadata {
    pub version: String,
    pub release_url: String,
}

#[derive(serde::Deserialize)]
struct GitHubRelease {
    tag_name: String,
}

/// Checks the latest published release without downloading or installing anything.
pub async fn check(current: &Version) -> Result<AppUpdateStatus> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = reqwest::Client::builder()
        .user_agent("EcoPaste-Next")
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .context("failed to configure GitHub Releases client")?;
    let response = client
        .get(LATEST_RELEASE_API)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .context("GitHub Releases request failed")?;

    let update = match response.status() {
        StatusCode::NOT_FOUND => None,
        StatusCode::OK => {
            let release = response
                .json::<GitHubRelease>()
                .await
                .context("invalid GitHub release response")?;
            release_update(current, &release.tag_name)?
        }
        status => return Err(anyhow::anyhow!("GitHub Releases returned HTTP {status}").into()),
    };

    Ok(AppUpdateStatus {
        current_version: current.to_string(),
        update,
    })
}

/// Extracts the numeric version using the same tag formats as the Release workflow.
fn release_update(current: &Version, tag: &str) -> Result<Option<UpdateMetadata>> {
    static RELEASE_TAG: LazyLock<Regex> = LazyLock::new(|| {
        let label = r"[A-Za-z0-9]+(?:[._-][A-Za-z0-9]+)*";
        let number = r"(?:0|[1-9][0-9]*)";
        let version = format!(r"{number}\.{number}\.{number}");

        Regex::new(&format!(
            r"\A(?:v({version})|{label}-v({version})(?:-{label})?)\z"
        ))
        .expect("valid release tag regex")
    });
    let captures = RELEASE_TAG
        .captures(tag)
        .context("unexpected GitHub release tag format")?;
    let numeric = captures
        .get(1)
        .or_else(|| captures.get(2))
        .context("release tag has no version")?;
    let version = Version::parse(numeric.as_str()).context("invalid GitHub release version")?;

    Ok(
        (version.cmp_precedence(current).is_gt()).then(|| UpdateMetadata {
            version: version.to_string(),
            release_url: format!("{PROJECT_URL}/releases/tag/{tag}"),
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_release_tags_and_keeps_original_tag_in_url() {
        let current = Version::new(1, 2, 3);

        for tag in ["v1.10.0", "stable-v1.10.0", "stable-v1.10.0-test"] {
            let update = release_update(&current, tag).unwrap().unwrap();
            assert_eq!(update.version, "1.10.0");
            assert_eq!(
                update.release_url,
                format!("{PROJECT_URL}/releases/tag/{tag}")
            );
        }
    }

    #[test]
    fn ignores_older_and_equal_releases() {
        let current = Version::new(1, 2, 3);

        for tag in ["v1.2.2", "stable-v1.2.3-test"] {
            assert!(release_update(&current, tag).unwrap().is_none());
        }
    }

    #[test]
    fn rejects_unexpected_release_tags() {
        for tag in ["1.2.3", "v01.2.3", "v1.2.3-test", "v1.2.3/extra"] {
            assert!(release_update(&Version::new(1, 0, 0), tag).is_err());
        }
    }
}
