use std::{
    sync::LazyLock,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use regex::Regex;
use reqwest::{header, Client, StatusCode, Url};
use semver::Version;
use tauri::async_runtime::Mutex;

use crate::core::Result;

const RELEASES_API: &str = "https://api.github.com/repos/ZhonFortune/EcoPaste-Next/releases";
const GITHUB_API_VERSION: &str = "2022-11-28";
const STABLE_CHANNEL: &str = "stable";
const CACHE_TTL: Duration = Duration::from_secs(600);
const FAILURE_COOLDOWN: Duration = Duration::from_secs(60);
pub(crate) const PROJECT_URL: &str = env!("CARGO_PKG_REPOSITORY");

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub current_version: String,
    pub update: Option<UpdateMetadata>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMetadata {
    pub version: String,
    pub release_url: String,
}

#[derive(serde::Deserialize)]
struct GitHubRelease {
    tag_name: String,
    draft: bool,
}

#[derive(Default)]
struct ReleaseCheck {
    cached: Option<(Instant, Option<UpdateMetadata>)>,
    retry_at: Option<Instant>,
    cooldown: Duration,
}

/// Checks the build's release channel, sharing a cache and cooldown across callers.
pub async fn check(current: &Version) -> Result<AppUpdateStatus> {
    static CHECK: LazyLock<Mutex<ReleaseCheck>> = LazyLock::new(|| Mutex::new(Default::default()));

    let mut check = CHECK.lock().await;
    let now = Instant::now();
    let update = match &check.cached {
        Some((expires, update)) if now < *expires => update.clone(),
        _ => {
            if check.retry_at.is_some_and(|retry_at| now < retry_at) {
                return Err(
                    anyhow::anyhow!("GitHub Releases check is temporarily unavailable").into(),
                );
            }

            check.retry_at = None;
            let channel = option_env!("ECOPASTE_RELEASE_CHANNEL").unwrap_or(STABLE_CHANNEL);
            match fetch_update(current, channel, &mut check).await {
                Ok(update) => {
                    check.cached = Some((Instant::now() + CACHE_TTL, update.clone()));
                    check.cooldown = Duration::ZERO;
                    update
                }
                Err(error) => {
                    check.cooldown = (check.cooldown * 2).clamp(FAILURE_COOLDOWN, CACHE_TTL);
                    let cooldown = Instant::now() + check.cooldown;
                    check.retry_at =
                        Some(check.retry_at.map_or(cooldown, |retry| retry.max(cooldown)));
                    return Err(error.into());
                }
            }
        }
    };

    Ok(AppUpdateStatus {
        current_version: current.to_string(),
        update,
    })
}

/// Scans published releases sequentially because GitHub does not filter by tag prefix.
async fn fetch_update(
    current: &Version,
    channel: &str,
    check: &mut ReleaseCheck,
) -> anyhow::Result<Option<UpdateMetadata>> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = Client::builder()
        .user_agent("EcoPaste-Next")
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .build()
        .context("failed to configure GitHub Releases client")?;

    let mut newest = current.clone();
    let mut update = None;
    let mut next = Some(Url::parse(&format!("{RELEASES_API}?per_page=100"))?);
    while let Some(url) = next {
        if check
            .retry_at
            .is_some_and(|retry_at| Instant::now() < retry_at)
        {
            anyhow::bail!("GitHub Releases rate limit reached");
        }

        let response = client
            .get(url)
            .header(header::ACCEPT, "application/vnd.github+json")
            .header("x-github-api-version", GITHUB_API_VERSION)
            .send()
            .await
            .context("GitHub Releases request failed")?;
        check.retry_at =
            retry_delay(response.headers()).and_then(|delay| Instant::now().checked_add(delay));
        if response.status() != StatusCode::OK {
            anyhow::bail!("GitHub Releases returned HTTP {}", response.status());
        }

        next = next_release_page(response.headers())?;
        let releases = response
            .json::<Vec<GitHubRelease>>()
            .await
            .context("invalid GitHub releases response")?;
        for release in releases.into_iter().filter(|release| !release.draft) {
            let Some(version) = release_version(&release.tag_name, channel) else {
                continue;
            };
            if version.cmp_precedence(&newest).is_gt() {
                update = Some(UpdateMetadata {
                    version: version.to_string(),
                    release_url: format!("{PROJECT_URL}/releases/tag/{}", release.tag_name),
                });
                newest = version;
            }
        }
    }

    Ok(update)
}

