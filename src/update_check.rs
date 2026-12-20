//! "New version available" badge (F2). Asks GitHub for the latest release at the start, at most
//! once an hour, and on the button in Settings, which also shows why a check failed.
//! It never downloads or replaces the exe: the badge only opens the release page.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The site's own address, which forwards to the page of the last release. The API has the same
/// answer, but only 60 times an hour for everyone behind one address (a provider, a VPN).
const LATEST_RELEASE: &str = "https://github.com/Kansikoru/rimworld-mod-manager/releases/latest";
pub const RELEASES_PAGE: &str = "https://github.com/Kansikoru/rimworld-mod-manager/releases";
pub const REPO_PAGE: &str = "https://github.com/Kansikoru/rimworld-mod-manager";
const CHECK_EVERY_SECS: u64 = 60 * 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LatestRelease {
    /// Release tag, e.g. "v2.1.0".
    pub tag: String,
    /// Release page on GitHub.
    pub url: String,
}

/// Result of the last check, so the badge shows at once, before GitHub answers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateCache {
    /// Unix time of the last successful check.
    pub checked_at: u64,
    pub latest: Option<LatestRelease>,
}

pub fn cache_path() -> PathBuf {
    crate::game_install::manager_data_dir().join("update_check.json")
}

pub fn load_cache(path: &Path) -> UpdateCache {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn save_cache(path: &Path, cache: &UpdateCache) {
    if let Ok(text) = serde_json::to_string_pretty(cache) {
        let _ = std::fs::write(path, text);
    }
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// An hour has passed since the last check (or the clock went back).
pub fn needs_check(cache: &UpdateCache, now: u64) -> bool {
    cache.checked_at > now || now - cache.checked_at >= CHECK_EVERY_SECS
}

/// "v2.0.10" -> [2, 0, 10]. A suffix such as "-beta" is ignored.
pub fn parse_version(s: &str) -> Option<Vec<u32>> {
    let core = s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next()?;
    core.split('.').map(|part| part.parse().ok()).collect()
}

/// Compares numbers, not text: 2.0.10 is newer than 2.0.9, and 2.1 equals 2.1.0.
pub fn is_newer(latest: &str, current: &str) -> bool {
    let (Some(mut a), Some(mut b)) = (parse_version(latest), parse_version(current)) else {
        return false;
    };
    let len = a.len().max(b.len());
    a.resize(len, 0);
    b.resize(len, 0);
    a > b
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The error without the long address in front of it, which says nothing to the player.
fn without_address(error: &str) -> String {
    let short = error.strip_prefix(LATEST_RELEASE).unwrap_or(error);
    short.trim_start_matches(':').trim().to_string()
}

/// The release whose page `location` is; anything else (a provider's own page) is no answer.
fn release_at(location: &str) -> Option<LatestRelease> {
    let tag = location.strip_prefix(RELEASES_PAGE)?.strip_prefix("/tag/")?;
    parse_version(tag)?;
    Some(LatestRelease {
        tag: tag.to_string(),
        url: location.to_string(),
    })
}

fn fetch_latest() -> Result<LatestRelease, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        // The address it forwards to is the answer; the page itself isn't needed.
        .redirects(0)
        .build();
    let response = agent
        .head(LATEST_RELEASE)
        .set(
            "User-Agent",
            concat!("rimworld-mod-manager/", env!("CARGO_PKG_VERSION")),
        )
        .call()
        .map_err(|e| without_address(&e.to_string()))?;
    response
        .header("Location")
        .and_then(release_at)
        .ok_or_else(|| format!("HTTP {}", response.status()))
}

/// Asks GitHub (background thread) and remembers the answer; an error leaves the old one.
pub fn check_now(cache_file: &Path) -> Result<LatestRelease, String> {
    let latest = fetch_latest()?;
    save_cache(
        cache_file,
        &UpdateCache {
            checked_at: now_secs(),
            latest: Some(latest.clone()),
        },
    );
    Ok(latest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(parse_version("v2.0.10"), Some(vec![2, 0, 10]));
        assert_eq!(parse_version("2.1.0-beta"), Some(vec![2, 1, 0]));
        assert_eq!(parse_version("latest"), None);
        assert!(is_newer("v2.0.10", "2.0.9"));
        assert!(is_newer("v2.1", "2.0.4"));
        assert!(!is_newer("v2.0.4", "2.0.4"));
        assert!(!is_newer("v2.1", "2.1.0"));
        assert!(!is_newer("v2.0.3", "2.0.4"));
        assert!(!is_newer("nightly", "2.0.4"));
    }

    #[test]
    fn an_error_is_shown_without_the_address() {
        let error = format!("{LATEST_RELEASE}: status code 403");
        assert_eq!(without_address(&error), "status code 403");
        assert_eq!(without_address("timed out"), "timed out");
    }

    #[test]
    fn only_a_release_page_is_an_answer() {
        let url = format!("{RELEASES_PAGE}/tag/v2.2.6");
        assert_eq!(
            release_at(&url),
            Some(LatestRelease {
                tag: "v2.2.6".into(),
                url: url.clone()
            })
        );
        assert_eq!(release_at(RELEASES_PAGE), None, "no releases");
        assert_eq!(release_at("https://example.org/blocked"), None);
        assert_eq!(release_at(&format!("{RELEASES_PAGE}/tag/nightly")), None);
    }

    #[test]
    #[ignore = "asks GitHub"]
    fn github_names_the_last_release() {
        let latest = fetch_latest().unwrap();
        assert!(!is_newer("2.2.6", &latest.tag), "{latest:?}");
    }

    #[test]
    fn checks_once_an_hour() {
        let hour = 60 * 60;
        let cache = UpdateCache {
            checked_at: 1_000_000,
            latest: None,
        };
        assert!(!needs_check(&cache, 1_000_000 + hour - 1));
        assert!(needs_check(&cache, 1_000_000 + hour));
        assert!(needs_check(&cache, 999_000), "clock went back");
        assert!(needs_check(&UpdateCache::default(), 1_000_000), "never checked");
    }

    #[test]
    fn cache_roundtrip() {
        let path = std::env::temp_dir().join(format!("rwmm_update_{}.json", std::process::id()));
        let cache = UpdateCache {
            checked_at: 42,
            latest: Some(LatestRelease {
                tag: "v9.9.9".into(),
                url: "https://example.org".into(),
            }),
        };
        save_cache(&path, &cache);
        assert_eq!(load_cache(&path), cache);
        let _ = std::fs::remove_file(&path);
        assert_eq!(load_cache(&path), UpdateCache::default());
    }
}
