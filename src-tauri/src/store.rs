//! Account metadata + settings persistence (JSON file, atomic replace).
//! No credentials are ever stored here; sign-in state lives in each
//! account's WebView2 profile directory, managed by the system.

use crate::quota::QuotaRecord;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// Persisted account-window geometry (stage 8). Logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default)]
    pub maximized: bool,
}

/// Clamp saved bounds into one of the monitor rects (x, y, w, h logical).
/// Returns None when there are no monitors or the size is unusable; the
/// window then opens at the default size/position. A window saved on a
/// monitor that is no longer connected lands on the first monitor.
pub fn clamp_bounds(b: WindowBounds, monitors: &[(f64, f64, f64, f64)]) -> Option<WindowBounds> {
    if monitors.is_empty() || !b.x.is_finite() || !b.y.is_finite()
        || !b.width.is_finite() || !b.height.is_finite() {
        return None;
    }
    let monitors: Vec<_> = monitors.iter().copied()
        .filter(|(x, y, w, h)| x.is_finite() && y.is_finite() && w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .collect();
    if monitors.is_empty() { return None; }
    let monitors = &monitors[..];
    let width = b.width.clamp(480.0, 7680.0);
    let height = b.height.clamp(360.0, 4320.0);
    // Prefer the monitor containing the saved top-left corner.
    let (mx, my, mw, mh) = monitors.iter().copied()
        .find(|(mx, my, mw, mh)| b.x >= *mx && b.x < mx + mw && b.y >= *my && b.y < my + mh)
        .unwrap_or(monitors[0]);
    let width = width.min(mw.max(480.0));
    let height = height.min(mh.max(360.0));
    // Keep at least a grabbable strip on screen.
    let x = b.x.clamp(mx - width + 120.0, mx + mw - 120.0);
    let y = b.y.clamp(my, (my + mh - 48.0).max(my));
    Some(WindowBounds { x, y, width, height, maximized: b.maximized })
}

/// Account colours end up in CSS, so only
/// plain hex colours are accepted; anything else falls back.
pub fn normalize_color(color: &str) -> String {
    let c = color.trim();
    let hex = c.strip_prefix('#').unwrap_or("");
    if (hex.len() == 3 || hex.len() == 6) && hex.chars().all(|ch| ch.is_ascii_hexdigit()) {
        format!("#{}", hex.to_lowercase())
    } else {
        "#7c5cff".into()
    }
}

/// Customizable global shortcuts (stage 8). Specs like "ctrl+shift+k";
/// switch_modifier applies to the 1..9 account-switch digits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Shortcuts {
    #[serde(default = "default_switch_modifier")]
    pub switch_modifier: String,
    #[serde(default = "default_previous_shortcut")]
    pub previous: String,
    #[serde(default = "default_palette_shortcut")]
    pub palette: String,
    #[serde(default = "default_floating_shortcut")]
    pub floating: String,
}
fn default_switch_modifier() -> String { "ctrl".into() }
fn default_previous_shortcut() -> String { "ctrl+`".into() }
fn default_palette_shortcut() -> String { "ctrl+k".into() }
fn default_floating_shortcut() -> String { "ctrl+shift+m".into() }
impl Default for Shortcuts {
    fn default() -> Self {
        Self { switch_modifier: default_switch_modifier(), previous: default_previous_shortcut(),
               palette: default_palette_shortcut(), floating: default_floating_shortcut() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default = "default_color")]
    pub color: String,
    /// Group name; empty = ungrouped. Stage 3 (P1-5); absent in old files.
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    /// "embedded" (isolated WebView2 window) or "external" (system
    /// Edge/Chrome with its own profile). Stage 3 (P1-7).
    #[serde(default = "default_open_mode")]
    pub open_mode: String,
    /// Per-account proxy (stage 4, P2-2). Empty = off, inherit the
    /// Windows system proxy / TUN. Non-empty is a validated
    /// scheme://[user:pass@]host:port and that account's window leaves
    /// the system proxy path. Never included in backup exports.
    #[serde(default)]
    pub proxy_url: String,
    /// Last window position/size (stage 8); None = never opened embedded.
    #[serde(default)]
    pub window_bounds: Option<WindowBounds>,
    #[serde(default)]
    pub created_at: u128,
    #[serde(default)]
    pub last_opened_at: Option<u128>,
}

fn default_color() -> String { "#7c5cff".into() }
fn default_open_mode() -> String { "embedded".into() }

/// Normalize an open-mode string; anything unknown falls back to embedded.
pub fn normalize_open_mode(mode: &str) -> String {
    if mode == "external" { "external".into() } else { "embedded".into() }
}

/// Validate + normalize a per-account proxy setting: empty stays empty
/// (off = inherit system proxy), a configured value is stored in its
/// validated canonical form. See proxy_guard::validate_proxy_url.
pub fn normalize_proxy_url(proxy_url: &str) -> Result<String, String> {
    Ok(crate::proxy_guard::validate_proxy_url(proxy_url)?.unwrap_or_default())
}

