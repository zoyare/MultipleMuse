//! Regression guard for the old Muse Desk bug: account windows must inherit
//! the Windows system proxy / TUN by default. Passing Chromium a
//! forced-direct flag bypassed the system proxy and made auth.muse.ai time
//! out (endless spinner). This module is the single place that defines
//! browser proxy arguments for account windows, and tests assert the
//! forbidden flags never appear.
//!
//! Stage 4 (P2-2) adds an explicit, per-account, off-by-default proxy:
//! only when the user configured one for that account do we pass a single
//! `--proxy-server=<url>` argument (that account then deliberately leaves
//! the system proxy path; the UI warns about this). The default empty
//! proxy still passes zero arguments, exactly as before.

/// Browser arguments for an account window.
///
/// - `None` / empty proxy (the default): no arguments at all, so WebView2
///   follows the Windows system proxy settings and TUN routing.
/// - A configured, valid proxy: exactly one `--proxy-server=<url>`.
///
/// An invalid value yields no arguments rather than a malformed flag;
/// callers validate with [`validate_proxy_url`] first and surface the
/// error to the user, so this is only a last-resort guard.
pub fn account_window_browser_args(proxy: Option<&str>) -> Vec<String> {
    match proxy {
        Some(raw) => match validate_proxy_url(raw) {
            Ok(Some(url)) => vec![format!("--proxy-server={url}")],
            _ => Vec::new(),
        },
        None => Vec::new(),
    }
}

/// Validate a per-account proxy setting.
///
/// Empty (or whitespace-only) means "off" and returns `Ok(None)`.
/// Otherwise the value must be exactly
/// `scheme://[user[:pass]@]host:port` with scheme http / https / socks5.
/// Whitespace, quotes and `--`-style argument injection are rejected, so
/// the value is always safe to embed in one `--proxy-server=<url>`
/// argument even if accounts.json was hand-edited. Mirrors
/// `src/lib/proxy.ts`; keep the two in sync.
pub fn validate_proxy_url(input: &str) -> Result<Option<String>, String> {
    let value = input.trim();
    if value.is_empty() {
        return Ok(None);
    }
    let invalid = || {
        "代理地址格式不正确，应为 http/https/socks5://[用户名:密码@]主机:端口，且不能含空格或引号"
            .to_string()
    };
    if value.starts_with("--") {
        return Err(invalid());
    }
    if value
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | '`' | '\\'))
    {
        return Err(invalid());
    }
    let Some((scheme_raw, rest)) = value.split_once("://") else {
        return Err(invalid());
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "socks5") {
        return Err(invalid());
    }
    let authority = rest.strip_suffix('/').unwrap_or(rest);
    if authority.is_empty() || authority.contains(['/', '?', '#']) {
        return Err(invalid());
    }
    // Optional userinfo: user[:pass]@
    let host_port = match authority.rsplit_once('@') {
        Some((userinfo, host_port)) => {
            let user = userinfo.split(':').next().unwrap_or("");
            if userinfo.is_empty()
                || userinfo.contains('@')
                || userinfo.starts_with('-')
                || user.is_empty()
            {
                return Err(invalid());
            }
            host_port
        }
        None => authority,
    };
    if host_port.is_empty() {
        return Err(invalid());
    }
    let (host, port_text) = if let Some(stripped) = host_port.strip_prefix('[') {
        // IPv6 literal: [::1]:8080
        let Some((host, after)) = stripped.split_once(']') else {
            return Err(invalid());
        };
        let Some(port) = after.strip_prefix(':') else {
            return Err(invalid());
        };
        if host.is_empty()
            || !host
                .chars()
                .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
        {
            return Err(invalid());
        }
        (host, port)
    } else {
        let Some((host, port)) = host_port.rsplit_once(':') else {
            return Err(invalid());
        };
        if host.is_empty()
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
            || host.starts_with('.')
            || host.ends_with('.')
            || host.starts_with('-')
        {
            return Err(invalid());
        }
        (host, port)
    };
    if host.is_empty() || port_text.is_empty() || !port_text.chars().all(|c| c.is_ascii_digit()) {
        return Err(invalid());
    }
    match port_text.parse::<u32>() {
        Ok(port) if (1..=65535).contains(&port) => {}
        _ => return Err(invalid()),
    }
    Ok(Some(format!("{scheme}://{authority}")))
}

