use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::error::AppError;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_GITHUB_REPO: &str = "innboom/flint-ssh";

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(600);
const MIN_VALID_BINARY_BYTES: u64 = 512 * 1024;
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(80);

#[derive(Debug, Clone)]
pub struct UpdateReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub name: String,
    pub release_notes: String,
    pub html_url: String,
    pub published_at: String,
    pub asset_name: Option<String>,
    pub download_url: Option<String>,
    pub asset_size: u64,
    pub sha256_digest: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GithubReleaseDto {
    tag_name: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    published_at: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAssetDto>,
}

#[derive(Debug, Clone, Deserialize)]
struct GithubAssetDto {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    digest: Option<String>,
}

fn github_repo() -> String {
    std::env::var("FLINTSSH_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().trim_matches('/').to_string())
        .filter(|s| s.contains('/') && !s.contains(".."))
        .unwrap_or_else(|| DEFAULT_GITHUB_REPO.to_string())
}

pub fn releases_page_url() -> String {
    format!("https://github.com/{}/releases", github_repo())
}

/// Returns release asset candidates in preference order for the running OS and CPU architecture.
pub fn expected_asset_candidates() -> &'static [&'static str] {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        &["flint-ssh-windows-x86_64-setup.exe", "flint-ssh-windows-x86_64.zip"]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["flint-ssh-macos-arm64.tar.gz"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["flint-ssh-macos-x86_64.tar.gz"]
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        &["flint-ssh-linux-x86_64.tar.gz"]
    } else {
        &[]
    }
}

/// Returns the preferred release package filename for the running OS and CPU architecture.
pub fn expected_asset_name() -> Option<&'static str> {
    expected_asset_candidates().first().copied()
}

/// Returns `true` when `asset_name` names a standalone Windows installer executable.
pub fn is_windows_installer_name(asset_name: &str) -> bool {
    asset_name.trim().to_ascii_lowercase().ends_with("-setup.exe")
}

/// Returns `true` when `path` points to a staged standalone Windows installer executable.
pub fn is_windows_installer_path(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(is_windows_installer_name)
        .unwrap_or(false)
}

fn select_matching_asset<'a>(
    assets: &'a [GithubAssetDto],
    candidates: &[&str],
) -> Option<&'a GithubAssetDto> {
    candidates
        .iter()
        .find_map(|expected| assets.iter().find(|a| a.name == *expected))
}

fn expected_binary_filename() -> &'static str {
    if cfg!(target_os = "windows") {
        "flint-ssh.exe"
    } else {
        "flint-ssh"
    }
}

fn is_trusted_github_https_host(url: &reqwest::Url) -> bool {
    if url.scheme() != "https" {
        return false;
    }
    let Some(host) = url.host_str() else {
        return false;
    };
    let lower = host.to_ascii_lowercase();
    lower == "github.com"
        || lower == "api.github.com"
        || lower == "githubusercontent.com"
        || lower.ends_with(".githubusercontent.com")
}

fn build_updater_client(timeout: Duration) -> Result<reqwest::Client, AppError> {
    let policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 6 {
            return attempt.error("too many HTTP redirects");
        }
        if !is_trusted_github_https_host(attempt.url()) {
            return attempt.error("untrusted redirect host for software update");
        }
        attempt.follow()
    });

    reqwest::Client::builder()
        .connect_timeout(DOWNLOAD_CONNECT_TIMEOUT)
        .timeout(timeout)
        .redirect(policy)
        .user_agent(concat!("FlintSSH/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| AppError::InvalidInput(format!("Failed to build HTTP client: {e}")))
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedSemVer {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

fn parse_semver(raw: &str) -> Option<ParsedSemVer> {
    let trimmed = raw.trim().trim_start_matches(['v', 'V']);
    if trimmed.is_empty() {
        return None;
    }
    // Strip build metadata (`+...`)
    let without_build = trimmed.split('+').next().unwrap_or(trimmed);
    let (core, prerelease) = match without_build.split_once('-') {
        Some((c, pre)) => (
            c,
            if pre.trim().is_empty() {
                None
            } else {
                Some(pre.trim().to_ascii_lowercase())
            },
        ),
        None => (without_build, None),
    };

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }

    Some(ParsedSemVer {
        major,
        minor,
        patch,
        prerelease,
    })
}

/// Returns `true` strictly when `candidate` is newer than `current` according to SemVer.
pub fn is_newer_version(current: &str, candidate: &str) -> bool {
    let (Some(cur), Some(cand)) = (parse_semver(current), parse_semver(candidate)) else {
        return false;
    };
    match (cand.major, cand.minor, cand.patch).cmp(&(cur.major, cur.minor, cur.patch)) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (&cur.prerelease, &cand.prerelease) {
            // Stable release is newer than a prerelease of the same version
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (Some(cur_pre), Some(cand_pre)) => cand_pre > cur_pre,
            (None, None) => false,
        },
    }
}

fn parse_sha256_digest(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    let hex = s.strip_prefix("sha256:").unwrap_or(s).trim();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hex.to_ascii_lowercase())
    } else {
        None
    }
}

