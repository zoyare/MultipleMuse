import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, revealWindowAfterPaint, type AccountInput } from "./lib/api";
import { messages, type Lang, type Messages } from "./lib/i18n";
import { moveAccount, validateAccountName } from "./lib/validate";
import {
  ACCOUNT_COLORS, type Account, type AppState, type ExternalBrowser,
  type NetworkReport, type OpenMode, type Settings, type UpdateStatus,
} from "./lib/types";
import { hasProxy, validateProxyUrl } from "./lib/proxy";
import { validateUpdateRepo } from "./lib/update";
import { clampPercent, clampThreshold, cleanQuotaText, formatPercent, isQuotaRefreshing, lowestQuotaAccount, lowQuotaAccounts, parseQuotaStatus, quotaLevel } from "./lib/quota";
import { createDebouncer } from "./lib/debounce";
// v0.12 perf: githubSkill / mcpConfig / backup are low-frequency
// (settings import flows) and load via dynamic import() on first use,
// keeping them out of the main chunk. Only types are imported here.
import type { FetchedSkill, GithubTarget } from "./lib/githubSkill";
import type { ImportedSkill, McpConfig } from "./lib/types";
import type { McpDraft } from "./lib/mcpConfig";
import { buildPaletteItems, filterPaletteItems, moveSelection, type PaletteItem } from "./lib/palette";
import { allGroupNames, filterByGroup, parseTags, validateGroupName } from "./lib/groups";
import type { DuplicateMode } from "./lib/backup";
import {
  clampOpacity, clampRefreshMinutes, createShortcutDeduper, eventMatchesModifier,
  eventMatchesShortcut, normalizeShortcut, resolveTheme, trendPoints, validateShortcuts,
} from "./lib/stage8";
import { createSettingsCommitter, createStateGate, type SettingsPatch } from "./lib/stateSync";
import { readableTextColor } from "./lib/contrast";
import type { Shortcuts } from "./lib/types";
import { clampRect, layoutChanged, shouldOpen, type Rect } from "./lib/layout";
import { anyOverlayOpen } from "./lib/overlay";
import { suspectDuplicateQuotaIds } from "./lib/quotaSuspect";
import { alertText, dismissAlert, playReminderSound, upsertAlert, type NewMessageAlert } from "./lib/newMessage";


/** MultipleMuse identity: layered-M mark (parallel accounts) + a restrained
 *  original penguin line mark used only in brand/empty states. Pure SVG. */
export function BrandMark() {
  return (
    <svg className="brand-mark-svg" viewBox="0 0 32 32" aria-hidden="true">
      <defs>
        <linearGradient id="mm-grad" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#7c5cff" /><stop offset="100%" stopColor="#4f7cff" />
        </linearGradient>
      </defs>
      <rect x="7" y="7" width="20" height="20" rx="6" fill="url(#mm-grad)" opacity="0.45" />
      <rect x="3" y="3" width="20" height="20" rx="6" fill="url(#mm-grad)" />
      <path d="M7.5 18.5v-8l5.5 5 5.5-5v8" fill="none" stroke="#fff" strokeWidth="2.6"
        strokeLinecap="round" strokeLinejoin="round" />
    </svg>
  );
}
export function MmBirdMark({ size = 72 }: { size?: number }) {
  return (
    <svg className="mm-bird-mark" width={size} height={size} viewBox="0 0 96 96" aria-hidden="true">
      <defs>
        <linearGradient id="mm-bird" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0%" stopColor="#7c5cff" /><stop offset="100%" stopColor="#4f7cff" />
        </linearGradient>
      </defs>
      <ellipse cx="48" cy="52" rx="26" ry="34" fill="none" stroke="url(#mm-bird)" strokeWidth="3.5" />
      <ellipse cx="48" cy="60" rx="15" ry="22" fill="none" stroke="url(#mm-bird)" strokeWidth="2.5" opacity="0.65" />
      <circle cx="40" cy="40" r="2.6" fill="url(#mm-bird)" />
      <circle cx="56" cy="40" r="2.6" fill="url(#mm-bird)" />
      <path d="M43 47h10l-5 5z" fill="#f5a623" />
      <path d="M22 52c-6 3-8 9-7 15M74 52c6 3 8 9 7 15" fill="none" stroke="url(#mm-bird)"
        strokeWidth="3.5" strokeLinecap="round" />
      <path d="M38 88h8M52 88h8" stroke="#f5a623" strokeWidth="3.5" strokeLinecap="round" />
    </svg>
  );
}

/** Shared loading skeleton (main window + floating Suspense fallback). */
export function LoadingSkeleton({ text = "MultipleMuse…" }: { text?: string }) {
  return (
    <div className="loading">
      <div className="pane-skeleton"><MmBirdMark size={54} /><span className="spinner" /><span className="muted">{text}</span></div>
    </div>
  );
}

type Page = "dashboard" | "accounts" | "settings" | "account" | "group";

/** Avatar style with luminance-chosen text color (contrast fix). */
function avatarStyle(color: string): CSSProperties {
  return { background: color, color: readableTextColor(color), "--acct": color } as CSSProperties;
}

/** Skill body size for display: state may elide content (contentBytes). */
function skillSize(skill: ImportedSkill): number {
  return skill.content ? skill.content.length : (skill.contentBytes ?? 0);
}

