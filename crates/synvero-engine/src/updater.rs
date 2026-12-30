use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use sha2::{Digest, Sha256};
use synvero_core::UpdateCheckResult;

const GITHUB_LATEST_RELEASE_API: &str =
    "https://api.github.com/repos/TomateMozzarella/Synvero/releases/latest";
const ALLOWED_DOWNLOAD_PREFIX: &str = "https://github.com/TomateMozzarella/Synvero/releases/";

#[derive(Debug, Deserialize)]
struct GitHubAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Debug, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

fn fetch_latest_release(current_version: &str) -> Result<GitHubRelease, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();

    let resp = agent
        .get(GITHUB_LATEST_RELEASE_API)
        .set("User-Agent", &format!("Synvero/{current_version}"))
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("Failed to reach GitHub Releases: {e}"))?;

    resp.into_json()
        .map_err(|e| format!("Invalid GitHub release payload: {e}"))
}

fn select_asset(assets: &[GitHubAsset], portable_mode: bool) -> Option<&GitHubAsset> {
    if cfg!(windows) {
        if portable_mode {
            assets
                .iter()
                .find(|a| a.name.ends_with("-windows-x64-portable.zip"))
        } else {
            assets.iter().find(|a| a.name.ends_with("-setup.exe"))
        }
    } else {
        assets
            .iter()
            .find(|a| a.name.ends_with(".AppImage") || a.name.ends_with(".deb"))
    }
}

