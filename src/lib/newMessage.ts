/**
 * New-message reminders (v0.12.3), frontend side.
 *
 * The Rust host decides when a reminder fires (unread count increase
 * on a background account, debounced) and emits a `new-message`
 * event carrying only account id/name + unread count. Message
 * content is never read, stored, or shown. This module keeps the
 * in-app banner list (one entry per account, latest count wins)
 * and the optional reminder sound.
 */
export interface NewMessageAlert {
  accountId: string;
  accountName: string;
  count: number;
}

/** Add/replace the banner for an account; newest first. */
export function upsertAlert(
  alerts: NewMessageAlert[],
  alert: NewMessageAlert,
): NewMessageAlert[] {
  return [alert, ...alerts.filter((a) => a.accountId !== alert.accountId)];
}

export function dismissAlert(
  alerts: NewMessageAlert[],
  accountId: string,
): NewMessageAlert[] {
  return alerts.filter((a) => a.accountId !== accountId);
}

/**
 * Banner text. A badge-only unread signal reports count 1 (= at
 * least one), so only counts above 1 are stated as a number.
 */
export function alertText(
  alert: NewMessageAlert,
  tpl: { one: string; many: string },
): string {
  return alert.count > 1
    ? tpl.many.replace("{name}", alert.accountName).replace("{n}", String(alert.count))
    : tpl.one.replace("{name}", alert.accountName);
}

/** Short two-tone beep via WebAudio; no audio asset needed. */
export function playReminderSound(): void {
  try {
    const Ctx = window.AudioContext
      ?? (window as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!Ctx) return;
    const ctx = new Ctx();
    const beep = (freq: number, start: number) => {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.frequency.value = freq;
      osc.type = "sine";
      gain.gain.setValueAtTime(0.12, ctx.currentTime + start);
      gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + start + 0.18);
      osc.connect(gain).connect(ctx.destination);
      osc.start(ctx.currentTime + start);
      osc.stop(ctx.currentTime + start + 0.2);
    };
    beep(880, 0);
    beep(1318, 0.16);
    window.setTimeout(() => void ctx.close().catch(() => {}), 600);
  } catch {
    /* sound is best-effort */
  }
}
