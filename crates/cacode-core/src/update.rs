//! Self-update: fetch the latest GitHub release, verify its SHA-256, extract
//! the matching binary and replace the running executable safely.

use anyhow::{anyhow, Result};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::io::Cursor;
use std::path::{Path, PathBuf};

const REPO: &str = "cecepazhar/cacode";
const API_LATEST: &str = "https://api.github.com/repos/cecepazhar/cacode/releases/latest";

#[derive(Debug, Clone)]
pub struct ReleaseAsset {
    pub name: String,
    pub url: String,
    pub checksum_url: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Release {
    pub tag: String,
    pub version: String,
    pub asset: ReleaseAsset,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// Target triple matching the names produced by `.github/workflows/release.yml`.
pub fn target_triple() -> &'static str {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    { "x86_64-unknown-linux-gnu" }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    { "aarch64-unknown-linux-gnu" }
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    { "aarch64-apple-darwin" }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    { "x86_64-apple-darwin" }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    { "x86_64-pc-windows-msvc" }
    #[cfg(not(any(
        all(target_os = "linux", target_arch = "x86_64"),
        all(target_os = "linux", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "aarch64"),
        all(target_os = "macos", target_arch = "x86_64"),
        all(target_os = "windows", target_arch = "x86_64"),
    )))]
    { "unsupported" }
}

pub fn is_newer(current: &str, latest: &str) -> bool {
    let a = numeric_version(current);
    let b = numeric_version(latest);
    b > a
}

fn numeric_version(v: &str) -> Vec<u64> {
    v.trim()
        .trim_start_matches('v')
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .split('.')
        .map(|p| p.parse::<u64>().unwrap_or(0))
        .collect()
}

pub fn parse_checksum(text: &str) -> Option<String> {
    let first = text.split_whitespace().next()?;
    if first.len() == 64 && first.chars().all(|c| c.is_ascii_hexdigit()) {
        Some(first.to_ascii_lowercase())
    } else {
        None
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

async fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .user_agent(concat!("cacode/", env!("CARGO_PKG_VERSION")))
        .build()?)
}

pub async fn fetch_latest() -> Result<Release> {
    let c = client().await?;
    let resp = c.get(API_LATEST).send().await?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(anyhow!(
            "no published release found for {}. Self-update needs at least one GitHub release; download manually from https://github.com/{}/releases",
            REPO, REPO
        ));
    }
    if !resp.status().is_success() {
        return Err(anyhow!(
            "GitHub release lookup failed ({}). Rate-limited? Try again later or download manually from https://github.com/{}/releases",
            resp.status(),
            REPO
        ));
    }
    let body: Value = resp.json().await?;
    let tag = body.get("tag_name").and_then(|v| v.as_str()).ok_or_else(|| anyhow!("release has no tag_name"))?;
    let version = tag.trim_start_matches('v').to_string();
    let target = target_triple();
    if target == "unsupported" {
        return Err(anyhow!("self-update is not supported on this platform/arch"));
    }
    let assets = body.get("assets").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let asset_name = assets
        .iter()
        .filter_map(|a| a.get("name").and_then(|v| v.as_str()))
        .find(|n| n.contains(target) && (n.ends_with(".tar.gz") || n.ends_with(".zip")))
        .ok_or_else(|| anyhow!("no release asset for target {}", target))?;
    let asset_url = assets
        .iter()
        .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(asset_name))
        .and_then(|a| a.get("browser_download_url").and_then(|v| v.as_str()))
        .ok_or_else(|| anyhow!("asset {} has no download url", asset_name))?;
    let base = asset_name.trim_end_matches(".tar.gz").trim_end_matches(".zip");
    let checksum_name = format!("{}.sha256", base);
    let checksum_url = assets
        .iter()
        .find(|a| a.get("name").and_then(|v| v.as_str()) == Some(checksum_name.as_str()))
        .and_then(|a| a.get("browser_download_url").and_then(|v| v.as_str()))
        .map(|s| s.to_string());
    Ok(Release {
        tag: tag.to_string(),
        version,
        asset: ReleaseAsset { name: asset_name.to_string(), url: asset_url.to_string(), checksum_url },
    })
}

