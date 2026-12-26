/**
 * Per-account proxy validation (stage 4, P2-2).
 *
 * Empty string = proxy off: the account window inherits the Windows system
 * proxy / TUN and no browser proxy argument is passed at all (design §5.2).
 * A non-empty value must be exactly `scheme://[user[:pass]@]host:port`
 * with scheme http / https / socks5. The Rust side (proxy_guard.rs)
 * re-validates with the same rules before anything is passed to a browser,
 * so a hand-edited accounts.json cannot smuggle extra browser arguments:
 * whitespace, quotes and `--`-style argument injection are rejected.
 */

/** Returns null when valid (including empty = off), else an error code. */
export function validateProxyUrl(input: string): "invalid" | null {
  const value = input.trim();
  if (!value) return null;
  if (value.startsWith("--")) return "invalid";
  // No whitespace/control anywhere inside, no quotes/backslash: the value
  // ends up inside a single --proxy-server=<url> browser argument.
  if (/[\s'"`\\]/.test(value)) return "invalid";
  for (const ch of value) {
    if (ch.charCodeAt(0) < 0x20 || ch.charCodeAt(0) === 0x7f) return "invalid";
  }

  const schemeEnd = value.indexOf("://");
  if (schemeEnd <= 0) return "invalid";
  const scheme = value.slice(0, schemeEnd).toLowerCase();
  if (scheme !== "http" && scheme !== "https" && scheme !== "socks5") return "invalid";

  let authority = value.slice(schemeEnd + 3);
  if (authority.endsWith("/")) authority = authority.slice(0, -1);
  if (!authority || /[/?#]/.test(authority)) return "invalid";

  // Optional userinfo: user[:pass]@
  const at = authority.lastIndexOf("@");
  let hostPort = authority;
  if (at >= 0) {
    const userinfo = authority.slice(0, at);
    hostPort = authority.slice(at + 1);
    if (!userinfo || userinfo.includes("@") || userinfo.startsWith("-")) return "invalid";
    const user = userinfo.split(":")[0];
    if (!user) return "invalid";
  }
  if (!hostPort) return "invalid";

  let host: string;
  let portText: string;
  if (hostPort.startsWith("[")) {
    // IPv6 literal: [::1]:8080
    const close = hostPort.indexOf("]");
    if (close <= 1 || hostPort[close + 1] !== ":") return "invalid";
    host = hostPort.slice(1, close);
    if (!/^[0-9a-fA-F:.]+$/.test(host)) return "invalid";
    portText = hostPort.slice(close + 2);
  } else {
    const colon = hostPort.lastIndexOf(":");
    if (colon <= 0) return "invalid";
    host = hostPort.slice(0, colon);
    portText = hostPort.slice(colon + 1);
    if (!/^[A-Za-z0-9._-]+$/.test(host)) return "invalid";
    if (host.startsWith(".") || host.endsWith(".") || host.startsWith("-")) return "invalid";
  }
  if (!/^\d+$/.test(portText)) return "invalid";
  const port = Number(portText);
  if (port < 1 || port > 65535) return "invalid";
  return null;
}

/** True when the account has a per-account proxy configured (non-empty). */
export function hasProxy(proxyUrl: string | undefined): boolean {
  return !!proxyUrl && proxyUrl.trim() !== "";
}