fn to_hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Cleans up leftover `.exe.old` or `.prev.exe` backup files and stale staging dirs on startup.
pub fn cleanup_previous_update_artifacts() {
    if let Ok(exe) = std::env::current_exe() {
        let old_exe = exe.with_extension("exe.old");
        let _ = std::fs::remove_file(old_exe);
        let unix_old = exe.with_extension("old");
        let _ = std::fs::remove_file(unix_old);
    }

    if let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().starts_with("flint-ssh-update-") {
                continue;
            }
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(3600));
            if is_stale {
                let _ = std::fs::remove_dir_all(entry.path());
            }
        }
    }
}

/// Queries GitHub Releases for the latest stable version.
/// Returns `Ok(None)` when the running version is already up to date (or no release exists yet).
pub async fn check_latest_release() -> Result<Option<UpdateReleaseInfo>, AppError> {
    let client = build_updater_client(CHECK_TIMEOUT)?;
    let url = format!("https://api.github.com/repos/{}/releases/latest", github_repo());

    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| AppError::InvalidInput(e.to_string()))?;

    // If the repository has not published its first GitHub Release yet, treat 404 as up-to-date.
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !resp.status().is_success() {
        return Err(AppError::InvalidInput(format!(
            "GitHub API returned HTTP {}",
            resp.status()
        )));
    }

    let dto: GithubReleaseDto = resp
        .json()
        .await
        .map_err(|e| AppError::InvalidInput(format!("Invalid release metadata: {e}")))?;

    if dto.draft || dto.prerelease {
        return Ok(None);
    }
    if !is_newer_version(CURRENT_VERSION, &dto.tag_name) {
        return Ok(None);
    }

    let clean_ver = dto.tag_name.trim().trim_start_matches(['v', 'V']).to_string();
    let matched_asset = select_matching_asset(&dto.assets, expected_asset_candidates());

    Ok(Some(UpdateReleaseInfo {
        version: clean_ver.clone(),
        tag_name: dto.tag_name.clone(),
        name: if dto.name.trim().is_empty() {
            format!("FlintSSH v{clean_ver}")
        } else {
            dto.name
        },
        release_notes: dto.body.unwrap_or_default().trim().to_string(),
        html_url: dto.html_url,
        published_at: dto.published_at,
        asset_name: matched_asset.map(|a| a.name.clone()),
        download_url: matched_asset.map(|a| a.browser_download_url.clone()),
        asset_size: matched_asset.map(|a| a.size).unwrap_or(0),
        sha256_digest: matched_asset.and_then(|a| parse_sha256_digest(a.digest.as_deref())),
    }))
}

