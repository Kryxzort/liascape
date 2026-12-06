// `node app/shell/list-cells.js <probe.js>` prints a JSON array of the names of every cell the probe would run, in order
// (scripts/arm-cell-counts.py, the landing's cell counter, reads it). It runs the probe's own code under node with `electron`,
// `child_process`, `net`, `http` and `fetch` stubbed, in a temporary HOME / XDG dir with none of the stack's environment: no
// display, no backend, no window, no process started, no network, nothing of the owner's read. Each cell function returns at
// once (cell-list.js) instead of running its body, so only the setup between cells runs, against stubs that answer anything.
// Fails closed (exit 1, a message on stderr, nothing on stdout) wherever the list could be short: the probe's setup failed (its
// `catch` records that and exits 1), it iterates a value only a running stack has (a stub throws on iteration), it exits
// non-zero or never ends within 30 s, or the file can't be loaded.
const fs = require("fs");
const os = require("os");
const path = require("path");
const Module = require("module");

const limit = +process.env.LIASCAPE_LIST_CELLS_TIMEOUT || 30;   // seconds, read before the stack's variables are dropped
const file = process.argv[2];
if (!file) { console.error("usage: node list-cells.js <probe.js>"); process.exit(2); }

// the probe's own PASS / FAIL lines are dropped, stdout carries the list alone; the error a failed setup prints stays on stderr
let lastError = "";
console.log = console.info = (...a) => {
  const failed = /^(ERROR|FAIL  probe)/.test(String(a[0]));
  if (failed) lastError = String(a[0]).split("\n")[0];
  if (failed || process.env.LIST_DEBUG) console.error(...a);
};
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), "liascape-list-cells-"));
let done = false;
function finish(code, why) {
  if (done) return;
  done = true;
  try { fs.rmSync(tmp, { recursive: true, force: true }); } catch { /* scratch */ }
  if (code === 0 && tainted.length) { code = 1; why = `cells named inside a loop over a value only a running stack has (${tainted.slice(0, 3).map((n) => JSON.stringify(n)).join(", ")}): listed once, not as often as they run`; }
  if (code === 0) { process.stdout.write(JSON.stringify(names) + "\n"); process.exit(0); }
  console.error(`list-cells: ${path.basename(file)}: ${why || `the probe exited ${code}`}`);
  process.exit(1);
}

// a value that answers any property, call, construction and await. Iterating one (a loop over what a running stack answers)
// yields a single stub element; a cell named while such a loop runs would be listed once whatever the real count, so that fails
// the listing (a cell's own loop is over the probe's literal lists)
let iterating = 0;
const tainted = [];
const names = globalThis.__liascapeCellNames = [];
names.push = function (...n) { if (iterating) tainted.push(...n); return Array.prototype.push.apply(this, n); };
function iterate(label) {
  let n = 0, open = false;
  const close = () => { if (open) { open = false; iterating--; } };
  return { next() { if (n++) { close(); return { done: true, value: undefined }; } open = true; iterating++; return { done: false, value: stub(`${label}[0]`) }; },
    return() { close(); return { done: true, value: undefined }; },
    [Symbol.iterator]() { return this; }, [Symbol.asyncIterator]() { return this; } };
}
function stub(label) {
  return new Proxy(function () {}, {
    get(_, k) {
      if (k === "then" || k === "toJSON" || k === "constructor") return undefined;
      if (k === Symbol.toPrimitive) return (hint) => (hint === "number" ? 100 : "");   // a count a setup wants at least some of
      if (k === Symbol.iterator || k === Symbol.asyncIterator) return () => iterate(label);
      return stub(`${label}.${String(k)}`);
    },
    set() { return true; },
    has() { return true; },
    apply() { return stub(`${label}()`); },
    construct() { return stub(`new ${label}`); },
  });
}

const app = {
  setPath() {}, getPath: () => tmp, whenReady: () => Promise.resolve(), on() { return app; }, once() { return app; },
  exit: (code = 0) => finish(code, code ? `the probe ended with failures${lastError ? `: ${lastError}` : ""}` : undefined), quit: () => finish(0),
  commandLine: { appendSwitch() {} }, disableHardwareAcceleration() {},
};
const electron = stub("electron");
const stubbed = {
  electron: new Proxy(electron, { get: (t, k) => (k === "app" ? app : t[k]) }),
  child_process: childProcess(), net: stub("net"), http: servers(stub("http")),
};
// a server never listens, but says so at once to what waits for it
function servers(http) {
  const server = stub("server");
  const listening = new Proxy(server, { get: (t, k) => (k === "listen" ? (...a) => { a.filter((x) => typeof x === "function").forEach((f) => f()); return listening; } : k === "address" ? () => ({ port: 1 }) : t[k]) });
  return new Proxy(http, { get: (t, k) => (k === "createServer" ? () => listening : t[k]) });
}
// no process starts: a call answers with a stub, but ffmpeg's last argument (the file it makes, which a setup copies and links)
// comes out empty
function childProcess() {
  const run = (cmd, args) => {
    if (/(^|\/)ffmpeg$/.test(String(cmd)) && Array.isArray(args) && args.length) {
      const out = String(args[args.length - 1]);
      if (path.isAbsolute(out)) { fs.mkdirSync(path.dirname(out), { recursive: true }); fs.writeFileSync(out, ""); }
    }
    return stub(`child_process.${cmd}()`);
  };
  const cp = stub("child_process");
  return new Proxy(cp, { get: (t, k) => (["execFileSync", "spawnSync", "execFile", "spawn", "execSync", "exec"].includes(k) ? run : t[k]) });
}
const load = Module._load;
Module._load = function (request, ...rest) { return request in stubbed ? stubbed[request] : load.call(this, request, ...rest); };

