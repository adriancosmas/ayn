//! Update check against GitHub Releases.
//!
//! ayn does not replace itself: it tells the user a newer release exists and
//! opens the download for their OS. Release asset names come from
//! `.github/workflows/release.yml`; keep the two in step.

use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;

pub const REPO: &str = "adriancosmas/ayn";
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// A release newer than the running version.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Available {
    pub version: String,
    /// The download for this OS and CPU, or the release page when none fits.
    pub url: String,
    pub notes_url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
}

/// `v1.2.3`, `1.2.3` or `1.2` → (1, 2, 3). Pre-release suffixes are ignored.
pub fn parse_version(s: &str) -> Option<(u64, u64, u64)> {
    let core = s.trim().trim_start_matches('v').split(['-', '+']).next()?;
    let mut parts = core.split('.').map(|p| p.parse::<u64>());
    let major = parts.next()?.ok()?;
    let minor = parts.next().unwrap_or(Ok(0)).ok()?;
    let patch = parts.next().unwrap_or(Ok(0)).ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(c), Some(r)) => c > r,
        _ => false,
    }
}

/// Asset name suffix the release workflow uses for this platform.
fn platform_suffix(os: &str, arch: &str) -> Option<String> {
    let os = match os {
        "windows" => "windows",
        "macos" => "macos",
        "linux" => "linux",
        _ => return None,
    };
    let arch = match arch {
        "x86_64" => "x86_64",
        "aarch64" => "aarch64",
        _ => return None,
    };
    Some(format!("{os}-{arch}"))
}

fn pick_asset<'a>(assets: &'a [Asset], os: &str, arch: &str) -> Option<&'a Asset> {
    let suffix = platform_suffix(os, arch)?;
    assets.iter().find(|a| a.name.starts_with("ayn-desktop-") && a.name.contains(&suffix))
}

/// Ask GitHub for the latest release. Blocking: run off the UI thread.
pub fn check() -> Result<Option<Available>> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .user_agent(concat!("ayn-desktop/", env!("CARGO_PKG_VERSION")))
        .build()
        .into();
    let response = agent
        .get(format!("https://api.github.com/repos/{REPO}/releases/latest"))
        .header("Accept", "application/vnd.github+json")
        .call();
    // 404: the repository has no published release yet, so nothing is newer.
    let mut response = match response {
        Err(ureq::Error::StatusCode(404)) => return Ok(None),
        other => other.context("could not reach GitHub")?,
    };
    let release: Release = response
        .body_mut()
        .read_json()
        .context("unexpected reply from GitHub")?;
    Ok(newer_release(release, CURRENT, std::env::consts::OS, std::env::consts::ARCH))
}

fn newer_release(release: Release, current: &str, os: &str, arch: &str) -> Option<Available> {
    if release.draft || release.prerelease || !is_newer(&release.tag_name, current) {
        return None;
    }
    let url = pick_asset(&release.assets, os, arch)
        .map(|a| a.browser_download_url.clone())
        .unwrap_or_else(|| release.html_url.clone());
    Some(Available {
        version: release.tag_name.trim_start_matches('v').to_owned(),
        url,
        notes_url: release.html_url,
    })
}

/// Release notes page for a version, for the "Updated" notice.
pub fn notes_url(version: &str) -> String {
    format!("https://github.com/{REPO}/releases/tag/v{version}")
}

#[cfg(test)]
mod tests {
    use super::{Asset, Release, is_newer, newer_release, parse_version};

    fn release(tag: &str, assets: &[&str]) -> Release {
        Release {
            tag_name: tag.into(),
            html_url: format!("https://github.com/x/y/releases/tag/{tag}"),
            draft: false,
            prerelease: false,
            assets: assets
                .iter()
                .map(|n| Asset { name: (*n).into(), browser_download_url: format!("https://dl/{n}") })
                .collect(),
        }
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some((1, 2, 3)));
        assert_eq!(parse_version("0.3"), Some((0, 3, 0)));
        assert_eq!(parse_version("1.0.0-beta.1"), Some((1, 0, 0)));
        assert_eq!(parse_version("nightly"), None);
        assert!(is_newer("v0.3.0", "0.2.9"));
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("garbage", "0.2.0"));
    }

    #[test]
    fn picks_platform_asset_or_page() {
        let names = [
            "ayn-desktop-0.3.0-windows-x86_64.zip",
            "ayn-desktop-0.3.0-macos-aarch64.zip",
            "ayn-desktop-0.3.0-linux-x86_64.tar.gz",
            "ayn-server-0.3.0-linux-x86_64.tar.gz",
        ];
        let a = newer_release(release("v0.3.0", &names), "0.2.0", "macos", "aarch64").unwrap();
        assert_eq!(a.version, "0.3.0");
        assert_eq!(a.url, "https://dl/ayn-desktop-0.3.0-macos-aarch64.zip");
        let b = newer_release(release("v0.3.0", &names), "0.2.0", "linux", "aarch64").unwrap();
        assert!(b.url.contains("/releases/tag/v0.3.0"), "falls back to the page");
        assert!(newer_release(release("v0.2.0", &names), "0.2.0", "linux", "x86_64").is_none());
        let mut pre = release("v9.0.0", &names);
        pre.prerelease = true;
        assert!(newer_release(pre, "0.2.0", "linux", "x86_64").is_none());
    }
}
