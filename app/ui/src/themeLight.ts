// Whether a theme is light: its page ground's relative luminance over 0.4. The one place the logo's picture is picked by
// theme (Lavender on a light theme, Night, the installed icon's, on a dark one): the store sets `:root.theme-light` from it
// on every theme it applies, and every logo (components/Logo.tsx, the window's opening) reads that class. index.html's
// first-frame script computes the same before any of this code loads. Guard: --probe probe-logo.js logo:theme
export function isLightBg(hex: string): boolean {
  const m = /^#?([0-9a-f]{6})$/i.exec(hex);
  if (!m) return false;
  const n = parseInt(m[1], 16);
  const lin = (c: number) => { c /= 255; return c <= 0.04045 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4); };
  return 0.2126 * lin(n >> 16) + 0.7152 * lin((n >> 8) & 255) + 0.0722 * lin(n & 255) > 0.4;
}