/// Follows GitHub's pagination link while keeping requests on the API origin.
fn next_release_page(headers: &header::HeaderMap) -> anyhow::Result<Option<Url>> {
    for value in headers.get_all(header::LINK).iter() {
        for link in value.to_str()?.split(',') {
            let Some(url) = link.trim().strip_suffix(">; rel=\"next\"") else {
                continue;
            };
            let url = Url::parse(url.strip_prefix('<').context("invalid release page link")?)?;
            if url.scheme() != "https" || url.host_str() != Some("api.github.com") {
                anyhow::bail!("invalid release page origin");
            }
            return Ok(Some(url));
        }
    }

    Ok(None)
}

/// Applies the most restrictive of GitHub's retry and quota reset headers.
fn retry_delay(headers: &header::HeaderMap) -> Option<Duration> {
    let header_seconds = |name| headers.get(name)?.to_str().ok()?.parse::<u64>().ok();
    let retry_after = header_seconds("retry-after");
    let quota_reset = (header_seconds("x-ratelimit-remaining") == Some(0))
        .then(|| {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_secs();
            Some(header_seconds("x-ratelimit-reset")?.saturating_sub(now))
        })
        .flatten();

    retry_after.max(quota_reset).map(Duration::from_secs)
}

/// Parses supported release tags and treats unprefixed version tags as stable.
fn release_version(tag: &str, channel: &str) -> Option<Version> {
    static RELEASE_TAG: LazyLock<Regex> = LazyLock::new(|| {
        let label = r"[A-Za-z0-9]+(?:[._-][A-Za-z0-9]+)*";
        let number = r"(?:0|[1-9][0-9]*)";
        let version = format!(r"{number}\.{number}\.{number}");

        Regex::new(&format!(
            r"\A(?:v({version})|(test|preview|stable)-v({version})(?:-{label})?)\z"
        ))
        .expect("valid release tag regex")
    });
    let captures = RELEASE_TAG.captures(tag)?;
    let tag_channel = captures
        .get(2)
        .map_or(STABLE_CHANNEL, |capture| capture.as_str());
    if tag_channel != channel {
        return None;
    }

    let numeric = captures.get(1).or_else(|| captures.get(3))?;
    Version::parse(numeric.as_str()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_matching_channels_and_legacy_stable_tags() {
        for (tag, channel) in [
            ("v1.10.0", "stable"),
            ("stable-v1.10.0", "stable"),
            ("stable-v1.10.0-upstream", "stable"),
            ("preview-v1.10.0-rc.1", "preview"),
            ("test-v1.10.0", "test"),
        ] {
            assert_eq!(release_version(tag, channel), Some(Version::new(1, 10, 0)));
        }
    }

    #[test]
    fn ignores_other_channels() {
        for (tag, channel) in [
            ("v1.10.0", "preview"),
            ("stable-v1.10.0", "preview"),
            ("test-v1.10.0-stable", "stable"),
            ("preview-v1.10.0", "stable"),
        ] {
            assert!(release_version(tag, channel).is_none());
        }
    }

    #[test]
    fn rejects_unexpected_release_tags() {
        for tag in [
            "1.2.3",
            "v01.2.3",
            "v1.2.3-test",
            "v1.2.3/extra",
            "nightly-v1.2.3",
        ] {
            assert!(release_version(tag, STABLE_CHANNEL).is_none());
        }
    }
}
