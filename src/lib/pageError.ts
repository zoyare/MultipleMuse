/**
 * muse.ai error-page classification (v0.12.3), mirrored by the
 * injected script in src-tauri/src/inject.rs (same thresholds and
 * phrases; regression tests pin both sides).
 *
 * Conservative by design: the site's error page is a near-empty
 * document — a red "!" , one short line （出错了 / Something went
 * wrong), a settings gear, and NO chat composer. A normal chat
 * where the user or assistant merely says 「出错了」 always has a
 * composer, far more elements and far more text, so it can never
 * classify as an error page. Only page *state* is judged; chat
 * content is neither read beyond this bounded shape check nor
 * stored anywhere.
 */

export interface PageShape {
  /** Visible body text, whitespace-collapsed (caller caps length). */
  text: string;
  /** Total element count in body. */
  elementCount: number;
  /** textarea / contenteditable chat composer present. */
  hasComposer: boolean;
  /** Any input (login form etc.) present. */
  hasInput: boolean;
}

export type PageKind = "error" | "ok" | "unknown";

/** Error page copy is one short line; anything longer is content. */
export const ERROR_TEXT_MAX = 200;
/** Error page DOM is tiny (icon + line + gear). */
export const ERROR_ELEMENTS_MAX = 60;
export const ERROR_PHRASE = /出错了|something went wrong|an error occurred/i;

export function classifyPage(shape: PageShape): PageKind {
  // A composer or login input means the app shell rendered.
  if (shape.hasComposer || shape.hasInput) return "ok";
  const text = shape.text.replace(/\s+/g, " ").trim();
  if (
    text.length > 0 &&
    text.length <= ERROR_TEXT_MAX &&
    shape.elementCount <= ERROR_ELEMENTS_MAX &&
    ERROR_PHRASE.test(text)
  ) {
    return "error";
  }
  // Substantial rendered content without an error phrase is a
  // working page (e.g. a settings/usage view without a composer).
  if (shape.elementCount > ERROR_ELEMENTS_MAX || text.length > ERROR_TEXT_MAX) {
    return ERROR_PHRASE.test(text) && shape.elementCount <= ERROR_ELEMENTS_MAX
      ? "error"
      : "ok";
  }
  return "unknown";
}

/** Backoff schedule shared with the Rust host (page_error.rs). */
export const RETRY_BACKOFF_SECS = [3, 8, 20] as const;
export const MAX_RETRIES = RETRY_BACKOFF_SECS.length;
