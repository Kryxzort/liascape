import { defineConfig, type Plugin } from "vite";
import react from "@vitejs/plugin-react";
import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";
import { join } from "node:path";

// DEV ONLY (`vite serve`): hand the page the backend's API token (.claude/rules/backend/api.md § Security). The app's shell
// passes it as ?token=, but a shell from before the token (an installed build loading this dev server — the owner's setup,
// 2026-11-11) doesn't, and every request would 401. `/__liascape/token` answers with serve.token (0600, the user's own)
// ONLY to a same-origin request (`Sec-Fetch-Site`, set by the browser — a script can't forge it): another site's fetch is
// "cross-site" → 403. The page asks it synchronously before the app module runs (index.html, injected here) unless the URL
// already brought one. Never part of a build. (A local process can forge headers — but it's this user's dev server.)
function devApiToken(): Plugin {
  const file = () => join(process.env.XDG_CONFIG_HOME || join(homedir(), ".config"), "liascape", "serve.token");
  return {
    name: "liascape-dev-api-token",
    apply: "serve",
    configureServer(server) {
      server.middlewares.use("/__liascape/token", (req, res) => {
        // the marker the installed app's shell looks for (app/shell/vite-detect.js): this is Liascape's dev server, not
        // another project's on the same port. Sent on every answer, the 403 to the shell's own request included.
        res.setHeader("X-Liascape-Vite", "1");
        let t = "";
        try { t = readFileSync(file(), "utf8").trim(); } catch { /* no backend yet */ }
        if (req.headers["sec-fetch-site"] !== "same-origin" || !/^[A-Za-z0-9_-]{16,128}$/.test(t)) { res.statusCode = 403; res.end(); return; }
        res.setHeader("Cache-Control", "no-store");
        res.setHeader("Content-Type", "text/plain");
        res.end(t);
      });
    },
    transformIndexHtml: () => [{ tag: "script", injectTo: "head-prepend",
      children: 'try{if(!new URLSearchParams(location.search).has("token")){var x=new XMLHttpRequest();x.open("GET","/__liascape/token",false);x.send();'
        + 'if(x.status===200&&x.responseText)sessionStorage.setItem("liascape_token",x.responseText)}}catch(e){}' }],
  };
}

// The app logo's two pictures (Night, and Lavender on a light theme: :root.theme-light, src/themeLight.ts) come inline with the
// page as CSS data URLs, so no frame waits on an image request or a decode: the window's opening draws the logo in the page's
// first frame (index.html #intro), before any of the app's code, and the hand-over's tiles (.intro-card-logo,
// components/Intro.tsx) and every logo in the app (.app-logo, components/Logo.tsx) draw the same picture, each rule naming
// them all so the page carries each picture once. Read from public/ (app/icon/generate.py writes them) on every build and dev
// request. Guard: probe-intro intro:firstFrame, --probe probe-logo.js logo:theme
function introLogos(): Plugin {
  const pic = (f: string) => {
    const svg = readFileSync(fileURLToPath(new URL(`./public/${f}`, import.meta.url)), "utf8").trim();
    return `url("data:image/svg+xml,${svg.replace(/[%#<>"\n]/g, encodeURIComponent)}")`;
  };
  return {
    name: "liascape-intro-logos",
    transformIndexHtml: () => [{ tag: "style", injectTo: "head",
      children: `.intro-img,.intro-card-logo,.app-logo{background-image:${pic("favicon.svg")}}`
        + `:root.theme-light :is(.intro-img,.intro-card-logo,.app-logo){background-image:${pic("logo-lavender.svg")}}` }],
  };
}

// The version Settings' About shows: app/ui/package.json's (the one the flake packages too), and the commit it was built
// from where the build has a git checkout (install.sh, the AUR package, the dev server; the flake's source has none).
// Guard: --probe probe-logo.js logo:about
function appVersion(): string {
  const pkg = JSON.parse(readFileSync(fileURLToPath(new URL("./package.json", import.meta.url)), "utf8")) as { version: string };
  let commit = "";
  try {
    commit = execFileSync("git", ["rev-parse", "--short=7", "HEAD"], { cwd: fileURLToPath(new URL(".", import.meta.url)),
      encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim();
  } catch { /* no git, or not a checkout */ }
  return /^[0-9a-f]{7,}$/.test(commit) ? `${pkg.version} (${commit})` : pkg.version;
}

export default defineConfig({
  base: "./",
  plugins: [react(), devApiToken(), introLogos()],
  define: { __LIASCAPE_VERSION__: JSON.stringify(appVersion()) },
  // dev HMR server (systemd liascape-vite). strictPort so Electron's auto-detect URL is stable.
  server: { port: 5173, strictPort: true },
  build: {
    // PERF: split the stable, rarely-changing vendor libs into their own chunks. Electron's V8 code
    // cache is per-file, so a stable vendor chunk stays compiled across launches (only the app chunk
    // recompiles when our code changes) → faster repeat startup. framer-motion is the heaviest dep.
    rollupOptions: {
      output: {
        manualChunks(id: string) {
          if (!id.includes("node_modules")) return;
          if (/node_modules\/(react|react-dom|scheduler)\//.test(id)) return "react";
          if (id.includes("framer-motion") || id.includes("motion-dom") || id.includes("motion-utils")) return "motion";
          if (id.includes("@dnd-kit")) return "dnd";
        },
      },
    },
  },
});