/// Checks GitHub Releases for a newer version of Synvero.
pub fn check_for_updates(
    current_version: &str,
    portable_mode: bool,
) -> Result<UpdateCheckResult, String> {
    let release = fetch_latest_release(current_version)?;
    let latest = release.tag_name.trim_start_matches('v').to_string();
    let update_available = is_newer_version(current_version, &latest);
    let selected = select_asset(&release.assets, portable_mode);

    Ok(UpdateCheckResult {
        current_version: current_version.to_string(),
        latest_version: latest,
        update_available,
        release_url: release.html_url,
        release_notes: release.body,
        asset_name: selected.map(|a| a.name.clone()),
        download_url: selected.map(|a| a.browser_download_url.clone()),
    })
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct UpdateProgressEvent {
    pub phase: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub percent: u8,
}

/// Downloads the latest release asset from GitHub, verifies its SHA-256 checksum against
/// `SHA256SUMS.txt` (when published in the release), and launches the silent upgrade.
pub fn download_and_install_update(
    current_version: &str,
    portable_mode: bool,
) -> Result<String, String> {
    download_and_install_update_with_progress(current_version, portable_mode, |_| {})
}

/// Same as `download_and_install_update`, emitting progress events during download,
/// SHA-256 verification, and installer launch.
pub fn download_and_install_update_with_progress<F>(
    current_version: &str,
    portable_mode: bool,
    mut on_progress: F,
) -> Result<String, String>
where
    F: FnMut(UpdateProgressEvent),
{
    let release = fetch_latest_release(current_version)?;
    let latest = release.tag_name.trim_start_matches('v').to_string();
    if !is_newer_version(current_version, &latest) {
        return Err(format!("Already up to date (v{current_version})."));
    }

    let asset = select_asset(&release.assets, portable_mode)
        .ok_or_else(|| "No compatible release asset found for this platform.".to_string())?;
    if !asset
        .browser_download_url
        .starts_with(ALLOWED_DOWNLOAD_PREFIX)
    {
        return Err("Refusing to download update from untrusted URL.".to_string());
    }

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(120))
        .build();

    // P1-17: SHA256SUMS.txt verification is strictly mandatory — refuse to install without a valid checksum.
    let expected_sha256 = release
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.txt")
        .and_then(|sums_asset| {
            if !sums_asset
                .browser_download_url
                .starts_with(ALLOWED_DOWNLOAD_PREFIX)
            {
                return None;
            }
            let text = agent
                .get(&sums_asset.browser_download_url)
                .set("User-Agent", &format!("Synvero/{current_version}"))
                .call()
                .ok()?
                .into_string()
                .ok()?;
            parse_sha256_for_asset(&text, &asset.name)
        })
        .ok_or_else(|| {
            format!(
                "Refusing to install {}: SHA256SUMS.txt checksum is missing or unreadable in release v{latest}.",
                asset.name
            )
        })?;

    let update_dir = std::env::temp_dir().join("synvero-update");
    fs::create_dir_all(&update_dir)
        .map_err(|e| format!("Failed to create temp update folder: {e}"))?;
    let dest_path: PathBuf = update_dir.join(&asset.name);

    let resp = agent
        .get(&asset.browser_download_url)
        .set("User-Agent", &format!("Synvero/{current_version}"))
        .call()
        .map_err(|e| format!("Failed to download {}: {e}", asset.name))?;

    let total_bytes = resp
        .header("Content-Length")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .filter(|&n| n > 0);

    on_progress(UpdateProgressEvent {
        phase: "downloading".to_string(),
        downloaded_bytes: 0,
        total_bytes,
        percent: 0,
    });

    let mut reader = resp.into_reader();
    let mut file = File::create(&dest_path)
        .map_err(|e| format!("Failed to write {}: {e}", dest_path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut downloaded: u64 = 0;
    let mut last_emit = std::time::Instant::now();
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("Download read error: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("Write error: {e}"))?;
        hasher.update(&buf[..n]);
        downloaded += n as u64;
        if last_emit.elapsed() >= Duration::from_millis(80) {
            let percent = total_bytes
                .map(|tot| ((downloaded.saturating_mul(100)) / tot).min(100) as u8)
                .unwrap_or(0);
            on_progress(UpdateProgressEvent {
                phase: "downloading".to_string(),
                downloaded_bytes: downloaded,
                total_bytes,
                percent,
            });
            last_emit = std::time::Instant::now();
        }
    }
    file.flush().map_err(|e| format!("Flush error: {e}"))?;
    drop(file);

    on_progress(UpdateProgressEvent {
        phase: "verifying".to_string(),
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: 100,
    });

    let actual_hex = format!("{:x}", hasher.finalize());
    if let Err(err) = verify_update_checksum(Some(&expected_sha256), &actual_hex, &asset.name) {
        let _ = fs::remove_file(&dest_path);
        return Err(err);
    }
    tracing::info!(asset = %asset.name, sha256 = %actual_hex, "Update SHA-256 verified");

    on_progress(UpdateProgressEvent {
        phase: "installing".to_string(),
        downloaded_bytes: downloaded,
        total_bytes: total_bytes.or(Some(downloaded)),
        percent: 100,
    });

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if portable_mode {
            // For portable mode, open the folder containing the verified ZIP so the user
            // or a follow-up script can extract safely without risking ./data.
            let _ = std::process::Command::new("explorer")
                .args(["/select,", &dest_path.display().to_string()])
                .spawn();
            Ok(format!(
                "Downloaded & verified {} in {}",
                asset.name,
                dest_path.display()
            ))
        } else {
            // Run Inno Setup silent upgrade. synvero.iss stops running synvero & daemon safely
            // and relaunches synvero.exe visibly upon completion.
            std::process::Command::new(&dest_path)
                .args(["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
                .map_err(|e| format!("Failed to launch installer: {e}"))?;
            Ok(format!("Installing Synvero v{latest}..."))
        }
    }

    #[cfg(not(windows))]
    {
        Ok(format!(
            "Downloaded & verified {} to {}",
            asset.name,
            dest_path.display()
        ))
    }
}

pub fn verify_update_checksum(
    expected_sha256: Option<&str>,
    actual_hex: &str,
    asset_name: &str,
) -> Result<(), String> {
    let expected = expected_sha256.ok_or_else(|| {
        format!(
            "Refusing to install {asset_name}: SHA256SUMS.txt checksum is missing or unreadable."
        )
    })?;
    if !actual_hex.eq_ignore_ascii_case(expected) {
        return Err(format!(
            "SHA-256 verification failed for {asset_name} (expected {expected}, got {actual_hex})"
        ));
    }
    Ok(())
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*');
        if name == asset_name && hash.len() == 64 {
            return Some(hash.to_lowercase());
        }
    }
    None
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

    #[test]
    fn parses_sha256sums_line() {
        let sums = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  Synvero_0.9.0_x64-setup.exe\n";
        assert_eq!(
            parse_sha256_for_asset(sums, "Synvero_0.9.0_x64-setup.exe").as_deref(),
            Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        );
        assert!(parse_sha256_for_asset(sums, "other.exe").is_none());
    }

    #[test]
    fn p1_17_rejects_missing_or_mismatched_update_checksum() {
        let valid = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let other = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        assert!(verify_update_checksum(None, valid, "Synvero-setup.exe").is_err());
        assert!(verify_update_checksum(Some(valid), other, "Synvero-setup.exe").is_err());
        assert!(verify_update_checksum(Some(valid), valid, "Synvero-setup.exe").is_ok());
    }
}