/// Clean a tag list: trim, cap length/count, de-duplicate case-insensitively.
pub fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tag in tags {
        let tag: String = tag.trim().chars().take(20).collect();
        if !tag.is_empty() && !out.iter().any(|t| t.eq_ignore_ascii_case(&tag)) {
            out.push(tag);
            if out.len() >= 8 { break; }
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: String,
    pub language: String,
    pub close_to_tray: bool,
    #[serde(default = "default_true")]
    pub quota_auto_read: bool,
    #[serde(default = "default_skills")]
    pub skills: Vec<String>,
    /// Managed group names (P1-5); accounts reference a group by name.
    #[serde(default)]
    pub groups: Vec<String>,
    /// Low-quota reminder threshold, percent remaining (P1-2).
    #[serde(default = "default_low_threshold")]
    pub low_quota_threshold: f64,
    #[serde(default = "default_true")]
    pub low_quota_notify: bool,
    /// Preferred external browser: "edge" or "chrome" (P1-7).
    #[serde(default = "default_external_browser")]
    pub external_browser: String,
    /// Stored autostart preference; the registry is the source of truth
    /// for the actual state shown in the UI (P1-8).
    #[serde(default)]
    pub autostart: bool,
    /// Floating quota mini window shown (stage 4, P2-1). Default off.
    #[serde(default)]
    pub floating_window: bool,
    /// Floating switcher collapsed to a mini bar (stage 7).
    #[serde(default)]
    pub floating_collapsed: bool,
    /// Persisted floating window position, logical px (stage 7).
    #[serde(default)]
    pub floating_x: Option<f64>,
    #[serde(default)]
    pub floating_y: Option<f64>,
    /// Check for updates at startup (stage 4, P2-4). Default off.
    #[serde(default)]
    pub update_check: bool,
    /// GitHub repo "owner/repo" for update checks; empty = the update
    /// channel is not configured and no check is made (P2-4).
    #[serde(default)]
    pub update_repo: String,
    /// Floating window opacity 0.4..=1 (stage 8).
    #[serde(default = "default_opacity")]
    pub floating_opacity: f64,
    /// Reopen last session's account windows at startup (stage 8).
    #[serde(default = "default_true")]
    pub restore_session: bool,
    /// Legacy (stage 8 toolbar, removed v0.12.1): kept only so old
    /// settings files / payloads still parse. Ignored everywhere.
    #[serde(default)]
    pub toolbar_enabled: bool,
    #[serde(default)]
    pub shortcuts: Shortcuts,
    /// Background quota refresh for open windows (stage 8). Default on.
    #[serde(default = "default_true")]
    pub quota_refresh_enabled: bool,
    /// Refresh interval in minutes (stage 8). Default 60 (hourly).
    #[serde(default = "default_refresh_minutes")]
    pub quota_refresh_minutes: u64,
    /// Download directory for account-window downloads (stage 9).
    /// Empty = system Downloads folder.
    #[serde(default)]
    pub download_dir: String,
    /// New-message reminders for background accounts (v0.12.3).
    /// Default on; only account name + unread count, never content.
    #[serde(default = "default_true")]
    pub new_message_notify: bool,
    /// Reminder sound in the main window (v0.12.3). Default off.
    #[serde(default)]
    pub new_message_sound: bool,
}
fn default_refresh_minutes() -> u64 { 60 }
fn default_opacity() -> f64 { 1.0 }

fn default_low_threshold() -> f64 { 20.0 }
fn default_external_browser() -> String { "edge".into() }

fn default_true() -> bool { true }

pub fn default_skills() -> Vec<String> {
    vec![
        "请帮我审查这段代码，指出 bug 和可改进之处：".into(),
        "请把下面的内容整理成要点清单：".into(),
        "请用中文解释这个概念，并举一个例子：".into(),
        "请帮我把这段话改得更简洁专业：".into(),
    ]
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "light".into(), language: "zh".into(), close_to_tray: true,
            quota_auto_read: true, skills: default_skills(), groups: Vec::new(),
            low_quota_threshold: default_low_threshold(), low_quota_notify: true,
            external_browser: default_external_browser(), autostart: false,
            floating_window: false, floating_collapsed: false, floating_x: None, floating_y: None, update_check: false, update_repo: String::new(),
            floating_opacity: default_opacity(), restore_session: true, toolbar_enabled: false,
            shortcuts: Shortcuts::default(), quota_refresh_enabled: true, quota_refresh_minutes: default_refresh_minutes(), download_dir: String::new(),
            new_message_notify: true, new_message_sound: false,
        }
    }
}

/// A GitHub-imported Skill (v0.11.0). Content is prompt text only;
/// nothing in it is ever executed. The local copy is the fallback
/// even after "saving into" a Muse account via chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportedSkill {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub content: String,
    /// v0.12: body size when content is elided in state snapshots.
    #[serde(default)]
    pub content_bytes: usize,
    pub source_url: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub imported_at: u128,
    #[serde(default)]
    pub bound_account_ids: Vec<String>,
    #[serde(default)]
    pub save_marks: Vec<SkillSaveMark>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillSaveMark {
    pub account_id: String,
    /// When the user clicked "存入该账号" (message filled into chat).
    pub initiated_at: u128,
    /// Only true when the user confirms that Muse replied it saved.
    #[serde(default)]
    pub confirmed_by_user: bool,
}

pub const MAX_SKILL_BYTES: usize = 256 * 1024;

pub fn validate_imported_skill(skill: &ImportedSkill) -> Result<(), String> {
    if skill.name.trim().is_empty() {
        return Err("Skill 名称不能为空".into());
    }
    if skill.content.trim().is_empty() {
        return Err("Skill 正文不能为空".into());
    }
    if skill.content.len() > MAX_SKILL_BYTES {
        return Err(format!("Skill 正文超过 {}KB 上限", MAX_SKILL_BYTES / 1024));
    }
    let url = skill.source_url.trim();
    let ok = ["https://github.com/", "https://raw.githubusercontent.com/", "https://api.github.com/"]
        .iter().any(|prefix| url.starts_with(prefix));
    if !ok {
        return Err("Skill 来源必须是 https 的 GitHub 地址".into());
    }
    Ok(())
}


/// An MCP server configuration (v0.11.0). Configuration management
/// only: MultipleMuse never connects to the server and never runs
/// `command`. env/headers may hold secrets in this local plaintext
/// file — the UI warns about that; chat text, copies and backups
/// always carry placeholders instead of secret values.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpConfig {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default = "default_transport")]
    pub transport: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub env: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub source_url: String,
    #[serde(default)]
    pub source_path: String,
    #[serde(default)]
    pub bound_account_ids: Vec<String>,
    #[serde(default)]
    pub save_marks: Vec<SkillSaveMark>,
    #[serde(default)]
    pub created_at: u128,
    #[serde(default)]
    pub updated_at: u128,
}
fn default_transport() -> String { "stdio".into() }

pub fn is_secret_key(key: &str) -> bool {
    let k = key.to_lowercase();
    ["key", "token", "secret", "password", "passwd", "passphrase", "pwd",
     "authorization", "auth", "credential", "private", "session", "cookie",
     "dsn", "jwt", "database_url", "webhook", "signing"]
        .iter().any(|w| k.contains(w))
}

pub const SECRET_PLACEHOLDER: &str = "<请在该账号的安全入口填写>";

/// Copy with every secret value replaced by the placeholder — the
/// only form allowed in backups (chat/copy redaction is frontend).
pub fn redacted_mcp_config(config: &McpConfig) -> McpConfig {
    let mut out = config.clone();
    // Default-deny: every env/header value is redacted in backups.
    // Non-sensitive values are cheap for the user to re-enter; a
    // leaked credential is not.
    for v in out.env.values_mut().chain(out.headers.values_mut()) {
        if !v.is_empty() {
            *v = SECRET_PLACEHOLDER.into();
        }
    }
    out.url = redact_url(&out.url);
    out.command = redact_command_line(&out.command);
    out.args = redact_args(&out.args);
    out
}

