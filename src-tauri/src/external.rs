//! External-browser mode (stage 3, P1-7): open an account in the system
//! Edge/Chrome with its own per-account profile directory, as an
//! alternative to the embedded window (the two modes are exclusive per
//! account and switchable in the account dialog).
//!
//! Network rule (design §5.2): by default we pass no network/proxy
//! arguments at all, so the external browser inherits the Windows system
//! proxy / TUN exactly like the embedded window. The only exception is an
//! explicit per-account proxy (stage 4, P2-2, off by default), passed as
//! a single validated argument. proxy_guard tests scan this file too.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserKind {
    Edge,
    Chrome,
}

impl BrowserKind {
    pub fn parse(value: &str) -> BrowserKind {
        if value.eq_ignore_ascii_case("chrome") {
            BrowserKind::Chrome
        } else {
            BrowserKind::Edge
        }
    }
    pub fn other(self) -> BrowserKind {
        match self {
            BrowserKind::Edge => BrowserKind::Chrome,
            BrowserKind::Chrome => BrowserKind::Edge,
        }
    }
    pub fn display_name(self) -> &'static str {
        match self {
            BrowserKind::Edge => "Microsoft Edge",
            BrowserKind::Chrome => "Google Chrome",
        }
    }
    fn exe_name(self) -> &'static str {
        match self {
            BrowserKind::Edge => "msedge.exe",
            BrowserKind::Chrome => "chrome.exe",
        }
    }
    fn install_subpath(self) -> [&'static str; 3] {
        match self {
            BrowserKind::Edge => ["Microsoft", "Edge", "Application"],
            BrowserKind::Chrome => ["Google", "Chrome", "Application"],
        }
    }
}

/// Standard install locations, from the usual Windows environment roots.
/// Pure function of its inputs so it is unit-testable anywhere.
pub fn candidate_paths(
    kind: BrowserKind,
    program_files_x86: Option<&str>,
    program_files: Option<&str>,
    local_app_data: Option<&str>,
) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for root in [program_files_x86, program_files, local_app_data]
        .into_iter()
        .flatten()
    {
        if root.trim().is_empty() {
            continue;
        }
        let mut path = PathBuf::from(root);
        for part in kind.install_subpath() {
            path.push(part);
        }
        path.push(kind.exe_name());
        out.push(path);
    }
    out
}

fn env_candidates(kind: BrowserKind) -> Vec<PathBuf> {
    candidate_paths(
        kind,
        std::env::var("ProgramFiles(x86)").ok().as_deref(),
        std::env::var("ProgramFiles").ok().as_deref(),
        std::env::var("LOCALAPPDATA").ok().as_deref(),
    )
}

/// Find a browser executable: preferred kind first, then the other one as
/// a fallback so a missing Edge does not block a Chrome user (and vice
/// versa). The returned kind tells the caller which one actually launched.
pub fn find_browser(preferred: BrowserKind) -> Result<(BrowserKind, PathBuf), String> {
    for kind in [preferred, preferred.other()] {
        for candidate in env_candidates(kind) {
            if candidate.is_file() {
                return Ok((kind, candidate));
            }
        }
        // PATH lookup (also covers non-Windows dev machines).
        if let Some(found) = search_path(kind) {
            return Ok((kind, found));
        }
    }
    Err(format!(
        "没有找到 {} 或 {}，请先安装其中一个浏览器，或把该账号切回内嵌窗口",
        BrowserKind::Edge.display_name(),
        BrowserKind::Chrome.display_name()
    ))
}

fn search_path(kind: BrowserKind) -> Option<PathBuf> {
    let names: &[&str] = match kind {
        BrowserKind::Edge => &["msedge.exe", "microsoft-edge", "microsoft-edge-stable"],
        BrowserKind::Chrome => &["chrome.exe", "google-chrome", "google-chrome-stable", "chromium"],
    };
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        for name in names {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Command-line arguments for the external browser: the isolated profile
/// directory and first-run suppression, plus — only when the user set a
/// per-account proxy (P2-2) — one proxy argument. With no proxy (the
/// default) nothing network-related is passed, so the system proxy / TUN
/// is inherited exactly as before.
pub fn browser_args(profile_dir: &Path, url: &str, proxy: Option<&str>) -> Vec<String> {
    let mut args = vec![
        format!("--user-data-dir={}", profile_dir.display()),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
    ];
    // Reuse the guard: invalid values yield no argument, never a bad flag.
    args.extend(crate::proxy_guard::account_window_browser_args(proxy));
    args.push(url.to_string());
    args
}

/// Launch the external browser for one account. Returns which browser ran.
pub fn launch(
    preferred: BrowserKind,
    profile_dir: &Path,
    url: &str,
    proxy: Option<&str>,
) -> Result<BrowserKind, String> {
    let (kind, exe) = find_browser(preferred)?;
    std::fs::create_dir_all(profile_dir).map_err(|e| e.to_string())?;
    std::process::Command::new(&exe)
        .args(browser_args(profile_dir, url, proxy))
        .spawn()
        .map_err(|e| format!("启动 {} 失败：{e}", kind.display_name()))?;
    Ok(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn candidate_paths_cover_standard_install_roots() {
        let edge = candidate_paths(
            BrowserKind::Edge,
            Some(r"C:\Program Files (x86)"),
            Some(r"C:\Program Files"),
            Some(r"C:\Users\u\AppData\Local"),
        );
        assert_eq!(edge.len(), 3);
        assert!(edge[0].ends_with("msedge.exe"));
        assert!(edge[0].to_string_lossy().contains("Edge"));
        let chrome = candidate_paths(BrowserKind::Chrome, None, Some("/opt"), None);
        assert_eq!(chrome.len(), 1);
        assert!(chrome[0].ends_with("chrome.exe"));
        assert!(candidate_paths(BrowserKind::Edge, None, None, None).is_empty());
    }

    #[test]
    fn args_isolate_profile_and_never_touch_network() {
        let args = browser_args(Path::new("/data/external-profiles/abc"), "https://muse.ai", None);
        assert!(args.iter().any(|a| a == "--user-data-dir=/data/external-profiles/abc"));
        assert_eq!(args.last().unwrap(), "https://muse.ai");
        for arg in &args {
            let lower = arg.to_lowercase();
            assert!(
                !lower.contains("proxy"),
                "external browser must inherit system network settings, got arg: {arg}"
            );
        }
    }

    #[test]
    fn args_with_account_proxy_add_exactly_one_proxy_arg() {
        let args = browser_args(
            Path::new("/data/external-profiles/abc"),
            "https://muse.ai",
            Some("socks5://127.0.0.1:1080"),
        );
        let proxy_args: Vec<&String> = args.iter().filter(|a| a.contains("proxy")).collect();
        assert_eq!(proxy_args.len(), 1);
        assert_eq!(proxy_args[0], "--proxy-server=socks5://127.0.0.1:1080");
        assert_eq!(args.last().unwrap(), "https://muse.ai");
        // Empty proxy = default = no network arguments at all.
        let args = browser_args(Path::new("/p"), "https://muse.ai", Some(""));
        assert!(args.iter().all(|a| !a.to_lowercase().contains("proxy")));
    }

    #[test]
    fn parse_and_fallback_kind() {
        assert_eq!(BrowserKind::parse("chrome"), BrowserKind::Chrome);
        assert_eq!(BrowserKind::parse("edge"), BrowserKind::Edge);
        assert_eq!(BrowserKind::parse("anything"), BrowserKind::Edge);
        assert_eq!(BrowserKind::Edge.other(), BrowserKind::Chrome);
    }
}
