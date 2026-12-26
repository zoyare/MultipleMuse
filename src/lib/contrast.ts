/** Avatar text contrast: pick near-black or white by the background
 * color's relative luminance (WCAG), whichever contrasts more.
 * Light account colors (amber, sky) get dark text instead of the
 * unreadable white-on-light they had before. */

function parseHex(color: string): [number, number, number] | null {
  const m = color.trim().match(/^#([0-9a-f]{3}|[0-9a-f]{6})$/i);
  if (!m) return null;
  const hex = m[1].length === 3
    ? m[1].split("").map((c) => c + c).join("")
    : m[1];
  return [
    parseInt(hex.slice(0, 2), 16),
    parseInt(hex.slice(2, 4), 16),
    parseInt(hex.slice(4, 6), 16),
  ];
}

export function relativeLuminance(color: string): number {
  const rgb = parseHex(color);
  if (!rgb) return 0;
  const [r, g, b] = rgb.map((v) => {
    const c = v / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

/** "#ffffff" or "#171a26", whichever has the higher contrast ratio. */
export function readableTextColor(background: string): string {
  const lum = relativeLuminance(background);
  const vsWhite = 1.05 / (lum + 0.05);
  const vsDark = (lum + 0.05) / (relativeLuminance("#171a26") + 0.05);
  return vsDark >= vsWhite ? "#171a26" : "#ffffff";
}
