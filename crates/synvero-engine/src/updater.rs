use std::time::Duration;

use serde::Deserialize;
use synvero_core::UpdateCheckResult;

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/TomateMozzarella/Synvero/releases/latest";

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
}

/// Checks GitHub Releases for a newer version of Synvero.
pub fn check_for_updates(current_version: &str) -> Result<UpdateCheckResult, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();

    let resp = agent
        .get(GITHUB_LATEST_RELEASE_API)
        .set("User-Agent", &format!("Synvero/{current_version}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Failed to reach GitHub Releases: {e}"))?;

    let release: GitHubRelease = resp
        .into_json()
        .map_err(|e| format!("Invalid GitHub release payload: {e}"))?;

    let latest = release.tag_name.trim_start_matches('v').to_string();
    let update_available = is_newer_version(current_version, &latest);

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: latest,
        update_available,
        release_url: release.html_url,
        release_notes: release.body,
    })
}

pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let parse = |s: &str| -> (u32, u32, u32) {
        let clean = s.trim().trim_start_matches('v');
        let mut parts = clean
            .split(|c: char| !c.is_ascii_digit())
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<u32>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    };
    parse(candidate) > parse(current)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_accurately() {
        assert!(is_newer_version("0.4.0", "0.5.0"));
        assert!(is_newer_version("0.5.0", "v0.5.1"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(!is_newer_version("0.5.0", "0.5.0"));
        assert!(!is_newer_version("0.5.0", "0.4.9"));
    }
}
