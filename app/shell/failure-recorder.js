// What a failed probe cell leaves behind, so the failure can be read without rerunning it (a matrix cell takes a minute
// and some fail only under load). A recorder keeps, in memory, the cell's last ~20 actions (page evaluations, input
// events, backend and player calls, waits, with when each began and how long it took), its console output and the
// network requests that failed since it began. Nothing is written while a cell passes; `save()` writes, for a failed one,
// beside the cell's log (`<LIASCAPE_OUT>/failures/<slug>/`):
//   actions.json   the last actions: { t: ms since the cell began, ms: how long, kind, what, err? }, oldest first
//   console.log    the page's console, one line per message, `+<ms> [level] text`
//   network.json   requests that errored or answered >= 400 since the cell began
//   screen.png     the window as the cell left it
//   dom.html       the page's document as the cell left it
//   summary.json   the cell's name and the reasons it failed
// Used by the probes' cell runners (probe-matrix.js's runCell loop, the `cell(name, fn)` of the others); the one-shot CDP
// clients (cdp.js, drive.js) run no cells. Guard: scripts/test-failure-recorder.sh
const fs = require("fs");
const path = require("path");

// the API token rides in page addresses (`?token=`); a saved file is read by anyone, so it never keeps one
// (also in the DOM, where `&` is `&amp;`)
const redact = (s) => String(s).replace(/\b(token=)[^&"'\s)<;]+/g, "$1REDACTED");
const clip = (s, n) => { s = redact(s); return s.length > n ? s.slice(0, n) + "…" : s; };
// the wrapper probes put around a page evaluation (`(async () => { const m = window.__mx; …`) says nothing about it
const bare = (code) => String(code).replace(/^\(async \(\) => \{ const m = window\.__\w+; /, "");
const slug = (name) => name.replace(/[^A-Za-z0-9._-]+/g, "_").replace(/^_+|_+$/g, "").slice(0, 120) || "cell";

function create({ out, max = 20, now = Date.now } = {}) {
  // app/shell/list-cells.js runs a probe against stubs to list its cells (cell-list.js): nothing is recorded or written then
  if (globalThis.__liascapeCellNames) {
    const no = () => {}, same = (kind, f) => f;
    return { fn: same, group: same, wrap: no, attach: no, noteHttp: no, begin: no, end: no, capture: async () => {}, save: async () => null, dir: null, slug };
  }
  const dir = path.join(out, "failures");
  let name = null, t0 = now(), ring = [], konsole = [], failed = [], shot = null, dom = null, mute = 0;
  let wc = null, ownHttp = false, rawEval = null;

  const push = (e) => { ring.push(e); if (ring.length > max) ring.shift(); };
  const record = (kind, what, began, err) => { if (mute) return; push({ t: began - t0, ms: now() - began, kind, what: clip(what, 300), ...(err ? { err: clip(err.message || err, 200) } : {}) }); };

  // A timed wrapper: `kind` and `describe(...args)` name the call in actions.json. Sync results are recorded at once, a
  // promise when it settles; a rejection is recorded and passed on unchanged.
  function fn(kind, f, describe = (...a) => a.map(String).join(" ")) {
    return function (...args) {
      const began = now(); let r;
      try { r = f.apply(this, args); } catch (e) { record(kind, describe(...args), began, e); throw e; }
      if (r && typeof r.then === "function") return r.then((v) => { record(kind, describe(...args), began); return v; }, (e) => { record(kind, describe(...args), began, e); throw e; });
      record(kind, describe(...args), began); return r;
    };
  }
  // a wait polls: the polls inside it are one action, the wait
  function group(kind, f, describe) {
    const g = fn(kind, async function (...args) { mute++; try { return await f.apply(this, args); } finally { mute--; } }, describe);
    return g;
  }
  const wrap = (obj, key, kind, describe) => { obj[key] = fn(kind, obj[key], describe).bind(obj); };

  function noteHttp(d) {
    if (!name) return;
    const status = d.statusCode ?? d.status;
    if (d.error || status >= 400) failed.push({ t: now() - t0, method: d.method, url: redact(d.url), status: status ?? null, error: d.error ?? null });
  }
  function onConsole(...a) {
    if (!name) return;
    const e = a[0] && typeof a[0] === "object" && "message" in a[0] ? a[0] : { level: a[1], message: a[2] };
    if (konsole.length < 2000) konsole.push(`+${now() - t0} [${e.level}] ${clip(e.message, 1000)}`);
  }
  let regSession = null;
  function registerErrors() {
    // one listener per event per session, and a cell that sets its own replaces this one for its run; a cell begins with it back
    try { regSession.webRequest.onErrorOccurred({ urls: ["<all_urls>"] }, (d) => noteHttp({ ...d, status: null })); } catch { /* none to register on */ }
  }
  // Records `win`'s page evaluations and input events, console and failed requests. `ownHttp: false`: the run keeps its own
  // webRequest.onCompleted (probe-matrix's httpLog) and feeds each response to noteHttp.
  function attach(win, opts = {}) {
    wc = win.webContents; ownHttp = opts.ownHttp !== false;
    rawEval = wc.executeJavaScript.bind(wc);
    wc.executeJavaScript = fn("page", rawEval, (code) => bare(code).replace(/\s+/g, " "));
    wc.sendInputEvent = fn("input", wc.sendInputEvent.bind(wc), (ev) => JSON.stringify(ev));
    wc.on("console-message", onConsole);
    regSession = wc.session;
    if (ownHttp) try { regSession.webRequest.onCompleted({ urls: ["<all_urls>"] }, (d) => noteHttp(d)); } catch { /* the run owns it */ }
    registerErrors();
  }

  function begin(cell) { name = cell; t0 = now(); ring = []; konsole = []; failed = []; shot = null; dom = null; mute = 0; if (regSession) registerErrors(); }
  function end() { name = null; shot = dom = null; }

  const within = (p, ms) => Promise.race([p, new Promise((_, rej) => setTimeout(() => rej(new Error("timed out")), ms))]);
  // the window and document as they are now; `save()` takes them if the cell hasn't (a runner that is about to change the
  // page for its own checks takes them first, only once something already failed)
  async function capture() {
    if (!wc) return;
    try { shot = (await within(wc.capturePage(), 5000)).toPNG(); } catch { shot = null; }
    try { dom = await within(rawEval("document.documentElement.outerHTML"), 5000); } catch (e) { dom = `<!-- no DOM: ${e.message} -->`; }
  }
  async function save(reasons = []) {
    if (!name) return null;
    if (!shot && !dom) await capture();
    const d = path.join(dir, slug(name));
    fs.mkdirSync(d, { recursive: true });
    const w = (f, s) => fs.writeFileSync(path.join(d, f), s);
    w("actions.json", JSON.stringify(ring, null, 1) + "\n");
    w("console.log", konsole.join("\n") + (konsole.length ? "\n" : ""));
    w("network.json", JSON.stringify(failed, null, 1) + "\n");
    if (shot) w("screen.png", shot);
    w("dom.html", redact(dom ?? "<!-- no DOM -->"));
    w("summary.json", JSON.stringify({ cell: name, reasons: reasons.map((r) => clip(r, 500)), actions: ring.length, console: konsole.length, failedRequests: failed.length }, null, 1) + "\n");
    return d;
  }
  return { fn, group, wrap, attach, noteHttp, begin, end, capture, save, dir, slug };
}
// A probe prints what the page showed (an <img>'s address carries the token): its console lines go through `redact` too, so a
// run's log and the cells.jsonl hold none. Guard: scripts/test-failure-recorder.sh
function redactConsole(c = console) {
  for (const k of ["log", "info", "warn", "error"]) {
    const was = c[k].bind(c);
    c[k] = (...a) => was(...a.map((x) => (typeof x === "string" ? redact(x) : x)));
  }
}
module.exports = { create, redact, redactConsole, slug };