/// Strip userinfo and sensitive query params from a URL.
pub fn redact_url(url: &str) -> String {
    let mut out = url.to_string();
    if let Some(scheme_end) = out.find("://") {
        let rest = &out[scheme_end + 3..];
        if let Some(at) = rest.find('@') {
            let host_start = scheme_end + 3 + at + 1;
            out = format!("{}://{}", &out[..scheme_end], &out[host_start..]);
        }
    }
    if let Some(q) = out.find('?') {
        let (base, query) = out.split_at(q);
        let params: Vec<String> = query[1..].split('&').map(|pair| {
            let key = pair.split('=').next().unwrap_or("");
            if is_secret_key(key) && pair.contains('=') {
                format!("{key}={SECRET_PLACEHOLDER}")
            } else {
                pair.to_string()
            }
        }).collect();
        out = format!("{base}?{}", params.join("&"));
    }
    out
}

fn redact_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push(SECRET_PLACEHOLDER.into());
            redact_next = false;
            continue;
        }
        // Authorization: Bearer xxx / Authorization: xxx as one arg.
        let lower = arg.to_lowercase();
        if let Some(pos) = lower.find("authorization:") {
            out.push(format!("{}Authorization: {SECRET_PLACEHOLDER}", &arg[..pos]));
            continue;
        }
        if lower.contains("bearer ") || lower.contains("basic ") {
            let pos = lower.find("bearer ").or_else(|| lower.find("basic ")).unwrap();
            out.push(format!("{}{}", &arg[..pos + 7], SECRET_PLACEHOLDER));
            continue;
        }
        if let Some(eq) = arg.find('=') {
            let key = arg[..eq].trim_start_matches('-');
            if is_secret_key(key) {
                out.push(format!("{}={SECRET_PLACEHOLDER}", &arg[..eq]));
                continue;
            }
        }
        if arg.starts_with('-') && is_secret_key(arg.trim_start_matches('-')) {
            redact_next = true;
        }
        out.push(redact_url(arg));
    }
    out
}

fn redact_command_line(command: &str) -> String {
    // Token-level: split on whitespace (quotes are not preserved in
    // the redacted form; it is for display/backup, never executed).
    let tokens: Vec<String> = command.split_whitespace().map(|t| t.to_string()).collect();
    redact_args(&tokens).join(" ")
}

pub fn validate_mcp_config(config: &McpConfig) -> Result<(), String> {
    if config.name.trim().is_empty() {
        return Err("MCP 配置名称必填".into());
    }
    let size = serde_json::to_string(config).map(|s| s.len()).unwrap_or(usize::MAX);
    if size > MAX_SKILL_BYTES {
        return Err(format!("MCP 配置超过 {}KB 上限", MAX_SKILL_BYTES / 1024));
    }
    match config.transport.as_str() {
        "stdio" => {
            if config.command.trim().is_empty() {
                return Err("stdio 传输必须填写 command".into());
            }
        }
        "http" | "sse" => {
            let url = config.url.trim();
            let host = url.split("://").nth(1).unwrap_or("")
                .split(['/', ':', '?', '#']).next().unwrap_or("");
            let local = url.starts_with("http://") && matches!(host, "localhost" | "127.0.0.1" | "[::1]");
            if !url.starts_with("https://") && !local {
                return Err("http/sse 的 url 必须是 https（本地 http://localhost 例外）".into());
            }
        }
        other => return Err(format!("未知传输类型：{other}")),
    }
    Ok(())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoreData {
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub settings: Settings,
    #[serde(default)]
    pub imported_skills: Vec<ImportedSkill>,
    #[serde(default)]
    pub mcp_configs: Vec<McpConfig>,
    /// Latest quota per account is the last entry; history capped at 20.
    #[serde(default)]
    pub quotas: HashMap<String, Vec<QuotaRecord>>,
    /// Account ids whose windows were open at last exit (stage 8 restore).
    #[serde(default)]
    pub last_open_accounts: Vec<String>,
}

pub fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

pub fn validate_name(name: &str, accounts: &[Account], exclude_id: Option<&str>) -> Result<String, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("名称不能为空".into());
    }
    if trimmed.chars().count() > 40 {
        return Err("名称太长（最多 40 字）".into());
    }
    let lower = trimmed.to_lowercase();
    if accounts.iter().any(|a| Some(a.id.as_str()) != exclude_id && a.name.trim().to_lowercase() == lower) {
        return Err("已有同名账号".into());
    }
    Ok(trimmed.to_string())
}

/// Which side effects an update_settings call actually needs
/// (v0.10.2). Slider drags used to re-register every global
/// shortcut and re-apply the floating window dozens of times.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsEffects {
    pub apply_floating: bool,
    pub register_shortcuts: bool,
    pub evaluate_low_quota: bool,
    pub save: bool,
}

pub fn settings_effects(old: &Settings, new: &Settings) -> SettingsEffects {
    SettingsEffects {
        apply_floating: old.floating_window != new.floating_window,
        register_shortcuts: old.shortcuts != new.shortcuts,
        evaluate_low_quota: old.low_quota_threshold != new.low_quota_threshold
            || old.low_quota_notify != new.low_quota_notify,
        save: old != new,
    }
}

pub struct Store {
    path: PathBuf,
    pub data: StoreData,
}