export default function App() {
  const [state, setState] = useState<AppState | null>(null);
  const [loadError, setLoadError] = useState("");
  const [page, setPage] = useState<Page>("dashboard");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  // v0.12.3: new-message reminder banners (one per account).
  const [msgAlerts, setMsgAlerts] = useState<NewMessageAlert[]>([]);
  const [showAdd, setShowAdd] = useState(false);
  const [editing, setEditing] = useState<Account | null>(null);
  const [deleting, setDeleting] = useState<Account | null>(null);
  const [deleteProfile, setDeleteProfile] = useState(false);
  const [deletingBusy, setDeletingBusy] = useState(false);
  const [showClearAll, setShowClearAll] = useState(false);
  const [clearingBusy, setClearingBusy] = useState(false);
  // Every open of the delete dialog starts with the profile checkbox
  // unchecked — never carry a previous tick into a new deletion.
  const openDelete = (a: Account) => { setDeleteProfile(false); setDeleting(a); };
  const [report, setReport] = useState<NetworkReport | null>(null);
  const [checking, setChecking] = useState(false);
  const [quotaFor, setQuotaFor] = useState<Account | null>(null);
  const [skillFor, setSkillFor] = useState<Account | null>(null);
  const [newSkill, setNewSkill] = useState("");
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [groupFilter, setGroupFilter] = useState<string>("all");
  const [newGroup, setNewGroup] = useState("");
  const [renamingGroup, setRenamingGroup] = useState<string | null>(null);
  const [groupDraft, setGroupDraft] = useState("");
  const [backupJson, setBackupJson] = useState("");
  const [backupPath, setBackupPath] = useState("");
  const [importText, setImportText] = useState("");
  const [dupMode, setDupMode] = useState<DuplicateMode>("skip");
  const [copied, setCopied] = useState(false);
  const [updateStatus, setUpdateStatus] = useState<UpdateStatus | null>(null);
  const [updateChecking, setUpdateChecking] = useState(false);
  const [updateCopied, setUpdateCopied] = useState(false);
  const [shortcutDraft, setShortcutDraft] = useState<Shortcuts | null>(null);
  const [accountSearch, setAccountSearch] = useState("");
  const [refreshingLocal, setRefreshingLocal] = useState<Set<string>>(new Set());
  const [opacityDraft, setOpacityDraft] = useState<number | null>(null);
  const [thresholdDraft, setThresholdDraft] = useState<number | null>(null);
  const [refreshMinutesDraft, setRefreshMinutesDraft] = useState<string | null>(null);
  const [skillImportInput, setSkillImportInput] = useState("");
  const [skillBusy, setSkillBusy] = useState(false);
  const [skillCandidates, setSkillCandidates] = useState<{ target: GithubTarget; paths: string[] } | null>(null);
  const [skillPreview, setSkillPreview] = useState<{ fetched: FetchedSkill; overwriteId: string | null } | null>(null);
  const [skillDetail, setSkillDetail] = useState<{
    skill: ImportedSkill; content: string | null; expanded: boolean; error: string;
  } | null>(null);
  const [confirmBusy, setConfirmBusy] = useState(false);
  const [truncatedWarn, setTruncatedWarn] = useState(false);
  const [bindSelection, setBindSelection] = useState<Record<string, string>>({});
  const [mcpJsonInput, setMcpJsonInput] = useState("");
  const [mcpGithubInput, setMcpGithubInput] = useState("");
  const [mcpCandidates, setMcpCandidates] = useState<{ target: GithubTarget; paths: string[] } | null>(null);
  const [mcpPreview, setMcpPreview] = useState<{ drafts: McpDraft[]; sourceUrl: string; sourcePath: string; redacted: string[] } | null>(null);
  const [mcpDetail, setMcpDetail] = useState<{ config: McpConfig; redacted: string; masked: [string, string][] } | null>(null);
  const [backupMod, setBackupMod] = useState<typeof import("./lib/backup") | null>(null);
  const backupFileRef = useRef<HTMLInputElement | null>(null);
  const fetchAbortRef = useRef<AbortController | null>(null);
  const skillContentCache = useRef(new Map<string, string>());
  const [mcpForm, setMcpForm] = useState({ id: "", name: "", transport: "stdio" as McpDraft["transport"],
    command: "", args: "", url: "", env: "", headers: "" });
  const paneRef = useRef<HTMLDivElement | null>(null);
  const settingsRef = useRef<Settings | null>(null);

  const lang: Lang = state?.settings.language ?? "zh";
  const langRef = useRef<Lang>(lang);
  langRef.current = lang;
  const t = messages[lang];

  // Revision gate: stale invoke responses / events never overwrite
  // fresher state (backend revision is monotonic).
  const stateGate = useRef(createStateGate());
  const applyState = useCallback((next: AppState): boolean => {
    if (!stateGate.current.accept(next)) return false;
    settingsRef.current = next.settings;
    setState(next);
    return true;
  }, []);

  /** Run a state-returning command. Returns success so dialogs can
   * stay open (keeping user input) when the backend rejects. */
  const run = useCallback(async (fn: () => Promise<AppState>): Promise<boolean> => {
    try { setError(""); applyState(await fn()); return true; }
    catch (e) { setError(String(e)); return false; }
  }, [applyState]);

  // Settings commits are serialized through a patch queue: each one
  // merges its patch onto the latest persisted settings at execution
  // time, so same-tick opacity + threshold flushes both land instead
  // of whole-table overwriting each other.
  const settingsCommitter = useRef(createSettingsCommitter<Settings>(
    () => settingsRef.current,
    async (merged) => {
      try {
        setError("");
        applyState(await api.updateSettings(merged));
        return true;
      } catch (e) {
        setError(String(e));
        setOpacityDraft(null); setThresholdDraft(null); setRefreshMinutesDraft(null);
        return false;
      }
    },
  ));
  const commitSettings = useCallback(
    (patch: SettingsPatch<Settings>) => settingsCommitter.current(patch),
    [],
  );
  // Slider/number commits are debounced: dragging must not fire
  // dozens of concurrent updateSettings invokes (the opacity-slider
  // error). Local drafts preview instantly; pointer-up/blur flushes.
  const opacityDebouncer = useRef(createDebouncer<number>((v) => {
    void commitSettings({ floatingOpacity: v }).then((ok) => { if (ok) setOpacityDraft(null); });
  }, 300));
  const thresholdDebouncer = useRef(createDebouncer<number>((v) => {
    void commitSettings({ lowQuotaThreshold: v }).then((ok) => { if (ok) setThresholdDraft(null); });
  }, 300));
  const refreshMinutesDebouncer = useRef(createDebouncer<number>((v) => {
    void commitSettings({ quotaRefreshMinutes: v }).then((ok) => { if (ok) setRefreshMinutesDraft(null); });
  }, 500));

  const loadState = useCallback(async () => {
    try {
      setLoadError("");
      applyState(await api.getState());
    } catch (e) {
      setLoadError(String(e));
    }
  }, [applyState]);

  useEffect(() => { void loadState(); }, [loadState]);
  // Shortcut double-path dedupe (global event + local keydown).
  const shortcutDeduper = useRef(createShortcutDeduper(300));
  const togglePaletteFromShortcut = useCallback(() => {
    if (!shortcutDeduper.current.shouldFire("palette", Date.now())) return;
    setPaletteOpen((v) => !v);
  }, []);
  useEffect(() => {
    const un = listen<AppState>("state-changed", (e) => applyState(e.payload));
    const unPalette = listen("open-command-palette", () => togglePaletteFromShortcut());
    // Stage 12: tray/shortcut/floating opens switch the shell to the
    // account page so the embedded pane never covers dashboard/settings.
    const unShow = listen("show-account-page", () => setPage("account"));
    const unPopup = listen<string>("popup-blocked", () => setError(messages[langRef.current].popupBlocked));
    const unMsg = listen<NewMessageAlert>("new-message", (e) => {
      setMsgAlerts((prev) => upsertAlert(prev, e.payload));
      if (settingsRef.current?.newMessageSound) playReminderSound();
    });
    return () => {
      void un.then((f) => f());
      void unPalette.then((f) => f());
      void unShow.then((f) => f());
      void unPopup.then((f) => f());
      void unMsg.then((f) => f());
    };
  }, [applyState, togglePaletteFromShortcut]);
  useEffect(() => {
    const setting = state?.settings.theme ?? "light";
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      const resolved = resolveTheme(setting, mq.matches);
      document.documentElement.dataset.theme = resolved;
      // Mirror for index.html's boot skeleton: next launch paints
      // the skeleton in the right theme from the first frame.
      try { localStorage.setItem("mm-resolved-theme", resolved); } catch { /* private mode */ }
      // Stage 12: keep embedded pane backgrounds in sync with the
      // resolved theme (incl. OS flips under "system") — no flash.
      void api.setEmbeddedBackground(resolved === "dark").catch(() => {});
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [state?.settings.theme]);
  // v0.12.1: main window starts hidden; reveal after the shell
  // (or the load-error page) has actually painted — no white flash,
  // no skeleton colour flip. Rust timeout is the fallback.
  const shellReady = state !== null || loadError !== "";
  useEffect(() => {
    if (shellReady) revealWindowAfterPaint();
  }, [shellReady]);
  // v0.12.2: never gate window visibility on state loading — if
  // getState hangs, the window must still appear (skeleton/error
  // page inside). Reveal on mount and again shortly after.
  useEffect(() => {
    revealWindowAfterPaint();
    const t = setTimeout(revealWindowAfterPaint, 1000);
    return () => clearTimeout(t);
  }, []);
  // Shortcut effect depends on the individual spec strings (not the
  // shortcuts object identity, which changes on every state push).
  const switchModifier = state?.settings.shortcuts.switchModifier;
  const previousSpec = state?.settings.shortcuts.previous;
  const paletteSpec = state?.settings.shortcuts.palette;
  const shortcutErrorsKey = (state?.shortcutErrors ?? []).join("\n");
  useEffect(() => {
    if (!switchModifier || !previousSpec || !paletteSpec) return;
    const failed = new Set(shortcutErrorsKey.split("\n").filter(Boolean)
      .map((spec) => normalizeShortcut(spec) ?? spec));
    // When the system-wide shortcut registered successfully, the Rust
    // side already performs previous/switch itself; handling the
    // in-window keydown too would fire it twice (previous would
    // toggle straight back). Local handling is the fallback for
    // specs that failed to register (reported in shortcutErrors).
    const globalPrevious = !failed.has(normalizeShortcut(previousSpec) ?? previousSpec);
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const typing = !!target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      if (eventMatchesShortcut(e, paletteSpec)) {
        e.preventDefault();
        togglePaletteFromShortcut();
      } else if (!typing && eventMatchesModifier(e, switchModifier)
        && e.key >= "1" && e.key <= "9") {
        const spec = normalizeShortcut(`${switchModifier}+${e.key}`);
        if (spec && !failed.has(spec)) return; // global path handles it
        if (!shortcutDeduper.current.shouldFire(`switch-${e.key}`, Date.now())) return;
        e.preventDefault();
        void run(() => api.focusAccountIndex(Number(e.key) - 1));
      } else if (!typing && eventMatchesShortcut(e, previousSpec)) {
        if (globalPrevious) return; // global path handles it
        if (!shortcutDeduper.current.shouldFire("previous", Date.now())) return;
        e.preventDefault();
        void run(api.focusPreviousAccount);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [run, switchModifier, previousSpec, paletteSpec, shortcutErrorsKey, togglePaletteFromShortcut]);

  // Stage 10/12: report the embedded account pane rect to Rust so
  // the child webview matches the layout; hidden on non-account
  // pages. Stage 12: rect is clamped to the viewport, identical
  // reports are deduped (sub-pixel jitter must not re-set the child
  // webview's bounds — that flickers), resize reports are coalesced
  // through requestAnimationFrame, and a ResizeObserver catches
  // layout shifts that are not window resizes.
  const currentAccountId = state?.currentAccountId ?? null;
  // Stage 12: any modal overlay hides the native embedded pane
  // (it composites above HTML and would cover the dialog, making
  // the app look frozen — the "+" button bug). Visibility is
  // derived, so every close path restores the pane automatically.
  const overlayOpen = anyOverlayOpen({
    addAccount: showAdd,
    editAccount: editing !== null,
    deleteAccount: deleting !== null,
    manualQuota: quotaFor !== null,
    skillFill: skillFor !== null,
    commandPalette: paletteOpen,
    skillImport: skillPreview !== null || skillDetail !== null || mcpPreview !== null || mcpDetail !== null,
    clearAllData: showClearAll,
  });
  const lastLayout = useRef<{ rect: Rect; visible: boolean } | null>(null);
  useEffect(() => {
    let raf = 0;
    const report = () => {
      const el = paneRef.current;
      if (page === "account" && !overlayOpen && el) {
        const r = el.getBoundingClientRect();
        const rect = clampRect(
          { x: r.x, y: r.y, width: r.width, height: r.height },
          { width: window.innerWidth, height: window.innerHeight },
        );
        const next = { rect, visible: true };
        if (!layoutChanged(lastLayout.current, next)) return;
        lastLayout.current = next;
        void api.setEmbeddedLayout(rect.x, rect.y, rect.width, rect.height, true).catch(() => {});
      } else {
        const rect = lastLayout.current?.rect ?? { x: 280, y: 0, width: 900, height: 760 };
        const next = { rect, visible: false };
        if (!layoutChanged(lastLayout.current, next)) return;
        lastLayout.current = next;
        void api.setEmbeddedLayout(rect.x, rect.y, rect.width, rect.height, false).catch(() => {});
      }
    };
    const schedule = () => {
      cancelAnimationFrame(raf);
      raf = requestAnimationFrame(report);
    };
    report();
    const t1 = setTimeout(report, 120);
    window.addEventListener("resize", schedule);
    const ro = typeof ResizeObserver !== "undefined" && paneRef.current
      ? new ResizeObserver(schedule)
      : null;
    if (ro && paneRef.current) ro.observe(paneRef.current);
    return () => {
      clearTimeout(t1);
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", schedule);
      ro?.disconnect();
    };
  }, [page, currentAccountId, overlayOpen]);

  // v0.12.3: Ctrl+R / F5 refreshes the current account page when
  // the shell has focus (the injected script covers focus inside
  // the account page / pop-out). Not registered globally, so other
  // apps keep their Ctrl+R; typing in shell inputs is guarded.
  useEffect(() => {
    if (page !== "account" || !currentAccountId) return;
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const typing = !!target && (target.tagName === "INPUT" || target.tagName === "TEXTAREA" || target.isContentEditable);
      if (typing) return;
      const k = e.key.toLowerCase();
      if (k === "f5" || ((e.ctrlKey || e.metaKey) && !e.altKey && k === "r")) {
        e.preventDefault();
        void run(() => api.reloadAccount(currentAccountId));
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [page, currentAccountId, run]);

  const openGuard = useRef<{ id: string; at: number }>({ id: "", at: 0 });
  const openEmbedded = (id: string) => {
    // Stage 12 guard: same-account double-clicks (800ms) and rapid
    // cross-account clicks (250ms) are no-ops, so open+layout logic
    // cannot run twice and stack panes over the shell.
    const now = Date.now();
    if (!shouldOpen(openGuard.current, id, now)) return;
    openGuard.current = { id, at: now };
    setPage("account");
    void run(() => api.openAccount(id));
  };

  /** Begin a cancellable GitHub fetch; returns its abort signal. */
  const beginFetch = (): AbortSignal => {
    fetchAbortRef.current?.abort();
    const controller = new AbortController();
    fetchAbortRef.current = controller;
    setTruncatedWarn(false);
    return controller.signal;
  };
  const fetchOpts = (signal: AbortSignal) => ({
    signal,
    onTruncated: () => setTruncatedWarn(true),
  });

  /** Full skill body: state may elide content; pull it on demand.
   * Throws on failure so callers show the error instead of filling
   * an empty/partial text and claiming success. */
  const ensureSkillContent = async (skill: ImportedSkill): Promise<ImportedSkill> => {
    if (skill.content) return skill;
    const cached = skillContentCache.current.get(skill.id);
    if (cached != null) return { ...skill, content: cached };
    const raw: unknown = await api.getSkillContent(skill.id);
    const content = typeof raw === "string" ? raw
      : raw && typeof raw === "object" && typeof (raw as { content?: unknown }).content === "string"
        ? (raw as { content: string }).content : "";
    if (!content) throw new Error(t.contentLoadFailed);
    skillContentCache.current.set(skill.id, content);
    return { ...skill, content };
  };

  const openSkillDetail = async (skill: ImportedSkill) => {
    setError("");
    setSkillDetail({ skill, content: skill.content || null, expanded: false, error: "" });
    if (skill.content) return;
    try {
      const full = await ensureSkillContent(skill);
      setSkillDetail((d) => (d && d.skill.id === skill.id ? { ...d, content: full.content } : d));
    } catch (e) {
      setSkillDetail((d) => (d && d.skill.id === skill.id
        ? { ...d, error: `${t.contentLoadFailed}：${String(e)}` } : d));
    }
  };

  const findSkills = async () => {
    const gh = await import("./lib/githubSkill");
    const parsed = gh.parseGithubInput(skillImportInput);
    if ("error" in parsed) {
      setError(parsed.error === "not-github"
        ? "只支持 GitHub 地址（github.com / raw.githubusercontent.com / api.github.com）"
        : "地址格式不正确：可用 github.com/owner/repo、owner/repo，或 SKILL.md 的 blob/raw 链接");
      return;
    }
    setSkillBusy(true); setError("");
    try {
      const signal = beginFetch();
      const paths = await gh.listSkillCandidates(parsed.target, fetch, fetchOpts(signal));
      if (paths.length === 1) {
        const fetched = await gh.fetchSkill(parsed.target, paths[0], fetch, fetchOpts(signal));
        const dup = gh.findDuplicate(importedSkills, fetched.sourceUrl, fetched.sourcePath);
        setSkillPreview({ fetched, overwriteId: dup?.id ?? null });
        setSkillCandidates(null);
      } else {
        setSkillCandidates({ target: parsed.target, paths });
      }
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    setSkillBusy(false);
  };
  const chooseSkillCandidate = async (path: string) => {
    if (!skillCandidates) return;
    const gh = await import("./lib/githubSkill");
    setSkillBusy(true); setError("");
    try {
      const fetched = await gh.fetchSkill(skillCandidates.target, path, fetch, fetchOpts(beginFetch()));
      const dup = gh.findDuplicate(importedSkills, fetched.sourceUrl, fetched.sourcePath);
      setSkillPreview({ fetched, overwriteId: dup?.id ?? null });
      setSkillCandidates(null);
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    setSkillBusy(false);
  };
  const confirmSkillImport = async (overwrite: boolean) => {
    if (!skillPreview || confirmBusy) return;
    setConfirmBusy(true);
    const { fetched, overwriteId } = skillPreview;
    const existing = overwriteId ? importedSkills.find((x) => x.id === overwriteId) : undefined;
    const skill: ImportedSkill = {
      id: overwrite && existing ? existing.id : "",
      name: fetched.name, description: fetched.description, content: fetched.content,
      sourceUrl: fetched.sourceUrl, sourcePath: fetched.sourcePath,
      importedAt: Date.now(),
      boundAccountIds: overwrite && existing ? existing.boundAccountIds : [],
      saveMarks: overwrite && existing ? existing.saveMarks : [],
    };
    if (await run(() => api.saveImportedSkill(skill))) setSkillPreview(null);
    setConfirmBusy(false);
  };
  const reimportSkill = async (skill: ImportedSkill) => {
    const gh = await import("./lib/githubSkill");
    const parsed = gh.parseGithubInput(skill.sourceUrl);
    if ("error" in parsed) { setError("该 Skill 的来源地址无法解析"); return; }
    setSkillBusy(true); setError("");
    try {
      const fetched = await gh.fetchSkill(parsed.target, skill.sourcePath, fetch, fetchOpts(beginFetch()));
      setSkillPreview({ fetched, overwriteId: skill.id });
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    setSkillBusy(false);
  };
  const fillSkillText = async (account: Account, text: string) => {
    try { await api.fillSkill(account.id, text); setError(""); return true; }
    catch (e) { setError(String(e)); return false; }
  };
  const saveSkillToAccount = async (skill: ImportedSkill, account: Account) => {
    if (!runningIds.includes(account.id)) {
      setError(`请先打开 ${account.name} 的账号窗口，再存入 Skill`);
      return;
    }
    // Fill only — the user reviews and sends. Mark initiated, never
    // claim that Muse saved it until the user confirms its reply.
    // Body is fetched first when elided; failure aborts the fill.
    let text: string;
    try {
      const gh = await import("./lib/githubSkill");
      text = gh.buildSaveToAccountText(await ensureSkillContent(skill));
    } catch (e) { setError(`${t.contentLoadFailed}：${String(e)}`); return; }
    if (await fillSkillText(account, text)) {
      if (!(await run(() => api.markSkillSave(skill.id, account.id, false)))) return;
      setNotice(`已把「存入 ${account.name}」的消息填入其聊天输入框，请检查后发送；它回复确认后再点「我确认它已保存成功」。`);
      openEmbedded(account.id);
    }
  };

  const previewMcpJson = async (text: string, sourceUrl: string, sourcePath: string) => {
    const mcp = await import("./lib/mcpConfig");
    const parsed = mcp.parseMcpJson(text);
    if ("error" in parsed) { setError(parsed.error); return; }
    setError("");
    setMcpPreview({
      drafts: parsed.drafts, sourceUrl, sourcePath,
      redacted: parsed.drafts.map((draft) => mcp.redactedMcpJson(draft)),
    });
  };
  const findMcpOnGithub = async () => {
    const gh = await import("./lib/githubSkill");
    const mcp = await import("./lib/mcpConfig");
    const parsed = gh.parseGithubInput(mcpGithubInput);
    if ("error" in parsed) {
      setError(parsed.error === "not-github" ? "只支持 GitHub 地址" : "地址格式不正确");
      return;
    }
    setSkillBusy(true); setError("");
    try {
      const signal = beginFetch();
      if (parsed.target.kind === "file" && parsed.target.path) {
        const text = await gh.fetchRepoFileText(parsed.target, parsed.target.path, fetch, fetchOpts(signal));
        await previewMcpJson(text, `https://github.com/${parsed.target.owner}/${parsed.target.repo}`, parsed.target.path);
      } else {
        const paths = mcp.candidateMcpPaths(await gh.listRepoTreePaths(parsed.target, fetch, fetchOpts(signal)));
        if (paths.length === 0) {
          setError("该仓库里没找到 MCP 配置文件（mcp.json / .mcp.json / .cursor/mcp.json / claude_desktop_config.json），可以改贴 JSON 导入。");
        } else if (paths.length === 1) {
          const text = await gh.fetchRepoFileText(parsed.target, paths[0], fetch, fetchOpts(signal));
          await previewMcpJson(text, `https://github.com/${parsed.target.owner}/${parsed.target.repo}`, paths[0]);
        } else {
          setMcpCandidates({ target: parsed.target, paths });
        }
      }
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    setSkillBusy(false);
  };
  const chooseMcpCandidate = async (path: string) => {
    if (!mcpCandidates) return;
    const gh = await import("./lib/githubSkill");
    setSkillBusy(true); setError("");
    try {
      const text = await gh.fetchRepoFileText(mcpCandidates.target, path, fetch, fetchOpts(beginFetch()));
      await previewMcpJson(text,
        `https://github.com/${mcpCandidates.target.owner}/${mcpCandidates.target.repo}`, path);
      setMcpCandidates(null);
    } catch (e) { setError(String(e instanceof Error ? e.message : e)); }
    setSkillBusy(false);
  };
  const confirmMcpImport = async () => {
    if (!mcpPreview || confirmBusy) return;
    setConfirmBusy(true);
    for (const draft of mcpPreview.drafts) {
      const existing = mcpConfigs.find((c) => c.name === draft.name
        && c.sourceUrl === mcpPreview.sourceUrl && c.sourcePath === mcpPreview.sourcePath);
      const config: McpConfig = {
        id: existing?.id ?? "", ...draft,
        sourceUrl: mcpPreview.sourceUrl, sourcePath: mcpPreview.sourcePath,
        boundAccountIds: existing?.boundAccountIds ?? [],
        saveMarks: existing?.saveMarks ?? [],
        createdAt: existing?.createdAt ?? Date.now(), updatedAt: Date.now(),
      };
      if (!(await run(() => api.saveMcpConfig(config)))) { setConfirmBusy(false); return; }
    }
    setMcpPreview(null);
    setConfirmBusy(false);
  };
  const saveMcpForm = async () => {
    const mcp = await import("./lib/mcpConfig");
    const parseLines = (text: string) => Object.fromEntries(
      text.split("\n").map((line) => line.trim()).filter(Boolean)
        .map((line) => {
          const i = line.indexOf("=");
          return i < 0 ? [line, ""] : [line.slice(0, i).trim(), line.slice(i + 1).trim()];
        }));
    const draft: McpDraft = {
      name: mcpForm.name.trim(), transport: mcpForm.transport,
      command: mcpForm.command.trim(),
      args: mcpForm.args.trim() ? mcpForm.args.trim().split(/\s+/) : [],
      url: mcpForm.url.trim(), env: parseLines(mcpForm.env), headers: parseLines(mcpForm.headers),
    };
    const problem = mcp.validateMcpDraft(draft);
    if (problem) { setError(problem); return; }
    const existing = mcpConfigs.find((c) => c.id === mcpForm.id);
    const ok = await run(() => api.saveMcpConfig({
      id: mcpForm.id, ...draft,
      sourceUrl: existing?.sourceUrl ?? "", sourcePath: existing?.sourcePath ?? "",
      boundAccountIds: existing?.boundAccountIds ?? [],
      saveMarks: existing?.saveMarks ?? [],
      createdAt: existing?.createdAt ?? Date.now(), updatedAt: Date.now(),
    }));
    if (ok) setMcpForm({ id: "", name: "", transport: "stdio", command: "", args: "", url: "", env: "", headers: "" });
  };
  const saveMcpToAccount = async (config: McpConfig, account: Account) => {
    if (!runningIds.includes(account.id)) {
      setError(`请先打开 ${account.name} 的账号窗口，再存入 MCP 配置`);
      return;
    }
    const mcp = await import("./lib/mcpConfig");
    if (await fillSkillText(account, mcp.buildMcpSaveToAccountText(config))) {
      if (!(await run(() => api.markMcpSave(config.id, account.id, false)))) return;
      setNotice(`已把去密钥的「${config.name}」MCP 配置填入 ${account.name} 聊天输入框，请检查后发送；它回复确认后再点「我确认它已保存成功」。`);
      openEmbedded(account.id);
    }
  };
  const openMcpDetail = async (config: McpConfig) => {
    const mcp = await import("./lib/mcpConfig");
    setError("");
    setMcpDetail({
      config,
      redacted: mcp.redactedMcpJson(config),
      masked: Object.entries({ ...config.env, ...config.headers })
        .map(([k, v]) => [k, mcp.maskSecret(v)] as [string, string]),
    });
  };
  const copyRedactedMcp = async (config: McpConfig) => {
    try {
      const mcp = await import("./lib/mcpConfig");
      await navigator.clipboard.writeText(mcp.redactedMcpJson(config));
      setNotice(t.mcpCopied);
    } catch (e) { setError(String(e)); }
  };

  const prevOverlayOpen = useRef(false);
  useEffect(() => {
    if (overlayOpen && !prevOverlayOpen.current) setError("");
    prevOverlayOpen.current = overlayOpen;
  }, [overlayOpen]);

  // Esc closes the topmost overlay; pane visibility re-derives.
  useEffect(() => {
    if (!overlayOpen) return;
    const onEsc = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.preventDefault();
      if (mcpPreview) setMcpPreview(null);
      else if (mcpDetail) setMcpDetail(null);
      else if (skillPreview) setSkillPreview(null);
      else if (skillDetail) setSkillDetail(null);
      else if (deleting && !deletingBusy) setDeleting(null);
      else if (skillFor) setSkillFor(null);
      else if (quotaFor) setQuotaFor(null);
      else if (showAdd || editing) { setShowAdd(false); setEditing(null); }
      else if (paletteOpen) setPaletteOpen(false);
    };
    window.addEventListener("keydown", onEsc);
    return () => window.removeEventListener("keydown", onEsc);
  }, [overlayOpen, deleting, deletingBusy, skillFor, quotaFor, showAdd, editing, paletteOpen, skillPreview, skillDetail, mcpPreview, mcpDetail]);

  // Palette items are only computed while the palette is open.
  const paletteItems = useMemo(
    () => (paletteOpen && state ? buildPaletteItems(state.accounts, state.runningIds, t) : []),
    [paletteOpen, state, t],
  );

  // Backup module loads lazily when settings (its only surface) opens.
  useEffect(() => {
    if (page === "settings" && !backupMod) {
      void import("./lib/backup").then(setBackupMod).catch((e) => setError(String(e)));
    }
  }, [page, backupMod]);

  const IMPORT_LIMIT = 5 * 1024 * 1024;
  const importPreview = useMemo(() => {
    if (!importText.trim()) return null;
    if (importText.length > IMPORT_LIMIT) {
      return { backup: null, plan: null, error: t.importTooLarge };
    }
    if (!backupMod) return null;
    try {
      const backup = backupMod.parseBackup(importText);
      return { backup, plan: backupMod.planImport(backup, state?.accounts ?? [], dupMode), error: "" };
    } catch (e) {
      return { backup: null, plan: null, error: e instanceof Error ? e.message : String(e) };
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [importText, state?.accounts, dupMode, backupMod, t.importTooLarge]);


  if (!state) {
    if (loadError) {
      return (
        <div className="loading">
          <div className="pane-skeleton" role="alert">
            <MmBirdMark size={54} />
            <strong>{t.loadFailed}</strong>
            <span className="muted small">{loadError}</span>
            <button className="primary" onClick={() => void loadState()}>{t.retry}</button>
          </div>
        </div>
      );
    }
    return <LoadingSkeleton text={t.loading} />;
  }
  const { accounts, settings, runningIds, quotas } = state;
  const suspectQuotaIds = suspectDuplicateQuotaIds(quotas);
  settingsRef.current = settings;
  const importedSkills = state.importedSkills ?? [];
  const mcpConfigs = state.mcpConfigs ?? [];
  const lowest = lowestQuotaAccount(accounts, quotas);
  const knownPercents = accounts.map((a) => quotas[a.id]?.remainingPercent).filter((v): v is number => v != null);
  const avgRemaining = knownPercents.length ? knownPercents.reduce((x, y) => x + y, 0) / knownPercents.length : null;
  const hour = new Date().getHours();
  const greeting = hour < 6 ? t.greetNight : hour < 12 ? t.greetMorning : hour < 18 ? t.greetAfternoon : t.greetEvening;
  const lowList = settings.lowQuotaNotify
    ? lowQuotaAccounts(accounts, quotas, settings.lowQuotaThreshold)
    : [];
  const groups = allGroupNames(accounts, settings.groups);
  const visibleAccounts = filterByGroup(accounts, groupFilter);

  const errText = (code: string | null) =>
    code === "empty" ? t.errEmpty : code === "tooLong" ? t.errTooLong : code === "duplicate" ? t.errDuplicate : "";
  const groupErrText = (code: string | null) =>
    code === "empty" ? t.errGroupEmpty : code === "tooLong" ? t.errGroupTooLong : code === "duplicate" ? t.errGroupDuplicate : "";

  const submitAccount = async (input: AccountInput) => {
    const code = validateAccountName(input.name, accounts, editing?.id);
    if (code) { setError(errText(code)); return; }
    if (validateProxyUrl(input.proxyUrl)) { setError(t.errProxy); return; }
    input = { ...input, proxyUrl: input.proxyUrl.trim() };
    // Failure keeps the dialog open with the user's input intact;
    // the error renders inside the dialog (role=alert).
    if (editing) {
      if (await run(() => api.renameAccount(editing.id, { ...input, name: input.name.trim() }))) setEditing(null);
    } else if (await run(() => api.addAccount({ ...input, name: input.name.trim() }))) {
      setShowAdd(false);
    }
  };

  const reorder = (id: string, dir: -1 | 1) => {
    const next = moveAccount(accounts, id, dir);
    if (next !== accounts) void run(() => api.reorderAccounts(next.map((a) => a.id)));
  };

  const executePalette = (item: PaletteItem) => {
    setPaletteOpen(false);
    const account = accounts.find((a) => a.id === item.accountId);
    switch (item.action) {
      case "open": case "focus":
        if (account) openEmbedded(account.id);
        break;
      case "close":
        if (account) void run(() => api.closeAccount(account.id));
        break;
      case "rename":
        if (account) setEditing(account);
        break;
      case "settings": setPage("settings"); break;
      case "add": setShowAdd(true); break;
      case "dashboard": setPage("dashboard"); break;
      case "accounts": setPage("accounts"); break;
    }
  };

  const card = (a: Account) => {
    const running = runningIds.includes(a.id);
    const quotaStatus = parseQuotaStatus(state.quotaStatus[a.id]);
    const refreshing = refreshingLocal.has(a.id) || isQuotaRefreshing(state.quotaStatus[a.id]);
    const statusText = quotaStatus.reason === "refreshing" ? t.refreshingQuota
      : quotaStatus.reason === "ok" ? t.quotaRefreshOk
      : quotaStatus.reason === "api-no-hit" ? t.quotaReasonApiNoHit
      : quotaStatus.reason === "no-complete-statement" ? t.quotaReasonNoComplete
      : quotaStatus.reason === "suspect" ? t.quotaReasonSuspect
      : quotaStatus.reason === "not-logged-in" ? t.quotaReasonNotLoggedIn
      : quotaStatus.reason === "no-percent-on-page" ? t.quotaReasonNoPercent
      : quotaStatus.reason === "hidden" ? t.quotaReasonHidden
      : quotaStatus.reason === "scan-error" ? t.quotaReasonScanError
      : "";
    const external = a.openMode === "external";
    const q = quotas[a.id];
    const low = settings.lowQuotaNotify && q?.remainingPercent != null
      && q.remainingPercent < settings.lowQuotaThreshold;
    return (
      <div className={low ? "card low" : "card"} key={a.id} style={{ "--acct": a.color } as CSSProperties}>
        <div className="card-head">
          <div className="avatar" style={avatarStyle(a.color)}>{a.name.slice(0, 1).toUpperCase()}</div>
          <div className="card-title">
            <strong>{a.name}</strong>
            {a.note && <span className="muted">{a.note}</span>}
          </div>
          {state.unreadIds.includes(a.id) && (
            <span className="unread-badge" title={t.unread} aria-label={t.unread}>
              {(state.unreadCounts?.[a.id] ?? 1) > 1 ? state.unreadCounts?.[a.id] : ""}
            </span>
          )}
          {low && <span className="badge low-badge">{t.lowBadge}</span>}
          <span className={running ? "badge on" : "badge"}>{running ? t.running : t.idle}</span>
        </div>
        <div className="row small">
          {a.group && <span className="chip">{a.group}</span>}
          {a.tags.map((tag) => <span className="chip tag" key={tag}>{tag}</span>)}
          <span className="chip mode">{external ? t.externalBadge : t.embeddedBadge}</span>
          {hasProxy(a.proxyUrl) && <span className="chip proxy-chip">{t.proxyBadge}</span>}
        </div>
        {(() => {
          const level = quotaLevel(q);
          if (!q || q.remainingPercent == null) {
            const reason = (state.quotaStatus[a.id] ?? "").split("@")[0];
            const text = !running ? t.quotaReasonNotOpened
              : reason === "not-logged-in" ? t.quotaReasonNotLoggedIn
              : reason === "no-percent-on-page" ? t.quotaReasonNoPercent
              : reason === "hidden" ? t.quotaReasonHidden
              : reason === "scan-error" ? t.quotaReasonScanError
              : reason === "api-no-hit" ? t.quotaReasonApiNoHit
              : reason === "no-complete-statement" ? t.quotaReasonNoComplete
              : reason === "refreshing" ? t.refreshingQuota
              : t.quotaUnknown;
            return <div className="muted small">{text}</div>;
          }
          return (
            <div className="quota">
              <div className="row spread">
                <span className="small">{t.quotaRemaining}</span>
                <strong className={`quota-num ${level}`}>{formatPercent(q.remainingPercent)}</strong>
              </div>
              <div className="bar"><div className={`fill ${level}`} style={{ width: `${clampPercent(q.remainingPercent)}%` }} /></div>
              {cleanQuotaText(q.resetText) && <div className="muted small">{cleanQuotaText(q.resetText)}</div>}
              {cleanQuotaText(q.extraText) && <div className="muted small">{cleanQuotaText(q.extraText)}</div>}
              <div className="muted small">
                {q.source === "auto-api" ? t.quotaSourceAutoApi : q.source === "auto-page" || q.source === "auto" ? t.quotaSourceAutoPage : t.quotaSourceManual} · {t.quotaUpdated}{" "}
                {new Date(q.updatedAt).toLocaleString()}
              </div>
              {(state.quotaStatus[a.id] ?? "").split("@")[0] === "suspect" && (
                <div className="muted small quota-suspect">{t.quotaReasonSuspect}</div>
              )}
              {(state.quotaStatus[a.id] ?? "").split("@")[0] === "api-no-hit" && q.source === "manual" && (
                <div className="muted small">{t.quotaReasonApiNoHit}</div>
              )}
            </div>
          );
        })()}
        {(() => {
          const pts = trendPoints(state.quotaHistory[a.id]);
          return pts ? (
            <div className="trend">
              <span className="muted small">{t.quotaTrend}</span>
              <svg viewBox="0 0 100 32" preserveAspectRatio="none" className="trend-svg" aria-label={t.quotaTrend}>
                <polyline points={pts} fill="none" stroke="var(--accent)" strokeWidth="2" />
              </svg>
            </div>
          ) : <div className="muted small">{t.quotaTrend}：{t.quotaTrendEmpty}</div>;
        })()}
        {quotaStatus.at != null && (
          <div className="muted small">
            {t.lastAttempt} {new Date(quotaStatus.at).toLocaleTimeString()}
            {statusText ? ` · ${statusText}` : ""}
          </div>
        )}
        <div className="muted small">
          {t.lastOpened}：{a.lastOpenedAt ? new Date(a.lastOpenedAt).toLocaleString() : t.never}
        </div>
        <div className="row">
          <button className="primary" onClick={() => openEmbedded(a.id)}>
            {running ? t.focus : t.open}
          </button>
          {!external && (
            <button onClick={() => void run(() => api.openAccountPopout(a.id))}>{t.popOut}</button>
          )}
          {running && <button onClick={() => void run(() => api.closeAccount(a.id))}>{t.closeWindow}</button>}
          <button onClick={() => setEditing(a)}>{t.rename}</button>
          <button onClick={() => reorder(a.id, -1)} aria-label="up">↑</button>
          <button onClick={() => reorder(a.id, 1)} aria-label="down">↓</button>
          <button className="danger" onClick={() => openDelete(a)}>{t.remove}</button>
        </div>
        <div className="row">
          <button disabled={!running || refreshing} title={!running ? t.refreshNeedsOpen : refreshing ? t.refreshingQuota : undefined}
            onClick={async () => {
              setRefreshingLocal((prev) => new Set(prev).add(a.id));
              await run(() => api.refreshQuota(a.id));
              setRefreshingLocal((prev) => { const next = new Set(prev); next.delete(a.id); return next; });
            }}>{refreshing ? t.refreshingQuota : t.refreshQuota}</button>
          <button disabled={!running} title={running ? t.refreshPageHint : t.refreshNeedsOpen}
            onClick={() => void run(() => api.reloadAccount(a.id))}>↻ {t.refreshPage}</button>
          <button onClick={() => setQuotaFor(a)}>{t.manualQuota}</button>
          <button disabled={!running} title={running ? undefined : t.skillNeedsOpen}
            onClick={() => setSkillFor(a)}>{t.skillFill}</button>
        </div>
        {external && <div className="muted small">{t.externalHint}</div>}
        <button className="link" disabled={running} title={running ? t.resetRunningHint : undefined}
          onClick={() => { if (confirm(t.resetConfirm)) void run(() => api.resetProfile(a.id)); }}>
          {t.resetProfile}
        </button>
        {running && <span className="muted small">{t.resetRunningHint}</span>}
      </div>
    );
  };

  /** Fill an imported skill into the open account; dialog closes
   * only on success, body fetched first when elided. */
  const fillImportedSkill = async (skill: ImportedSkill, mode: "short" | "full") => {
    if (!skillFor) return;
    let text: string;
    try {
      const gh = await import("./lib/githubSkill");
      const full = mode === "full" ? await ensureSkillContent(skill) : skill;
      text = gh.buildSkillFillText(full, mode);
    } catch (e) { setError(`${t.contentLoadFailed}：${String(e)}`); return; }
    if (await fillSkillText(skillFor, text)) setSkillFor(null);
  };
  const fillMcpConfig = async (config: McpConfig, mode: "short" | "full") => {
    if (!skillFor) return;
    const mcp = await import("./lib/mcpConfig");
    if (await fillSkillText(skillFor, mcp.buildMcpCallText(config, mode))) setSkillFor(null);
  };

  const searchQuery = accountSearch.trim().toLowerCase();
  const searchedAccounts = accounts.filter((a) =>
    !searchQuery || [a.name, a.group, a.note, ...a.tags]
      .some((field) => field.toLowerCase().includes(searchQuery)));
  const runningCount = runningIds.length;

  return (
    <div className="shell">
      <header className="topbar">
        <div className="brand"><BrandMark /><span className="brand-word"><strong>MultipleMuse</strong><span className="brand-sub">{t.brandSub}</span></span></div>
        <nav className="top-tabs">
          {(["dashboard", "accounts", "group", "settings"] as const).map((p) => (
            <button key={p} className={page === p ? "top-tab active" : "top-tab"}
              onClick={() => setPage(p)}>{p === "group" ? t.groupTab : t[p]}</button>
          ))}
        </nav>
        <div className="top-actions">
          {page === "account" && currentAccountId && runningIds.includes(currentAccountId) && (
            <button className="icon-btn" aria-label={t.refreshPage} title={t.refreshPageHint}
              onClick={() => void run(() => api.reloadAccount(currentAccountId))}>↻</button>
          )}
          <button className="top-cmd" onClick={() => setPaletteOpen(true)}>
            {lang === "zh" ? "命令" : "Command"} <kbd>{settings.shortcuts.palette}</kbd>
          </button>
          <button className="icon-btn" aria-label={t.theme} onClick={() => void commitSettings({ theme: settings.theme === "dark" ? "light" : settings.theme === "light" ? "system" : "dark" })}>
            {settings.theme === "dark" ? "☾" : settings.theme === "light" ? "☀" : "◐"}
          </button>
          <span className="muted small">v{state.appVersion}</span>
        </div>
      </header>
      <div className="layout">
      <div className="icon-rail">
        <button className={page === "account" || page === "dashboard" ? "rail-btn active" : "rail-btn"}
          aria-label={t.dashboard} title={t.dashboard} onClick={() => setPage("dashboard")}>◍</button>
        <button className={page === "group" ? "rail-btn active" : "rail-btn"}
          aria-label={t.groupTab} title={t.groupTab} onClick={() => setPage("group")}>♟</button>
        <button className={page === "accounts" ? "rail-btn active" : "rail-btn"}
          aria-label={t.accounts} title={t.accounts} onClick={() => setPage("accounts")}>▦</button>
        <div className="spacer" />
        <button className={page === "settings" ? "rail-btn active" : "rail-btn"}
          aria-label={t.settings} title={t.settings} onClick={() => setPage("settings")}>⚙</button>
      </div>
      <aside className="account-column">
        <div className="search-row">
          <input value={accountSearch} placeholder={t.searchAccounts}
            onChange={(e) => setAccountSearch(e.target.value)} />
          <button className="add-btn" aria-label={t.addAccount} title={t.addAccount}
            onClick={() => setShowAdd(true)}>+</button>
        </div>
        <button className={page === "group" ? "group-entry active" : "group-entry"}
          onClick={() => setPage("group")}>
          <span className="group-avatars">
            {accounts.slice(0, 4).map((a) => (
              <span key={a.id} className="mini-avatar" style={{ background: a.color }}>
                {a.name.slice(0, 1).toUpperCase()}
              </span>
            ))}
            {accounts.length === 0 && <span className="mini-avatar" style={avatarStyle("#7c5cff")}>M</span>}
          </span>
          <span className="side-main">
            <span className="side-name">{t.groupEntry}
              <span className="chip tag">{lang === "zh" ? `群(${accounts.length})` : `(${accounts.length})`}</span>
            </span>
            <span className="muted small">{accounts.length} {t.groupMembers} · {runningCount} {t.running}</span>
          </span>
        </button>
        <div className="side-accounts">
          {searchedAccounts.map((a) => {
            const q = quotas[a.id];
            const active = page === "account" && state.currentAccountId === a.id;
            const used = q?.remainingPercent != null ? Math.max(0, Math.min(100, 100 - q.remainingPercent)) : null;
            return (
              <button key={a.id} className={active ? "side-account active" : "side-account"}
                style={{ "--acct": a.color } as CSSProperties}
                onClick={() => openEmbedded(a.id)}>
                <span className="side-avatar-wrap">
                  <span className="side-avatar" style={avatarStyle(a.color)}>
                    {a.name.slice(0, 1).toUpperCase()}
                  </span>
                  {runningIds.includes(a.id) && <span className="run-dot avatar-dot" />}
                </span>
                <span className="side-main">
                  <span className="side-name">{a.name}
                    <span className="web-tag">{t.webTag}</span>
                    {state.unreadIds.includes(a.id) && (
                      <span className="unread-badge" title={t.unread} aria-label={t.unread}>
                        {(state.unreadCounts?.[a.id] ?? 1) > 1 ? state.unreadCounts?.[a.id] : ""}
                      </span>
                    )}
                  </span>
                  <span className="muted small">{t.clickOpen}</span>
                  {used != null ? (
                    <>
                      <span className="bar side-bar">
                        <span className={`fill ${quotaLevel(q)}`} style={{ width: `${used}%`, display: "block" }} />
                      </span>
                      <span className="muted small">
                        {t.used} {formatPercent(used)}{cleanQuotaText(q?.resetText) ? ` · ${cleanQuotaText(q?.resetText)}` : ""}
                        {suspectQuotaIds.has(a.id) && <span className="chip tag warn-chip">{t.quotaSuspectDup}</span>}
                      </span>
                    </>
                  ) : <span className="muted small">{t.quotaUnknownShort}</span>}
                </span>
              </button>
            );
          })}
          {searchedAccounts.length === 0 && <div className="muted small side-empty"><MmBirdMark size={40} /><div>{accounts.length === 0 ? t.emptyTitle : t.noSearchResult}</div></div>}
        </div>
      </aside>
      <main>
        {/* While a dialog is open the error renders inside it instead. */}
        {error && !overlayOpen && <div className="error error-banner" role="alert">{error}</div>}
        {state.shortcutErrors.length > 0 && (
          <div className="error" role="alert">{t.shortcutConflict}{state.shortcutErrors.join("、")}</div>
        )}
        {notice && <div className="notice">{notice}</div>}
        {msgAlerts.map((alert) => (
          <div key={alert.accountId} className="msg-banner" role="alert">
            <span>🔔 {alertText(alert, { one: t.newMessageOne, many: t.newMessageMany })}</span>
            <button onClick={() => { setMsgAlerts((prev) => dismissAlert(prev, alert.accountId)); openEmbedded(alert.accountId); }}>
              {t.viewAccount}
            </button>
            <button onClick={() => setMsgAlerts((prev) => dismissAlert(prev, alert.accountId))}>
              {t.dismiss}
            </button>
          </div>
        ))}
        {Object.entries(state.pageErrors ?? {}).map(([id, info]) => {
          const acct = accounts.find((a) => a.id === id);
          if (!acct) return null;
          return (
            <div key={id} className="error error-banner" role="alert">
              ⚠ {acct.name}：{info.status === "failed" ? t.pageErrorFailed
                : `${t.pageErrorRetrying}（${t.pageErrorAttempt.replace("{n}", String(info.attempt))}/3）`}
              {" "}
              <button onClick={() => void run(() => api.reloadAccount(id))}>↻ {t.refreshPage}</button>
            </div>
          );
        })}
        {page === "group" && (
          <div className="group-view">
            <div className="group-head">
              <h2>{t.groupEntry} ({accounts.length})</h2>
              <span className="muted small">{runningCount} {t.running}</span>
            </div>
            <div className="notice">{t.groupFramework}</div>
            <div className="group-members">
              {accounts.map((a) => (
                <button key={a.id} className="group-member" onClick={() => openEmbedded(a.id)}>
                  <span className="side-avatar" style={avatarStyle(a.color)}>
                    {a.name.slice(0, 1).toUpperCase()}
                  </span>
                  <span className="side-main">
                    <span className="side-name">{a.name}
                      {runningIds.includes(a.id) && <span className="run-dot" />}
                    </span>
                    <span className="muted small">
                      {runningIds.includes(a.id) ? t.running : t.memberIdle}
                      {quotas[a.id]?.remainingPercent != null &&
                        ` · ${t.used} ${formatPercent(clampPercent(100 - (quotas[a.id].remainingPercent as number)))}`}
                    </span>
                  </span>
                </button>
              ))}
              {accounts.length === 0 && <div className="muted">{t.emptyTitle}</div>}
            </div>
            <div className="group-input">
              <input disabled placeholder={t.groupInputPlaceholder} title={t.groupSendDisabled} />
              <button className="primary" disabled title={t.groupSendDisabled}>{t.send}</button>
            </div>
          </div>
        )}
        {page === "account" && (
          <div className="account-pane" ref={paneRef}>
            <div className="account-pane-hint"><div className="pane-skeleton"><MmBirdMark size={54} /><span className="spinner" /><span className="muted">{t.switchHint}</span></div></div>
          </div>
        )}
        {page !== "settings" && page !== "account" && page !== "group" && (
          <>
            {state.downloads.length > 0 && (
              <div className="panel downloads-panel">
                <h3>{t.downloads}</h3>
                {state.downloads.slice(0, 5).map((d) => (
                  <div className="row download-row" key={d.id}>
                    <span>{d.status === "started" ? "⬇" : d.status === "finished" ? "✅" : "❌"}</span>
                    <span className="skill-text">
                      {d.accountName} · {d.fileName}
                      <span className="muted small">（{d.status === "started" ? t.downloadStarted : d.status === "finished" ? t.downloadFinished : t.downloadFailed}
                      {" · "}{new Date(d.updatedAt).toLocaleTimeString()}）</span>
                      {d.detail && <span className="muted small download-detail">{d.detail}</span>}
                    </span>
                    {d.status === "finished" && d.path && (
                      <button onClick={() => void api.openDownloadFolder(d.path).catch((e) => setError(String(e)))}>
                        {t.openDownloadFolder}
                      </button>
                    )}
                  </div>
                ))}
              </div>
            )}
            <div className="dash-head">
              <div>
                <h2 className="dash-greeting">{greeting}</h2>
                <div className="muted small">{t.dashSub} · {new Date().toLocaleDateString(lang === "zh" ? "zh-CN" : "en-US", { month: "long", day: "numeric", weekday: "long" })}</div>
              </div>
              <div className="row dash-actions">
                <button disabled={accounts.length === 0} title={accounts.length === 0 ? t.openAllDisabled : undefined} onClick={() => void run(api.openAll)}>{t.openAll}</button>
                <button disabled={runningIds.length === 0} title={runningIds.length === 0 ? t.closeAllDisabled : undefined} onClick={() => void run(api.closeAll)}>{t.closeAll}</button>
                <button className="primary" onClick={() => setShowAdd(true)}>+ {t.addAccount}</button>
              </div>
            </div>
            <div className="stat-grid">
              <div className="stat-tile"><span className="stat-label">{t.totalAccounts}</span>
                <strong className="stat-num">{accounts.length}</strong>
                <span className="muted small">{runningIds.length} {t.running}</span></div>
              <div className="stat-tile"><span className="stat-label">{t.avgRemaining}</span>
                <strong className="stat-num">{avgRemaining != null ? formatPercent(clampPercent(avgRemaining)) : "—"}</strong>
                <span className="muted small">{t.quotaRemaining}</span></div>
              <div className="stat-tile"><span className="stat-label">{t.lowestQuota}</span>
                <strong className="stat-num">{lowest ? formatPercent(clampPercent(lowest.percent)) : "—"}</strong>
                <span className="muted small">{lowest ? lowest.account.name : t.quotaUnknownShort}</span></div>
              <div className="stat-tile"><span className="stat-label">{t.runningWindows}</span>
                <strong className="stat-num">{runningIds.length}</strong>
                <span className="muted small">{accounts.length - runningIds.length} {t.idle}</span></div>
            </div>
            {lowList.length > 0 && (
              <div className="low-banner" role="alert">
                <strong>⚠ {t.lowQuotaBanner}（&lt; {settings.lowQuotaThreshold}%）：</strong>
                {lowList.map(({ account, percent }) => (
                  <button key={account.id} className="low-item"
                    onClick={() => openEmbedded(account.id)}>
                    {account.name} {formatPercent(clampPercent(percent))}
                  </button>
                ))}
              </div>
            )}
            {groups.length > 0 && (
              <div className="row group-filter">
                <button className={groupFilter === "all" ? "chip-btn sel" : "chip-btn"}
                  onClick={() => setGroupFilter("all")}>{t.allGroups}</button>
                {groups.map((g) => (
                  <button key={g} className={groupFilter === g ? "chip-btn sel" : "chip-btn"}
                    onClick={() => setGroupFilter(g)}>
                    {g}（{accounts.filter((a) => a.group === g).length}）
                  </button>
                ))}
                <button className={groupFilter === "" ? "chip-btn sel" : "chip-btn"}
                  onClick={() => setGroupFilter("")}>
                  {t.ungrouped}（{accounts.filter((a) => !a.group).length}）
                </button>
              </div>
            )}
            {page === "accounts" && (
              <div className="panel">
                <h3>{t.groups}</h3>
                {groups.map((g) => (
                  <div className="row" key={g}>
                    {renamingGroup === g ? (
                      <>
                        <input value={groupDraft} onChange={(e) => setGroupDraft(e.target.value)} autoFocus />
                        <button className="primary" onClick={async () => {
                          const code = validateGroupName(groupDraft, groups, g);
                          if (code) { setError(groupErrText(code)); return; }
                          if (await run(() => api.renameGroup(g, groupDraft.trim()))) {
                            if (groupFilter === g) setGroupFilter(groupDraft.trim());
                            setRenamingGroup(null);
                          }
                        }}>{t.save}</button>
                        <button onClick={() => setRenamingGroup(null)}>{t.cancel}</button>
                      </>
                    ) : (
                      <>
                        <span className="skill-text">{g}（{accounts.filter((a) => a.group === g).length}）</span>
                        <button onClick={() => { setRenamingGroup(g); setGroupDraft(g); }}>{t.renameGroup}</button>
                        <button className="danger" onClick={async () => {
                          if (!confirm(t.deleteGroupConfirm)) return;
                          if (await run(() => api.deleteGroup(g)) && groupFilter === g) {
                            setGroupFilter("all");
                          }
                        }}>{t.deleteGroup}</button>
                      </>
                    )}
                  </div>
                ))}
                <div className="row">
                  <input value={newGroup} onChange={(e) => setNewGroup(e.target.value)}
                    placeholder={t.groupPlaceholder} />
                  <button disabled={!newGroup.trim()} title={!newGroup.trim() ? t.addGroupDisabled : undefined} onClick={async () => {
                    const code = validateGroupName(newGroup, groups);
                    if (code) { setError(groupErrText(code)); return; }
                    if (await run(() => api.addGroup(newGroup.trim()))) setNewGroup("");
                  }}>{t.addGroup}</button>
                </div>
              </div>
            )}
            {accounts.length === 0 ? (
              <div className="empty"><MmBirdMark /><h2>{t.emptyTitle}</h2><p className="muted">{t.emptyHint}</p>
                <button className="primary" onClick={() => setShowAdd(true)}>+ {t.addAccount}</button></div>
            ) : (
              <div className="grid">{visibleAccounts.map(card)}</div>
            )}
          </>
        )}
        {page === "settings" && (
          <div className="settings">
            <h3>{t.general}</h3>
            <label>{t.theme}
              <select value={settings.theme} onChange={(e) => void commitSettings({ theme: e.target.value as typeof settings.theme })}>
                <option value="light">{t.light}</option><option value="dark">{t.dark}</option><option value="system">{t.systemTheme}</option>
              </select>
            </label>
            <label>{t.language}
              <select value={settings.language} onChange={(e) => void commitSettings({ language: e.target.value as Lang })}>
                <option value="zh">中文</option><option value="en">English</option>
              </select>
            </label>
            <label className="check">
              <input type="checkbox" checked={settings.closeToTray} onChange={(e) => void commitSettings({ closeToTray: e.target.checked })} />
              {t.closeToTray}
            </label>
            <label className="check">
              <input type="checkbox" checked={state.autostart} onChange={(e) =>
                void run(() => api.setAutostart(e.target.checked))} />
              {t.autostart}
            </label>
            <p className="muted small">{t.autostartHint}</p>
            <label className="check">
              <input type="checkbox" checked={settings.floatingWindow} onChange={(e) =>
                void run(() => api.setFloatingWindow(e.target.checked))} />
              {t.floatingWindow}
            </label>
            <p className="muted small">{t.floatingHint.replace("{floating}", settings.shortcuts.floating)}</p>
            <label>{t.floatingOpacity}（{Math.round((opacityDraft ?? settings.floatingOpacity) * 100)}%）
              <input type="range" min={40} max={100}
                value={Math.round((opacityDraft ?? settings.floatingOpacity) * 100)}
                onChange={(e) => {
                  const v = clampOpacity(Number(e.target.value) / 100);
                  setOpacityDraft(v);
                  opacityDebouncer.current.schedule(v);
                }}
                onPointerUp={() => opacityDebouncer.current.flush()}
                onBlur={() => opacityDebouncer.current.flush()} />
            </label>
            <label className="check">
              <input type="checkbox" checked={settings.restoreSession} onChange={(e) => void commitSettings({ restoreSession: e.target.checked })} />
              {t.restoreSession}
            </label>
            <label>{t.externalBrowser}
              <select value={settings.externalBrowser} onChange={(e) => void commitSettings({ externalBrowser: e.target.value as ExternalBrowser })}>
                <option value="edge">{t.browserEdge}</option>
                <option value="chrome">{t.browserChrome}</option>
              </select>
            </label>
            <p className="muted small">{t.externalHint}</p>
            <label>{t.downloadDir}
              <input key={settings.downloadDir} defaultValue={settings.downloadDir}
                placeholder="C:\\Users\\你\\Downloads"
                onBlur={(e) => {
                  const value = e.target.value.trim();
                  if (value !== settings.downloadDir) {
                    void commitSettings({ downloadDir: value });
                  }
                }} />
            </label>
            <p className="muted small">{t.downloadDirHint}</p>
            {state.downloadDirResolved && (
              <p className="muted small">{t.downloadDirResolved}：{state.downloadDirResolved}</p>
            )}
            <div className="row">
              <button onClick={() => void api.openDownloadFolder("").catch((e) => setError(String(e)))}>
                {t.openDownloadFolder}
              </button>
            </div>
            <p className="muted small">{t.shortcutHint
              .replace("{switch}", settings.shortcuts.switchModifier)
              .replace("{previous}", settings.shortcuts.previous)
              .replace("{palette}", settings.shortcuts.palette)
              .replace("{floating}", settings.shortcuts.floating)}</p>

            <h3>{t.quotaSettings}</h3>
            <label className="check">
              <input type="checkbox" checked={settings.quotaAutoRead} onChange={(e) => void commitSettings({ quotaAutoRead: e.target.checked })} />
              {t.quotaAutoRead}
            </label>
            <div className="row">
              <button onClick={() => void run(() => api.clearAutoQuotas())}>{t.clearAutoQuotas}</button>
            </div>
            <p className="muted small">{t.clearAutoQuotasHint}</p>
            <label>{t.lowQuotaThreshold}
              <span className="row">
                <input type="range" min={0} max={100} value={thresholdDraft ?? settings.lowQuotaThreshold}
                  onChange={(e) => {
                    const v = clampThreshold(Number(e.target.value));
                    setThresholdDraft(v);
                    thresholdDebouncer.current.schedule(v);
                  }}
                  onPointerUp={() => thresholdDebouncer.current.flush()}
                  onBlur={() => thresholdDebouncer.current.flush()} />
                <input type="number" min={0} max={100} value={thresholdDraft ?? settings.lowQuotaThreshold}
                  onChange={(e) => {
                    const v = clampThreshold(Number(e.target.value));
                    setThresholdDraft(v);
                    thresholdDebouncer.current.schedule(v);
                  }}
                  onBlur={() => thresholdDebouncer.current.flush()} />
                <span>%</span>
              </span>
            </label>
            <label className="check">
              <input type="checkbox" checked={settings.lowQuotaNotify} onChange={(e) => void commitSettings({ lowQuotaNotify: e.target.checked })} />
              {t.lowQuotaNotify}
            </label>
            <label className="check">
              <input type="checkbox" checked={settings.newMessageNotify} onChange={(e) => void commitSettings({ newMessageNotify: e.target.checked })} />
              {t.newMessageNotify}
            </label>
            <label className="check">
              <input type="checkbox" checked={settings.newMessageSound} disabled={!settings.newMessageNotify} onChange={(e) => void commitSettings({ newMessageSound: e.target.checked })} />
              {t.newMessageSound}
            </label>
            <p className="muted small">{t.newMessageHint}</p>
            <label className="check">
              <input type="checkbox" checked={settings.quotaRefreshEnabled} onChange={(e) => void commitSettings({ quotaRefreshEnabled: e.target.checked })} />
              {t.quotaRefresh}
            </label>
            <label>{t.quotaRefreshMinutes}
              <input type="number" min={5} max={1440}
                value={refreshMinutesDraft ?? settings.quotaRefreshMinutes}
                onChange={(e) => {
                  setRefreshMinutesDraft(e.target.value);
                  const v = Number(e.target.value);
                  if (Number.isFinite(v) && e.target.value.trim() !== "") {
                    refreshMinutesDebouncer.current.schedule(clampRefreshMinutes(v));
                  }
                }}
                onBlur={() => refreshMinutesDebouncer.current.flush()} />
            </label>
            <p className="muted small">{t.quotaRefreshHint}</p>

            <h3>{t.shortcuts}</h3>
            <p className="muted small">{t.shortcutHint2}</p>
            {(() => {
              const draft = shortcutDraft ?? settings.shortcuts;
              const set = (patch: Partial<Shortcuts>) => setShortcutDraft({ ...draft, ...patch });
              return (
                <>
                  <label>{t.shortcutSwitch}
                    <input value={draft.switchModifier} spellCheck={false}
                      onChange={(e) => set({ switchModifier: e.target.value })} />
                  </label>
                  <label>{t.shortcutPrevious}
                    <input value={draft.previous} spellCheck={false}
                      onChange={(e) => set({ previous: e.target.value })} />
                  </label>
                  <label>{t.shortcutPalette}
                    <input value={draft.palette} spellCheck={false}
                      onChange={(e) => set({ palette: e.target.value })} />
                  </label>
                  <label>{t.shortcutFloating}
                    <input value={draft.floating} spellCheck={false}
                      onChange={(e) => set({ floating: e.target.value })} />
                  </label>
                  <div className="row">
                    <button className="primary" disabled={!shortcutDraft} title={!shortcutDraft ? t.shortcutSaveDisabled : undefined} onClick={async () => {
                      const code = validateShortcuts(draft);
                      if (code) {
                        setError(code === "conflict" ? t.shortcutConflictInternal : t.shortcutInvalid);
                        return;
                      }
                      setError("");
                      if (await commitSettings({ shortcuts: draft })) setShortcutDraft(null);
                    }}>{t.shortcutSave}</button>
                  </div>
                </>
              );
            })()}

            <h3>{t.skills} · {t.skillBuiltin}</h3>
            {settings.skills.map((skill, i) => (
              <div className="row" key={i}>
                <span className="skill-text">{skill}</span>
                <button className="danger" onClick={() => void commitSettings((cur) => ({
                  skills: cur.skills.filter((_, j) => j !== i),
                }))}>
                  {t.remove}
                </button>
              </div>
            ))}
            <div className="row">
              <input value={newSkill} onChange={(e) => setNewSkill(e.target.value)} placeholder={t.addSkill} />
              <button disabled={!newSkill.trim()} title={!newSkill.trim() ? t.addSkill : undefined} onClick={async () => {
                const value = newSkill.trim();
                if (await commitSettings((cur) => ({ skills: [...cur.skills, value] }))) setNewSkill("");
              }}>{t.addSkill}</button>
            </div>

            <h3>{t.skillImport}</h3>
            <p className="muted small">{t.skillThirdPartyWarn}</p>
            <p className="muted small">{t.skillSaveHonest}</p>
            <div className="row">
              <input value={skillImportInput} placeholder={t.skillImportPlaceholder}
                onChange={(e) => setSkillImportInput(e.target.value)} />
              <button className="primary" disabled={skillBusy || !skillImportInput.trim()}
                title={skillBusy ? t.skillBusyHint : !skillImportInput.trim() ? t.findDisabled : undefined}
                onClick={() => void findSkills()}>
                {skillBusy ? t.skillImporting : t.skillImportFind}
              </button>
              {skillBusy && (
                <button onClick={() => fetchAbortRef.current?.abort()}>{t.cancelFetch}</button>
              )}
            </div>
            {truncatedWarn && <div className="notice" role="alert">{t.treeTruncated}</div>}
            {skillCandidates && (
              <div className="panel">
                <div className="muted small">{t.skillCandidates}</div>
                {skillCandidates.paths.map((path) => (
                  <button key={path} className="skill-item" disabled={skillBusy}
                    onClick={() => void chooseSkillCandidate(path)}>{path}</button>
                ))}
              </div>
            )}
            <h3>{t.skillImportedList}</h3>
            {importedSkills.length === 0 && <p className="muted small">—</p>}
            {importedSkills.map((skill) => {
              const bindAccountId = bindSelection[skill.id] ?? accounts[0]?.id ?? "";
              const bindAccount = accounts.find((a) => a.id === bindAccountId);
              return (
                <div className="panel" key={skill.id}>
                  <div className="row spread">
                    <strong>{skill.name}</strong>
                    <span className="muted small">{skillSize(skill)} {t.skillChars}</span>
                  </div>
                  {skill.description && <div className="muted small">{skill.description}</div>}
                  <div className="muted small">{t.skillSource}：{skill.sourceUrl} · {skill.sourcePath}</div>
                  {skill.boundAccountIds.map((accountId) => {
                    const account = accounts.find((a) => a.id === accountId);
                    if (!account) return null;
                    const mark = skill.saveMarks.find((m) => m.accountId === accountId);
                    return (
                      <div className="row" key={accountId}>
                        <span className="chip">{t.skillBound}：{account.name}</span>
                        {mark && <span className="muted small">
                          {mark.confirmedByUser ? t.skillSaveConfirmed : t.skillSaveInitiated}
                          {" · "}{new Date(mark.initiatedAt).toLocaleString()}
                        </span>}
                        <button onClick={() => void saveSkillToAccount(skill, account)}>{t.skillSaveToAccount}</button>
                        {mark && !mark.confirmedByUser && (
                          <button onClick={() => void run(() => api.markSkillSave(skill.id, accountId, true))}>
                            {t.skillConfirmSaved}
                          </button>
                        )}
                        <button className="link" onClick={() => void run(() =>
                          api.setSkillBinding(skill.id, accountId, false))}>{t.skillUnbind}</button>
                      </div>
                    );
                  })}
                  <div className="row">
                    <button onClick={() => void openSkillDetail(skill)}>{t.skillDetail}</button>
                    <button disabled={skillBusy} title={skillBusy ? t.skillBusyHint : undefined} onClick={() => void reimportSkill(skill)}>{t.skillReimport}</button>
                    <select value={bindAccountId} aria-label={t.skillBindAccount}
                      onChange={(e) => setBindSelection((prev) => ({ ...prev, [skill.id]: e.target.value }))}>
                      {accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
                    </select>
                    <button disabled={!bindAccount || skill.boundAccountIds.includes(bindAccountId)}
                      title={!bindAccount ? t.noAccountToBind
                        : skill.boundAccountIds.includes(bindAccountId) ? t.alreadyBound : undefined}
                      onClick={() => bindAccount && void run(() =>
                        api.setSkillBinding(skill.id, bindAccount.id, true))}>
                      {t.skillBindAccount}
                    </button>
                    <button className="danger" onClick={() => {
                      if (confirm(t.skillDeleteConfirm)) {
                        void run(() => api.deleteImportedSkill(skill.id));
                      }
                    }}>{t.remove}</button>
                  </div>
                </div>
              );
            })}

            <h3>{t.mcpTitle}</h3>
            <p className="muted small">{t.mcpHonest}</p>
            <p className="muted small">{t.mcpSecretWarn}</p>
            <label>{t.mcpPasteJson}
              <textarea value={mcpJsonInput} placeholder={t.mcpJsonPlaceholder} rows={4}
                onChange={(e) => setMcpJsonInput(e.target.value)} />
            </label>
            <div className="row">
              <button disabled={!mcpJsonInput.trim()} title={!mcpJsonInput.trim() ? t.mcpImportDisabled : undefined}
                onClick={() => void previewMcpJson(mcpJsonInput, "", "")}>{t.mcpImportJson}</button>
            </div>
            <label>{t.mcpGithub}
              <span className="row">
                <input value={mcpGithubInput} placeholder={t.skillImportPlaceholder}
                  onChange={(e) => setMcpGithubInput(e.target.value)} />
                <button className="primary" disabled={skillBusy || !mcpGithubInput.trim()}
                  title={skillBusy ? t.skillBusyHint : !mcpGithubInput.trim() ? t.findDisabled : undefined}
                  onClick={() => void findMcpOnGithub()}>{t.skillImportFind}</button>
                {skillBusy && (
                  <button onClick={() => fetchAbortRef.current?.abort()}>{t.cancelFetch}</button>
                )}
              </span>
            </label>
            {mcpCandidates && (
              <div className="panel">
                <div className="muted small">{t.skillCandidates}</div>
                {mcpCandidates.paths.map((path) => (
                  <button key={path} className="skill-item" disabled={skillBusy}
                    onClick={() => void chooseMcpCandidate(path)}>{path}</button>
                ))}
              </div>
            )}
            <h3>{t.mcpManual}</h3>
            <div className="row">
              <input value={mcpForm.name} placeholder={t.mcpName}
                onChange={(e) => setMcpForm({ ...mcpForm, name: e.target.value })} />
              <select value={mcpForm.transport} aria-label={t.mcpTransport}
                onChange={(e) => setMcpForm({ ...mcpForm, transport: e.target.value as McpDraft["transport"] })}>
                <option value="stdio">stdio</option><option value="http">http</option><option value="sse">sse</option>
              </select>
            </div>
            {mcpForm.transport === "stdio" ? (
              <div className="row">
                <input value={mcpForm.command} placeholder={t.mcpCommand}
                  onChange={(e) => setMcpForm({ ...mcpForm, command: e.target.value })} />
                <input value={mcpForm.args} placeholder={t.mcpArgs}
                  onChange={(e) => setMcpForm({ ...mcpForm, args: e.target.value })} />
              </div>
            ) : (
              <label>{t.mcpUrl}
                <input value={mcpForm.url} placeholder="https://…"
                  onChange={(e) => setMcpForm({ ...mcpForm, url: e.target.value })} />
              </label>
            )}
            <label>{t.mcpEnv}
              <textarea value={mcpForm.env} rows={2}
                onChange={(e) => setMcpForm({ ...mcpForm, env: e.target.value })} />
            </label>
            <label>{t.mcpHeaders}
              <textarea value={mcpForm.headers} rows={2}
                onChange={(e) => setMcpForm({ ...mcpForm, headers: e.target.value })} />
            </label>
            <div className="row">
              <button className="primary" onClick={() => void saveMcpForm()}>{t.mcpSave}</button>
            </div>
            {mcpConfigs.map((config) => {
              const bindAccountId = bindSelection[config.id] ?? accounts[0]?.id ?? "";
              const bindAccount = accounts.find((a) => a.id === bindAccountId);
              return (
                <div className="panel" key={config.id}>
                  <div className="row spread">
                    <strong>{config.name}</strong>
                    <span className="chip">{config.transport}</span>
                  </div>
                  <div className="muted small">
                    {config.transport === "stdio" ? config.command : config.url}
                    {config.sourceUrl ? ` · ${t.skillSource}：${config.sourceUrl} · ${config.sourcePath}` : ""}
                  </div>
                  {config.boundAccountIds.map((accountId) => {
                    const account = accounts.find((a) => a.id === accountId);
                    if (!account) return null;
                    const mark = config.saveMarks.find((m) => m.accountId === accountId);
                    return (
                      <div className="row" key={accountId}>
                        <span className="chip">{t.skillBound}：{account.name}</span>
                        {mark && <span className="muted small">
                          {mark.confirmedByUser ? t.skillSaveConfirmed : t.skillSaveInitiated}
                        </span>}
                        <button onClick={() => void saveMcpToAccount(config, account)}>{t.skillSaveToAccount}</button>
                        {mark && !mark.confirmedByUser && (
                          <button onClick={() => void run(() => api.markMcpSave(config.id, accountId, true))}>
                            {t.skillConfirmSaved}
                          </button>
                        )}
                        <button className="link" onClick={() => void run(() =>
                          api.setMcpBinding(config.id, accountId, false))}>{t.skillUnbind}</button>
                      </div>
                    );
                  })}
                  <div className="row">
                    <button onClick={() => void openMcpDetail(config)}>{t.skillDetail}</button>
                    <button onClick={() => setMcpForm({
                      id: config.id, name: config.name, transport: config.transport,
                      command: config.command, args: config.args.join(" "), url: config.url,
                      env: Object.entries(config.env).map(([k, v]) => `${k}=${v}`).join("\n"),
                      headers: Object.entries(config.headers).map(([k, v]) => `${k}=${v}`).join("\n"),
                    })}>{t.mcpEdit}</button>
                    <button onClick={() => void copyRedactedMcp(config)}>{t.mcpCopyRedacted}</button>
                    <select value={bindAccountId} aria-label={t.skillBindAccount}
                      onChange={(e) => setBindSelection((prev) => ({ ...prev, [config.id]: e.target.value }))}>
                      {accounts.map((a) => <option key={a.id} value={a.id}>{a.name}</option>)}
                    </select>
                    <button disabled={!bindAccount || config.boundAccountIds.includes(bindAccountId)}
                      title={!bindAccount ? t.noAccountToBind
                        : config.boundAccountIds.includes(bindAccountId) ? t.alreadyBound : undefined}
                      onClick={() => bindAccount && void run(() =>
                        api.setMcpBinding(config.id, bindAccount.id, true))}>
                      {t.skillBindAccount}
                    </button>
                    <button className="danger" onClick={() => {
                      if (confirm(t.mcpDeleteConfirm)) void run(() => api.deleteMcpConfig(config.id));
                    }}>{t.remove}</button>
                  </div>
                </div>
              );
            })}

            <h3>{t.dataSettings} · {t.backup}</h3>
            <p className="muted small">{t.backupHint}</p>
            <div className="row">
              <button className="primary" onClick={async () => {
                try {
                  const exported = await api.exportBackup();
                  // Defense in depth: scrub MCP secrets / proxyUrl
                  // again on the frontend before display or copy.
                  const backup = backupMod ?? await import("./lib/backup");
                  let safeJson: string;
                  try {
                    safeJson = await backup.redactBackupJson(exported.json);
                  } catch {
                    setError(t.backupRedactFailed);
                    return;
                  }
                  setBackupJson(safeJson);
                  setBackupPath(exported.path);
                  setCopied(false);
                  setError("");
                } catch (e) { setError(String(e)); }
              }}>{t.exportBackup}</button>
              {backupJson && (
                <button onClick={async () => {
                  await navigator.clipboard.writeText(backupJson);
                  setCopied(true);
                }}>{copied ? t.copied : t.copyBackup}</button>
              )}
            </div>
            {backupPath && <p className="muted small">{t.backupExported}：{backupPath}</p>}
            {backupJson && <textarea rows={6} readOnly value={backupJson} />}
            <label>{t.importBackup}
              <textarea rows={6} value={importText} placeholder={t.importPlaceholder}
                onChange={(e) => setImportText(e.target.value)} />
            </label>
            <div className="row">
              <button type="button" className="file-btn"
                onClick={() => backupFileRef.current?.click()}>{t.chooseFile}</button>
              <input ref={backupFileRef} type="file" accept=".json,application/json"
                className="sr-only" tabIndex={-1} aria-hidden="true"
                onChange={async (e) => {
                  const file = e.target.files?.[0];
                  if (file) {
                    if (file.size > IMPORT_LIMIT) setError(t.importTooLarge);
                    else setImportText(await file.text());
                  }
                  e.target.value = "";
                }} />
              <label>{t.duplicateHandling}
                <select value={dupMode} onChange={(e) => setDupMode(e.target.value as DuplicateMode)}>
                  <option value="skip">{t.dupSkip}</option>
                  <option value="rename">{t.dupRename}</option>
                </select>
              </label>
            </div>
            {importPreview?.error && <div className="error" role="alert">{importPreview.error}</div>}
            {importPreview?.plan && (
              <p className="muted small">
                {t.importPreview} {importPreview.plan.toAdd.length}
                {importPreview.plan.skipped.length > 0 &&
                  ` · ${t.importSkipped} ${importPreview.plan.skipped.join("、")}`}
                {importPreview.plan.renamed.length > 0 &&
                  ` · ${t.importRenamed} ${importPreview.plan.renamed.map((r) => `${r.from}→${r.to}`).join("、")}`}
                {importPreview.backup.importedSkillsCount > 0 &&
                  ` · Skill ${importPreview.backup.importedSkillsCount}`}
                {importPreview.backup.mcpConfigsCount > 0 &&
                  ` · MCP ${importPreview.backup.mcpConfigsCount}（密钥已去敏）`}
                <br />{t.importRelogin}
              </p>
            )}
            <div className="row">
              <button className="primary" disabled={!importPreview?.plan}
                title={!importPreview?.plan ? t.importDisabled : undefined}
                onClick={async () => {
                  try {
                    const result = await api.importBackup(importText, dupMode);
                    applyState(result.state);
                    setImportText("");
                    setNotice(
                      `${t.importDone}：+${result.added}` +
                      (result.skipped.length ? ` · ${t.importSkipped} ${result.skipped.join("、")}` : "") +
                      (result.renamed.length ? ` · ${t.importRenamed} ${result.renamed.join("、")}` : "") +
                      `。${t.importRelogin}`,
                    );
                    setError("");
                  } catch (e) { setError(String(e)); }
                }}>{t.importBackup}</button>
            </div>

            <h3>{t.dangerZone}</h3>
            <p className="muted small">{t.clearAllDataHint}</p>
            <div className="row">
              <button className="danger" onClick={() => setShowClearAll(true)}>{t.clearAllData}</button>
            </div>

            <h3>{t.update}</h3>
            <label className="check">
              <input type="checkbox" checked={settings.updateCheck} onChange={(e) => void commitSettings({ updateCheck: e.target.checked })} />
              {t.updateCheck}
            </label>
            <label>{t.updateRepo}
              <input key={settings.updateRepo} defaultValue={settings.updateRepo}
                placeholder={t.updateRepoPlaceholder}
                onBlur={(e) => {
                  const value = e.target.value.trim();
                  if (value === settings.updateRepo) return;
                  if (validateUpdateRepo(value)) { setError(t.errUpdateRepo); return; }
                  setError("");
                  void commitSettings({ updateRepo: value });
                }} />
            </label>
            <p className="muted small">{t.updateHint}</p>
            <p className="muted small">{t.updateCurrent}：v{state.appVersion}</p>
            <div className="row">
              <button className="primary" disabled={updateChecking} onClick={async () => {
                setUpdateChecking(true);
                setUpdateCopied(false);
                try { setUpdateStatus(await api.checkUpdate()); setError(""); }
                catch (e) { setError(String(e)); }
                setUpdateChecking(false);
              }}>{updateChecking ? t.checking : t.checkUpdateBtn}</button>
            </div>
            {updateStatus && (
              <div className="report">
                <div>{updateStatus.message}</div>
                {updateStatus.latestVersion && (
                  <div className="muted small">
                    {t.updateCurrent}：v{updateStatus.currentVersion} · {t.updateLatest}：v{updateStatus.latestVersion}
                  </div>
                )}
                {updateStatus.updateAvailable && updateStatus.releaseUrl && (
                  <>
                    <strong>{t.updateAvailable}</strong>
                    <div className="small break-all">{updateStatus.releaseUrl}</div>
                    <div className="row">
                      <button onClick={async () => {
                        await navigator.clipboard.writeText(updateStatus.releaseUrl as string);
                        setUpdateCopied(true);
                      }}>{updateCopied ? t.copied : t.copyLink}</button>
                    </div>
                  </>
                )}
              </div>
            )}

            <h3>{t.network}</h3>
            <p className="muted">{t.networkHint}</p>
            <button className="primary" disabled={checking} onClick={async () => {
              setChecking(true);
              try { setReport(await api.checkNetwork()); } catch (e) { setError(String(e)); }
              setChecking(false);
            }}>{checking ? t.checking : t.checkNetwork}</button>
            {report && (
              <div className="report">
                {[report.museAi, report.authMuseAi].map((r) => (
                  <div key={r.host}>{r.ok ? "✅" : "❌"} {r.host}
                    {r.status ? ` HTTP ${r.status}` : ""} · {r.elapsedMs}ms
                    {r.error ? ` · ${r.error}` : ""}</div>
                ))}
                <strong>{report.conclusion}</strong>
              </div>
            )}
          </div>
        )}
      </main>
      </div>

      {paletteOpen && (
        <CommandPalette t={t} items={paletteItems}
          onClose={() => setPaletteOpen(false)} onExecute={executePalette} />
      )}
      {quotaFor && (
        <QuotaDialog t={t} account={quotaFor} error={error}
          currentPercent={quotas[quotaFor.id]?.remainingPercent ?? null}
          onCancel={() => setQuotaFor(null)}
          onManual={async (percent, reset, extra) => {
            if (await run(() => api.setQuotaManual(quotaFor.id, percent, reset, extra))) {
              setQuotaFor(null);
            }
          }}
          onPaste={async (text) => {
            if (await run(() => api.importQuotaText(quotaFor.id, text))) setQuotaFor(null);
          }} />
      )}
      {skillFor && (
        <Dialog label={`${t.skillFill}：${skillFor.name}`} error={error}
          onClose={() => setSkillFor(null)}>
          <h3>{t.skillFill}：{skillFor.name}</h3>
          <p className="muted small">{t.skillHint}</p>
          <div className="muted small">{t.skillBuiltin}</div>
          {settings.skills.map((skill, i) => (
            <button key={i} className="skill-item" onClick={async () => {
              if (await fillSkillText(skillFor, skill)) setSkillFor(null);
            }}>{skill}</button>
          ))}
          <div className="muted small">{t.skillLocalLibrary}</div>
          {importedSkills.map((skill) => {
            const mark = skill.saveMarks.find((m) => m.accountId === skillFor.id);
            const savedHere = skill.boundAccountIds.includes(skillFor.id) && !!mark;
            return (
              <div className="panel" key={skill.id}>
                <strong>{skill.name}</strong>
                {skill.description && <div className="muted small">{skill.description}</div>}
                <div className="muted small">{skillSize(skill)} {t.skillChars}
                  {skillSize(skill) > 20000 ? ` · ${t.skillLongWarn}` : ""}</div>
                <div className="row">
                  {savedHere && (
                    <button className="primary" onClick={() => void fillImportedSkill(skill, "short")}>
                      {t.skillCallShort}
                    </button>
                  )}
                  <button onClick={() => void fillImportedSkill(skill, "full")}>
                    {savedHere ? t.skillCallFull : t.skillFill}
                  </button>
                </div>
              </div>
            );
          })}
          <div className="muted small">{t.mcpLocal}</div>
          {mcpConfigs.map((config) => {
            const mark = config.saveMarks.find((m) => m.accountId === skillFor.id);
            const savedHere = config.boundAccountIds.includes(skillFor.id) && !!mark;
            return (
              <div className="panel" key={config.id}>
                <strong>{config.name}</strong>
                <span className="muted small"> · {config.transport}</span>
                <div className="row">
                  {savedHere && (
                    <button className="primary" onClick={() => void fillMcpConfig(config, "short")}>
                      {t.mcpCallShort}
                    </button>
                  )}
                  <button onClick={() => void fillMcpConfig(config, "full")}>
                    {savedHere ? t.mcpCallFull : t.skillFill}
                  </button>
                </div>
              </div>
            );
          })}
          <div className="row"><button onClick={() => setSkillFor(null)}>{t.cancel}</button></div>
        </Dialog>
      )}
      {(showAdd || editing) && (
        <AccountDialog t={t} initial={editing} groups={groups} error={error}
          onCancel={() => { setShowAdd(false); setEditing(null); }}
          onSubmit={submitAccount} />
      )}
      {skillPreview && (
        <Dialog label={`${t.skillPreview}：${skillPreview.fetched.name}`} error={error}
          className="skill-dialog" onClose={() => { if (!confirmBusy) setSkillPreview(null); }}>
          <h3>{t.skillPreview}：{skillPreview.fetched.name}</h3>
          {skillPreview.fetched.description && <p className="muted small">{skillPreview.fetched.description}</p>}
          <div className="muted small">{t.skillSource}：{skillPreview.fetched.sourceUrl} · {skillPreview.fetched.sourcePath}
            {" · "}{skillPreview.fetched.content.length} {t.skillChars}</div>
          <p className="muted small">{t.skillThirdPartyWarn}</p>
          {skillPreview.overwriteId && <p className="notice">{t.skillDuplicate}</p>}
          <pre className="skill-preview">{skillPreview.fetched.content.split("\n").slice(0, 30).join("\n")}</pre>
          <div className="row">
            <button disabled={confirmBusy} onClick={() => setSkillPreview(null)}>{t.cancel}</button>
            {skillPreview.overwriteId && (
              <button disabled={confirmBusy} onClick={() => void confirmSkillImport(false)}>
                {confirmBusy ? t.importing : t.skillSaveAsNew}
              </button>
            )}
            <button className="primary" disabled={confirmBusy}
              onClick={() => void confirmSkillImport(!!skillPreview.overwriteId)}>
              {confirmBusy ? t.importing
                : skillPreview.overwriteId ? t.skillOverwrite : t.skillConfirmImport}
            </button>
          </div>
        </Dialog>
      )}
      {skillDetail && (
        <Dialog label={skillDetail.skill.name} error={skillDetail.error || error}
          className="skill-dialog" onClose={() => setSkillDetail(null)}>
          <h3>{skillDetail.skill.name}</h3>
          {skillDetail.skill.description && <p className="muted small">{skillDetail.skill.description}</p>}
          <div className="muted small">{t.skillSource}：{skillDetail.skill.sourceUrl} · {skillDetail.skill.sourcePath}
            {" · "}{skillSize(skillDetail.skill)} {t.skillChars}</div>
          {skillDetail.content == null && !skillDetail.error && (
            <p className="muted small">{t.loadingContent}</p>
          )}
          {skillDetail.error && (
            <div className="row">
              <button onClick={() => void openSkillDetail(skillDetail.skill)}>{t.retry}</button>
            </div>
          )}
          {skillDetail.content != null && (
            <>
              <pre className="skill-preview">{skillDetail.expanded
                ? skillDetail.content
                : skillDetail.content.slice(0, 4000)}</pre>
              {skillDetail.content.length > 4000 && (
                <div className="row">
                  <button onClick={() => setSkillDetail((d) => d && { ...d, expanded: !d.expanded })}>
                    {skillDetail.expanded ? t.collapseContent : t.expandContent}
                  </button>
                </div>
              )}
            </>
          )}
          <div className="row"><button onClick={() => setSkillDetail(null)}>{t.cancel}</button></div>
        </Dialog>
      )}
      {mcpPreview && (
        <Dialog label={t.mcpPreview} error={error} className="skill-dialog"
          onClose={() => { if (!confirmBusy) setMcpPreview(null); }}>
          <h3>{t.mcpPreview}</h3>
          <p className="muted small">{t.mcpSecretWarn}</p>
          {mcpPreview.drafts.map((draft, i) => (
            <div key={draft.name}>
              <strong>{draft.name}</strong>
              <span className="muted small"> · {draft.transport}</span>
              <pre className="skill-preview">{mcpPreview.redacted[i]}</pre>
            </div>
          ))}
          <div className="row">
            <button disabled={confirmBusy} onClick={() => setMcpPreview(null)}>{t.cancel}</button>
            <button className="primary" disabled={confirmBusy} onClick={() => void confirmMcpImport()}>
              {confirmBusy ? t.importing : t.mcpConfirmImport}
            </button>
          </div>
        </Dialog>
      )}
      {mcpDetail && (
        <Dialog label={mcpDetail.config.name} error={error} className="skill-dialog"
          onClose={() => setMcpDetail(null)}>
          <h3>{mcpDetail.config.name}</h3>
          <div className="muted small">{mcpDetail.config.transport}
            {mcpDetail.config.sourceUrl ? ` · ${t.skillSource}：${mcpDetail.config.sourceUrl} · ${mcpDetail.config.sourcePath}` : ""}</div>
          {mcpDetail.masked.map(([k, v]) => (
            <div className="muted small" key={k}>{k} = {v}</div>
          ))}
          <pre className="skill-preview">{mcpDetail.redacted}</pre>
          <div className="row"><button onClick={() => setMcpDetail(null)}>{t.cancel}</button></div>
        </Dialog>
      )}
      {deleting && (() => {
        const deletingRunning = runningIds.includes(deleting.id);
        return (
        <Dialog label={`${t.deleteConfirm}：${deleting.name}`} error={error}
          onClose={() => { if (!deletingBusy) setDeleting(null); }}>
          <h3>{t.deleteConfirm}：{deleting.name}</h3>
          {deletingRunning && <p className="muted small">{t.deleteRunningHint}</p>}
          <label className="check">
            <input type="checkbox" checked={deleteProfile} disabled={deletingBusy}
              onChange={(e) => setDeleteProfile(e.target.checked)} />
            {t.deleteProfile}
          </label>
          <div className="row">
            <button disabled={deletingBusy} onClick={() => setDeleting(null)}>{t.cancel}</button>
            <button className="danger-solid" disabled={deletingBusy}
              onClick={async () => {
                if (deletingBusy) return;
                setDeletingBusy(true);
                const ok = await run(() => deletingRunning
                  ? api.closeAndDeleteAccount(deleting.id, deleteProfile)
                  : api.deleteAccount(deleting.id, deleteProfile));
                setDeletingBusy(false);
                // On failure keep the dialog open; the backend error
                // renders inside the dialog and the record is untouched.
                if (ok) setDeleting(null);
              }}>
              {deletingBusy ? t.deletingBusy : deletingRunning ? t.closeAndDelete : t.remove}
            </button>
          </div>
        </Dialog>
        );
      })()}
      {showClearAll && (
        <Dialog label={t.clearAllDataConfirmTitle} error={error}
          onClose={() => { if (!clearingBusy) setShowClearAll(false); }}>
          <h3>{t.clearAllDataConfirmTitle}</h3>
          <p className="muted small">{t.clearAllDataConfirmBody}</p>
          <div className="row">
            <button disabled={clearingBusy} onClick={() => setShowClearAll(false)}>{t.cancel}</button>
            <button className="danger-solid" disabled={clearingBusy}
              onClick={async () => {
                if (clearingBusy) return;
                setClearingBusy(true);
                const ok = await run(() => api.clearAllData());
                setClearingBusy(false);
                if (ok) { setShowClearAll(false); setPage("dashboard"); }
              }}>
              {clearingBusy ? t.clearingAllData : t.clearAllDataConfirmBtn}
            </button>
          </div>
        </Dialog>
      )}
    </div>
  );
}

/**
 * Modal dialog shell: role=dialog + aria-modal, focus moves in on
 * open and is restored on close, Tab is trapped inside, and the
 * current error renders inside the dialog (role=alert) so failures
 * are visible above the overlay instead of behind it. Esc is handled
 * by the topmost-overlay effect in App.
 */
function Dialog({ label, error, className, onClose, children }: {
  label: string;
  error?: string;
  className?: string;
  onClose: () => void;
  children: React.ReactNode;
}) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const previouslyFocused = document.activeElement as HTMLElement | null;
    const el = ref.current;
    const first = el?.querySelector<HTMLElement>(
      "[data-autofocus], input:not([type=hidden]), textarea, select, button",
    );
    (first ?? el)?.focus();
    return () => { previouslyFocused?.focus?.(); };
  }, []);
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== "Tab" || !ref.current) return;
    const focusables = [...ref.current.querySelectorAll<HTMLElement>(
      "button:not(:disabled), input:not(:disabled), textarea:not(:disabled), select:not(:disabled), [tabindex]:not([tabindex='-1'])",
    )].filter((el) => el.offsetParent !== null || el === document.activeElement);
    if (focusables.length === 0) return;
    const first = focusables[0];
    const last = focusables[focusables.length - 1];
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault(); last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault(); first.focus();
    }
  };
  return (
    <div className="overlay" onClick={(e) => { if (e.target === e.currentTarget) onClose(); }}>
      <div ref={ref} className={className ? `dialog ${className}` : "dialog"}
        role="dialog" aria-modal="true" aria-label={label} tabIndex={-1}
        onKeyDown={onKeyDown}>
        {error && <div className="error dialog-error" role="alert">{error}</div>}
        {children}
      </div>
    </div>
  );
}

function CommandPalette({ t, items, onClose, onExecute }: {
  t: Messages;
  items: PaletteItem[];
  onClose: () => void;
  onExecute: (item: PaletteItem) => void;
}) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const filtered = useMemo(() => filterPaletteItems(items, query), [items, query]);

  useEffect(() => {
    const previouslyFocused = document.activeElement as HTMLElement | null;
    inputRef.current?.focus();
    return () => { previouslyFocused?.focus?.(); };
  }, []);
  useEffect(() => { setSelected(0); }, [query]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key === "Escape") { e.preventDefault(); onClose(); }
    else if (e.key === "ArrowDown") {
      e.preventDefault();
      setSelected((s) => moveSelection(s, 1, filtered.length));
    } else if (e.key === "ArrowUp") {
      e.preventDefault();
      setSelected((s) => moveSelection(s, -1, filtered.length));
    } else if (e.key === "Enter") {
      e.preventDefault();
      const item = filtered[selected];
      if (item) onExecute(item);
    }
  };

  return (
    <div className="overlay palette-overlay" onClick={onClose}>
      <div className="palette" role="dialog" aria-modal="true" aria-label={t.palettePlaceholder}
        onClick={(e) => e.stopPropagation()}>
        <input ref={inputRef} value={query} placeholder={t.palettePlaceholder}
          onChange={(e) => setQuery(e.target.value)} onKeyDown={onKeyDown} />
        <div className="palette-list">
          {filtered.length === 0 && <div className="muted palette-empty">{t.paletteEmpty}</div>}
          {filtered.map((item, i) => (
            <button key={item.id}
              className={i === selected ? "palette-item sel" : "palette-item"}
              onMouseEnter={() => setSelected(i)}
              onClick={() => onExecute(item)}>
              <span>{item.title}</span>
              {item.subtitle && <span className="muted small">{item.subtitle}</span>}
            </button>
          ))}
        </div>
        <div className="muted small palette-hint">{t.paletteHint}</div>
      </div>
    </div>
  );
}

function AccountDialog({ t, initial, groups, error, onCancel, onSubmit }: {
  t: Messages;
  initial: Account | null;
  groups: string[];
  error?: string;
  onCancel: () => void;
  onSubmit: (input: AccountInput) => void;
}) {
  const [name, setName] = useState(initial?.name ?? "");
  const [note, setNote] = useState(initial?.note ?? "");
  const [color, setColor] = useState(initial?.color ?? ACCOUNT_COLORS[0]);
  const [group, setGroup] = useState(initial?.group ?? "");
  const [tags, setTags] = useState((initial?.tags ?? []).join(", "));
  const [openMode, setOpenMode] = useState<OpenMode>(initial?.openMode ?? "embedded");
  const [proxyUrl, setProxyUrl] = useState(initial?.proxyUrl ?? "");
  return (
    <Dialog label={initial ? t.rename : t.addAccount} error={error} onClose={onCancel}>
      <h3>{initial ? t.rename : t.addAccount}</h3>
      <label>{t.name}<input data-autofocus value={name} onChange={(e) => setName(e.target.value)} /></label>
      <label>{t.note}<input value={note} onChange={(e) => setNote(e.target.value)} /></label>
      <label>{t.group}
        <input value={group} placeholder={t.groupPlaceholder} list="mm-groups"
          onChange={(e) => setGroup(e.target.value)} />
        <datalist id="mm-groups">
          {groups.map((g) => <option key={g} value={g} />)}
        </datalist>
      </label>
      <label>{t.tags}
        <input value={tags} placeholder={t.tagsPlaceholder}
          onChange={(e) => setTags(e.target.value)} />
      </label>
      <label>{t.openMode}
        <select value={openMode} onChange={(e) => setOpenMode(e.target.value as OpenMode)}>
          <option value="embedded">{t.modeEmbedded}</option>
          <option value="external">{t.modeExternal}</option>
        </select>
      </label>
      {openMode === "external" && <p className="muted small">{t.externalHint}</p>}
      <details className="advanced" open={hasProxy(proxyUrl)}>
        <summary>{t.proxyAdvanced}</summary>
        <label>{t.proxyUrl}
          <input value={proxyUrl} placeholder={t.proxyPlaceholder} autoComplete="off"
            spellCheck={false} onChange={(e) => setProxyUrl(e.target.value)} />
        </label>
        <p className="proxy-warning small">{t.proxyWarning}</p>
      </details>
      <label>{t.color}
        <span className="row">{ACCOUNT_COLORS.map((c) => (
          <button key={c} className={c === color ? "swatch sel" : "swatch"} style={{ background: c }}
            onClick={() => setColor(c)} aria-label={c} />
        ))}</span>
      </label>
      <div className="row">
        <button onClick={onCancel}>{t.cancel}</button>
        <button className="primary" onClick={() => onSubmit({
          name, note, color, group: group.trim(), tags: parseTags(tags), openMode, proxyUrl,
        })}>
          {initial ? t.save : t.create}
        </button>
      </div>
    </Dialog>
  );
}

function QuotaDialog({ t, account, error, currentPercent, onCancel, onManual, onPaste }: {
  t: Messages;
  account: Account;
  error?: string;
  /** Known remaining percent; reset/extra-only edits must not wipe it. */
  currentPercent: number | null;
  onCancel: () => void;
  onManual: (percent: number | null, reset: string | null, extra: string | null) => void;
  onPaste: (text: string) => void;
}) {
  const [percent, setPercent] = useState("");
  const [reset, setReset] = useState("");
  const [extra, setExtra] = useState("");
  const [paste, setPaste] = useState("");
  const [validation, setValidation] = useState("");
  const submitManual = () => {
    const hasPercent = percent.trim() !== "";
    const hasOther = reset.trim() !== "" || extra.trim() !== "";
    if (!hasPercent && !hasOther) { setValidation(t.manualQuotaEmpty); return; }
    if (!hasPercent) {
      // Reset/extra-only: submitting a null percent would wipe the
      // known value, so require the percent too (placeholder shows
      // the current one).
      setValidation(t.manualQuotaNeedPercent);
      return;
    }
    const value = Number(percent);
    if (value == null || !Number.isFinite(value) || value < 0 || value > 100) {
      setValidation(t.quotaPercentInvalid);
      return;
    }
    setValidation("");
    onManual(value, reset.trim() || null, extra.trim() || null);
  };
  return (
    <Dialog label={`${t.manualQuota}：${account.name}`} error={validation || error} onClose={onCancel}>
      <h3>{t.manualQuota}：{account.name}</h3>
      <label>{t.quotaRemaining} (%)
        <input data-autofocus type="number" min={0} max={100} value={percent}
          placeholder={currentPercent != null ? String(Math.round(currentPercent)) : undefined}
          onChange={(e) => setPercent(e.target.value)} />
      </label>
      <label>{t.quotaReset}
        <input value={reset} onChange={(e) => setReset(e.target.value)} />
      </label>
      <label>{t.quotaExtra}
        <input value={extra} onChange={(e) => setExtra(e.target.value)} />
      </label>
      <div className="row">
        <button onClick={onCancel}>{t.cancel}</button>
        <button className="primary" onClick={submitManual}>{t.save}</button>
      </div>
      <label>{t.pasteQuota}
        <textarea rows={4} value={paste} onChange={(e) => setPaste(e.target.value)} />
      </label>
      <div className="row">
        <button className="primary" disabled={!paste.trim()}
          title={!paste.trim() ? t.pasteQuotaDisabled : undefined}
          onClick={() => onPaste(paste)}>{t.save}</button>
      </div>
    </Dialog>
  );
}