// the backend: anything answers with a stub, but for the two answers a setup waits for, given as a running one would (it is up;
// the item applied is the one playing)
let applied;
globalThis.fetch = async (url, init = {}) => {
  const p = new URL(url).pathname;
  let sent = {}; try { sent = JSON.parse(init.body); } catch { /* none */ }
  if (p === "/apply") applied = sent.path;
  const body = p === "/health" ? { ok: true } : p === "/current" ? { path: applied } : p === "/library/import" ? { videoPath: sent.path } : stub("json");
  return { ok: true, status: 200, headers: stub("headers"), json: async () => body, text: async () => "", arrayBuffer: async () => new ArrayBuffer(0) };
};
for (const k of Object.keys(process.env)) if (/^(LIASCAPE|ELECTRON)_/.test(k)) delete process.env[k];
process.env.HOME = tmp;
process.env.XDG_CONFIG_HOME = path.join(tmp, "config");
process.env.LIASCAPE_OUT = path.join(tmp, "out");
fs.mkdirSync(process.env.LIASCAPE_OUT, { recursive: true });
process.env.LIASCAPE_URL = "http://127.0.0.1:1";
// what the matrix stack hands a probe (scripts/test-ui-matrix.sh start_probe): the library's four clips and its scenes as paths,
// and files and programs named but never run; a cell's name doesn't depend on any of them
for (const k of ["BACKEND_LOG", "BACKEND_PID_FILE", "ADAPTER_LOG", "USER_MUTE", "WEB_SOURCES_FIXTURE", "VRAM_FAKE", "PLAYER_SOCKET",
  "STEAM_CM_FIXTURE", "MATRIX_BASE_SETTINGS", "MATRIX_CELL_FILE"]) process.env[`LIASCAPE_${k}`] = path.join(tmp, k.toLowerCase());
for (const k of ["DOTNET", "DLL", "PLAYER_BIN"]) process.env[`LIASCAPE_${k}`] = path.join(tmp, "none", k.toLowerCase());
fs.mkdirSync(path.join(tmp, "none"), { recursive: true });
fs.writeFileSync(process.env.LIASCAPE_PLAYER_BIN, "");
process.env.LIASCAPE_CLIPS = JSON.stringify(["k1", "k2", "k3", "k4"].map((k) => path.join(tmp, "stack", "lib", k, `${k}.mp4`)));
process.env.LIASCAPE_SCENES = JSON.stringify(["900000001", "900000002", "900000003"].map((k) => path.join(tmp, "workshop", k)));

// a wait costs no time: the probe's `sleep` ends at once and the clock it polls against moves on by what it asked for, so a
// poll of a stub that never changes gives up in a moment instead of after its timeout
const realSetTimeout = globalThis.setTimeout, realNow = Date.now;
let skew = 0;
Date.now = () => realNow() + skew;
// (a limit of a minute or more is a probe's watchdog, left to its real clock: it never fires in the seconds a listing takes)
globalThis.setTimeout = (fn, ms, ...a) => {
  if (ms >= 60000) return realSetTimeout(fn, ms, ...a).unref();
  skew += Math.max(0, +ms || 0); return realSetTimeout(fn, 0, ...a);
};
// the clips and library files the stack's setup made, empty: a probe copies, links and reads them before its first cell

for (const f of JSON.parse(process.env.LIASCAPE_CLIPS)) { fs.mkdirSync(path.dirname(f), { recursive: true }); fs.writeFileSync(f, ""); }
for (const d of JSON.parse(process.env.LIASCAPE_SCENES)) fs.mkdirSync(d, { recursive: true });
fs.writeFileSync(path.join(tmp, "stack", "lib", "index.json"), "{}");

process.on("uncaughtException", (e) => finish(1, e.message));
process.on("unhandledRejection", (e) => finish(1, (e && e.message) || String(e)));
process.on("beforeExit", () => finish(1, "the probe never ended (no app.exit)"));
realSetTimeout(() => finish(1, `no end within ${limit} s`), limit * 1000).unref();

if (!fs.existsSync(file)) finish(1, "no such file");
try { require(path.resolve(file)); } catch (e) { finish(1, `loading failed: ${e.message}`); }
