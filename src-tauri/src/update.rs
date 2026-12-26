//! Update check framework (stage 4, P2-4).
//!
//! Deliberately lightweight and honest: there is no signing key and no
//! release channel yet, so we do NOT pretend tauri-plugin-updater can
//! auto-install anything. Instead, when the user fills in a GitHub
//! repository (`owner/repo`) in Settings, "检查更新" queries that repo's
//! latest Release via the GitHub API, compares its tag with the running
//! version, and — if newer — hands back the release page URL for a manual
//! download/install. Nothing is downloaded or installed automatically.
//!
//! With no repo configured (the default) the check reports
//! "未配置更新渠道" and makes no network request at all.
//! See docs/自动更新配置.md for how to publish releases and how to move
//! to signed tauri-plugin-updater later.

use serde::Serialize;
use std::cmp::Ordering;
use std::time::Duration;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    /// False when no update repo is configured in Settings.
    pub configured: bool,
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub release_url: Option<String>,
    pub message: String,
}

/// Parse "v1.2.3" / "1.2" / "1.2.3-beta" into numeric parts.
pub fn parse_version(value: &str) -> Option<Vec<u64>> {
    let text = value.trim();
    let text = text.strip_prefix(['v', 'V']).unwrap_or(text);
    let core = text.split(['-', '+']).next().unwrap_or("");
    if core.is_empty() {
        return None;
    }
    let mut numbers = Vec::new();
    for part in core.split('.') {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        numbers.push(part.parse::<u64>().ok()?);
    }
    if numbers.is_empty() {
        None
    } else {
        Some(numbers)
    }
}

/// Numeric version comparison; missing parts count as 0, so
/// "0.4" == "0.4.0" and "0.10.0" > "0.9.9". None if unparseable.
/// Mirrors `compareVersions` in src/lib/update.ts.
pub fn compare_versions(a: &str, b: &str) -> Option<Ordering> {
    let pa = parse_version(a)?;
    let pb = parse_version(b)?;
    for i in 0..pa.len().max(pb.len()) {
        let x = pa.get(i).copied().unwrap_or(0);
        let y = pb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => continue,
            other => return Some(other),
        }
    }
    Some(Ordering::Equal)
}

pub fn is_newer_version(current: &str, latest: &str) -> bool {
    compare_versions(latest, current) == Some(Ordering::Greater)
}

/// Validate a GitHub `owner/repo` slug. Empty is handled by the caller
/// (not configured); anything else malformed is an error, so the value
/// can never turn into a different API path.
pub fn validate_repo(input: &str) -> Result<String, String> {
    let value = input.trim();
    let invalid = || {
        "更新仓库格式不正确，应为 owner/repo（如 your-name/MultipleMuse）".to_string()
    };
    let mut parts = value.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(invalid());
    };
    let ok_part = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            && !s.starts_with('.')
            && !s.starts_with('-')
            && s != "."
            && s != ".."
    };
    if ok_part(owner) && ok_part(repo) {
        Ok(format!("{owner}/{repo}"))
    } else {
        Err(invalid())
    }
}

/// Status when no update channel is configured: explicit, no guessing.
pub fn unconfigured_status(current_version: &str) -> UpdateStatus {
    UpdateStatus {
        configured: false,
        current_version: current_version.to_string(),
        latest_version: None,
        update_available: false,
        release_url: None,
        message: "未配置更新渠道：请先在设置中填写 GitHub 仓库 owner/repo（配置方法见 docs/自动更新配置.md）。未配置时不会联网检查，也不会自动下载或安装。".into(),
    }
}

/// Build a status from a fetched latest-release tag + page URL.
pub fn status_from_release(
    current_version: &str,
    tag: &str,
    release_url: Option<String>,
) -> UpdateStatus {
    let latest = tag.trim().trim_start_matches(['v', 'V']).to_string();
    if parse_version(&latest).is_none() {
        return UpdateStatus {
            configured: true,
            current_version: current_version.to_string(),
            latest_version: Some(latest.clone()),
            update_available: false,
            release_url,
            message: format!(
                "最新 Release 标签「{tag}」不是可识别的版本号，无法与当前版本 v{current_version} 比较，请到发布页人工确认。"
            ),
        };
    }
    let available = is_newer_version(current_version, &latest);
    UpdateStatus {
        configured: true,
        current_version: current_version.to_string(),
        latest_version: Some(latest.clone()),
        update_available: available,
        release_url,
        message: if available {
            format!("发现新版本 v{latest}（当前 v{current_version}）。请打开下载链接，下载后手动安装；程序不会自动下载或安装。")
        } else {
            format!("当前已是最新版本 v{current_version}（最新 Release 为 v{latest}）。")
        },
    }
}

