use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const APP_REPO: &str = "T58574/snarta-llm-harness-gui";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const HTTP_TIMEOUT_SECS: u64 = 20;
const DOWNLOAD_TIMEOUT_SECS: u64 = 300;
const TRUSTED_DL_PREFIX: &str =
    "https://github.com/T58574/snarta-llm-harness-gui/releases/download/";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppUpdateInfo {
    pub version: String,
    pub tag: String,
    pub html_url: String,
    pub installer_name: String,
    pub installer_url: String,
    pub installer_size: u64,
    pub sha256_url: Option<String>,
    pub notes: String,
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
}

pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    let core = trimmed.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    match (parse_semver(current), parse_semver(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    let target = asset_name.trim().to_ascii_lowercase();
    for line in sums_text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let hash = parts.next()?;
        let name = parts.next()?.trim_start_matches('*').to_ascii_lowercase();
        if hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit()) && name == target {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn is_trusted_download_url(url: &str) -> bool {
    url.starts_with(TRUSTED_DL_PREFIX)
}

pub fn check_latest_update() -> io::Result<Option<AppUpdateInfo>> {
    let url = format!("https://api.github.com/repos/{APP_REPO}/releases/latest");
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(HTTP_TIMEOUT_SECS)))
        .build();
    let agent: ureq::Agent = config.into();
    let ua = format!("snarta/{CURRENT_VERSION}");
    let mut resp = agent
        .get(&url)
        .header("User-Agent", &ua)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28")
        .call()
        .map_err(|e| io::Error::other(format!("update check failed: {e}")))?;
    let rel: GhRelease = resp
        .body_mut()
        .read_json()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, format!("bad release JSON: {e}")))?;
    if rel.draft || rel.prerelease {
        return Ok(None);
    }
    let version = rel.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    if !is_newer_version(CURRENT_VERSION, &version) {
        return Ok(None);
    }
    let installer = rel
        .assets
        .iter()
        .find(|a| {
            let l = a.name.to_ascii_lowercase();
            l.ends_with("-setup.exe") && is_trusted_download_url(&a.browser_download_url)
        })
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "installer asset not found in latest release"))?;
    let sha256_url = rel
        .assets
        .iter()
        .find(|a| {
            a.name.eq_ignore_ascii_case("SHA256SUMS.txt")
                && is_trusted_download_url(&a.browser_download_url)
        })
        .map(|a| a.browser_download_url.clone());

    Ok(Some(AppUpdateInfo {
        version,
        tag: rel.tag_name,
        html_url: rel.html_url,
        installer_name: installer.name.clone(),
        installer_url: installer.browser_download_url.clone(),
        installer_size: installer.size,
        sha256_url,
        notes: rel.body,
    }))
}

pub fn download_and_verify_installer(update: &AppUpdateInfo) -> io::Result<PathBuf> {
    if !is_trusted_download_url(&update.installer_url) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "untrusted installer download URL",
        ));
    }
    let sums_url = update.sha256_url.as_deref().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "release is missing SHA256SUMS.txt; refusing unverified install",
        )
    })?;
    if !is_trusted_download_url(sums_url) {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "untrusted SHA256SUMS download URL",
        ));
    }

    let ua = format!("snarta/{CURRENT_VERSION}");
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(DOWNLOAD_TIMEOUT_SECS)))
        .build();
    let agent: ureq::Agent = config.into();

    let mut sums_resp = agent
        .get(sums_url)
        .header("User-Agent", &ua)
        .call()
        .map_err(|e| io::Error::other(format!("failed to fetch SHA256SUMS.txt: {e}")))?;
    let sums_text = sums_resp
        .body_mut()
        .read_to_string()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e.to_string()))?;
    let expected_hash = parse_sha256_for_asset(&sums_text, &update.installer_name)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "installer hash missing from SHA256SUMS.txt"))?;

    let update_dir = std::env::temp_dir().join("snarta-update");
    fs::create_dir_all(&update_dir)?;
    let safe_name: String = update
        .installer_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .collect();
    if safe_name.is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid installer filename"));
    }
    let dest = update_dir.join(safe_name);

    let mut resp = agent
        .get(&update.installer_url)
        .header("User-Agent", &ua)
        .call()
        .map_err(|e| io::Error::other(format!("installer download failed: {e}")))?;
    let mut reader = resp.body_mut().as_reader();
    let mut file = File::create(&dest)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n])?;
    }
    file.flush()?;
    drop(file);

    let actual_hash = format!("{:x}", hasher.finalize());
    if actual_hash != expected_hash {
        let _ = fs::remove_file(&dest);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("SHA-256 mismatch (expected {expected_hash}, got {actual_hash})"),
        ));
    }

    Ok(dest)
}

#[cfg(windows)]
pub fn launch_installer(installer_path: &Path) -> io::Result<()> {
    std::process::Command::new(installer_path).spawn()?;
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_installer(_installer_path: &Path) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "installer launch is only supported on Windows",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_correctly() {
        assert!(is_newer_version("0.1.0", "0.2.0"));
        assert!(is_newer_version("0.1.0", "v0.1.1"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0"));
        assert!(!is_newer_version("0.2.0", "bad"));
    }

    #[test]
    fn parses_sha256sums_line() {
        let sums = "cb0d137218dac23fbe5b5adb68062d3622e1a3372148e2feb615b10c153b6884  Snarta_0.2.0_x64-setup.exe\n";
        assert_eq!(
            parse_sha256_for_asset(sums, "Snarta_0.2.0_x64-setup.exe").as_deref(),
            Some("cb0d137218dac23fbe5b5adb68062d3622e1a3372148e2feb615b10c153b6884")
        );
        assert_eq!(parse_sha256_for_asset(sums, "other.exe"), None);
    }

    #[test]
    fn rejects_untrusted_download_urls() {
        assert!(is_trusted_download_url(
            "https://github.com/T58574/snarta-llm-harness-gui/releases/download/v0.2.0/Snarta_0.2.0_x64-setup.exe"
        ));
        assert!(!is_trusted_download_url(
            "https://evil.example/Snarta_0.2.0_x64-setup.exe"
        ));
    }
}
