//! Account metadata backup export/import (stage 3, P1-6).
//!
//! The backup contains account *metadata only* — name, note, color, group,
//! tags, open mode. It never contains passwords, cookies, sign-in state or
//! profile data. Imported accounts receive fresh ids (and therefore fresh
//! profiles), so the user signs in again after importing; the UI says so.
//!
//! Stage 4 (P2-2): the per-account proxyUrl is deliberately NOT exported
//! (it may contain a proxy password). A proxyUrl field present in an
//! imported file is ignored by serde (unknown field), so imported
//! accounts always start with the proxy off / system proxy inherited;
//! the user re-enters a proxy manually if they still want one.

use crate::store::{normalize_color, normalize_open_mode, normalize_tags, now_ms, redacted_mcp_config, validate_imported_skill, validate_mcp_config, Account, ImportedSkill, McpConfig, Store};
use serde::{Deserialize, Serialize};

pub const BACKUP_KIND: &str = "account-backup";
pub const BACKUP_VERSION: u32 = 1;
const MAX_ACCOUNTS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupAccount {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default = "default_color")]
    pub color: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default = "default_open_mode")]
    pub open_mode: String,
    #[serde(default)]
    pub created_at: Option<u128>,
}

fn default_color() -> String { "#7c5cff".into() }
fn default_open_mode() -> String { "embedded".into() }

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupFile {
    #[serde(default = "default_app")]
    pub app: String,
    #[serde(default = "default_kind")]
    pub kind: String,
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub exported_at: u128,
    pub accounts: Vec<BackupAccount>,
    #[serde(default)]
    pub groups: Vec<String>,
    /// v0.11.0: imported skills incl. content + bindings. Bindings
    /// reference account ids that change on import, so they are
    /// cleared during import (skills themselves are kept).
    #[serde(default)]
    pub imported_skills: Vec<ImportedSkill>,
    /// v0.11.0 MCP configs, exported with secrets redacted to
    /// placeholders (keys kept). Bindings cleared on import.
    #[serde(default)]
    pub mcp_configs: Vec<McpConfig>,
}

fn default_app() -> String { "MultipleMuse".into() }
fn default_kind() -> String { BACKUP_KIND.into() }
fn default_version() -> u32 { BACKUP_VERSION }

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    pub added: usize,
    pub skipped: Vec<String>,
    pub renamed: Vec<String>,
    pub skills_added: usize,
    pub mcp_added: usize,
}

/// Parse and validate a backup JSON text. Structural problems reject the
/// whole file before anything is written.
pub fn parse_backup(text: &str) -> Result<BackupFile, String> {
    let backup: BackupFile =
        serde_json::from_str(text).map_err(|e| format!("备份内容不是有效的备份 JSON：{e}"))?;
    if backup.kind != BACKUP_KIND {
        return Err("这不是 MultipleMuse 账号备份文件".into());
    }
    if backup.version > BACKUP_VERSION {
        return Err(format!(
            "备份版本 {} 高于当前支持的版本 {}，请升级 MultipleMuse",
            backup.version, BACKUP_VERSION
        ));
    }
    if backup.accounts.len() > MAX_ACCOUNTS {
        return Err(format!("备份账号过多（最多 {MAX_ACCOUNTS} 个）"));
    }
    for (i, account) in backup.accounts.iter().enumerate() {
        let name = account.name.trim();
        if name.is_empty() {
            return Err(format!("第 {} 个账号名称为空", i + 1));
        }
        if name.chars().count() > 40 {
            return Err(format!("账号「{}」名称太长（最多 40 字）", name));
        }
        if account.group.trim().chars().count() > 30 {
            return Err(format!("账号「{}」分组名太长（最多 30 字）", name));
        }
    }
    // Validate the managed-group list up front too, so import cannot
    // fail halfway through and leave in-memory state ahead of disk.
    for group in &backup.groups {
        if group.trim().chars().count() > 30 {
            return Err(format!("分组「{}」名称太长（最多 30 字）", group.trim()));
        }
    }
    if backup.imported_skills.len() > 200 || backup.mcp_configs.len() > 200 {
        return Err("备份中的 Skill/MCP 数量过多（最多各 200 个）".into());
    }
    // Validate skills/MCP up front: import must be all-or-nothing,
    // never half-applied in memory after reporting failure.
    for skill in &backup.imported_skills {
        validate_imported_skill(skill)?;
    }
    for config in &backup.mcp_configs {
        validate_mcp_config(config)?;
    }
    Ok(backup)
}