/// Streams the release package (Windows installer or Unix/legacy archive), verifies its
/// SHA-256 digest when provided by GitHub, and returns the path to the staged installer or binary.
pub async fn download_and_stage_update<F>(
    info: UpdateReleaseInfo,
    cancel_token: CancellationToken,
    on_progress: F,
) -> Result<PathBuf, AppError>
where
    F: Fn(u64, u64) + Send + 'static,
{
    let download_url = info
        .download_url
        .as_deref()
        .ok_or_else(|| AppError::InvalidInput("No prebuilt binary package for this platform".into()))?;
    let parsed_url = reqwest::Url::parse(download_url)
        .map_err(|e| AppError::InvalidInput(format!("Invalid download URL: {e}")))?;
    if !is_trusted_github_https_host(&parsed_url) {
        return Err(AppError::InvalidInput(
            "Refusing update download from untrusted host".into(),
        ));
    }

    let asset_name = info
        .asset_name
        .as_deref()
        .unwrap_or("flint-ssh-update.archive");
    if asset_name.contains('/') || asset_name.contains('\\') || asset_name.contains("..") {
        return Err(AppError::InvalidInput("Unsafe release asset filename".into()));
    }

    let staging_dir = std::env::temp_dir().join(format!("flint-ssh-update-{}", Uuid::new_v4()));
    tokio::fs::create_dir_all(&staging_dir).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staging_dir, std::fs::Permissions::from_mode(0o700));
    }

    let archive_path = staging_dir.join(asset_name);
    let client = build_updater_client(DOWNLOAD_TIMEOUT)?;

    let result: Result<PathBuf, AppError> = async {
        let resp = tokio::select! {
            _ = cancel_token.cancelled() => return Err(AppError::TransferCancelled),
            res = client.get(parsed_url).send() => res.map_err(|e| AppError::InvalidInput(e.to_string()))?,
        };
        if !resp.status().is_success() {
            return Err(AppError::InvalidInput(format!(
                "Download failed with HTTP {}",
                resp.status()
            )));
        }

        let total_bytes = resp.content_length().unwrap_or(info.asset_size);
        on_progress(0, total_bytes);

        let mut file = tokio::fs::File::create(&archive_path).await?;
        let mut stream = resp.bytes_stream();
        let mut hasher = Sha256::new();
        let mut downloaded: u64 = 0;
        let mut last_emit = Instant::now();

        loop {
            let next_chunk = tokio::select! {
                _ = cancel_token.cancelled() => return Err(AppError::TransferCancelled),
                chunk = stream.next() => chunk,
            };
            let Some(chunk) = next_chunk else {
                break;
            };
            let bytes = chunk.map_err(|e| AppError::InvalidInput(e.to_string()))?;
            hasher.update(&bytes);
            file.write_all(&bytes).await?;
            downloaded += bytes.len() as u64;

            if last_emit.elapsed() >= PROGRESS_EMIT_INTERVAL {
                on_progress(downloaded, total_bytes.max(downloaded));
                last_emit = Instant::now();
            }
        }

        file.flush().await?;
        drop(file);
        on_progress(downloaded, total_bytes.max(downloaded));

        if let Some(expected_sha256) = info.sha256_digest.as_deref() {
            let actual_sha256 = to_hex_lower(&hasher.finalize());
            if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
                return Err(AppError::InvalidInput(
                    "SHA-256 checksum mismatch on downloaded update package".into(),
                ));
            }
        }

        if is_windows_installer_name(asset_name) {
            let meta = tokio::fs::metadata(&archive_path).await?;
            if meta.len() < MIN_VALID_BINARY_BYTES {
                return Err(AppError::InvalidInput(
                    "Downloaded update installer is unexpectedly small or incomplete".into(),
                ));
            }
            return Ok(archive_path);
        }

        let extract_dir = staging_dir.join("extracted");
        tokio::fs::create_dir_all(&extract_dir).await?;
        extract_archive(&archive_path, &extract_dir).await?;

        let bin_path = find_extracted_binary(&extract_dir, expected_binary_filename())?;
        let meta = tokio::fs::metadata(&bin_path).await?;
        if meta.len() < MIN_VALID_BINARY_BYTES {
            return Err(AppError::InvalidInput(
                "Extracted update binary is unexpectedly small or incomplete".into(),
            ));
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            tokio::fs::set_permissions(&bin_path, std::fs::Permissions::from_mode(0o755)).await?;
        }

        Ok(bin_path)
    }
    .await;

    if result.is_err() {
        let _ = tokio::fs::remove_dir_all(&staging_dir).await;
    }
    result
}

