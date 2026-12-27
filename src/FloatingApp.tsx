import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api, revealWindowAfterPaint } from "./lib/api";
import { messages, type Lang } from "./lib/i18n";
import type { AppState } from "./lib/types";
import { clampPercent, formatPercent } from "./lib/quota";
import { createStateGate } from "./lib/stateSync";
import { readableTextColor } from "./lib/contrast";
import { floatingLowest, floatingRows } from "./lib/floating";
import { resolveTheme } from "./lib/stage8";

/**
 * Floating quota mini window (stage 4, P2-1). Same frontend entry as the
 * main window; main.tsx renders this when the Tauri window label is
 * "floating". The window itself is frameless/always-on-top (created by
 * the Rust side), so this view provides the drag region and close button.
 * Data comes from get_state + state-changed events, exactly like the main
 * window — no separate polling, no fabricated values.
 */
export default function FloatingApp() {
  const [state, setState] = useState<AppState | null>(null);
  const [error, setError] = useState("");

  const stateGate = useRef(createStateGate());
  const applyState = useCallback((next: AppState) => {
    if (stateGate.current.accept(next)) setState(next);
  }, []);
  const refresh = useCallback(async () => {
    try { setError(""); applyState(await api.getState()); }
    catch (e) { setError(String(e)); }
  }, [applyState]);

  useEffect(() => { void refresh(); }, [refresh]);
  // v0.12.1: created hidden; reveal after first real paint.
  const floatingReady = state !== null || error !== "";
  useEffect(() => {
    if (floatingReady) revealWindowAfterPaint();
  }, [floatingReady]);
  useEffect(() => {
    const un = listen<AppState>("state-changed", (e) => applyState(e.payload));
    return () => { void un.then((f) => f()); };
  }, [applyState]);
  useEffect(() => {
    const setting = state?.settings.theme ?? "light";
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const apply = () => {
      document.documentElement.dataset.theme = resolveTheme(setting, mq.matches);
    };
    apply();
    mq.addEventListener("change", apply);
    return () => mq.removeEventListener("change", apply);
  }, [state?.settings.theme]);

  const lang: Lang = state?.settings.language ?? "zh";
  const t = messages[lang];
  const rows = state ? floatingRows(state.accounts, state.quotas, state.runningIds, state.currentAccountId) : [];
  const lowest = floatingLowest(rows);

  const quotaReason = (id: string): string => {
    if (!state?.runningIds.includes(id)) return t.quotaReasonNotOpened;
    const [reason, at] = (state.quotaStatus[id] ?? "").split("@");
    const base = reason === "not-logged-in" ? t.quotaReasonNotLoggedIn
      : reason === "no-percent-on-page" ? t.quotaReasonNoPercent
      : reason === "hidden" ? t.quotaReasonHidden
      : reason === "scan-error" ? t.quotaReasonScanError
      : reason === "api-no-hit" ? t.quotaReasonApiNoHit
      : reason === "no-complete-statement" ? t.quotaReasonNoComplete
      : reason === "suspect" ? t.quotaReasonSuspect
      : reason === "refreshing" ? t.refreshingQuota
      : reason === "ok" ? t.quotaRefreshOk
      : t.quotaUnknown;
    return at ? `${base}（${new Date(Number(at)).toLocaleTimeString()}）` : base;
  };
  const open = async (id: string) => {
    try { setError(""); applyState(await api.openAccount(id)); }
    catch (e) { setError(String(e)); }
  };
  const avatarStyle = (color: string) => ({ background: color, color: readableTextColor(color) });
  const remainingLabel = (percent: number) =>
    lang === "zh" ? `${t.quotaRemainingShort} ${formatPercent(percent)}`
      : `${formatPercent(percent)} ${t.quotaRemainingShort}`;

  const collapsed = state?.settings.floatingCollapsed ?? false;
  const opacity = state?.settings.floatingOpacity ?? 1;
  const unreadIds = state?.unreadIds ?? [];
  const current = rows.find((r) => r.isCurrent) ?? rows[0];
  if (collapsed) {
    return (
      <div className="floating floating-collapsed" style={{ opacity }}>
        <span className="floating-drag floating-collapsed-drag" data-tauri-drag-region>
          {current ? (
            <>
              <span className="floating-avatar" style={avatarStyle(current.account.color)}>
                {current.account.name.slice(0, 1).toUpperCase()}
              </span>
              <strong>{current.account.name}</strong>
              {unreadIds.length > 0 && <span className="unread-dot" title={t.unread} />}
              <span className={`quota-num ${current.level}`}>
                {current.percent != null ? remainingLabel(current.percent) : "—"}
              </span>
            </>
          ) : <strong>MultipleMuse</strong>}
        </span>
        {error && <span className="floating-collapsed-error" role="alert" title={error}>⚠ {error}</span>}
        <button className="floating-expand" title={t.floatingExpand} aria-label={t.floatingExpand}
          onClick={() => void api.setFloatingCollapsed(false).then(applyState).catch((e) => setError(String(e)))}>
          {t.floatingExpandBtn} ▸
        </button>
      </div>
    );
  }
  return (
    <div className="floating" style={{ opacity }}>
      <div className="floating-head">
        <strong className="floating-drag" data-tauri-drag-region>MultipleMuse · {t.floatingTitle}</strong>
        <button className="floating-collapse-btn" aria-label={t.floatingCollapse} title={t.floatingCollapse}
          onClick={() => void api.setFloatingCollapsed(true).then(applyState).catch((e) => setError(String(e)))}>
          {t.floatingCollapse} –
        </button>
        <button className="floating-close" aria-label={t.closeWindow}
          onClick={() => void api.setFloatingWindow(false).catch((e) => setError(String(e)))}>
          ×
        </button>
      </div>
      {error && (
        <div className="error floating-error" role="alert">
          {error}
          {!state && <button onClick={() => void refresh()}>{t.retry}</button>}
        </div>
      )}
      {!state ? (
        <div className="muted small floating-empty">MultipleMuse…</div>
      ) : rows.length === 0 ? (
        <div className="muted small floating-empty">{t.floatingEmpty}</div>
      ) : (
        <div className="floating-list">
          {rows.map((row) => (
            <button key={row.account.id}
              className={`floating-row${row.isLowest ? " lowest" : ""}${row.isCurrent ? " current" : ""}`}
              onClick={() => void open(row.account.id)}
              title={row.running ? t.focus : t.open}>
              <span className="floating-avatar" style={avatarStyle(row.account.color)}>
                {row.account.name.slice(0, 1).toUpperCase()}
              </span>
              <span className="floating-main">
                <span className="floating-name">
                  {row.account.name}
                  {row.running && <span className="floating-dot" aria-label={t.running} />}
                  {unreadIds.includes(row.account.id) && (
                    <span className="unread-badge" title={t.unread} aria-label={t.unread}>
                      {(state.unreadCounts?.[row.account.id] ?? 1) > 1 ? state.unreadCounts?.[row.account.id] : ""}
                    </span>
                  )}
                  {row.isCurrent && <span className="badge current-badge">{t.floatingCurrent}</span>}
                  {row.isLowest && <span className="badge low-badge">{t.lowestQuota}</span>}
                </span>
                {row.percent != null ? (
                  <span className="bar floating-bar">
                    <span className={`fill ${row.level}`} style={{ width: `${clampPercent(row.percent)}%` }} />
                  </span>
                ) : (
                  <span className="muted small">{quotaReason(row.account.id)}</span>
                )}
              </span>
              <strong className={`quota-num ${row.level}`}>
                {row.percent != null ? remainingLabel(row.percent) : "—"}
              </strong>
            </button>
          ))}
        </div>
      )}
      {state && rows.length > 0 && (
        <div className="floating-actions">
          <button onClick={() => void api.openAll().then(applyState).catch((e) => setError(String(e)))}>{t.openAll}</button>
          <button onClick={() => void api.closeAll().then(applyState).catch((e) => setError(String(e)))}>{t.closeAll}</button>
          <button onClick={() => void api.refreshQuotaAll().then(applyState).catch((e) => setError(String(e)))}>{t.refreshQuota}</button>
        </div>
      )}
      {state && state.downloads.length > 0 && (
        <div className="muted small floating-foot">
          {state.downloads[0].status === "started" ? "⬇" : state.downloads[0].status === "finished" ? "✅" : "❌"}{" "}
          {state.downloads[0].accountName} · {state.downloads[0].fileName}
        </div>
      )}
      {state && lowest && lowest.percent != null && (
        <div className="muted small floating-foot">
          {t.lowestQuota}：{lowest.account.name} {remainingLabel(lowest.percent)}
          {" · "}{t.runningWindows}：{state.runningIds.length}
        </div>
      )}
    </div>
  );
}
