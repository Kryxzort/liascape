// The app logo where a logo belongs: the top bar's left end (small), the Library's welcome (larger) and Settings' About.
// The picture is the installed icon's own SVG (app/icon/generate.py), never a redraw: inline with the page as a CSS data URL
// (app/ui/vite.config.ts introLogos: nothing to fetch or decode late, so nothing shifts when it lands), Night on a dark theme
// and Lavender on a light one through `:root.theme-light` (src/themeLight.ts, the one place that picks). A vector picture in
// a box of whole pixels stays sharp at every scale; its halo is the theme's accent, none under no-glow (index.css § the app
// logo). Guard: --probe probe-logo.js (every cell)
export function Logo({ where }: { where: "topbar" | "welcome" | "about" }) {
  return <span className={`app-logo app-logo-${where}`} role="img" aria-label="Liascape" data-logo={where} />;
}