pub async fn run(check_only: bool, force: bool) -> Result<()> {
    let rel = fetch_latest().await?;
    let current = current_version();
    println!("cacode {} → latest {}", current, rel.version);
    if !force && !is_newer(current, &rel.version) {
        println!("Already up to date.");
        return Ok(());
    }
    if check_only {
        println!("Update available: {} ({})", rel.version, rel.asset.name);
        return Ok(());
    }

    let c = client().await?;
    let bytes = c.get(&rel.asset.url).send().await?.error_for_status()?.bytes().await?;
    if let Some(cu) = &rel.asset.checksum_url {
        let text = c.get(cu).send().await?.error_for_status()?.text().await?;
        let expected = parse_checksum(&text).ok_or_else(|| anyhow!("malformed SHA-256 file from release"))?;
        let actual = sha256_hex(&bytes);
        if expected != actual {
            return Err(anyhow!("checksum mismatch: expected {}, got {}", expected, actual));
        }
        println!("Checksum verified (sha256 {}…).", &actual[..12]);
    } else {
        println!("Warning: release has no .sha256 asset; skipping checksum verification.");
    }

    let temp = std::env::temp_dir().join(format!("cacode-update-{}-{}", std::process::id(), chrono::Utc::now().timestamp()));
    std::fs::create_dir_all(&temp)?;
    let extracted = if rel.asset.name.ends_with(".tar.gz") {
        extract_tar_gz(&bytes, &temp)?
    } else if rel.asset.name.ends_with(".zip") {
        extract_zip(&bytes, &temp)?
    } else {
        return Err(anyhow!("unsupported archive type: {}", rel.asset.name));
    };
    install_binary(&extracted)?;
    println!("Updated to {}. Restart cacode to use the new binary.", rel.version);
    let _ = std::fs::remove_dir_all(&temp);
    Ok(())
}

fn extract_tar_gz(bytes: &[u8], dir: &Path) -> Result<PathBuf> {
    let gz = flate2::read::GzDecoder::new(Cursor::new(bytes));
    let mut ar = tar::Archive::new(gz);
    for entry in ar.entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_path_buf();
        if path.file_name().and_then(|n| n.to_str()).map(|n| n == "cacode" || n == "cacode.exe").unwrap_or(false) {
            let out = dir.join("cacode-new");
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut entry, &mut f)?;
            return Ok(out);
        }
    }
    Err(anyhow!("archive does not contain a cacode binary"))
}

fn extract_zip(bytes: &[u8], dir: &Path) -> Result<PathBuf> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let name = file.name().to_string();
        if name.ends_with("cacode") || name.ends_with("cacode.exe") {
            let out = dir.join("cacode-new");
            let mut f = std::fs::File::create(&out)?;
            std::io::copy(&mut file, &mut f)?;
            return Ok(out);
        }
    }
    Err(anyhow!("archive does not contain a cacode binary"))
}

fn install_binary(new_bin: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(new_bin, std::fs::Permissions::from_mode(0o755))?;
    }
    self_replace::self_replace(new_bin).map_err(|e| anyhow!("cannot replace running binary: {} (download manually from https://github.com/{}/releases)", e, REPO))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_ordering() {
        assert!(is_newer("1.3.0", "1.3.1"));
        assert!(is_newer("1.3.0", "v1.4.0"));
        assert!(!is_newer("1.4.0", "1.4.0"));
        assert!(!is_newer("1.4.0", "1.3.9"));
    }

    #[test]
    fn extracts_tar_gz_binary() {
        let d = tempfile::tempdir().unwrap();
        let path = d.path().join("cacode.tar.gz");
        let f = std::fs::File::create(&path).unwrap();
        let gz = flate2::write::GzEncoder::new(f, flate2::Compression::fast());
        let mut ar = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        header.set_size(7);
        header.set_mode(0o755);
        header.set_cksum();
        ar.append_data(&mut header, "cacode-1.4.0-x86_64-unknown-linux-gnu/cacode", &b"#!/bin
"[..]).unwrap();
        ar.into_inner().unwrap().finish().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let out = extract_tar_gz(&bytes, d.path()).unwrap();
        assert_eq!(std::fs::read_to_string(out).unwrap(), "#!/bin\n");
    }

    #[test]
    fn checksum_parser() {
        let h = "a".repeat(64);
        assert_eq!(parse_checksum(&format!("{}  cacode.tar.gz\n", h)), Some(h));
        assert_eq!(parse_checksum("not-a-checksum"), None);
    }
}