impl Store {
    /// Serialize current account metadata as a backup file.
    pub fn export_backup(&self) -> BackupFile {
        BackupFile {
            app: default_app(),
            kind: default_kind(),
            version: BACKUP_VERSION,
            exported_at: now_ms(),
            accounts: self
                .data
                .accounts
                .iter()
                .map(|a| BackupAccount {
                    name: a.name.clone(),
                    note: a.note.clone(),
                    color: a.color.clone(),
                    group: a.group.clone(),
                    tags: a.tags.clone(),
                    open_mode: a.open_mode.clone(),
                    created_at: Some(a.created_at),
                })
                .collect(),
            groups: self.data.settings.groups.clone(),
            imported_skills: self.data.imported_skills.clone(),
            mcp_configs: self.data.mcp_configs.iter().map(redacted_mcp_config).collect(),
        }
    }

    /// Import a validated backup. `duplicate_mode` is "skip" (default) or
    /// "rename" (append " (2)", " (3)", ...). Name clashes are checked
    /// against existing accounts and earlier entries in the same backup.
    pub fn import_backup(
        &mut self,
        backup: BackupFile,
        duplicate_mode: &str,
    ) -> Result<ImportReport, String> {
        let rename = duplicate_mode == "rename";
        let snapshot = self.data.clone();
        for group in &backup.groups {
            self.ensure_group(group)?;
        }
        let mut report = ImportReport { added: 0, skipped: Vec::new(), renamed: Vec::new(), skills_added: 0, mcp_added: 0 };
        for entry in backup.accounts {
            let base_name = entry.name.trim().to_string();
            let taken = |name: &str, accounts: &[Account]| {
                accounts.iter().any(|a| a.name.trim().eq_ignore_ascii_case(name))
            };
            let final_name = if !taken(&base_name, &self.data.accounts) {
                base_name.clone()
            } else if !rename {
                report.skipped.push(base_name);
                continue;
            } else {
                let mut n = 2;
                loop {
                    let suffix = format!(" ({n})");
                    let keep = 40usize.saturating_sub(suffix.chars().count());
                    let candidate = format!("{}{suffix}", base_name.chars().take(keep).collect::<String>());
                    if !taken(&candidate, &self.data.accounts) {
                        report.renamed.push(format!("{base_name} → {candidate}"));
                        break candidate;
                    }
                    n += 1;
                }
            };
            let group = self.ensure_group(&entry.group)?;
            self.data.accounts.push(Account {
                id: uuid::Uuid::new_v4().to_string(),
                name: final_name,
                note: entry.note.trim().chars().take(200).collect(),
                color: normalize_color(&entry.color),
                group,
                tags: normalize_tags(&entry.tags),
                open_mode: normalize_open_mode(&entry.open_mode),
                // Never imported from a backup (may hold a password).
                proxy_url: String::new(),
                window_bounds: None,
                created_at: entry.created_at.unwrap_or_else(now_ms),
                last_opened_at: None,
            });
            report.added += 1;
        }
        // Imported skills: validate each; same source+path replaces,
        // otherwise append with a fresh id. Bindings/marks cleared
        // because imported accounts receive new ids.
        for mut skill in backup.imported_skills {
            validate_imported_skill(&skill)?;
            skill.bound_account_ids.clear();
            skill.save_marks.clear();
            let replaced = if !skill.source_url.is_empty() {
                if let Some(existing) = self.data.imported_skills.iter_mut()
                    .find(|x| x.source_url == skill.source_url && x.source_path == skill.source_path)
                {
                    skill.id = existing.id.clone();
                    *existing = skill.clone();
                    true
                } else { false }
            } else { false };
            if !replaced {
                skill.id = uuid::Uuid::new_v4().to_string();
                self.data.imported_skills.push(skill);
                report.skills_added += 1;
            }
        }
        for mut config in backup.mcp_configs {
            validate_mcp_config(&config)?;
            config.bound_account_ids.clear();
            config.save_marks.clear();
            let replaced = if !config.source_url.is_empty() {
                if let Some(existing) = self.data.mcp_configs.iter_mut()
                    .find(|x| x.name == config.name && x.source_url == config.source_url
                        && x.source_path == config.source_path)
                {
                    config.id = existing.id.clone();
                    *existing = config.clone();
                    true
                } else { false }
            } else { false };
            if !replaced {
                config.id = uuid::Uuid::new_v4().to_string();
                self.data.mcp_configs.push(config);
                report.mcp_added += 1;
            }
        }
        if let Err(e) = self.save() {
            self.data = snapshot;
            return Err(e);
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    fn temp_store(tag: &str) -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("mm-backup-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        (Store::load(&dir).unwrap(), dir)
    }

    #[test]
    fn export_contains_metadata_only_and_round_trips() {
        let (mut store, dir) = temp_store("roundtrip");
        store
            .add_account("Pengu", "主账号", "#7c5cff", "指挥", &["主力".into()], "external", "")
            .unwrap();
        let json = serde_json::to_string(&store.export_backup()).unwrap();
        // No credential/profile material may ever appear in a backup.
        for forbidden in ["password", "cookie", "profile", "token"] {
            assert!(!json.to_lowercase().contains(forbidden), "backup leaks {forbidden}");
        }
        let (mut restored, dir2) = temp_store("restored");
        let report = restored.import_backup(parse_backup(&json).unwrap(), "skip").unwrap();
        assert_eq!(report.added, 1);
        let account = &restored.data.accounts[0];
        assert_eq!(account.name, "Pengu");
        assert_eq!(account.group, "指挥");
        assert_eq!(account.open_mode, "external");
        assert!(account.last_opened_at.is_none(), "导入后需重新登录");
        assert_ne!(account.id, store.data.accounts[0].id, "导入生成新 id/新 profile");
        fs::remove_dir_all(&dir).ok();
        fs::remove_dir_all(&dir2).ok();
    }

    #[test]
    fn export_never_contains_proxy_or_its_password() {
        let (mut store, dir) = temp_store("proxy");
        store.add_account("Pengu", "", "#000", "", &[], "embedded",
            "socks5://user:secret-pass@proxy.example.com:1080").unwrap();
        let json = serde_json::to_string(&store.export_backup()).unwrap();
        assert!(!json.contains("proxy"), "备份不得包含代理设置: {json}");
        assert!(!json.contains("secret-pass"), "备份不得包含代理密码");
        // A hand-crafted backup carrying a proxyUrl is ignored on import.
        let crafted = parse_backup(
            r#"{"kind":"account-backup","version":1,"accounts":[
                {"name":"Crafted","proxyUrl":"socks5://user:secret-pass@h:1080"}]}"#,
        ).unwrap();
        let (mut restored, dir2) = temp_store("proxy-import");
        restored.import_backup(crafted, "skip").unwrap();
        assert_eq!(restored.data.accounts[0].proxy_url, "",
            "导入账号代理必须为关（继承系统代理）");
        fs::remove_dir_all(&dir).ok();
        fs::remove_dir_all(&dir2).ok();
    }

