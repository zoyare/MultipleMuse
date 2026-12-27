/** Stage 12 overlay vs embedded-pane visibility rules.
 *
 * Root cause of the "click + and the app freezes" bug: the embedded
 * account pane is a native child webview, which always composites
 * above the main window's HTML. Modal dialogs (add/rename/delete
 * account, manual quota, skill fill, command palette) render in that
 * HTML, so the pane covered the dialog while the dialog's overlay
 * blocked the shell — the app looked hung.
 *
 * Rule: while any overlay is open, the embedded pane is hidden
 * (kept alive — no reload, login/page state preserved) and restored
 * when the last overlay closes, on every close path (Esc, overlay
 * click, cancel, submit), because visibility is derived from state
 * rather than toggled by event handlers.
 */

export interface OverlayFlags {
  addAccount: boolean;
  editAccount: boolean;
  deleteAccount: boolean;
  manualQuota: boolean;
  skillFill: boolean;
  commandPalette: boolean;
  skillImport?: boolean;
  clearAllData?: boolean;
}

export function anyOverlayOpen(flags: OverlayFlags): boolean {
  return (
    flags.addAccount ||
    flags.editAccount ||
    flags.deleteAccount ||
    flags.manualQuota ||
    flags.skillFill ||
    flags.commandPalette ||
    !!flags.skillImport ||
    !!flags.clearAllData
  );
}

/** The embedded pane is visible only on the account page with no
 * overlay open. Nested overlays keep it hidden until all close;
 * switching accounts/views while an overlay is open cannot strand
 * it hidden, because closing the overlay re-derives visibility. */
export function embeddedPaneVisible(page: string, flags: OverlayFlags): boolean {
  return page === "account" && !anyOverlayOpen(flags);
}
