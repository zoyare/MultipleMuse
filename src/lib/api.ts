import { invoke } from "@tauri-apps/api/core";
import type { AppState, BackupExport, ImportedSkill, ImportResult, McpConfig, NetworkReport, OpenMode, Settings, UpdateStatus } from "./types";

export interface AccountInput {
  name: string;
  note: string;
  color: string;
  group: string;
  tags: string[];
  openMode: OpenMode;
  /** "" = inherit system proxy; see Account.proxyUrl. */
  proxyUrl: string;
}

export const api = {
  getState: () => invoke<AppState>("get_state"),
  addAccount: (input: AccountInput) => invoke<AppState>("add_account", { ...input }),
  renameAccount: (id: string, input: AccountInput) =>
    invoke<AppState>("rename_account", { id, ...input }),
  deleteAccount: (id: string, deleteProfile: boolean) =>
    invoke<AppState>("delete_account", { id, deleteProfile }),
  closeAndDeleteAccount: (id: string, deleteProfile: boolean) =>
    invoke<AppState>("close_and_delete_account", { id, deleteProfile }),
  reorderAccounts: (ids: string[]) => invoke<AppState>("reorder_accounts", { ids }),
  openAccount: (id: string) => invoke<AppState>("open_account", { id }),
  closeAccount: (id: string) => invoke<AppState>("close_account", { id }),
  resetProfile: (id: string) => invoke<AppState>("reset_profile", { id }),
  updateSettings: (settings: Settings) => invoke<AppState>("update_settings", { settings }),
  checkNetwork: () => invoke<NetworkReport>("check_network"),
  focusAccountIndex: (index: number) => invoke<AppState>("focus_account_index", { index }),
  focusPreviousAccount: () => invoke<AppState>("focus_previous_account"),
  refreshQuota: (id: string) => invoke<AppState>("refresh_quota", { id }),
  setQuotaManual: (id: string, remainingPercent: number | null, resetText: string | null, extraText: string | null) =>
    invoke<AppState>("set_quota_manual", { id, remainingPercent, resetText, extraText }),
  importQuotaText: (id: string, text: string) => invoke<AppState>("import_quota_text", { id, text }),
  fillSkill: (id: string, text: string) => invoke<void>("fill_skill", { id, text }),
  // v0.11.0 GitHub skill import (fetch happens in frontend; storage here)
  /** Full skill body when state elides it (content === ""). */
  getSkillContent: (id: string) => invoke<string>("get_skill_content", { id }),
  saveImportedSkill: (skill: ImportedSkill) =>
    invoke<AppState>("save_imported_skill", { skill }),
  deleteImportedSkill: (id: string) =>
    invoke<AppState>("delete_imported_skill", { id }),
  setSkillBinding: (skillId: string, accountId: string, bound: boolean) =>
    invoke<AppState>("set_skill_binding", { skillId, accountId, bound }),
  markSkillSave: (skillId: string, accountId: string, confirmedByUser: boolean) =>
    invoke<AppState>("mark_skill_save", { skillId, accountId, confirmedByUser }),
  saveMcpConfig: (config: McpConfig) =>
    invoke<AppState>("save_mcp_config", { config }),
  deleteMcpConfig: (id: string) =>
    invoke<AppState>("delete_mcp_config", { id }),
  setMcpBinding: (configId: string, accountId: string, bound: boolean) =>
    invoke<AppState>("set_mcp_binding", { configId, accountId, bound }),
  markMcpSave: (configId: string, accountId: string, confirmedByUser: boolean) =>
    invoke<AppState>("mark_mcp_save", { configId, accountId, confirmedByUser }),
  // Stage 3
  addGroup: (name: string) => invoke<AppState>("add_group", { name }),
  renameGroup: (oldName: string, newName: string) =>
    invoke<AppState>("rename_group", { oldName, newName }),
  deleteGroup: (name: string) => invoke<AppState>("delete_group", { name }),
  exportBackup: () => invoke<BackupExport>("export_backup"),
  importBackup: (json: string, duplicateMode: "skip" | "rename") =>
    invoke<ImportResult>("import_backup", { json, duplicateMode }),
  setAutostart: (enabled: boolean) => invoke<AppState>("set_autostart", { enabled }),
  // Stage 4
  setFloatingWindow: (enabled: boolean) =>
    invoke<AppState>("set_floating_window", { enabled }),
  checkUpdate: () => invoke<UpdateStatus>("check_update"),
  setFloatingCollapsed: (collapsed: boolean) =>
    invoke<AppState>("set_floating_collapsed", { collapsed }),
  // Stage 8
  openAll: () => invoke<AppState>("open_all"),
  closeAll: () => invoke<AppState>("close_all"),
  refreshQuotaAll: () => invoke<AppState>("refresh_quota_all"),
  clearAutoQuotas: () => invoke<AppState>("clear_auto_quotas"),
  // v0.12.3: reload one account page in place (login kept);
  // clear-all-data danger zone (double-confirmed in UI).
  reloadAccount: (id: string) => invoke<AppState>("reload_account", { id }),
  clearAllData: () => invoke<AppState>("clear_all_data"),
  openDownloadFolder: (path: string) => invoke<void>("open_download_folder", { path }),
  // Stage 10: single-window embedded account pane
  openAccountPopout: (id: string) => invoke<AppState>("open_account_popout", { id }),
  setEmbeddedLayout: (x: number, y: number, width: number, height: number, visible: boolean) =>
    invoke<void>("set_embedded_layout", { x, y, width, height, visible }),
  // Stage 12: resolved-theme background sync for embedded panes
  setEmbeddedBackground: (dark: boolean) =>
    invoke<void>("set_embedded_background", { dark }),
  // v0.12.1: windows start hidden; show after first paint.
  showCurrentWindow: () => invoke<void>("show_current_window"),
};

/** Reveal the window after the next paint (v0.12.2: main window
 * starts visible; this is a focus/insurance signal, not a gate).
 * Double rAF = a frame with real content has been presented;
 * the timeout covers rAF pausing in a hidden webview. The Rust
 * side also arms its own fallback, so the window always appears. */
export function revealWindowAfterPaint(): void {
  let done = false;
  const fire = () => {
    if (done) return;
    done = true;
    void api.showCurrentWindow().catch(() => {});
  };
  requestAnimationFrame(() => requestAnimationFrame(fire));
  setTimeout(fire, 400);
}