async fn extract_archive(archive_path: &Path, extract_dir: &Path) -> Result<(), AppError> {
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
        let tar_exe = PathBuf::from(sys_root).join("System32").join("tar.exe");

        if tar_exe.exists() {
            let status = tokio::process::Command::new(&tar_exe)
                .arg("-xf")
                .arg(archive_path)
                .arg("-C")
                .arg(extract_dir)
                .creation_flags(CREATE_NO_WINDOW)
                .status()
                .await;
            if let Ok(st) = status {
                if st.success() {
                    return Ok(());
                }
            }
        }

        // Fallback to PowerShell Expand-Archive
        let ps_script = format!(
            "Expand-Archive -LiteralPath '{}' -DestinationPath '{}' -Force",
            archive_path.to_string_lossy().replace('\'', "''"),
            extract_dir.to_string_lossy().replace('\'', "''")
        );
        let st = tokio::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
            .creation_flags(CREATE_NO_WINDOW)
            .status()
            .await?;
        if !st.success() {
            return Err(AppError::InvalidInput(
                "Failed to extract Windows update archive".into(),
            ));
        }
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let st = tokio::process::Command::new("tar")
            .arg("-xzf")
            .arg(archive_path)
            .arg("-C")
            .arg(extract_dir)
            .status()
            .await?;
        if !st.success() {
            return Err(AppError::InvalidInput(
                "Failed to extract tar.gz update archive".into(),
            ));
        }
        Ok(())
    }
}

fn find_extracted_binary(dir: &Path, bin_name: &str) -> Result<PathBuf, AppError> {
    let direct = dir.join(bin_name);
    if direct.is_file() {
        return Ok(direct);
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let nested = path.join(bin_name);
            if nested.is_file() {
                return Ok(nested);
            }
        }
    }
    Err(AppError::InvalidInput(format!(
        "Binary '{bin_name}' not found inside update archive"
    )))
}