impl Store {
    pub fn load(dir: &Path) -> Result<Self, String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let path = dir.join("accounts.json");
        let mut data: StoreData = if path.exists() {
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            serde_json::from_str(&text).map_err(|e| format!("账号数据文件损坏：{e}"))?
        } else {
            StoreData::default()
        };
        // v0.10.2 migration: older versions stored raw page/chat
        // lines in quota reset/extra text. Clean every record on
        // load so legacy snippets vanish immediately after upgrade;
        // the next save persists the cleaned form.
        for history in data.quotas.values_mut() {
            for record in history.iter_mut() {
                crate::quota::sanitize_record(record);
            }
        }
        Ok(Self { path, data })
    }

    pub fn save(&self) -> Result<(), String> {
        let text = serde_json::to_string(&self.data).map_err(|e| e.to_string())?;
        // Unique tmp name: concurrent saves (settings slider bursts,
        // deferred mark-opened, floating position) must not clobber
        // each other's tmp file mid-rename.
        static SAVE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let seq = SAVE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let tmp = self.path.with_extension(format!("json.tmp.{}-{seq}", std::process::id()));
        fs::write(&tmp, text).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &self.path).map_err(|e| e.to_string())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_account(
        &mut self, name: &str, note: &str, color: &str,
        group: &str, tags: &[String], open_mode: &str, proxy_url: &str,
    ) -> Result<Account, String> {
        let name = validate_name(name, &self.data.accounts, None)?;
        let proxy_url = normalize_proxy_url(proxy_url)?;
        let group = self.ensure_group(group)?;
        let account = Account {
            id: uuid::Uuid::new_v4().to_string(),
            name,
            note: note.trim().chars().take(200).collect(),
            color: normalize_color(color),
            group,
            tags: normalize_tags(tags),
            open_mode: normalize_open_mode(open_mode),
            proxy_url,
            window_bounds: None,
            created_at: now_ms(),
            last_opened_at: None,
        };
        self.data.accounts.push(account.clone());
        self.save()?;
        Ok(account)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn rename_account(
        &mut self, id: &str, name: &str, note: &str, color: &str,
        group: &str, tags: &[String], open_mode: &str, proxy_url: &str,
    ) -> Result<(), String> {
        let name = validate_name(name, &self.data.accounts, Some(id))?;
        let proxy_url = normalize_proxy_url(proxy_url)?;
        let group = self.ensure_group(group)?;
        let account = self.find_mut(id)?;
        account.name = name;
        account.note = note.trim().chars().take(200).collect();
        account.color = normalize_color(color);
        account.group = group;
        account.tags = normalize_tags(tags);
        account.open_mode = normalize_open_mode(open_mode);
        account.proxy_url = proxy_url;
        self.save()
    }

    /// Validate a group name and register it in the managed list if new.
    /// Returns the canonical (existing-cased) group name, or "" for none.
    pub fn ensure_group(&mut self, group: &str) -> Result<String, String> {
        let trimmed = group.trim();
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        if trimmed.chars().count() > 30 {
            return Err("分组名太长（最多 30 字）".into());
        }
        if let Some(existing) = self.data.settings.groups.iter()
            .find(|g| g.eq_ignore_ascii_case(trimmed))
        {
            return Ok(existing.clone());
        }
        self.data.settings.groups.push(trimmed.to_string());
        Ok(trimmed.to_string())
    }

    pub fn add_group(&mut self, name: &str) -> Result<(), String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("分组名不能为空".into());
        }
        if self.data.settings.groups.iter().any(|g| g.eq_ignore_ascii_case(trimmed)) {
            return Err("已有同名分组".into());
        }
        self.ensure_group(trimmed)?;
        self.save()
    }

    /// Rename a group everywhere; account data itself is untouched.
    pub fn rename_group(&mut self, old: &str, new: &str) -> Result<(), String> {
        let new = new.trim();
        if new.is_empty() {
            return Err("分组名不能为空".into());
        }
        if new.chars().count() > 30 {
            return Err("分组名太长（最多 30 字）".into());
        }
        if self.data.settings.groups.iter()
            .any(|g| g.eq_ignore_ascii_case(new) && !g.eq_ignore_ascii_case(old))
        {
            return Err("已有同名分组".into());
        }
        let mut found = false;
        for g in &mut self.data.settings.groups {
            if g.eq_ignore_ascii_case(old) {
                *g = new.to_string();
                found = true;
            }
        }
        for account in &mut self.data.accounts {
            if account.group.eq_ignore_ascii_case(old) {
                account.group = new.to_string();
                found = true;
            }
        }
        if !found {
            return Err("分组不存在".into());
        }
        if !self.data.settings.groups.iter().any(|g| g.eq_ignore_ascii_case(new)) {
            self.data.settings.groups.push(new.to_string());
        }
        self.save()
    }

    /// Delete a group; its accounts become ungrouped, never deleted.
    pub fn delete_group(&mut self, name: &str) -> Result<(), String> {
        let before = self.data.settings.groups.len();
        self.data.settings.groups.retain(|g| !g.eq_ignore_ascii_case(name));
        let mut touched = self.data.settings.groups.len() != before;
        for account in &mut self.data.accounts {
            if account.group.eq_ignore_ascii_case(name) {
                account.group = String::new();
                touched = true;
            }
        }
        if !touched {
            return Err("分组不存在".into());
        }
        self.save()
    }


    /// Upsert an imported skill (empty id = new; existing id =
    /// overwrite/re-import). Bindings/marks of the stored copy are
    /// preserved on overwrite unless the payload carries its own.
    pub fn upsert_imported_skill(&mut self, mut skill: ImportedSkill) -> Result<ImportedSkill, String> {
        validate_imported_skill(&skill)?;
        skill.name = skill.name.trim().chars().take(80).collect();
        skill.description = skill.description.trim().chars().take(300).collect();
        if skill.imported_at == 0 {
            skill.imported_at = now_ms();
        }
        if skill.id.is_empty() {
            skill.id = uuid::Uuid::new_v4().to_string();
            self.data.imported_skills.push(skill.clone());
        } else if let Some(existing) = self.data.imported_skills.iter_mut().find(|x| x.id == skill.id) {
            if skill.bound_account_ids.is_empty() {
                skill.bound_account_ids = existing.bound_account_ids.clone();
            }
            if skill.save_marks.is_empty() {
                skill.save_marks = existing.save_marks.clone();
            }
            *existing = skill.clone();
        } else {
            self.data.imported_skills.push(skill.clone());
        }
        self.save()?;
        Ok(skill)
    }

    pub fn delete_imported_skill(&mut self, id: &str) -> Result<(), String> {
        let before = self.data.imported_skills.len();
        self.data.imported_skills.retain(|x| x.id != id);
        if self.data.imported_skills.len() == before {
            return Err("Skill 不存在".into());
        }
        self.save()
    }

    pub fn set_skill_binding(&mut self, skill_id: &str, account_id: &str, bound: bool) -> Result<(), String> {
        self.find(account_id)?;
        let skill = self.data.imported_skills.iter_mut().find(|x| x.id == skill_id)
            .ok_or_else(|| "Skill 不存在".to_string())?;
        if bound {
            if !skill.bound_account_ids.iter().any(|x| x == account_id) {
                skill.bound_account_ids.push(account_id.to_string());
            }
        } else {
            skill.bound_account_ids.retain(|x| x != account_id);
        }
        self.save()
    }

    /// Record "存入该账号" initiation / user confirmation. Never
    /// claims the Muse saved it — confirmed_by_user is the user's
    /// own attestation after seeing that Muse's reply.
    pub fn mark_skill_save(&mut self, skill_id: &str, account_id: &str, confirmed_by_user: bool) -> Result<(), String> {
        self.find(account_id)?;
        let skill = self.data.imported_skills.iter_mut().find(|x| x.id == skill_id)
            .ok_or_else(|| "Skill 不存在".to_string())?;
        if !skill.bound_account_ids.iter().any(|x| x == account_id) {
            skill.bound_account_ids.push(account_id.to_string());
        }
        if let Some(mark) = skill.save_marks.iter_mut().find(|m| m.account_id == account_id) {
            if confirmed_by_user {
                mark.confirmed_by_user = true;
            } else {
                mark.initiated_at = now_ms();
                mark.confirmed_by_user = false;
            }
        } else {
            skill.save_marks.push(SkillSaveMark {
                account_id: account_id.to_string(),
                initiated_at: now_ms(),
                confirmed_by_user,
            });
        }
        self.save()
    }


    pub fn upsert_mcp_config(&mut self, mut config: McpConfig) -> Result<McpConfig, String> {
        validate_mcp_config(&config)?;
        config.name = config.name.trim().chars().take(80).collect();
        let now = now_ms();
        if config.created_at == 0 {
            config.created_at = now;
        }
        config.updated_at = now;
        if config.id.is_empty() {
            config.id = uuid::Uuid::new_v4().to_string();
            self.data.mcp_configs.push(config.clone());
        } else if let Some(existing) = self.data.mcp_configs.iter_mut().find(|x| x.id == config.id) {
            if config.bound_account_ids.is_empty() {
                config.bound_account_ids = existing.bound_account_ids.clone();
            }
            if config.save_marks.is_empty() {
                config.save_marks = existing.save_marks.clone();
            }
            config.created_at = existing.created_at;
            *existing = config.clone();
        } else {
            self.data.mcp_configs.push(config.clone());
        }
        self.save()?;
        Ok(config)
    }

    pub fn delete_mcp_config(&mut self, id: &str) -> Result<(), String> {
        let before = self.data.mcp_configs.len();
        self.data.mcp_configs.retain(|x| x.id != id);
        if self.data.mcp_configs.len() == before {
            return Err("MCP 配置不存在".into());
        }
        self.save()
    }

    pub fn set_mcp_binding(&mut self, config_id: &str, account_id: &str, bound: bool) -> Result<(), String> {
        self.find(account_id)?;
        let config = self.data.mcp_configs.iter_mut().find(|x| x.id == config_id)
            .ok_or_else(|| "MCP 配置不存在".to_string())?;
        if bound {
            if !config.bound_account_ids.iter().any(|x| x == account_id) {
                config.bound_account_ids.push(account_id.to_string());
            }
        } else {
            config.bound_account_ids.retain(|x| x != account_id);
        }
        self.save()
    }

    pub fn mark_mcp_save(&mut self, config_id: &str, account_id: &str, confirmed_by_user: bool) -> Result<(), String> {
        self.find(account_id)?;
        let config = self.data.mcp_configs.iter_mut().find(|x| x.id == config_id)
            .ok_or_else(|| "MCP 配置不存在".to_string())?;
        if !config.bound_account_ids.iter().any(|x| x == account_id) {
            config.bound_account_ids.push(account_id.to_string());
        }
        if let Some(mark) = config.save_marks.iter_mut().find(|m| m.account_id == account_id) {
            if confirmed_by_user {
                mark.confirmed_by_user = true;
            } else {
                mark.initiated_at = now_ms();
                mark.confirmed_by_user = false;
            }
        } else {
            config.save_marks.push(SkillSaveMark {
                account_id: account_id.to_string(),
                initiated_at: now_ms(),
                confirmed_by_user,
            });
        }
        self.save()
    }

    pub fn delete_account(&mut self, id: &str) -> Result<(), String> {
        let before = self.data.accounts.len();
        self.data.accounts.retain(|a| a.id != id);
        if self.data.accounts.len() == before {
            return Err("账号不存在".into());
        }
        self.data.quotas.remove(id);
        self.data.last_open_accounts.retain(|x| x != id);
        // v0.11.0: account deletion cleans skill bindings/marks.
        for skill in self.data.imported_skills.iter_mut() {
            skill.bound_account_ids.retain(|x| x != id);
            skill.save_marks.retain(|m| m.account_id != id);
        }
        for config in self.data.mcp_configs.iter_mut() {
            config.bound_account_ids.retain(|x| x != id);
            config.save_marks.retain(|m| m.account_id != id);
        }
        self.save()
    }

    pub fn reorder(&mut self, ids: &[String]) -> Result<(), String> {
        if ids.len() != self.data.accounts.len() {
            return Err("排序数据不完整".into());
        }
        {
            let mut seen = std::collections::HashSet::new();
            if ids.iter().any(|id| !seen.insert(id)) {
                return Err("排序数据包含重复账号".into());
            }
        }
        let mut next = Vec::with_capacity(ids.len());
        for id in ids {
            let account = self.data.accounts.iter().find(|a| &a.id == id)
                .ok_or_else(|| "排序数据包含未知账号".to_string())?;
            next.push(account.clone());
        }
        self.data.accounts = next;
        self.save()
    }

    pub fn set_window_bounds(&mut self, id: &str, bounds: WindowBounds) -> Result<(), String> {
        self.find_mut(id)?.window_bounds = Some(bounds);
        self.save()
    }

    pub fn set_last_open(&mut self, ids: Vec<String>) -> Result<(), String> {
        let valid: Vec<String> = ids.into_iter()
            .filter(|id| self.data.accounts.iter().any(|a| &a.id == id))
            .collect();
        if valid != self.data.last_open_accounts {
            self.data.last_open_accounts = valid;
            self.save()?;
        }
        Ok(())
    }

    pub fn mark_opened(&mut self, id: &str) -> Result<(), String> {
        // v0.12: switching accounts used to rewrite the whole store
        // file every time. lastOpenedAt is cosmetic: update memory
        // always, persist at most once a minute per account.
        let now = now_ms();
        let account = self.find_mut(id)?;
        let stale = account.last_opened_at.map(|t| now.saturating_sub(t) >= 60_000).unwrap_or(true);
        account.last_opened_at = Some(now);
        if stale { self.save() } else { Ok(()) }
    }

    /// Returns true when the record was actually stored. Stage 12:
    /// callers use this to skip state emits / tray rebuilds for the
    /// duplicate readings repeated DOM scans produce.
    pub fn record_quota(&mut self, id: &str, mut record: QuotaRecord) -> Result<bool, String> {
        self.find(id)?;
        // Data-layer guarantee: no raw page text ever reaches disk.
        crate::quota::sanitize_record(&mut record);
        let history = self.data.quotas.entry(id.to_string()).or_default();
        // Skip exact duplicates from repeated DOM scans.
        if let Some(last) = history.last() {
            if last.remaining_percent == record.remaining_percent
                && last.reset_text == record.reset_text
                && last.extra_text == record.extra_text
                && last.source == record.source
            {
                return Ok(false);
            }
        }
        history.push(record);
        if history.len() > 20 {
            let excess = history.len() - 20;
            history.drain(0..excess);
        }
        self.save()?;
        Ok(true)
    }

    /// v0.12.1 stock correction: drop every auto-read quota record
    /// (possibly cross-recorded by older versions), keep manual
    /// entries. Returns how many records were removed.
    pub fn clear_auto_quotas(&mut self) -> usize {
        let mut removed = 0;
        for history in self.data.quotas.values_mut() {
            let before = history.len();
            history.retain(|q| q.source == "manual");
            removed += before - history.len();
        }
        self.data.quotas.retain(|_, h| !h.is_empty());
        removed
    }

    pub fn latest_quotas(&self) -> HashMap<String, QuotaRecord> {
        self.data
            .quotas
            .iter()
            .filter_map(|(id, h)| h.last().map(|q| (id.clone(), q.clone())))
            .collect()
    }

    pub fn find(&self, id: &str) -> Result<&Account, String> {
        self.data.accounts.iter().find(|a| a.id == id).ok_or_else(|| "账号不存在".into())
    }

    fn find_mut(&mut self, id: &str) -> Result<&mut Account, String> {
        self.data.accounts.iter_mut().find(|a| a.id == id).ok_or_else(|| "账号不存在".into())
    }
}