    #[test]
    fn import_duplicate_modes() {
        let (mut store, dir) = temp_store("dup");
        store.add_account("Pengu", "", "#000", "", &[], "embedded", "").unwrap();
        let backup = parse_backup(
            r#"{"kind":"account-backup","version":1,"accounts":[
                {"name":"pengu"},{"name":"New"},{"name":"New"}]}"#,
        )
        .unwrap();
        let report = store.import_backup(backup.clone(), "skip").unwrap();
        assert_eq!(report.added, 1);
        assert_eq!(report.skipped, vec!["pengu".to_string(), "New".to_string()]);

        let report = store.import_backup(backup, "rename").unwrap();
        assert_eq!(report.added, 3);
        let names: Vec<&str> = store.data.accounts.iter().map(|a| a.name.as_str()).collect();
        assert!(names.contains(&"pengu (2)"));
        assert!(names.contains(&"New (2)"));
        assert!(names.contains(&"New (3)"));
        fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn import_validation_rejects_bad_files() {
        assert!(parse_backup("not json").is_err());
        assert!(parse_backup(r#"{"kind":"other","accounts":[]}"#).is_err());
        assert!(parse_backup(r#"{"version":99,"accounts":[]}"#).is_err());
        assert!(parse_backup(r#"{"accounts":[{"name":"  "}]}"#).is_err());
        assert!(parse_backup(r#"{"accounts":"x"}"#).is_err());
        // Minimal/legacy shape still parses with defaults.
        let ok = parse_backup(r#"{"accounts":[{"name":"Legacy"}]}"#).unwrap();
        assert_eq!(ok.accounts[0].open_mode, "embedded");
        assert_eq!(ok.accounts[0].group, "");
    }
}