/// Referenced by the regression tests (and kept as the canonical list).
#[allow(dead_code)]
pub const FORBIDDEN_ARGS: &[&str] = &[
    "--no-proxy-server",
    "--proxy-server=direct://",
    "--proxy-bypass-list=*",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_proxy_passes_zero_arguments() {
        // The stage 1-3 behaviour must not change: no proxy configured
        // means inherit the system proxy / TUN, with no flags at all.
        assert!(account_window_browser_args(None).is_empty());
        assert!(account_window_browser_args(Some("")).is_empty());
        assert!(account_window_browser_args(Some("   ")).is_empty());
    }

    #[test]
    fn configured_proxy_passes_exactly_one_proxy_server_arg() {
        let args = account_window_browser_args(Some("socks5://127.0.0.1:1080"));
        assert_eq!(args, vec!["--proxy-server=socks5://127.0.0.1:1080".to_string()]);
        let args = account_window_browser_args(Some(" http://user:pass@proxy.example.com:8080 "));
        assert_eq!(
            args,
            vec!["--proxy-server=http://user:pass@proxy.example.com:8080".to_string()]
        );
    }

    #[test]
    fn args_never_contain_forbidden_forced_direct_flags() {
        for proxy in [
            None,
            Some(""),
            Some("socks5://127.0.0.1:1080"),
            Some("https://user:pass@host:443"),
            // Even a hostile hand-edited value must not smuggle flags in.
            Some("--no-proxy-server"),
            Some("socks5://127.0.0.1:1080 --no-proxy-server"),
        ] {
            let args = account_window_browser_args(proxy);
            for forbidden in FORBIDDEN_ARGS {
                assert!(
                    !args.iter().any(|a| a.contains(forbidden)),
                    "forbidden forced-direct arg present for {proxy:?}: {forbidden}"
                );
            }
        }
    }

    #[test]
    fn validate_accepts_documented_forms() {
        assert_eq!(validate_proxy_url("").unwrap(), None);
        assert_eq!(validate_proxy_url("  ").unwrap(), None);
        for ok in [
            "http://127.0.0.1:8080",
            "https://proxy.example.com:443",
            "socks5://127.0.0.1:1080",
            "socks5://user:pass@proxy.example.com:1080",
            "http://user@10.0.0.2:3128",
            "http://[::1]:8080",
            "SOCKS5://127.0.0.1:1080",
        ] {
            assert!(validate_proxy_url(ok).unwrap().is_some(), "{ok}");
        }
        // Scheme is normalized to lowercase, the rest is preserved.
        assert_eq!(
            validate_proxy_url("SOCKS5://User:Pass@Host:1080/").unwrap(),
            Some("socks5://User:Pass@Host:1080".to_string())
        );
    }

    #[test]
    fn validate_rejects_bad_and_injected_forms() {
        for bad in [
            "ftp://host:21",
            "direct://",
            "127.0.0.1:1080",
            "socks5://127.0.0.1",
            "socks5://:1080",
            "socks5://host:0",
            "socks5://host:65536",
            "socks5://host:abc",
            "socks5://host:1080/path",
            "socks5://host:1080?x=1",
            "socks5://@host:1080",
            "socks5://:pass@host:1080",
            "--no-proxy-server",
            "--proxy-server=direct://",
            "socks5://127.0.0.1:1080 --no-proxy-server",
            "socks5://127.0.0.1:1080\"",
            "socks5://'127.0.0.1':1080",
            "socks5://user name:pass@host:1080",
        ] {
            assert!(validate_proxy_url(bad).is_err(), "{bad} must be rejected");
        }
    }

    #[test]
    fn source_tree_has_no_forbidden_args_outside_this_guard() {
        // Scan our own Rust sources (excluding this file, which names the
        // forbidden strings for the test) so a future edit cannot quietly
        // reintroduce forced-direct behaviour.
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        for entry in std::fs::read_dir(&src).unwrap() {
            let path = entry.unwrap().path();
            if path.file_name().map(|n| n == "proxy_guard.rs").unwrap_or(false) {
                continue;
            }
            if path.extension().map(|e| e == "rs").unwrap_or(false) {
                let text = std::fs::read_to_string(&path).unwrap();
                for forbidden in FORBIDDEN_ARGS {
                    assert!(
                        !text.contains(forbidden),
                        "{} contains forbidden arg {forbidden}",
                        path.display()
                    );
                }
            }
        }
    }
}