/// Query GitHub for the latest release of `repo` ("owner/repo") and
/// compare with `current_version`. Empty repo = not configured.
pub async fn check_update(repo: &str, current_version: &str) -> Result<UpdateStatus, String> {
    if repo.trim().is_empty() {
        return Ok(unconfigured_status(current_version));
    }
    let repo = validate_repo(repo)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("https://api.github.com/repos/{repo}/releases/latest");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", format!("MultipleMuse/{current_version}"))
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                "检查更新超时，请确认网络 / 系统代理可用后重试".to_string()
            } else {
                format!("检查更新失败：{e}")
            }
        })?;
    let status = resp.status();
    if status.as_u16() == 404 {
        return Err(format!(
            "仓库 {repo} 不存在、为私有仓库，或尚未发布任何 Release，无法检查更新"
        ));
    }
    if !status.is_success() {
        return Err(format!("GitHub API 返回 HTTP {}，检查更新失败", status.as_u16()));
    }
    // Parse manually: reqwest is built without its "json" feature.
    let text = resp
        .text()
        .await
        .map_err(|e| format!("读取 GitHub 响应失败：{e}"))?;
    let body: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("解析 GitHub 响应失败：{e}"))?;
    let tag = body
        .get("tag_name")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "GitHub 响应缺少 tag_name，无法判断最新版本".to_string())?;
    let release_url = body
        .get("html_url")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    Ok(status_from_release(current_version, tag, release_url))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parsing_and_comparison() {
        assert_eq!(parse_version("v0.4.0"), Some(vec![0, 4, 0]));
        assert_eq!(parse_version("1.2"), Some(vec![1, 2]));
        assert_eq!(parse_version("v1.0.0-beta.1"), Some(vec![1, 0, 0]));
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("1.x.0"), None);

        assert_eq!(compare_versions("0.4.0", "0.3.0"), Some(Ordering::Greater));
        assert_eq!(compare_versions("0.3.0", "0.4.0"), Some(Ordering::Less));
        assert_eq!(compare_versions("v0.4.0", "0.4"), Some(Ordering::Equal));
        assert_eq!(compare_versions("0.10.0", "0.9.9"), Some(Ordering::Greater));
        assert_eq!(compare_versions("nope", "1.0.0"), None);

        assert!(is_newer_version("0.4.0", "v0.5.0"));
        assert!(!is_newer_version("0.4.0", "v0.4.0"));
        assert!(!is_newer_version("0.4.0", "v0.3.9"));
        assert!(!is_newer_version("0.4.0", "garbage"));
    }

    #[test]
    fn repo_validation() {
        assert_eq!(validate_repo("your-name/MultipleMuse").unwrap(), "your-name/MultipleMuse");
        assert_eq!(validate_repo(" owner/repo.js ").unwrap(), "owner/repo.js");
        for bad in ["", "noslash", "a/b/c", "/repo", "owner/", "own er/repo", "../etc"] {
            assert!(validate_repo(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn unconfigured_is_explicit_and_never_claims_an_update() {
        let status = unconfigured_status("0.4.0");
        assert!(!status.configured);
        assert!(!status.update_available);
        assert!(status.latest_version.is_none());
        assert!(status.message.contains("未配置更新渠道"));
    }

    #[test]
    fn status_from_release_cases() {
        let newer = status_from_release("0.4.0", "v0.5.0", Some("https://example.invalid/r".into()));
        assert!(newer.update_available);
        assert_eq!(newer.latest_version.as_deref(), Some("0.5.0"));
        assert!(newer.message.contains("手动安装"));

        let same = status_from_release("0.4.0", "v0.4.0", None);
        assert!(!same.update_available);
        assert!(same.message.contains("最新版本"));

        let weird = status_from_release("0.4.0", "nightly", None);
        assert!(!weird.update_available, "不可识别标签绝不谎报有更新");
        assert!(weird.message.contains("无法"));
    }
}
