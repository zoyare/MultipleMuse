export type OpenMode = "embedded" | "external";
export type ExternalBrowser = "edge" | "chrome";

export interface WindowBounds {
  x: number; y: number; width: number; height: number; maximized: boolean;
}
export interface Shortcuts {
  switchModifier: string;
  previous: string;
  palette: string;
  floating: string;
}
export interface Account {
  id: string;
  name: string;
  note: string;
  color: string;
  /** Group name ("" = ungrouped). Groups are managed in Settings.groups. */
  group: string;
  tags: string[];
  /** embedded = isolated WebView2 window; external = system Edge/Chrome. */
  openMode: OpenMode;
  /**
   * Per-account proxy (P2-2). "" = off: inherit the Windows system
   * proxy / TUN. Non-empty = scheme://[user:pass@]host:port, and that
   * account's window leaves the system proxy path.
   */
  proxyUrl: string;
  /** Last window geometry (stage 8); null = never opened embedded. */
  windowBounds: WindowBounds | null;
  createdAt: number;
  lastOpenedAt: number | null;
}
export interface Settings {
  theme: "light" | "dark" | "system";
  language: "zh" | "en";
  closeToTray: boolean;
  quotaAutoRead: boolean;
  skills: string[];
  /** Managed group names; accounts reference a group by name. */
  groups: string[];
  /** Low-quota reminder threshold, percent remaining (0-100). */
  lowQuotaThreshold: number;
  lowQuotaNotify: boolean;
  /** Preferred external browser when an account opens externally. */
  externalBrowser: ExternalBrowser;
  autostart: boolean;
  /** Floating quota mini window (P2-1) shown. Default off. */
  floatingWindow: boolean;
  /** Floating switcher collapsed to a mini bar (stage 7). */
  floatingCollapsed: boolean;
  /** Persisted floating window position (logical px); null = default corner. */
  floatingX: number | null;
  floatingY: number | null;
  /** Check for updates at startup (P2-4). Default off. */
  updateCheck: boolean;
  /** GitHub repo "owner/repo" for update checks; "" = not configured. */
  updateRepo: string;
  /** Floating window opacity 0.4-1 (stage 8). */
  floatingOpacity: number;
  /** Reopen last session's windows at startup (stage 8). */
  restoreSession: boolean;
  shortcuts: Shortcuts;
  /** Background quota refresh of open windows (stage 8). */
  quotaRefreshEnabled: boolean;
  /** Refresh interval minutes; default 60 (hourly). */
  quotaRefreshMinutes: number;
  /** Download directory (stage 9); "" = system Downloads folder. */
  downloadDir: string;
  /** New-message reminders for background accounts (v0.12.3). Default on. */
  newMessageNotify: boolean;
  /** Reminder sound in the main window (v0.12.3). Default off. */
  newMessageSound: boolean;
}
export interface DownloadRecord {
  id: string;
  accountId: string;
  accountName: string;
  fileName: string;
  path: string;
  status: "started" | "finished" | "failed";
  /** Source/reason detail (size + path, or failure cause). */
  detail?: string;
  updatedAt: number;
}
export interface QuotaRecord {
  remainingPercent: number | null;
  /** Optional: quotaHistory entries may carry only the slim fields
   * (remainingPercent / updatedAt); never assume the rest exist. */
  resetText?: string | null;
  extraText?: string | null;
  source?: "auto" | "auto-api" | "auto-page" | "manual";
  updatedAt: number;
}
export interface SkillSaveMark {
  accountId: string;
  /** When the user clicked "存入该账号" (message filled, not yet sent). */
  initiatedAt: number;
  /** User later confirmed the Muse replied it saved the skill. */
  confirmedByUser: boolean;
}
export interface ImportedSkill {
  id: string;
  name: string;
  description: string;
  /** May be "" in AppState (body kept out of the state payload);
   * fetch via get_skill_content before display/fill. */
  content: string;
  /** Byte size of the full body when content is elided from state. */
  contentBytes?: number;
  sourceUrl: string;
  sourcePath: string;
  importedAt: number;
  boundAccountIds: string[];
  saveMarks: SkillSaveMark[];
}
export interface McpConfig {
  id: string;
  name: string;
  transport: "stdio" | "http" | "sse";
  command: string;
  args: string[];
  url: string;
  env: Record<string, string>;
  headers: Record<string, string>;
  sourceUrl: string;
  sourcePath: string;
  boundAccountIds: string[];
  saveMarks: SkillSaveMark[];
  createdAt: number;
  updatedAt: number;
}
export interface PageErrorInfo {
  /** "retrying" = auto-reload scheduled/performed; "failed" = retries exhausted. */
  status: "retrying" | "failed";
  attempt: number;
  updatedAt: number;
}
export interface AppState {
  /** Monotonic state revision (v0.12 backend contract); responses
   * with a lower revision than already applied are stale and dropped.
   * Optional so older payloads/fixtures still parse. */
  revision?: number;
  accounts: Account[];
  settings: Settings;
  runningIds: string[];
  quotas: Record<string, QuotaRecord>;
  /** Actual OS autostart state (registry), not just the stored preference. */
  autostart: boolean;
  /** Running app version, from the Rust crate version (single source). */
  appVersion: string;
  /** Most recently focused account id (floating switcher highlight). */
  currentAccountId: string | null;
  /** Global shortcuts that failed to register (conflict with other apps). */
  shortcutErrors: string[];
  quotaHistory: Record<string, QuotaRecord[]>;
  unreadIds: string[];
  /** Why quota is unknown: not-logged-in / no-percent-on-page / hidden / scan-error. */
  quotaStatus: Record<string, string>;
  /** Recent downloads, newest first (stage 9). */
  downloads: DownloadRecord[];
  /** Where downloads actually land (setting or system Downloads). */
  downloadDirResolved?: string;
  /** GitHub-imported skills (v0.11.0), shared by all accounts. */
  importedSkills: ImportedSkill[];
  mcpConfigs: McpConfig[];
  /** Accounts on muse.ai's error page (v0.12.3). Optional for old payloads. */
  pageErrors?: Record<string, PageErrorInfo>;
  /** Unread count per account (v0.12.3; badge-only signal = 1). */
  unreadCounts?: Record<string, number>;
}
/** Result of the backend update check (P2-4). Never auto-installs. */
export interface UpdateStatus {
  configured: boolean;
  currentVersion: string;
  latestVersion: string | null;
  updateAvailable: boolean;
  releaseUrl: string | null;
  message: string;
}
export interface NetworkReport {
  museAi: EndpointResult;
  authMuseAi: EndpointResult;
  conclusion: string;
}
export interface EndpointResult {
  host: string;
  ok: boolean;
  status: number | null;
  error: string | null;
  elapsedMs: number;
}
export interface BackupExport {
  path: string;
  json: string;
}
export interface ImportResult {
  state: AppState;
  added: number;
  skipped: string[];
  renamed: string[];
  skillsAdded: number;
  mcpAdded: number;
}
export const ACCOUNT_COLORS = ["#7c5cff", "#0ea5e9", "#10b981", "#f59e0b", "#ef4444", "#ec4899", "#64748b"];