/// Applies `staged_artifact` — launching a standalone Windows installer silently with
/// auto-relaunch, or replacing the running executable in place — and hands off execution.
pub fn apply_staged_update_and_restart(staged_artifact: &Path) -> Result<(), AppError> {
    if !staged_artifact.is_file() {
        return Err(AppError::InvalidInput(
            "Staged update package no longer exists".into(),
        ));
    }

    #[cfg(windows)]
    if is_windows_installer_path(staged_artifact) {
        use std::process::Stdio;
        std::process::Command::new(staged_artifact)
            .args([
                "/VERYSILENT",
                "/SUPPRESSMSGBOXES",
                "/NORESTART",
                "/CLOSEAPPLICATIONS",
                "/FORCECLOSEAPPLICATIONS",
                "/AUTOSTART",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        return Ok(());
    }

    let current_exe = std::env::current_exe()?;

    #[cfg(windows)]
    {
        let old_exe = current_exe.with_extension("exe.old");
        let _ = std::fs::remove_file(&old_exe);

        // Primary path: Windows NTFS allows renaming a running `.exe` in place!
        if std::fs::rename(&current_exe, &old_exe).is_ok() {
            match std::fs::copy(staged_artifact, &current_exe) {
                Ok(_) => {
                    std::process::Command::new(&current_exe).spawn()?;
                    return Ok(());
                }
                Err(copy_err) => {
                    // Roll back immediately so the existing binary remains intact
                    let _ = std::fs::rename(&old_exe, &current_exe);
                    return Err(AppError::Io(copy_err));
                }
            }
        }

        // Fallback helper batch script if direct rename was blocked
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let script_path = staged_artifact
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("apply_update.cmd");
        let pid = std::process::id();
        let script = format!(
            "@echo off\r\n\
             for /L %%i in (1,1,15) do (\r\n\
               tasklist /FI \"PID eq {pid}\" 2>NUL | find /I \"{pid}\" >NUL\r\n\
               if errorlevel 1 goto :replace\r\n\
               timeout /t 1 /nobreak >NUL\r\n\
             )\r\n\
             :replace\r\n\
             move /Y \"{}\" \"{}\" >NUL\r\n\
             start \"\" \"{}\"\r\n",
            staged_artifact.to_string_lossy(),
            current_exe.to_string_lossy(),
            current_exe.to_string_lossy()
        );
        std::fs::write(&script_path, script)?;
        std::process::Command::new("cmd.exe")
            .args(["/C", &script_path.to_string_lossy()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        use std::os::unix::fs::PermissionsExt;
        let new_exe = current_exe.with_extension("new");
        let _ = std::fs::remove_file(&new_exe);
        std::fs::copy(staged_artifact, &new_exe)?;
        std::fs::set_permissions(&new_exe, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&new_exe, &current_exe)?;
        std::process::Command::new(&current_exe).spawn()?;
        Ok(())
    }
}

/// Safely opens an `https://` URL in the user's default system browser.
pub fn open_https_url_in_browser(url: &str) -> Result<(), AppError> {
    let trimmed = url.trim();
    let parsed = reqwest::Url::parse(trimmed)
        .map_err(|_| AppError::InvalidInput("Invalid URL".into()))?;
    if parsed.scheme() != "https"
        || trimmed.chars().any(|c| c.is_control() || matches!(c, '"' | '\'' | '`' | ';'))
    {
        return Err(AppError::InvalidInput(
            "Only safe https:// URLs can be opened externally".into(),
        ));
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("rundll32.exe")
            .args(["url.dll,FileProtocolHandler", parsed.as_str()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(parsed.as_str())
            .spawn()?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        std::process::Command::new("xdg-open")
            .arg(parsed.as_str())
            .spawn()?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_semver_versions_accurately() {
        assert!(is_newer_version("0.1.0", "0.1.1"));
        assert!(is_newer_version("0.1.0", "v0.2.0"));
        assert!(is_newer_version("0.1.9", "0.2.0"));
        assert!(is_newer_version("0.9.9", "1.0.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0"));
        assert!(is_newer_version("0.2.0-beta.1", "0.2.0-rc.1"));

        assert!(!is_newer_version("0.1.0", "0.1.0"));
        assert!(!is_newer_version("0.1.0", "v0.1.0"));
        assert!(!is_newer_version("0.2.0", "0.1.9"));
        assert!(!is_newer_version("0.2.0", "0.2.0-rc.1"));
        assert!(!is_newer_version("0.1.0", "invalid"));
    }

    #[test]
    fn validates_github_https_hosts_and_digests() {
        let ok1 = reqwest::Url::parse("https://github.com/innboom/flint-ssh/releases").unwrap();
        let ok2 = reqwest::Url::parse("https://objects.githubusercontent.com/github-production-release-asset/123").unwrap();
        let bad_http = reqwest::Url::parse("http://github.com/innboom/flint-ssh").unwrap();
        let bad_host = reqwest::Url::parse("https://evil-github.com/payload.zip").unwrap();

        assert!(is_trusted_github_https_host(&ok1));
        assert!(is_trusted_github_https_host(&ok2));
        assert!(!is_trusted_github_https_host(&bad_http));
        assert!(!is_trusted_github_https_host(&bad_host));

        let digest = "sha256:E3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855";
        assert_eq!(
            parse_sha256_digest(Some(digest)).as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert!(parse_sha256_digest(Some("sha256:short")).is_none());
    }

    #[test]
    fn recognizes_and_prefers_windows_installer_assets() {
        assert!(is_windows_installer_name("flint-ssh-windows-x86_64-setup.exe"));
        assert!(is_windows_installer_name("Flint-SSH-Windows-x86_64-Setup.EXE"));
        assert!(!is_windows_installer_name("flint-ssh-windows-x86_64.zip"));
        assert!(!is_windows_installer_name("flint-ssh-linux-x86_64.tar.gz"));

        if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
            assert_eq!(
                expected_asset_name(),
                Some("flint-ssh-windows-x86_64-setup.exe")
            );
        }

        let assets = vec![
            GithubAssetDto {
                name: "flint-ssh-windows-x86_64.zip".to_string(),
                browser_download_url: "https://github.com/innboom/flint-ssh/releases/download/v0.1.2/flint-ssh-windows-x86_64.zip".to_string(),
                size: 10,
                digest: None,
            },
            GithubAssetDto {
                name: "flint-ssh-windows-x86_64-setup.exe".to_string(),
                browser_download_url: "https://github.com/innboom/flint-ssh/releases/download/v0.1.2/flint-ssh-windows-x86_64-setup.exe".to_string(),
                size: 20,
                digest: None,
            },
        ];
        let matched = select_matching_asset(
            &assets,
            &["flint-ssh-windows-x86_64-setup.exe", "flint-ssh-windows-x86_64.zip"],
        )
        .unwrap();
        assert_eq!(matched.name, "flint-ssh-windows-x86_64-setup.exe");

        let zip_only = vec![assets[0].clone()];
        let fallback = select_matching_asset(
            &zip_only,
            &["flint-ssh-windows-x86_64-setup.exe", "flint-ssh-windows-x86_64.zip"],
        )
        .unwrap();
        assert_eq!(fallback.name, "flint-ssh-windows-x86_64.zip");
    }
}