/// Profile directory for one account's isolated WebView2 user-data folder.
/// The account id is a UUID we generated; reject anything path-like.
fn checked_profile_dir(base: &Path, sub: &str, account_id: &str) -> Result<PathBuf, String> {
    if account_id.is_empty()
        || account_id.contains(['/', '\\', '.'])
        || !account_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err("非法的账号 ID".into());
    }
    Ok(base.join(sub).join(account_id))
}

pub fn profile_dir(base: &Path, account_id: &str) -> Result<PathBuf, String> {
    checked_profile_dir(base, "profiles", account_id)
}

/// Separate profile tree for external-browser mode (P1-7), so embedded and
/// external sign-in states never share a directory.
pub fn external_profile_dir(base: &Path, account_id: &str) -> Result<PathBuf, String> {
    checked_profile_dir(base, "external-profiles", account_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("mm-test-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn account_crud_and_persistence() {
        let dir = temp_dir("crud");
        let mut store = Store::load(&dir).unwrap();
        assert!(store.data.accounts.is_empty(), "首次启动必须为空列表，不硬编码账号");
        let a = store.add_account("Pengu", "主账号", "#7c5cff", "指挥", &["主力".into()], "embedded", "").unwrap();
        let b = store.add_account("MoMo", "", "#0ea5e9", "执行", &[], "external", "").unwrap();
        assert!(store.add_account("pengu", "", "#000", "", &[], "embedded", "").is_err(), "重名应被拒绝");
        assert!(store.add_account("  ", "", "#000", "", &[], "embedded", "").is_err());
        store.rename_account(&b.id, "MoMo2", "副手", "#10b981", "执行", &[], "external", "").unwrap();
        store.reorder(&[b.id.clone(), a.id.clone()]).unwrap();
        assert_eq!(store.data.accounts[0].name, "MoMo2");
        store.mark_opened(&a.id).unwrap();
        // Reload from disk: list, order and settings survive restart.
        let reloaded = Store::load(&dir).unwrap();
        assert_eq!(reloaded.data.accounts.len(), 2);
        assert_eq!(reloaded.data.accounts[0].id, b.id);
        assert!(reloaded.find(&a.id).unwrap().last_opened_at.is_some());
        let mut store = reloaded;
        store.delete_account(&a.id).unwrap();
        assert_eq!(store.data.accounts.len(), 1);
        assert!(store.delete_account("missing").is_err());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn old_accounts_json_without_stage3_fields_still_loads() {
        // Stage 1/2 file shape: no group/tags/openMode, minimal settings.
        let dir = temp_dir("legacy");
        fs::write(dir.join("accounts.json"), r##"{
            "accounts": [{
                "id": "123e4567-e89b-12d3-a456-426614174000",
                "name": "Old", "note": "", "color": "#000",
                "createdAt": 1, "lastOpenedAt": null
            }],
            "settings": { "theme": "dark", "language": "zh", "closeToTray": true }
        }"##).unwrap();
        let store = Store::load(&dir).unwrap();
        let account = &store.data.accounts[0];
        assert_eq!(account.group, "");
        assert!(account.tags.is_empty());
        assert_eq!(account.open_mode, "embedded");
        assert_eq!(store.data.settings.low_quota_threshold, 20.0);
        assert!(store.data.settings.low_quota_notify);
        assert_eq!(store.data.settings.external_browser, "edge");
        assert!(!store.data.settings.autostart);
        assert!(store.data.settings.groups.is_empty());
        assert_eq!(account.proxy_url, "", "旧数据无 proxyUrl = 关闭，继承系统代理");
        assert!(!store.data.settings.floating_window);
        assert!(!store.data.settings.update_check);
        assert_eq!(store.data.settings.update_repo, "");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn group_crud_never_touches_account_data() {
        let dir = temp_dir("groups");
        let mut store = Store::load(&dir).unwrap();
        let a = store.add_account("A", "备注", "#111", "指挥", &["主力".into(), "主力".into()], "embedded", "").unwrap();
        let b = store.add_account("B", "", "#222", "指挥", &[], "weird-mode", "").unwrap();
        assert_eq!(store.data.settings.groups, vec!["指挥".to_string()]);
        assert_eq!(store.find(&a.id).unwrap().tags, vec!["主力".to_string()], "标签去重");
        assert_eq!(store.find(&b.id).unwrap().open_mode, "embedded", "未知打开方式回退内嵌");
        assert!(store.add_group("指挥").is_err(), "重名分组应被拒绝");
        store.add_group("内容").unwrap();
        store.rename_group("指挥", "统筹").unwrap();
        assert_eq!(store.find(&a.id).unwrap().group, "统筹");
        assert_eq!(store.find(&a.id).unwrap().note, "备注", "改组名不影响账号数据");
        store.delete_group("统筹").unwrap();
        assert_eq!(store.data.accounts.len(), 2, "删分组不删账号");
        assert_eq!(store.find(&a.id).unwrap().group, "");
        assert!(store.delete_group("不存在").is_err());
        let reloaded = Store::load(&dir).unwrap();
        assert_eq!(reloaded.data.settings.groups, vec!["内容".to_string()]);
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn stage4_proxy_and_settings_persist_and_validate() {
        let dir = temp_dir("stage4");
        let mut store = Store::load(&dir).unwrap();
        let a = store.add_account("A", "", "#111", "", &[], "embedded",
            "socks5://user:pass@proxy.example.com:1080").unwrap();
        assert_eq!(a.proxy_url, "socks5://user:pass@proxy.example.com:1080");
        assert!(store.add_account("B", "", "#111", "", &[], "embedded",
            "socks5://host:1080 --bad-flag").is_err(), "注入式代理必须被拒绝");
        assert!(store.rename_account(&a.id, "A", "", "#111", "", &[], "embedded",
            "not-a-proxy").is_err());
        store.rename_account(&a.id, "A", "", "#111", "", &[], "embedded", "").unwrap();
        assert_eq!(store.find(&a.id).unwrap().proxy_url, "", "清空代理恢复系统代理");
        store.data.settings.floating_window = true;
        store.data.settings.update_check = true;
        store.data.settings.update_repo = "owner/repo".into();
        store.save().unwrap();
        let reloaded = Store::load(&dir).unwrap();
        assert!(reloaded.data.settings.floating_window);
        assert!(reloaded.data.settings.update_check);
        assert_eq!(reloaded.data.settings.update_repo, "owner/repo");
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn clamp_bounds_keeps_window_on_screen() {
        let monitors = [(0.0, 0.0, 1920.0, 1080.0), (1920.0, 0.0, 1920.0, 1080.0)];
        let on_second = clamp_bounds(WindowBounds { x: 2200.0, y: 100.0, width: 1280.0, height: 860.0, maximized: false }, &monitors).unwrap();
        assert_eq!(on_second.x, 2200.0);
        // Saved on a disconnected third monitor: lands on the first.
        let orphan = clamp_bounds(WindowBounds { x: 9000.0, y: 5000.0, width: 1280.0, height: 860.0, maximized: true }, &monitors).unwrap();
        assert!(orphan.x <= 1920.0 - 120.0 && orphan.y <= 1080.0 - 48.0);
        assert!(orphan.maximized);
        // Tiny/huge sizes are clamped; no monitors = default placement.
        let tiny = clamp_bounds(WindowBounds { x: 0.0, y: 0.0, width: 10.0, height: 10.0, maximized: false }, &monitors).unwrap();
        assert_eq!((tiny.width, tiny.height), (480.0, 360.0));
        assert!(clamp_bounds(tiny, &[]).is_none());
    }

    #[test]
    fn stage8_settings_defaults_and_last_open() {
        let dir = temp_dir("stage8");
        let mut store = Store::load(&dir).unwrap();
        assert_eq!(store.data.settings.floating_opacity, 1.0);
        assert!(store.data.settings.restore_session);
        assert!(!store.data.settings.toolbar_enabled, "工具条已移除，旧字段忽略");
        assert_eq!(store.data.settings.shortcuts, Shortcuts::default());
        let a = store.add_account("A", "", "#111", "", &[], "embedded", "").unwrap();
        store.set_window_bounds(&a.id, WindowBounds { x: 10.0, y: 20.0, width: 1000.0, height: 700.0, maximized: false }).unwrap();
        store.set_last_open(vec![a.id.clone(), "ghost".into()]).unwrap();
        let reloaded = Store::load(&dir).unwrap();
        assert_eq!(reloaded.data.last_open_accounts, vec![a.id.clone()], "未知账号被过滤");
        assert_eq!(reloaded.find(&a.id).unwrap().window_bounds.unwrap().width, 1000.0);
        let mut store = reloaded;
        store.delete_account(&a.id).unwrap();
        assert!(store.data.last_open_accounts.is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn profile_dir_rejects_traversal() {
        let base = Path::new("/data");
        assert!(profile_dir(base, "../evil").is_err());
        assert!(profile_dir(base, "a/b").is_err());
        assert!(profile_dir(base, "").is_err());
        let ok = profile_dir(base, "123e4567-e89b-12d3-a456-426614174000").unwrap();
        assert!(ok.ends_with("profiles/123e4567-e89b-12d3-a456-426614174000"));
    }

    #[test]
    fn v0102_legacy_quota_snippets_cleaned_on_load() {
        let dir = temp_dir("quota-clean");
        fs::write(dir.join("accounts.json"), r##"{
            "accounts": [{"id": "a1", "name": "MoLo", "note": "", "color": "#000"}],
            "settings": { "theme": "dark", "language": "zh", "closeToTray": true },
            "quotas": {"a1": [{
                "remainingPercent": 100.0,
                "resetText": "助手消息：想让我回传周额度已用/剩余百分比、重置时间、额外额度和查询时间。",
                "extraText": "助手消息：额外使用额度已用 0%，剩余 10 亿个词元。",
                "source": "auto-page", "updatedAt": 1
            }]}
        }"##).unwrap();
        let store = Store::load(&dir).unwrap();
        let q = &store.data.quotas["a1"][0];
        assert_eq!(q.reset_text, None, "旧聊天原文必须清除");
        assert_eq!(q.extra_text.as_deref(), Some("额外额度剩余 10亿词元"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v0102_settings_effects_skip_unchanged() {
        let old = Settings::default();
        // Opacity-only change: save, but no shortcut/floating/low-quota work.
        let mut new = old.clone();
        new.floating_opacity = 0.6;
        assert_eq!(settings_effects(&old, &new), SettingsEffects {
            apply_floating: false, register_shortcuts: false,
            evaluate_low_quota: false, save: true,
        });
        // No change at all: nothing.
        assert_eq!(settings_effects(&old, &old.clone()), SettingsEffects {
            apply_floating: false, register_shortcuts: false,
            evaluate_low_quota: false, save: false,
        });
        let mut new = old.clone();
        new.shortcuts.palette = "ctrl+shift+k".into();
        new.floating_window = !old.floating_window;
        new.low_quota_threshold = 30.0;
        let fx = settings_effects(&old, &new);
        assert!(fx.apply_floating && fx.register_shortcuts && fx.evaluate_low_quota && fx.save);
    }

    #[test]
    fn v0110_imported_skill_crud_binding_and_account_cleanup() {
        let dir = temp_dir("skills");
        let mut store = Store::load(&dir).unwrap();
        let a = store.add_account("Pengu", "", "#000", "", &[], "embedded", "").unwrap();
        let skill = ImportedSkill {
            id: String::new(), name: "demo".into(), description: "d".into(),
            content: "# Demo\nbody".into(), content_bytes: 0,
            source_url: "https://github.com/o/r".into(),
            source_path: "SKILL.md".into(), imported_at: 0,
            bound_account_ids: vec![], save_marks: vec![],
        };
        let saved = store.upsert_imported_skill(skill).unwrap();
        assert!(!saved.id.is_empty());
        store.set_skill_binding(&saved.id, &a.id, true).unwrap();
        store.mark_skill_save(&saved.id, &a.id, false).unwrap();
        let reloaded = Store::load(&dir).unwrap();
        assert_eq!(reloaded.data.imported_skills.len(), 1);
        assert_eq!(reloaded.data.imported_skills[0].bound_account_ids, vec![a.id.clone()]);
        assert!(!reloaded.data.imported_skills[0].save_marks[0].confirmed_by_user);
        // Oversize / non-GitHub source rejected.
        let mut bad = saved.clone();
        bad.content = "x".repeat(MAX_SKILL_BYTES + 1);
        assert!(store.upsert_imported_skill(bad).is_err());
        let mut bad2 = saved.clone();
        bad2.source_url = "https://example.com/o/r".into();
        assert!(store.upsert_imported_skill(bad2).is_err());
        // Account deletion cleans bindings and marks.
        store.delete_account(&a.id).unwrap();
        assert!(store.data.imported_skills[0].bound_account_ids.is_empty());
        assert!(store.data.imported_skills[0].save_marks.is_empty());
        store.delete_imported_skill(&saved.id).unwrap();
        assert!(store.data.imported_skills.is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v0110_mcp_config_crud_redaction_and_cleanup() {
        let dir = temp_dir("mcp");
        let mut store = Store::load(&dir).unwrap();
        let a = store.add_account("Pengu", "", "#000", "", &[], "embedded", "").unwrap();
        let config = McpConfig {
            id: String::new(), name: "demo-mcp".into(), transport: "stdio".into(),
            command: "npx".into(), args: vec!["-y".into(), "server".into(), "--token=abc123".into()],
            url: String::new(),
            env: [("API_KEY".to_string(), "sk-secret".to_string()),
                  ("REGION".to_string(), "cn".to_string())].into_iter().collect(),
            headers: [("Authorization".to_string(), "Bearer xyz".to_string())].into_iter().collect(),
            source_url: String::new(), source_path: String::new(),
            bound_account_ids: vec![], save_marks: vec![], created_at: 0, updated_at: 0,
        };
        let saved = store.upsert_mcp_config(config).unwrap();
        let redacted = redacted_mcp_config(&saved);
        let json = serde_json::to_string(&redacted).unwrap();
        for secret in ["sk-secret", "Bearer xyz", "abc123"] {
            assert!(!json.contains(secret), "redacted config leaks {secret}");
        }
        assert!(!json.contains("\"cn\""), "v0.12 default-deny: all env values redacted");
        // Validation: stdio without command, http without https.
        let mut bad = saved.clone();
        bad.command = String::new();
        assert!(store.upsert_mcp_config(bad).is_err());
        let mut bad2 = saved.clone();
        bad2.transport = "http".into();
        bad2.url = "http://example.com/mcp".into();
        assert!(store.upsert_mcp_config(bad2).is_err());
        store.set_mcp_binding(&saved.id, &a.id, true).unwrap();
        store.mark_mcp_save(&saved.id, &a.id, false).unwrap();
        store.delete_account(&a.id).unwrap();
        assert!(store.data.mcp_configs[0].bound_account_ids.is_empty());
        assert!(store.data.mcp_configs[0].save_marks.is_empty());
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn v012_redaction_color_reorder_clamp() {
        // URL userinfo + sensitive query, command/args token forms.
        let mut cfg = McpConfig {
            id: String::new(), name: "x".into(), transport: "http".into(),
            command: "npx --token=cmdsecret API_KEY=envsecret".into(),
            args: vec!["-H".into(), "Authorization: Bearer argsecret".into(),
                       "--header=Authorization: Bearer headsecret".into(), "API_KEY=argenv".into()],
            url: "https://user:urlpass@host.example/mcp?api_key=querysecret&v=1".into(),
            env: [("DATABASE_URL".into(), "postgres://u:p@h/db".into())].into_iter().collect(),
            headers: [("X-Custom".into(), "headerval".into())].into_iter().collect(),
            source_url: String::new(), source_path: String::new(),
            bound_account_ids: vec![], save_marks: vec![], created_at: 0, updated_at: 0,
        };
        let json = serde_json::to_string(&redacted_mcp_config(&cfg)).unwrap();
        for secret in ["cmdsecret","envsecret","argsecret","headsecret","argenv","urlpass","querysecret","postgres://","headerval"] {
            assert!(!json.contains(secret), "leaks {secret}: {json}");
        }
        // localhost lookalikes must not bypass https.
        cfg.transport = "http".into();
        cfg.url = "http://localhost.evil.example/mcp".into();
        assert!(validate_mcp_config(&cfg).is_err());
        cfg.url = "http://localhost@evil.example/mcp".into();
        assert!(validate_mcp_config(&cfg).is_err());
        cfg.url = "http://localhost:8080/mcp".into();
        assert!(validate_mcp_config(&cfg).is_ok());
        // Colour whitelist.
        assert_eq!(normalize_color("#7C5CFF"), "#7c5cff");
        assert_eq!(normalize_color("red; background:url(x)"), "#7c5cff");
        // NaN bounds / tiny monitor do not panic.
        assert!(clamp_bounds(WindowBounds{x:f64::NAN,y:0.0,width:800.0,height:600.0,maximized:false}, &[(0.0,0.0,1920.0,1080.0)]).is_none());
        assert!(clamp_bounds(WindowBounds{x:0.0,y:0.0,width:800.0,height:600.0,maximized:false}, &[(0.0,0.0,320.0,40.0)]).is_some());
    }
}
