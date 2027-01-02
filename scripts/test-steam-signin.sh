#!/usr/bin/env bash
# Hermetic test of the Steam paths that need no Steam account (a password sign-in beside the QR; Workshop downloads by the
# fallback order: the chosen mode — the Steam client or the sign-in —, the sign-in standing in for the Steam app, then the
# item's page in the Steam app, and nothing else):
#  1. `liascape-backend steam-selftest` — the password sign-in's plumbing with a scripted sign-in in place of SteamKit2
#     (email / authenticator / approve-in-the-app steps, a wrong code, cancel, replace, timeout, wrong password, Steam's
#     rate limit + the hold after it, what's saved, the password nowhere in the events / console / settings.json); the one
#     rule per mode × sign-in × action (only "Subscribe with Steam login"'s one-off without a sign-in is off); an unsubscribe
#     in its Undo window stays queued through a sign-out or Steam turning the sign-in down, and without a usable sign-in the
#     drain sends each item's page through the Steam to-do (Web/SteamTodo.cs: one page at a time — never the subscriptions
#     list —, pending until Next → blocked, Open again, Skip / Stop → kept subscribed, an item Steam doesn't have → no page,
#     a second drain leaves the to-do's ids alone, WS steam-todo); Undo's re-subscribe the same. First: it refuses to run
#     (exit 2, nothing written) while XDG_DATA_HOME or XDG_STATE_HOME points outside /tmp and /dev/shm.
#  2. A private backend whose PATH puts a stub `xdg-open` first (it only records the URL — the real Steam client is never
#     started), no Steam client, and whose Workshop folder is a temp dir: POST /download of a Workshop item (no network: the
#     result carries `trailerKnown`) under "Subscribe with Steam login" with no sign-in, then with a sign-in Steam turned
#     down (and merged, auto-import on) → the item's page "opened in Steam" (steam://url/CommunityFilePage/<id>) through the
#     Steam to-do, `download-progress` says "Opened in Steam: subscribe there and it downloads here", the test drops the item
#     into the Workshop folder (like Steam would) and the download finishes into the library; the sidebar's Subscribe the
#     same (a to-do entry); an item already on disk imports, nothing opened; under "Use the Steam app" with no Steam client
#     and no usable sign-in the page too, and with a usable sign-in (a pasted cookie, the sign-in's subscribe / unsubscribe
#     answered by a fake community, scripts/test-fixtures/fake-steam-community.mjs) the sign-in subscribes, nothing opened.
#     A download cancelled from the page stops waiting and imports nothing. An unsubscribe without a usable sign-in → its
#     page through the to-do once its Undo window ends. "Download without subscribing" (one-off: GET /workshop/one-off, POST
#     /download {oneOff}) takes each mode's own way, never a page: its route per mode × sign-in; signed out under
#     "Subscribe with Steam login" → none, the download refused (400 "Sign in to Steam…"), nothing sent; signed in →
#     subscribe, the test drops Steam's files, the library's own copy, unsubscribed at once (no unsub-progress for the UI),
#     the lingering folder blocked; an item already subscribed is copied, its subscription untouched; under "Use the Steam
#     app" with no Steam client, the sign-in's way. Cooldown hold (Helpers/SteamCooldownHold.cs): Steam's 429 on a
#     download's subscribe (the fake's /__ratelimit) holds it and the downloads after it (download-progress "Held…" with
#     cooldownMs, nothing sent), a cancel while held ends it unsent, at the end they go again in queue order and finish; signed
#     out while held, nothing is sent at the end (the item's page instead); a one-off held while the user subscribes the same
#     item leaves that subscription alone.
#     Stored "steamcmd" and "steampage" modes (dropped) read as "steamapp".
#     Presets (Web/PresetDownloads.cs; real Workshop ids from scripts/test-fixtures/presets/, Steam's details from a CM
#     fixture): a preset's download brings its base scene by the route the preset took — through its page only the
#     preset's page opens and the base is imported once Steam delivers it (a base that never comes: given up, "Needs its
#     base scene"); signed in the base is subscribed after the preset, a one-off's base is a one-off too; a download & apply
#     waits for the base, then applies (or says why not); a base in the library is reused; a web base is never asked for; a
#     Subscribe of a preset subscribes its base; unsubscribing the preset leaves the base alone.
#  2b. (scripts/test-fixtures/drive-unsub.mjs, its own backend) An unsubscribe or a subscribe Steam refuses with a number
#     starting with 1 (success 15) isn't taken for done: the unsubscribe stays queued, the user is told, the next drain sends
#     it again. An item unsubscribed here and subscribed again on Steam itself comes back by the auto-import and keeps
#     that subscription through a one-off, while a folder Steam hasn't removed yet (moved to another
#     drive meanwhile too), or a one-off's, stays out; an Undo after
#     Steam removed the folder still subscribes.
#  3. "Use the Steam app" (Helpers/SteamClientUgc.cs) against a FAKE steamclient.so
#     (scripts/test-fixtures/fake_steamclient.c, built here; driver drive-steam-client.mjs): a real percent between 0 and 1,
#     "Steam is downloading it…", imported from the folder Steam reported, nothing opened in the Steam app, the helper
#     released Steam + exited; Steam refusing (no sign-in here) → the item's page through the to-do; a cancel → the helper
#     releases Steam + exits, nothing imported; a Steam app download during Steam's cooldown is never held (the client
#     never reaches steamcommunity.com); "Subscribe with Steam login" signed out opens the page and never starts a
#     helper. Then the Steam to-do (h.): a bulk download of 3 by the page opens only the first page, a delivered item 1
#     doesn't advance it, Next opens page 2, Skip page 3 and ends item 2's /download as skipped at once, Stop the rest; a
#     bulk Delete from source (one page at a time, no page for an item with no Steam folder, Next / Skip); "Let the Steam
#     app do all 2" with Steam unreachable (unchanged + the message) and reachable (downloads and unsubscribes through the
#     fake client, the saved mode unchanged); the page route never starts a `steam-ugc` child (the fake's helpers.log); 3
#     steamapp downloads at once never run two helpers at the same time; an unsubscribe and Undo's re-subscribe with Steam
#     unreachable → the page. A
#     subscribe entry whose files weren't on disk when its page opened finishes by itself once Steam delivers (no Next); one
#     whose folder was already there waits for Next. Then (i.) the Browse sidebar: POST /steam/open-page → steam://url/
#     CommunityFilePage/<id> (a non-digit id → 400, nothing opened), /workshop/state, Subscribe without importing (the Steam
#     client; the to-do), Unsubscribe of a library item (trash + unsubscribe + Undo re-subscribes; an Undo while the drain
#     waits for the Steam client never reaches Steam, one while the client unsubscribes it is too late, says so and changes
#     nothing: the fake's hold-install / hold-unsub pin each side of that race) and of a non-library one,
#     and Unsubscribe without deleting (POST /workshop/unsubscribe-keep: the local/<id> link becomes the library's own copy at
#     the same path, Steam's folder untouched, nothing trashed; a copy that fails unsubscribes nothing; GET /library's
#     `subscribed` true before, false after). Then (j.) "Download without subscribing" through the client: DownloadItem, no
#     subscription, the library's own copy, the lingering folder blocked; a client that refuses DownloadItem → subscribe, copy,
#     unsubscribe through the client; an item already subscribed stays so; Steam unreachable (no sign-in) → the reason. Then
#     (k.) presets through the client (the fake installs $FAKE_UGC_DIR/template-<id>/): the preset then its base subscribed, a
#     one-off's both DownloadItem'd, a Subscribe of a preset subscribes its base, a Delete from source of the preset keeps the
#     base; a preset fetched by its page whose download or Subscribe was handed to "Let the Steam app do all 1" brings its
#     base through the client too (no page for it). A Delete from source of two items where one's trash entry can't be saved
#     (a 250-byte folder name): that item is named in `failed`, stays in the library and stays subscribed (nothing sent for
#     it), the other is trashed and unsubscribed (§ 2, with the presets), also when the trash is slow (8 s) and another
#     unsubscribe's drain runs meanwhile (LIASCAPE_TEST_TRASH_SLOW); the Browse sidebar's Unsubscribe of that item answers
#     the same (`failed`, no Undo step) and keeps it subscribed.
#  Where the sign-in's secrets live (Helpers/SecretStore.cs; never plaintext in settings.json): § 1 also
#     checks settings.json never holds a token, the 0600 steam-auth.json fallback (no session bus here), sign-out, and the
#     keyring path against a STUB secret-tool (the value on stdin, never argv; a refused lookup → signed out, not asked
#     again); § 2 a token in the running backend's store is read, never shown.
#  4. The selftest again against a PRIVATE Secret Service: dbus-run-session + gnome-keyring-daemon in the test's HOME /
#     XDG_RUNTIME_DIR (skipped when either is missing). The session's bus and keyring are never reached (DBUS_SESSION_BUS_ADDRESS
#     is a dead path everywhere else).
# Never signs in to Steam, never subscribes anything, never talks to steamcommunity.com, never touches ~/.config/liascape
# (temp HOME + every XDG dir), never prints settings.json. Everything it started is stopped on exit.
#
# Usage: scripts/test-steam-signin.sh [--no-build]     Needs: dotnet (or DOTNET=…), node (≥ 22: WebSocket), ffmpeg, curl, jq.
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
#   LIASCAPE_SS_ONLY=unsub: § 2b alone.
#   FAKE_UGC_OPEN_DELAY_MS=<ms>: every § 3 Steam-client helper takes that long to connect — a loaded or freshly booted machine,
#   where starting one takes seconds, made repeatable (§ 3 waits on events, never on a time; 5500 outlasts the Undo window).
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-no-network.sh"   # lp_real_network: a call to a real server fails the run
BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
[ -n "${LIASCAPE_NETNS:-}" ] && BUILD=0   # built outside, before the namespace
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
for t in node ffmpeg curl jq timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
# LIASCAPE_SS_DLL: another backend build to test (e.g. an older commit's, for a RED run of new checks; with --no-build)
DLL=${LIASCAPE_SS_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
if [ $BUILD = 1 ]; then
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }

# Everything from here on runs in its own network namespace (scripts/test-netns.sh, as this user): what the suite starts
# (the backend, the player, mpv, ffmpeg, the fake Steam servers on loopback) reaches no real network and looks no name up, under the backend's own
# LIASCAPE_TEST_NO_NETWORK guard. exec'd in place: this pid keeps the test lock.
if [ -z "${LIASCAPE_NETNS:-}" ]; then
  NSD=$(lp_tmp_make liascape-ns)
  LIASCAPE_NETNS=$NSD exec unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$NSD" bash "${BASH_SOURCE[0]}" "$@"
fi
lp_netns_entered
lp_no_lookup "RESULT pass=0 fail=1" || exit 1
T=$(lp_tmp_make liascape-steam)
mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
DLL=$T/backend/liascape-backend.dll
BP=""; BP3=""; FP=""
stopbe() { [ -n "$1" ] && { kill "$1" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$1" 2>/dev/null || break; sleep 0.1; done; kill -9 "$1" 2>/dev/null; }; }
cleanup() {
  rc=$?
  trap - EXIT INT TERM HUP
  stopbe "$BP"; stopbe "$BP3"; stopbe "$FP"
  lp_tmp_done "$T" liascape-steam- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
unset LIASCAPE_SECRETS LIASCAPE_SECRET_TOOL LIASCAPE_TEST_EXPECT_SECRETS
# the Steam secrets (Helpers/SecretStore.cs) must never reach the session's keyring: a dead bus → the file fallback here;
# § 4 starts its own private Secret Service
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
privhome() {   # $1 = dir: a fresh private HOME + XDG dirs
  mkdir -p "$1/.config/liascape" "$1/.cache" "$1/.local/share" "$1/rt" "$1/st"
  export HOME=$1 XDG_CONFIG_HOME=$1/.config XDG_CACHE_HOME=$1/.cache XDG_DATA_HOME=$1/.local/share XDG_RUNTIME_DIR=$1/rt XDG_STATE_HOME=$1/st
}

if [ "${LIASCAPE_SS_ONLY:-}" != unsub ]; then
echo "== 1. steam-selftest (scripted sign-in, stub xdg-open)"
# it refuses to run with a folder of the user's in reach. The folder stood in for one is under /proc, where nothing can be
# made even if it did run; a run that started would leave its files in the empty private home
for v in XDG_DATA_HOME XDG_STATE_HOME; do
  privhome "$T/h0-$v"; out=/proc/liascape-not-scratch
  (cd /tmp && export "$v=$out" && timeout 120 "$DOTNET" "$DLL" steam-selftest) > "$T/refuse-$v.log" 2>&1; rc=$?
  left=$(find "$T/h0-$v" -type f | wc -l)
  [ $rc = 2 ] && grep "refusing" "$T/refuse-$v.log" | grep -q "$v" && [ "$left" = 0 ] && [ ! -e $out ] \
    && ok "steam-selftest refuses $v outside /tmp and /dev/shm: exit 2, named, nothing written" \
    || { bad "steam-selftest with $v=$out: rc $rc (want 2), $left file(s) written in its home (want 0)"; tail -2 "$T/refuse-$v.log"; }
done
privhome "$T/h1"
(cd /tmp && timeout 120 "$DOTNET" "$DLL" steam-selftest) > "$T/selftest.log" 2>&1; rc=$?
grep -E "^(ok|FAIL)" "$T/selftest.log" | sed 's/^/      /'
[ $rc = 0 ] && grep -q "STEAM-SELFTEST PASS" "$T/selftest.log" && ok "steam-selftest" || { bad "steam-selftest (rc $rc)"; tail -5 "$T/selftest.log"; }

fi
echo "== 2. Workshop downloads by the fallback order (private backend, stub xdg-open, no Steam client)"
privhome "$T/h2"
mkdir -p "$T/bin" "$T/ws/431960"
cat > "$T/bin/xdg-open" <<EOF
#!/bin/sh
printf '%s\n' "\$1" >> "$T/xdg-open.urls"
EOF
chmod +x "$T/bin/xdg-open"
export PATH=$T/bin:$PATH
[ "$(command -v xdg-open)" = "$T/bin/xdg-open" ] || { bad "the stub xdg-open isn't first on PATH"; exit 1; }
# the player: a stub that never plays (a download & apply here reaches the apply, which can't play a scene)
printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"; export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopDownloadMode":"subscribe","WorkshopFolder":"$T/ws/431960","AutoAddWeWallpapersToLibrary":false,"NoAudio":true}
EOF
ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=320x180:rate=30" -t 1 -c:v libx264 -pix_fmt yuv420p "$T/clip.mp4"
# Steam's item details for every backend here (LIASCAPE_STEAM_CM_FIXTURE: no CM session, no network): the presets and their
# bases (Web/PresetDownloads.cs asks for a preset's base and its kind). Real Workshop ids for the fixtures' pairs
# (scripts/test-fixtures/presets/); 910000101, 910000103, 910000104 and 910000105 are made up, each a fixture with its base id
# rewritten (a base that never arrives, comes through the Steam to-do or is waited for by a download & apply, a web base). An id not listed = no such public item.
cat > "$T/cm.json" <<'EOF'
{"3583880694": {"tags": ["Preset", "Scene"], "title": "Preset fixture 4", "children": ["3354740764"]},
 "3520333138": {"tags": ["Preset", "Scene"], "title": "Preset fixture 3", "children": ["3354740764"]},
 "3420428971": {"tags": ["Preset", "Scene"], "title": "Preset fixture 2", "children": ["3419466417"]},
 "3009121253": {"tags": ["Preset", "Scene"], "title": "Preset fixture 1", "children": ["2932157836"]},
 "3354740764": {"tags": ["Scene"], "title": "Base scene A"},
 "3419466417": {"tags": ["Scene"], "title": "Base scene B"},
 "2932157836": {"tags": ["Scene"], "title": "Base scene C"},
 "910000101": {"tags": ["Preset", "Scene"], "title": "Preset, base never arrives", "children": ["900000001"]},
 "900000001": {"tags": ["Scene"], "title": "Base scene D"},
 "910000103": {"tags": ["Preset", "Web"], "title": "Preset of a web wallpaper", "children": ["900000005"]},
 "900000005": {"tags": ["Web"], "title": "A web wallpaper"},
 "910000104": {"tags": ["Preset", "Scene"], "title": "Preset, subscribed through the to-do", "children": ["900000006"]},
 "900000006": {"tags": ["Scene"], "title": "Base scene E"},
 "910000105": {"tags": ["Preset", "Scene"], "title": "Preset, download & apply", "children": ["900000007"]},
 "900000007": {"tags": ["Scene"], "title": "Base scene F"},
 "910000106": {"tags": ["Preset", "Scene"], "title": "Preset through its page, the Steam app's mode", "children": ["900000008"]},
 "900000008": {"tags": ["Scene"], "title": "Base scene G"}}
EOF
# "Download without subscribing" signed in (§ 2, one-off): the sign-in's subscribe / unsubscribe go to a fake community
# (scripts/test-fixtures/fake-steam-community.mjs, LIASCAPE_STEAM_COMMUNITY); a made-up account and cookie token
FAKE_ME=76561190000000042; FAKE_TOKEN=probe-cookie-token-not-real
node "$ROOT/scripts/test-fixtures/fake-steam-community.mjs" "$T/fake.port" "$FAKE_ME" "$FAKE_TOKEN" > "$T/fake.log" 2>&1 & FP=$!
for _ in $(seq 1 50); do [ -s "$T/fake.port" ] && break; sleep 0.1; done
[ -s "$T/fake.port" ] || { bad "the fake community server didn't start"; cat "$T/fake.log"; exit 1; }
FAKE=http://127.0.0.1:$(cat "$T/fake.port")
if [ "${LIASCAPE_SS_ONLY:-}" != unsub ]; then
# LIASCAPE_WORKSHOP_WAIT_MS: a preset's base that never arrives is given up after 10 s, not 10 min
(cd /tmp && LIASCAPE_TEST_TRASH_SLOW="$(printf 'k%.0s' $(seq 1 250))=8000" LIASCAPE_TEST_NO_NETWORK=1 LIASCAPE_WORKSHOP_POLL_MS=300 LIASCAPE_WORKSHOP_WAIT_MS=10000 LIASCAPE_STEAM_CM_FIXTURE=$T/cm.json LIASCAPE_STEAM_COMMUNITY=$FAKE exec "$DOTNET" "$DLL" serve > "$T/backend.log" 2>&1) & BP=$!
for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
[ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { wait $BP; echo "backend rc=$?"; BP=""; bad "backend didn't start"; tail -15 "$T/backend.log"; exit 1; }
U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
for _ in $(seq 1 50); do curl -sf -m 2 "$U/health" >/dev/null && break; sleep 0.1; done
cat > "$T/drive.mjs" <<'EOF'
// drives the private backend: POST /download of fake Workshop items, watches WS download-progress, plays Steam's part
// (drops the item into the Workshop folder once its page was "opened")
import fs from "node:fs";
const [U, T] = [process.env.U, process.env.T];
// the backend's API token (serve.token beside serve.port; .claude/rules/backend/api.md § Security) on every request + the WS
const TOKEN = fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/serve.token`, "utf8").trim();
const realFetch = globalThis.fetch;
globalThis.fetch = (u, o = {}) => realFetch(u, { ...o, headers: { ...(o.headers || {}), "X-Liascape-Token": TOKEN } });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = (ok, name, extra = "") => console.log(`${ok ? "PASS" : "FAIL"}  ${name}${extra ? " — " + extra : ""}`);
const urls = () => (fs.existsSync(`${T}/xdg-open.urls`) ? fs.readFileSync(`${T}/xdg-open.urls`, "utf8").trim().split("\n").filter(Boolean) : []);
const status = {}; // workshop id → the statuses seen
const ws = new WebSocket(U.replace("http", "ws") + "/events?token=" + encodeURIComponent(TOKEN));
const todo = []; // WS steam-todo payloads
const unsubEv = []; // WS unsub-progress payloads (the held message at its end)
const dlErr = {}; // workshop page URL → the download-progress error it ended with
const dlEv = {}; // workshop page URL → its download-progress payloads
const until = async (pred, ms) => { for (let i = 0; i < ms / 100; i++) { if (await pred()) return true; await sleep(100); } return !!(await pred()); };
ws.onmessage = (m) => { const e = JSON.parse(m.data); if (e.type === "download-progress" && e.payload.status) (status[e.payload.id] ??= []).push(e.payload.status);
  if (e.type === "download-progress") (dlEv[e.payload.id] ??= []).push(e.payload);
  if (e.type === "download-progress" && e.payload.error) dlErr[e.payload.id] = e.payload.error;
  if (e.type === "steam-todo") todo.push(e.payload);
  if (e.type === "unsub-progress") unsubEv.push(e.payload); };
await new Promise((r) => { ws.onopen = r; });
const sources = await (await fetch(U + "/sources")).json();
const src = sources.find((s) => s.supportsTagFilter)?.index ?? sources.findIndex((s) => s.supportsTagFilter);
if (src == null || src < 0) { out(false, "a Workshop source in /sources"); process.exit(1); }
const pageUrl = (id) => `https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`;
const result = (id) => ({ title: `ws-${id}`, thumbnailUrl: "", pageUrl: pageUrl(id), workshopId: id, isScene: false, trailerKnown: true });
const drop = (id) => { const d = `${T}/ws/431960/${id}`; fs.mkdirSync(d, { recursive: true });
  fs.copyFileSync(`${T}/clip.mp4`, `${d}/v.mp4`); fs.writeFileSync(`${d}/project.json`, JSON.stringify({ type: "video", file: "v.mp4", title: `ws-${id}` })); };
const download = (id, signal) => fetch(U + "/download", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ source: src, result: result(id), apply: false }), signal });
const lib = async () => (await (await fetch(U + "/library")).json());
const inLib = async (id) => (await lib()).some((i) => i.workshopId === id);

const setMode = async (mode) => { await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ workshopDownloadMode: mode }) }); };
const fakeLog = async () => (await realFetch(process.env.FAKE + "/__log")).json();
const subCalls = async (id) => (await fakeLog()).filter((e) => /^\/sharedfiles\/(un)?subscribe$/.test(e.path) && e.form.id === id).map((e) => `${e.path.slice(13)}${e.signedIn && e.sessionPair ? "" : "(no sign-in)"}`);

// the fallback order's last step: the item's page in the Steam app, through the to-do, its note on the card; nothing sent with
// a sign-in
async function viaSteam(id, label) {
  const n0 = urls().length;
  const p = download(id);
  let u = null;
  for (let i = 0; i < 100 && !u; i++) { await sleep(100); u = urls().slice(n0).find((x) => x.includes(id)) ?? null; }
  out(u === `steam://url/CommunityFilePage/${id}`, `${label}: the item's page opens in the Steam app`, u ?? "nothing opened");
  await sleep(300);
  const st = (status[pageUrl(id)] ?? []).join(" | ");
  out(st.includes("Opened in Steam: subscribe there and it downloads here"), `${label}: download-progress says "Opened in Steam: subscribe there and it downloads here"`, st);
  // Steam's staging folder (<workshop>/downloads/431960/<id>; this test's content root is $T/ws/431960 → <workshop> = $T): the
  // card's "Steam is downloading…" phase, then "Steam is finishing…" once the files are in but not yet steady
  const stage = `${T}/downloads/431960/${id}`; fs.mkdirSync(stage, { recursive: true });
  await sleep(900);
  drop(id); fs.rmSync(stage, { recursive: true });
  const r = await Promise.race([p, sleep(20000).then(() => null)]);
  const phases = (status[pageUrl(id)] ?? []);
  const iD = phases.indexOf("Steam is downloading it…"), iF = phases.indexOf("Steam is finishing…");
  out(iD >= 0 && iF > iD, `${label}: the phases "Steam is downloading it…" then "Steam is finishing…"`, phases.join(" | "));
  const body = r ? await r.json() : null;
  out(r?.status === 200 && body?.workshopId === id, `${label}: once Steam has it, the download finishes into the library`, r ? `${r.status} ${JSON.stringify(body).slice(0, 160)}` : "timed out");
  out(await inLib(id), `${label}: /library has it`);
  // the Steam to-do (Web/SteamTodo.cs): a queue of 1 whose files weren't there when its page opened — Steam delivering them is
  // the proof it's subscribed → it finishes by itself, no Next
  for (let i = 0; i < 40 && !todo.at(-1)?.finished; i++) await sleep(50);
  const mine = todo.filter((x) => x.current?.id === id);
  out(mine.length > 0 && mine.every((x) => x.index === 1 && x.total === 1 && x.autoNext === true) && todo.at(-1)?.finished === true,
    `${label}: the Steam to-do (1 of 1, autoNext) finished by itself once Steam delivered — no Next`, JSON.stringify(mine.at(-1) ?? null));
  out((await subCalls(id)).length === 0, `${label}: nothing sent with a sign-in`, (await subCalls(id)).join(" "));
}

// the sidebar's Subscribe (nothing imported) without a usable sign-in: a Steam to-do subscribe entry, its page opened
async function subscribeViaPage(id, label) {
  const n0 = urls().length;
  const rs = await fetch(U + "/workshop/subscribe", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ workshopId: id, title: `ws-${id}` }) });
  const bs = await rs.json().catch(() => null);
  let u = null;
  for (let i = 0; i < 50 && !u; i++) { await sleep(100); u = urls().slice(n0).find((x) => x.includes(id)) ?? null; }
  out(rs.status === 200 && bs?.inSteamTodo === true && bs.subscribed === false && u === `steam://url/CommunityFilePage/${id}` && (await subCalls(id)).length === 0,
    `${label}: Subscribe (the sidebar's) → a Steam to-do entry, its page opened, nothing sent`, `${rs.status} ${JSON.stringify(bs).slice(0, 160)} | ${u}`);
  await fetch(U + "/steam-todo/stop", { method: "POST" });
  for (let i = 0; i < 40 && !todo.at(-1)?.finished; i++) await sleep(50);
}

await viaSteam("700000001", "Subscribe with Steam login, no sign-in (the page, the order's last step)");
await subscribeViaPage("700000011", "Subscribe with Steam login, no sign-in");
// a sign-in Steam turned down (the flag the cookie mint sets): no request to Steam, straight to the app. The token sits in the
// secret store's file fallback (no Secret Service here: steam-auth.json, 0600), the flag in settings.json (never printed)
const sf = `${process.env.XDG_CONFIG_HOME}/liascape/settings.json`;
const af = `${process.env.XDG_CONFIG_HOME}/liascape/steam-auth.json`;
const fakeJwt = "e30." + Buffer.from(JSON.stringify({ sub: "76561190000000001", exp: Math.floor(Date.now() / 1000) + 9e6 })).toString("base64url") + ".c2ln";
fs.writeFileSync(af, JSON.stringify({ "steam-refresh-token": fakeJwt }), { mode: 0o600 });
const s = JSON.parse(fs.readFileSync(sf, "utf8"));
Object.assign(s, { SteamId: 76561190000000001, SteamAccountName: "fake", SteamSignInRejected: true });
fs.writeFileSync(sf + ".t", JSON.stringify(s)); fs.renameSync(sf + ".t", sf);
const st = await (await fetch(U + "/steam/status")).json();
out(st.signedIn && st.rejected, "/steam/status: signedIn + rejected");
out(!fs.readFileSync(sf, "utf8").includes(fakeJwt), "settings.json never holds the token");
const gs = await (await fetch(U + "/settings")).text();
out(!gs.includes(fakeJwt), "GET /settings carries no token");
const bl = fs.readFileSync(`${T}/backend.log`, "utf8");
out(bl.includes("secrets: file fallback") && !bl.includes(fakeJwt), "backend log: says which store, never the token");
await viaSteam("700000002", "Subscribe with Steam login, sign-in rejected (the page)");
await subscribeViaPage("700000015", "Subscribe with Steam login, sign-in rejected");
// merged (auto-import on + "subscribe": the Download button says Subscribe): the page all the same
await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ autoAddWeWallpapersToLibrary: true }) });
{
  const n1 = urls().length, ac1 = new AbortController();
  const pm = download("700000012", ac1.signal).catch(() => "aborted");
  let u1 = null;
  for (let i = 0; i < 100 && !u1; i++) { await sleep(100); u1 = urls().slice(n1).find((x) => x.includes("700000012")) ?? null; }
  await sleep(300);
  out(u1 === "steam://url/CommunityFilePage/700000012" && (status[pageUrl("700000012")] ?? []).includes("Opened in Steam: subscribe there and it downloads here"),
    "merged (auto-import on), sign-in rejected: the download opens its page with the note", `${u1} | ${(status[pageUrl("700000012")] ?? []).join(" | ")}`);
  ac1.abort(); await pm;
  // the cancel reaches the backend: its to-do entry ends, and Steam delivering the files later imports nothing (auto-import
  // off first, so only the download could bring it in)
  for (let i = 0; i < 40 && !todo.at(-1)?.finished; i++) await sleep(50);
  const fin = todo.at(-1)?.finished === true;
  await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ autoAddWeWallpapersToLibrary: false }) });
  drop("700000012"); await sleep(1500);
  out(fin && !(await inLib("700000012")), "…cancelled from the page: its to-do entry finished, nothing imported once Steam delivers",
    `finished ${fin} | in library ${await inLib("700000012")} | ${JSON.stringify(todo.at(-1))}`);
}
await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ autoAddWeWallpapersToLibrary: false }) });

// already on disk: the order reaches the page, but Steam already has it → imported, nothing opened
drop("700000003");
let n0 = urls().length;
let r = await download("700000003");
out(r.status === 200 && (await inLib("700000003")) && urls().length === n0, "already on disk, sign-in rejected (Subscribe with Steam login): imported, nothing opened in Steam",
  `${r.status}, ${urls().length - n0} opened`);
// stored "steamcmd" and "steampage" (dropped modes) read as the default, "steamapp"
for (const m0 of ["steamcmd", "steampage"]) {
  await setMode(m0);
  const m = (await (await fetch(U + "/settings")).json()).workshopDownloadMode;
  out(m === "steamapp", `a "${m0}" download mode (dropped) saves and reads as "steamapp", the default`, String(m));
}
await setMode("subscribe");

// an unsubscribe without a usable sign-in (here one Steam turned down): accepted, and once its Undo window ends the drain opens
// its page through the Steam to-do (the order's last step); Stop keeps it subscribed
{
  n0 = urls().length; unsubEv.length = 0;
  const ru = await fetch(U + "/workshop/unsubscribe", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ workshopId: "700000003", title: "ws" }) });
  let u = null;
  for (let i = 0; i < 100 && !u; i++) { await sleep(100); u = urls().slice(n0).find((x) => x.includes("700000003")) ?? null; }
  for (let i = 0; i < 30 && !unsubEv.some((e) => e.message); i++) await sleep(100);
  const msg = unsubEv.find((e) => e.message)?.message ?? "";
  const q = await (await fetch(U + "/workshop/queue")).json();
  out(ru.status === 200 && u === "steam://url/CommunityFilePage/700000003" && msg === "Click Unsubscribe on the page Steam opened, then Next." && q.pending.includes("700000003")
    && (await subCalls("700000003")).length === 0,
    "unsubscribe, sign-in rejected: once its Undo window ends its page opens through the to-do, pending until Next, nothing sent", `${ru.status} | ${u} | ${msg} | pending [${q.pending}]`);
  await fetch(U + "/steam-todo/stop", { method: "POST" });
  await sleep(300);
}

// "Download without subscribing" (POST /download {oneOff}; WorkshopDownloader.OneOffRouteFor / AcquireOneOffAsync): each
// download mode's own way (GET /workshop/one-off, asked before the menu opens) — "Subscribe with Steam login" signed in:
// subscribe → Steam's copy → the library's own copy → unsubscribe (no Undo window); signed out: none, "Sign in to Steam…";
// "Use the Steam app": the client's own (§ 3 j.), the sign-in when the client can't. Never a page in Steam or the to-do (a
// page can only subscribe); the copy is the library's own workshop/<id> folder; an item already subscribed stays so
{
  const json = { "Content-Type": "application/json" };
  const setS = (patch) => fetch(U + "/settings", { method: "POST", headers: json, body: JSON.stringify(patch) });
  const route = async () => { const r = await fetch(U + "/workshop/one-off"); return r.ok ? r.json() : { status: r.status }; };
  const oneOff = (id) => fetch(U + "/download", { method: "POST", headers: json, body: JSON.stringify({ source: src, result: result(id), apply: false, oneOff: true }) });
  const SIGN_IN = "Sign in to Steam to download without subscribing";
  const uf = `${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`;
  const unsubState = () => { try { return JSON.parse(fs.readFileSync(uf, "utf8")); } catch { return { Pending: [], Blocked: [] }; } };
  const libDir = (id) => `${process.env.XDG_DATA_HOME}/liascape/library/workshop/${id}`;
  const ownCopy = (b, id) => fs.existsSync(libDir(id)) && !fs.lstatSync(libDir(id)).isSymbolicLink() && (b?.videoPath ?? "").startsWith(libDir(id) + "/");
  const wsState = async (id) => (await (await fetch(U + "/workshop/state", { method: "POST", headers: json, body: JSON.stringify({ ids: [id] }) })).json())[id];
  // the route per mode (here a sign-in Steam turned down: not usable)
  const routes = {};
  for (const mode of ["steampage", "subscribe", "steamapp"]) {
    await setS({ workshopDownloadMode: mode });
    routes[mode] = await route();
  }
  const R = (k) => JSON.stringify(routes[k]);
  out(routes.steampage.route === "steamapp" && routes.steampage.missing == null,
    "one-off route, a stored \"steampage\" (the default, Use the Steam app): the Steam client's own", R("steampage"));
  out(routes.subscribe.route === null && routes.subscribe.missing === SIGN_IN,
    "one-off route, Subscribe with Steam login, no usable sign-in: none, \"Sign in to Steam to download without subscribing\"", R("subscribe"));
  out(routes.steamapp.route === "steamapp" && routes.steamapp.missing == null, "one-off route, Use the Steam app: the Steam client's own", R("steamapp"));
  // no usable sign-in under "Subscribe with Steam login": the download fails with the reason, nothing sent, opened or imported
  await setS({ workshopDownloadMode: "subscribe" });
  const n1 = urls().length;
  let r1 = await oneOff("700000007"), b1 = await r1.json().catch(() => null);
  out(r1.status === 400 && (b1?.error ?? "") === SIGN_IN && urls().length === n1 && !(await inLib("700000007")) && (await subCalls("700000007")).length === 0,
    "one-off signed out (Subscribe with Steam login): refused, 400 + the reason — nothing sent to Steam, opened or imported", `${r1.status} ${JSON.stringify(b1).slice(0, 200)}`);
  // "Subscribe with Steam login" signed in (a pasted cookie in the file secret store): subscribe → Steam delivers (this test
  // drops its files into the Workshop folder) → the library's own copy, even though the folder is under the Workshop folder
  // setting → unsubscribe at once (no 5 s Undo window); the lingering folder blocked, never called subscribed
  const authBefore = fs.readFileSync(af, "utf8");
  fs.writeFileSync(af, JSON.stringify({ "steam-login-secure": `${process.env.FAKE_ME}||${process.env.FAKE_TOKEN}` }), { mode: 0o600 });
  await setS({ workshopDownloadMode: "subscribe" });
  const rs = await route();
  out(rs.route === "subscribe" && rs.missing == null, "one-off route, Subscribe with Steam login, signed in: the sign-in's own", JSON.stringify(rs));
  // "Use the Steam app" with no Steam client here and a usable sign-in: the sign-in's one-off (the Steam app's backup)
  {
    await setS({ workshopDownloadMode: "steamapp" });
    const p13 = oneOff("700000013");
    let sub13 = false;
    for (let i = 0; i < 100 && !sub13; i++) { await sleep(100); sub13 = (await subCalls("700000013")).includes("subscribe"); }
    drop("700000013");
    const r13 = await Promise.race([p13, sleep(20000).then(() => null)]), b13 = r13 ? await r13.json().catch(() => null) : null;
    let c13 = [];
    for (let i = 0; i < 60; i++) { c13 = await subCalls("700000013"); if (c13.includes("unsubscribe")) break; await sleep(100); }
    out(r13?.status === 200 && ownCopy(b13, "700000013") && c13.join(" ") === "subscribe unsubscribe",
      "one-off under Use the Steam app, no Steam client, signed in: the sign-in's way (subscribe, the library's own copy, unsubscribe)", `${r13?.status} ${c13.join(" ")} ${JSON.stringify(b13).slice(0, 120)}`);
    await setS({ workshopDownloadMode: "subscribe" });
  }
  const n2 = urls().length, t2 = todo.length;
  const p9 = oneOff("700000009");
  unsubEv.length = 0;
  let subscribed9 = false;
  for (let i = 0; i < 100 && !subscribed9; i++) { await sleep(100); subscribed9 = (await subCalls("700000009")).includes("subscribe"); }
  const queued9 = !(unsubState().Pending ?? []).includes("700000009") && (unsubState().Blocked ?? []).includes("700000009");
  drop("700000009");
  const t9 = Date.now();
  const r9 = await Promise.race([p9, sleep(20000).then(() => null)]);
  const b9 = r9 ? await r9.json().catch(() => null) : null;
  let calls9 = [];
  for (let i = 0; i < 60; i++) { calls9 = await subCalls("700000009"); if (calls9.includes("unsubscribe")) break; await sleep(100); }
  const tUnsub9 = Date.now() - t9;
  await sleep(300);
  out(r9?.status === 200 && b9?.workshopId === "700000009" && ownCopy(b9, "700000009"),
    "one-off signed in (Subscribe with Steam login): the library's own workshop/<id> copy, not a link into Steam's folder", r9 ? `${r9.status} ${b9?.videoPath ?? JSON.stringify(b9)}` : "timed out");
  out(subscribed9 && queued9 && calls9.join(" ") === "subscribe unsubscribe" && tUnsub9 < 4500,
    "…subscribed with the sign-in, kept out of auto-import meanwhile, unsubscribed once copied (no 5 s Undo window)", `${calls9.join(" ")} after ${tUnsub9} ms, blocked while fetching ${queued9} | ${fs.readFileSync(`${T}/backend.log`, "utf8").split("\n").filter((l) => /700000009|unsubscribe|drain/.test(l)).slice(-6).join(" / ")}`);
  // its unsubscribe is part of the download: the UI is sent no progress for it (only the finish, which shows nothing)
  for (let i = 0; i < 50 && !unsubEv.some((e) => e.finished); i++) await sleep(100);
  out(unsubEv.some((e) => e.finished) && !unsubEv.some((e) => !e.finished),
    "…its unsubscribe sends no unsub-progress (nothing for the top bar's \"Unsubscribing\" count), only the finishing event", JSON.stringify(unsubEv));
  const st9 = await wsState("700000009"), q9 = unsubState();
  out((q9.Blocked ?? []).includes("700000009") && !(q9.Pending ?? []).includes("700000009") && st9?.subscribed === false && st9.onDisk === true,
    "…Steam's lingering folder blocked from auto-import, not called subscribed, nothing left queued", JSON.stringify({ q9, st9 }));
  out(urls().length === n2 && !todo.slice(t2).some((x) => x.current?.id === "700000009"), "…nothing opened in Steam, nothing in the Steam to-do", `${urls().length - n2} opened`);
  // "Use the Steam app" with no Steam client here and a usable sign-in: the download subscribes with the sign-in (the Steam
  // app's backup), Steam's files finish it, nothing opened in Steam
  {
    await setS({ workshopDownloadMode: "steamapp" });
    const n14 = urls().length, t14 = todo.length;
    const p14 = download("700000014");
    let sub14 = false;
    for (let i = 0; i < 100 && !sub14; i++) { await sleep(100); sub14 = (await subCalls("700000014")).includes("subscribe"); }
    drop("700000014");
    const r14 = await Promise.race([p14, sleep(20000).then(() => null)]), b14 = r14 ? await r14.json().catch(() => null) : null;
    out(r14?.status === 200 && b14?.workshopId === "700000014" && sub14 && urls().length === n14 && !todo.slice(t14).some((x) => x.current?.id === "700000014"),
      "Use the Steam app, no Steam client, signed in: the sign-in subscribes, the download finishes, nothing opened in Steam",
      `${r14?.status} | ${(await subCalls("700000014")).join(" ")} | ${urls().length - n14} opened | ${fs.readFileSync(`${T}/backend.log`, "utf8").split("\n").filter((l) => /700000014/.test(l)).slice(-3).join(" / ")}`);
    await setS({ workshopDownloadMode: "subscribe" });
  }
  // an item already subscribed (its folder in the Workshop folder, nothing queued): copied, never subscribed or unsubscribed
  drop("700000010");
  const r10 = await oneOff("700000010"), b10 = await r10.json().catch(() => null);
  await sleep(500);
  out(r10.status === 200 && ownCopy(b10, "700000010") && (await subCalls("700000010")).length === 0 && !(unsubState().Blocked ?? []).includes("700000010")
    && (await wsState("700000010"))?.subscribed === true,
    "one-off of a subscribed item (Subscribe with Steam login): its own copy, the subscription untouched", `${r10.status} ${JSON.stringify(b10).slice(0, 160)} | ${(await subCalls("700000010")).join(" ")}`);
  // cooldown hold (Helpers/SteamCooldownHold.cs): Steam refuses the first download's subscribe (a 429, Retry-After 4 s: the
  // app-wide cooldown); it and the downloads after it (a one-off among them) stay queued, each card told so with how long is
  // left, nothing sent meanwhile; one cancelled while held leaves the queue and is never sent; at the end they go again by
  // themselves, in the order they came, and finish — never "Download failed: Steam rate-limited the request"
  {
    const HELD = "Held: Steam is limiting requests from this connection";
    const [a, b, c, gone] = ["700000020", "700000021", "700000022", "700000023"];
    const held = (id) => (dlEv[pageUrl(id)] ?? []).find((e) => e.status === HELD);
    const ended = {};
    const track = (id, p) => p.then(async (r) => (ended[id] = { status: r.status, body: await r.json().catch(() => null) }), () => (ended[id] = "aborted"));
    await realFetch(process.env.FAKE + "/__ratelimit?after=4");
    const t0 = Date.now();
    const pa = track(a, download(a));
    const heldA = await until(() => !!held(a) || !!ended[a], 8000);
    const pb = track(b, download(b));
    await sleep(150);
    const pc = track(c, oneOff(c));
    const ac = new AbortController();
    const pg = track(gone, download(gone, ac.signal));
    const heldAll = await until(() => [b, c, gone].every((id) => !!held(id) || !!ended[id]), 5000);
    const sentWhileHeld = [...(await subCalls(b)), ...(await subCalls(c)), ...(await subCalls(gone))];
    const ms = held(a)?.cooldownMs;
    out(heldA && heldAll && [a, b, c, gone].every((id) => !!held(id) && !ended[id]) && sentWhileHeld.length === 0
      && typeof ms === "number" && ms > 0 && ms <= 4000,
      "cooldown hold: a download Steam's cooldown refuses (and the ones after it, a one-off too) stays queued — download-progress says it's held with cooldownMs, nothing sent meanwhile",
      `${JSON.stringify(Object.fromEntries([a, b, c, gone].map((id) => [id, held(id) ?? ended[id] ?? (dlEv[pageUrl(id)] ?? []).map((e) => e.status)])))} | sent ${sentWhileHeld.join(" ")}`);
    ac.abort(); await pg;
    out(ended[gone] === "aborted", "…a download cancelled while held ends at once", JSON.stringify(ended[gone]));
    // the end: each subscribed again by itself, in queue order; Steam's files (the test drops them) finish each
    const went = await until(async () => (await subCalls(c)).includes("subscribe"), 15000);
    const order = (await fakeLog()).filter((e) => e.path === "/sharedfiles/subscribe" && [a, b, c].includes(e.form.id)).map((e) => e.form.id);
    out(went && Date.now() - t0 >= 3500 && JSON.stringify(order) === JSON.stringify([a, a, b, c]),
      "…at the cooldown's end they go again by themselves, in the order they came (the refused one first)", `${order.join(" ")} after ${Date.now() - t0} ms`);
    for (const id of [a, b, c]) drop(id);
    await Promise.race([Promise.all([pa, pb, pc]), sleep(20000)]);
    out([a, b, c].every((id) => ended[id]?.status === 200 && ended[id].body?.workshopId === id) && [a, b, c].every((id) => !dlErr[pageUrl(id)]),
      "…and finish into the library, none failed", JSON.stringify(Object.fromEntries([a, b, c].map((id) => [id, ended[id]?.status ?? ended[id] ?? "pending"]))) + ` ${JSON.stringify(ended[a]?.body ?? null).slice(0, 120)}`);
    await sleep(500);
    out((await subCalls(gone)).length === 0 && !(await inLib(gone)), "…the cancelled one was never sent to Steam or imported", (await subCalls(gone)).join(" "));
  }
  // signed out while a download is held: at the end it reads the sign-in again, so the cookie it had before the wait (an
  // account no longer this app's to use) is never sent — the fallback order's next step, the item's page in Steam
  {
    const HELD = "Held: Steam is limiting requests from this connection", X = "700000024";
    const authIn = fs.readFileSync(af, "utf8"), n0 = urls().length;
    const signIn = (({ SteamId, SteamAccountName, SteamSignInRejected }) => ({ SteamId, SteamAccountName, SteamSignInRejected }))(JSON.parse(fs.readFileSync(sf, "utf8")));
    await realFetch(process.env.FAKE + "/__ratelimit?after=3");
    const p = download(X);
    const heldX = await until(() => (dlEv[pageUrl(X)] ?? []).some((e) => e.status === HELD), 8000);
    const before = (await subCalls(X)).length;
    await fetch(U + "/steam/signout", { method: "POST" });
    const opened = await until(() => urls().slice(n0).some((u) => u.includes(X)), 15000);
    const after = await subCalls(X);
    out(heldX && before === 1 && opened && after.length === 1,
      "cooldown hold, signed out while held: at the end nothing is sent with the sign-in read before the wait — the item's page in Steam",
      `held ${heldX}, sent ${before} → ${after.join(" ")}, page opened ${opened}`);
    drop(X); await Promise.race([p, sleep(20000)]);
    await fetch(U + "/steam-todo/stop", { method: "POST" });
    // the sign-in as it was (the sign-out cleared the account fields too: without them a refresh token restored later would
    // be minted against the real login server)
    fs.writeFileSync(af, authIn, { mode: 0o600 });
    const s2 = Object.assign(JSON.parse(fs.readFileSync(sf, "utf8")), signIn);
    fs.writeFileSync(sf + ".t", JSON.stringify(s2)); fs.renameSync(sf + ".t", sf);
  }
  // a one-off held while the user subscribes the same item (the sidebar's Subscribe: wanted, though the cooldown refuses
  // its request): the subscription the one-off then makes is the user's — never unsubscribed after the copy
  {
    const HELD = "Held: Steam is limiting requests from this connection", Y = "700000025";
    await realFetch(process.env.FAKE + "/__ratelimit?after=3");
    const p = oneOff(Y);
    const heldY = await until(() => (dlEv[pageUrl(Y)] ?? []).some((e) => e.status === HELD), 8000);
    const rs = await fetch(U + "/workshop/subscribe", { method: "POST", headers: json, body: JSON.stringify({ workshopId: Y, title: `ws-${Y}` }) });
    const went = await until(async () => (await subCalls(Y)).filter((c) => c === "subscribe").length >= 2, 15000);
    drop(Y);
    const r = await Promise.race([p, sleep(20000).then(() => null)]);
    await sleep(2000);
    const calls = await subCalls(Y);
    out(heldY && went && r?.status === 200 && !calls.includes("unsubscribe") && !(unsubState().Pending ?? []).includes(Y),
      "cooldown hold, a one-off held while the user subscribes the same item: the subscription stays (never unsubscribed)",
      `held ${heldY}, subscribe ${rs.status}, one-off ${r?.status} | ${calls.join(" ")} | ${JSON.stringify(unsubState())}`);
  }
  fs.writeFileSync(af, authBefore, { mode: 0o600 });
}

// "Use the Steam app" with no Steam client here and no usable sign-in: the page, then Steam's files finish the download
await setMode("steamapp");
await viaSteam("700000006", "Use the Steam app, no Steam client, sign-in rejected (the page)");
await setMode("subscribe");

// cancelled from the page (the UI's Cancel aborts the request): the wait stops, a later download of it by Steam imports nothing
n0 = urls().length;
const ac = new AbortController();
const p = download("700000004", ac.signal).catch(() => "aborted");
for (let i = 0; i < 50 && urls().length === n0; i++) await sleep(100);
ac.abort(); await p; await sleep(800);
drop("700000004"); await sleep(1500);
out(urls().length === n0 + 1 && !(await inLib("700000004")), "cancelled: its page had opened, nothing imported after Steam delivers");

// a download must not hang on "Downloading…": Steam's own Workshop folder a SYMLINK to another library's — the
// standard ~/.local/share/Steam root and the WE folder setting name one folder, both polled; one shared "last size" slot
// would alternate between the two paths and never match twice. So: per path.
const std = `${process.env.HOME}/.local/share/Steam/steamapps/workshop/content`;
fs.mkdirSync(std, { recursive: true }); fs.symlinkSync(`${T}/ws/431960`, `${std}/431960`);
await viaSteam("700000005", "Workshop folder reached through a symlink");

// A preset brings its base scene (Web/PresetDownloads.cs), by the preset's own route and action, never another: through its
// page only the preset's page opens (Steam's required-items prompt fetches the base) and the base is waited for with no
// page; the sign-in subscribes the base after the preset; a one-off gets a one-off base; a base in the library is reused; a
// base that isn't a scene is never asked for. The test plays Steam's part: it drops each folder into the Workshop folder.
{
  const json = { "Content-Type": "application/json" };
  const setS = (patch) => fetch(U + "/settings", { method: "POST", headers: json, body: JSON.stringify(patch) });
  const FIX = `${process.env.ROOT}/scripts/test-fixtures/presets`;
  const wsDir = (id) => `${T}/ws/431960/${id}`;
  // a preset as Steam delivers it: one of scripts/test-fixtures/presets/ (its own id, or `fixture` with the base id rewritten to `dep`)
  const dropPreset = (id, fixture = id, dep = null) => {
    const stage = `${T}/stage-${id}`; fs.cpSync(`${FIX}/${fixture}`, stage, { recursive: true });
    if (dep) { const pj = JSON.parse(fs.readFileSync(`${stage}/project.json`, "utf8")); pj.dependency = dep; fs.writeFileSync(`${stage}/project.json`, JSON.stringify(pj)); }
    fs.renameSync(stage, wsDir(id));
  };
  const dropBase = (id) => { const stage = `${T}/stage-${id}`; fs.mkdirSync(stage, { recursive: true });
    fs.writeFileSync(`${stage}/project.json`, JSON.stringify({ type: "scene", title: `base-${id}`, file: "scene.json" }));
    fs.writeFileSync(`${stage}/scene.pkg`, Buffer.alloc(16)); fs.renameSync(stage, wsDir(id)); };
  const presetResult = (id) => ({ ...result(id), isScene: true, isPreset: true });
  const dl = (id, oneOff = false, apply = false) => fetch(U + "/download", { method: "POST", headers: json, body: JSON.stringify({ source: src, result: presetResult(id), apply, oneOff }) });
  const item = async (id) => (await lib()).find((i) => i.workshopId === id);
  const until = async (pred, ms) => { for (let i = 0; i < ms / 100; i++) { if (await pred()) return true; await sleep(100); } return !!(await pred()); };
  const settle = (p, ms = 30000) => Promise.race([p.then(async (r) => ({ status: r.status, body: await r.json().catch(() => null) })), sleep(ms).then(() => null)]);
  const subCalls = async (id) => (await fakeLog()).filter((e) => /^\/sharedfiles\/(un)?subscribe$/.test(e.path) && e.form.id === id).map((e) => e.path.slice(13));
  const order = async () => (await fakeLog()).filter((e) => /^\/sharedfiles\/(un)?subscribe$/.test(e.path)).map((e) => `${e.path.slice(13)} ${e.form.id}`);
  const beLog = () => fs.readFileSync(`${T}/backend.log`, "utf8");
  const PLAYS = null; // a preset's presetReason once its base scene is here: it plays
  const libDir = (src, id) => `${process.env.XDG_DATA_HOME}/liascape/library/${src}/${id}`;
  const own = (id) => fs.existsSync(libDir("workshop", id)) && !fs.lstatSync(libDir("workshop", id)).isSymbolicLink();

  // through the page (Subscribe with Steam login, the sign-in Steam turned down): the preset's page only; the base arrives by
  // Steam's prompt (the test drops it) → both imported
  await setS({ workshopDownloadMode: "subscribe" });
  let n0 = urls().length;
  const pA = settle(dl("3583880694"));
  await until(() => urls().slice(n0).includes("steam://url/CommunityFilePage/3583880694"), 10000);
  dropPreset("3583880694");
  const rA = await pA;
  const waitingA = await until(() => (status[pageUrl("3354740764")] ?? []).includes("Waiting for Steam to download its base scene…"), 10000);
  dropBase("3354740764");
  await until(async () => (await item("3354740764")) && (await item("3583880694"))?.presetReason === PLAYS, 15000);
  const pa = await item("3583880694"), ba = await item("3354740764");
  out(rA?.status === 200 && pa?.isPreset === true && !!ba && pa.presetReason === PLAYS,
    "preset (through its page): the preset, then its base scene once Steam delivers it — both in the library, the preset no longer needs its base",
    `${rA?.status} | preset ${JSON.stringify(pa && { r: pa.presetReason, b: pa.baseWorkshopId })} base ${!!ba}`);
  out(waitingA && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/3583880694",
    "…only the preset's page opened (Steam's required-items prompt brings the base); the base waited with no page", `${waitingA} | ${urls().slice(n0).join(" ")}`);
  // a base that never arrives: given up after LIASCAPE_WORKSHOP_WAIT_MS, the preset "Needs its base scene", no page for it
  n0 = urls().length;
  const pB = settle(dl("910000101"));
  await until(() => urls().slice(n0).includes("steam://url/CommunityFilePage/910000101"), 10000);
  dropPreset("910000101", "3009121253", "900000001");
  const rB = await pB;
  const gaveUp = await until(() => !!dlErr[pageUrl("900000001")], 30000);
  const pb = await item("910000101");
  out(rB?.status === 200 && gaveUp && pb?.presetReason === "Needs its base scene" && !(await item("900000001"))
    && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/910000101",
    "…a base Steam never delivers: given up (the wait's limit), the preset reads \"Needs its base scene\", no page for the base",
    `${rB?.status} | ${dlErr[pageUrl("900000001")] ?? "no error"} | ${pb?.presetReason} | ${urls().slice(n0).join(" ")}`);

  // through its page under "Use the Steam app" (no Steam client here, the sign-in turned down): the base Steam delivers is
  // imported as it is, never asked of the Steam client or the sign-in again (PresetDownloads.FetchAsync's Page route)
  await setS({ workshopDownloadMode: "steamapp" });
  n0 = urls().length;
  const pH = settle(dl("910000106"));
  await until(() => urls().slice(n0).includes("steam://url/CommunityFilePage/910000106"), 15000);
  dropPreset("910000106", "3009121253", "900000008");
  const rH = await pH;
  const waitingH = await until(() => (status[pageUrl("900000008")] ?? []).includes("Waiting for Steam to download its base scene…"), 10000);
  dropBase("900000008");
  await until(async () => (await item("900000008")) && (await item("910000106"))?.presetReason === PLAYS, 15000);
  const askedH = beLog().split("\n").filter((l) => /900000008: .*(the Steam app couldn't|sign-in|[Ss]ubscrib)/.test(l));
  out(rH?.status === 200 && waitingH && !!(await item("900000008")) && (await item("910000106"))?.presetReason === PLAYS && askedH.length === 0
    && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/910000106",
    "preset through its page (Use the Steam app, no client): its delivered base imported as it is, never asked of the Steam client or the sign-in again",
    `${rH?.status} | waited ${waitingH} | ${(await item("910000106"))?.presetReason} | ${askedH.join(" / ")} | ${urls().slice(n0).join(" ")}`);
  await setS({ workshopDownloadMode: "subscribe" });

  // "Subscribe with Steam login", signed in (the fake community): the preset subscribed, then its base
  const authBefore = fs.readFileSync(af, "utf8");
  fs.writeFileSync(af, JSON.stringify({ "steam-login-secure": `${process.env.FAKE_ME}||${process.env.FAKE_TOKEN}` }), { mode: 0o600 });
  await setS({ workshopDownloadMode: "subscribe" });
  n0 = urls().length;
  const pC = settle(dl("3420428971"));
  await until(async () => (await subCalls("3420428971")).includes("subscribe"), 10000);
  dropPreset("3420428971");
  const rC = await pC;
  const subB = await until(async () => (await subCalls("3419466417")).includes("subscribe"), 10000);
  dropBase("3419466417");
  await until(async () => (await item("3419466417")) && (await item("3420428971"))?.presetReason === PLAYS, 15000);
  const ord = await order();
  const iP = ord.indexOf("subscribe 3420428971"), iB = ord.indexOf("subscribe 3419466417");
  out(rC?.status === 200 && subB && iP >= 0 && iB > iP && !!(await item("3419466417")) && (await item("3420428971"))?.presetReason === PLAYS && urls().length === n0,
    "preset (Subscribe with Steam login): Steam is asked to subscribe the preset, then its base; both imported, nothing opened", `${rC?.status} | ${ord.join(", ")}`);
  // "Download & apply" of a preset whose base isn't here: the answer waits for the base its download fetches, then applies;
  // scene support is off here (and the player a stub), so the apply refuses: it answers the item with why it isn't applied
  // — never a 500 "Download failed"
  const pG = settle(dl("910000105", false, true));
  await until(async () => (await subCalls("910000105")).includes("subscribe"), 10000);
  dropPreset("910000105", "3420428971", "900000007");
  const subG = await until(async () => (await subCalls("900000007")).includes("subscribe"), 10000);
  const early = await Promise.race([pG.then(() => "answered"), sleep(1500).then(() => "waiting")]);
  dropBase("900000007");
  const rG = await pG;
  out(rG?.status === 200 && subG && early === "waiting" && rG.body?.videoPath?.endsWith("/910000105") && rG.body?.notApplied === 'Turn on "Play scenes" in Settings to play scenes'
    && (status[pageUrl("910000105")] ?? []).includes("Getting its base scene…") && !!(await item("900000007")),
    "…download & apply: waits for its base (\"Getting its base scene…\"), then answers the preset with why it isn't applied, not a failure",
    `${rG?.status} ${early} | ${JSON.stringify(rG?.body && { error: rG.body.error, notApplied: rG.body.notApplied })} | ${(status[pageUrl("910000105")] ?? []).join(" / ")}`);
  // its base already in the library (3354740764, above): reused — never subscribed, downloaded or duplicated
  const pE = settle(dl("3520333138"));
  await until(async () => (await subCalls("3520333138")).includes("subscribe"), 10000);
  dropPreset("3520333138");
  const rE = await pE;
  const reused = await until(() => /3520333138: its base 3354740764 is in the library/.test(beLog()), 10000);
  await sleep(500);
  out(rE?.status === 200 && reused && (await subCalls("3354740764")).length === 0 && (await lib()).filter((i) => i.workshopId === "3354740764").length === 1
    && (await item("3520333138"))?.presetReason === PLAYS,
    "…a base already in the library: reused, never subscribed again or duplicated", `${rE?.status} | reused ${reused} | ${(await subCalls("3354740764")).join(" ")}`);
  // a base that isn't a scene: never asked for; the preset reads why
  const pF = settle(dl("910000103"));
  await until(async () => (await subCalls("910000103")).includes("subscribe"), 10000);
  dropPreset("910000103", "3583880694", "900000005");
  const rF = await pF;
  await until(async () => (await item("910000103"))?.presetReason === "Its base is a web wallpaper, not a scene", 10000);
  await sleep(500);
  out(rF?.status === 200 && (await item("910000103"))?.presetReason === "Its base is a web wallpaper, not a scene" && (await subCalls("900000005")).length === 0
    && !(await item("900000005")),
    "…a web base: never asked for, the preset reads \"Its base is a web wallpaper, not a scene\"", `${rF?.status} | ${(await item("910000103"))?.presetReason} | ${(await subCalls("900000005")).join(" ")}`);
  // "Download without subscribing": a one-off preset gets a one-off base — both the library's own copies, both let go
  const pD = settle(dl("3009121253", true));
  await until(async () => (await subCalls("3009121253")).includes("subscribe"), 10000);
  dropPreset("3009121253");
  const rD = await pD;
  const subD = await until(async () => (await subCalls("2932157836")).includes("subscribe"), 10000);
  dropBase("2932157836");
  await until(async () => (await item("2932157836")) && (await subCalls("2932157836")).includes("unsubscribe") && (await subCalls("3009121253")).includes("unsubscribe"), 15000);
  out(rD?.status === 200 && subD && own("3009121253") && own("2932157836") && !fs.existsSync(libDir("local", "2932157836"))
    && (await subCalls("3009121253")).join(" ") === "subscribe unsubscribe" && (await subCalls("2932157836")).join(" ") === "subscribe unsubscribe"
    && (await item("3009121253"))?.presetReason === PLAYS,
    "…one-off: the preset and its base each the library's own workshop/<id> copy, each unsubscribed once copied",
    `${rD?.status} | own ${own("3009121253")} ${own("2932157836")} | ${(await subCalls("3009121253")).join(" ")} / ${(await subCalls("2932157836")).join(" ")}`);
  // Subscribe (the sidebar's, nothing imported) of a preset whose base is neither subscribed nor in the library: its base too
  const rS = await fetch(U + "/workshop/subscribe", { method: "POST", headers: json, body: JSON.stringify({ workshopId: "910000101", title: "p" }) });
  const subS = await until(async () => (await subCalls("900000001")).includes("subscribe"), 10000);
  out(rS.status === 200 && (await subCalls("910000101")).includes("subscribe") && subS,
    "Subscribe of a preset (Subscribe with Steam login): its base scene is subscribed too", `${rS.status} | ${(await subCalls("900000001")).join(" ")}`);
  // unsubscribing the preset (the Browse sidebar's Unsubscribe: Delete from source for a library item) never unsubscribes its base
  const rU = await fetch(U + "/workshop/unsubscribe", { method: "POST", headers: json, body: JSON.stringify({ workshopId: "3420428971", title: "p" }) });
  const unsubP = await until(async () => (await subCalls("3420428971")).includes("unsubscribe"), 15000);
  await sleep(1000);
  out(rU.status === 200 && unsubP && !(await subCalls("3419466417")).includes("unsubscribe") && !!(await item("3419466417")),
    "unsubscribing a preset (Unsubscribe = Delete from source): its base stays subscribed and in the library", `${(await subCalls("3420428971")).join(" ")} / base ${(await subCalls("3419466417")).join(" ")}`);
  // a Delete from source whose trash fails for one item (its saved entry in the trash can't be written: the 250-byte folder name
  // makes `<key>.meta.json` longer than a file name may be) keeps that item, and keeps it subscribed: its unsubscribe leaves the
  // queue (AppOps.DeleteFromSource's Withdraw), so the drain sends only the sibling's. Guard: this test
  {
    const KEEP = "960000002", GONE = "960000001", longKey = "k".repeat(250);
    const impDir = `${process.env.XDG_DATA_HOME}/liascape/library/imported`;
    for (const key of ["dfs-ok", longKey]) { fs.mkdirSync(`${impDir}/${key}`, { recursive: true }); fs.copyFileSync(`${T}/clip.mp4`, `${impDir}/${key}/${key}.mp4`); }
    const idxFile = `${impDir}/index.json`;
    const idx = fs.existsSync(idxFile) ? JSON.parse(fs.readFileSync(idxFile, "utf8")) : {};
    idx["dfs-ok"] = { title: "dfs-ok", workshopId: GONE }; idx[longKey] = { title: "dfs-long", workshopId: KEEP };
    fs.writeFileSync(`${idxFile}.tmp`, JSON.stringify(idx)); fs.renameSync(`${idxFile}.tmp`, idxFile);
    const both = [await item(GONE), await item(KEEP)];
    // the failing item's trash takes 8 s (LIASCAPE_TEST_TRASH_SLOW, a big batch's): longer than the Undo window, and meanwhile
    // another unsubscribe starts a drain, which sends every queued id past its hold. The long item's must not be one of them.
    // An explicit drain (POST /workshop/drain, which skips every Undo window) runs meanwhile too: the trash's own hold is
    // not an Undo window and stays. Each drain must be seen while the trash still runs, or the check proved nothing.
    let trashDone = false;
    const pF = fetch(U + "/workshop/delete-from-source", { method: "POST", headers: json, body: JSON.stringify({ items: both }) })
      .finally(() => { trashDone = true; });
    await sleep(6500);
    await fetch(U + "/workshop/unsubscribe-keep", { method: "POST", headers: json, body: JSON.stringify({ workshopId: "960000003" }) });
    await fetch(U + "/workshop/drain", { method: "POST" });
    const midDrain = await until(async () => (await subCalls("960000003")).includes("unsubscribe"), 5000) && !trashDone;
    if (!midDrain) out(false, "…a drain while the batch is still being trashed (proved nothing: it came after the trash)", `trash done ${trashDone}`);
    const rF = await pF;
    const bF = await rF.json().catch(() => null);
    out(both.every(Boolean) && rF.status === 200 && JSON.stringify((bF?.failed ?? []).map((f) => f.title)) === '["dfs-long"]' && !!(await item(KEEP)) && !(await item(GONE)),
      "Delete from source of two items, one whose trash entry can't be saved: the answer names it in `failed`, it stays in the library, the other is trashed",
      `${rF.status} ${JSON.stringify(bF?.failed)} | kept ${!!(await item(KEEP))} other trashed ${!(await item(GONE))}`);
    await fetch(U + "/workshop/drain", { method: "POST" });
    const sentF = await until(async () => (await subCalls(GONE)).includes("unsubscribe"), 15000);
    await sleep(1000);
    const uq = JSON.parse(fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`, "utf8"));
    const queued = [...(uq.Pending ?? []), ...(uq.Blocked ?? [])];
    out(midDrain && sentF && (await subCalls(KEEP)).length === 0 && !queued.includes(KEEP),
      "…its subscription is kept, even when another drain ran while the batch was still being trashed: no unsubscribe sent for it, its id in neither queue list, while the other's unsubscribe is sent",
      `drain meanwhile ${midDrain} | other:${(await subCalls(GONE)).join(" ")} | kept: ${(await subCalls(KEEP)).join(" ")} | queue ${JSON.stringify(queued)}`);
    // the Browse sidebar's Unsubscribe of that same item (subscribed here first): the answer says it stayed, and its
    // subscription does (AppOps.DeleteFromSource's rule), which /workshop/state goes on saying
    const post = async (p, b) => { const r = await fetch(U + p, { method: "POST", headers: json, body: JSON.stringify(b) }); return { status: r.status, body: await r.json().catch(() => null) }; };
    const subscribed = async () => (await post("/workshop/state", { ids: [KEEP] })).body?.[KEEP]?.subscribed;
    const depth = async () => (await (await fetch(U + "/library/undo-depth")).json()).depth;
    await post("/workshop/subscribe", { workshopId: KEEP, title: "dfs-long" });
    const before = [await subscribed(), await depth()];
    const rB = await post("/workshop/unsubscribe", { workshopId: KEEP, title: "dfs-long" });
    const after = [await subscribed(), await depth()];
    await fetch(U + "/workshop/drain", { method: "POST" });
    await sleep(3000);
    const uqB = JSON.parse(fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`, "utf8"));
    out(before[0] === true && rB.status === 200 && rB.body?.inLibrary === true && JSON.stringify((rB.body?.failed ?? []).map((f) => [f.title, f.videoPath.endsWith(`${longKey}.mp4`)])) === '[["dfs-long",true]]'
      && rB.body.undo?.depth === before[1] && after[1] === before[1] && !!(await item(KEEP)),
      "the Browse sidebar's Unsubscribe of an item whose trash fails: the answer names it in `failed`, no Undo step, it stays in the library",
      `${rB.status} ${JSON.stringify(rB.body)} | subscribed before ${before[0]} | undo ${before[1]} → ${after[1]} | kept ${!!(await item(KEEP))}`);
    out(after[0] === true && !(await subCalls(KEEP)).includes("unsubscribe") && ![...(uqB.Pending ?? []), ...(uqB.Blocked ?? [])].includes(KEEP),
      "…it is still subscribed: no unsubscribe sent even by an explicit drain, its id in neither queue list, its state still says so",
      `state ${after[0]} | sent: ${(await subCalls(KEEP)).join(" ")} | queue ${JSON.stringify(uqB)}`);
    // the same for an item whose folder can't be moved to the trash (read-only, which the suite's own uid can't pass): kept and
    // still subscribed, by both routes, until it can be moved
    const RO = "960000004", OK = "960000005", roDir = `${impDir}/dfs-ro`;
    for (const key of ["dfs-ro", "dfs-ok2"]) { fs.mkdirSync(`${impDir}/${key}`, { recursive: true }); fs.copyFileSync(`${T}/clip.mp4`, `${impDir}/${key}/${key}.mp4`); }
    const idx2 = JSON.parse(fs.readFileSync(idxFile, "utf8"));
    idx2["dfs-ro"] = { title: "dfs-ro", workshopId: RO, volume: 33 }; idx2["dfs-ok2"] = { title: "dfs-ok2", workshopId: OK };
    fs.writeFileSync(`${idxFile}.tmp`, JSON.stringify(idx2)); fs.renameSync(`${idxFile}.tmp`, idxFile);
    fs.chmodSync(roDir, 0o555);
    const queue = () => { const q = JSON.parse(fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`, "utf8")); return [...(q.Pending ?? []), ...(q.Blocked ?? [])]; };
    const titles = (r) => JSON.stringify((r.body?.failed ?? []).map((f) => f.title));
    const kept = async () => (await item(RO))?.volumeOverride === 33 && JSON.parse(fs.readFileSync(idxFile, "utf8"))["dfs-ro"]?.volume === 33;
    const rR = await post("/workshop/delete-from-source", { items: [await item(RO), await item(OK)] });
    const keptR = await kept();
    await fetch(U + "/workshop/drain", { method: "POST" });
    const sentR = await until(async () => (await subCalls(OK)).includes("unsubscribe"), 15000);
    const rR2 = await post("/workshop/unsubscribe", { workshopId: RO, title: "dfs-ro" });
    const keptR2 = await kept();
    await fetch(U + "/workshop/drain", { method: "POST" });
    await sleep(3000);
    out(rR.status === 200 && titles(rR) === '["dfs-ro"]' && keptR && !(await item(OK)) && rR2.status === 200 && titles(rR2) === '["dfs-ro"]' && keptR2,
      "Delete from source, then the Browse sidebar's Unsubscribe, of an item whose folder can't be moved: `failed` names it, it stays in the library with its details, the other is trashed",
      `${rR.status} ${titles(rR)} kept ${keptR} | ${rR2.status} ${titles(rR2)} kept ${keptR2} | other trashed ${!(await item(OK))}`);
    out(sentR && !(await subCalls(RO)).includes("unsubscribe") && !queue().includes(RO),
      "…it is still subscribed: no unsubscribe sent even by an explicit drain, its id in neither queue list, while the other's is sent",
      `other: ${(await subCalls(OK)).join(" ")} | sent: ${(await subCalls(RO)).join(" ")} | queue ${JSON.stringify(queue())}`);
    fs.chmodSync(roDir, 0o755);
    // a Delete from source that fails as a whole: a watched folder's item, and settings.json can't be written (a folder in its
    // place), so nothing is deleted. Steam must not hear of it, or it would take the files the item plays
    {
      const SET = "960000006", cfg = `${process.env.XDG_CONFIG_HOME}/liascape/settings.json`;
      fs.mkdirSync(`${impDir}/dfs-set`, { recursive: true }); fs.copyFileSync(`${T}/clip.mp4`, `${impDir}/dfs-set/dfs-set.mp4`);
      const idx3 = JSON.parse(fs.readFileSync(idxFile, "utf8"));
      idx3["dfs-set"] = { title: "dfs-set", workshopId: SET, sourceUrl: `import:${T}/watched/dfs-set.mp4`, watchedFrom: `${T}/watched` };
      fs.writeFileSync(`${idxFile}.tmp`, JSON.stringify(idx3)); fs.renameSync(`${idxFile}.tmp`, idxFile);
      const it = await item(SET);
      fs.renameSync(cfg, `${cfg}.away`); fs.mkdirSync(cfg);
      let rS;
      try { rS = await post("/workshop/delete-from-source", { items: [it] }); } finally { fs.rmdirSync(cfg); fs.renameSync(`${cfg}.away`, cfg); }
      const queuedS = queue().includes(SET);
      await fetch(U + "/workshop/drain", { method: "POST" });
      await sleep(3000);
      out(!!it && rS.status !== 200 && !!(await item(SET)) && !queuedS && !(await subCalls(SET)).includes("unsubscribe"),
        "a Delete from source that fails as a whole (settings.json can't be written): the item stays, and no unsubscribe is queued or sent for it",
        `${rS.status} | there before ${!!it}, after ${!!(await item(SET))} | queued ${queuedS} | sent: ${(await subCalls(SET)).join(" ")}`);
    }
    // an Undo that can't put the item back (the library folder read-only): an unsubscribe not sent yet stays taken back, one
    // Steam had done stays done until the Undo that brings the item back, which subscribes it again
    const undo = async () => { const r = await post("/library/undo", {}); return JSON.stringify([r.body?.ok, (r.body?.failed ?? []).map((f) => f.title)]); };
    const locked = async (fn) => { fs.chmodSync(impDir, 0o555); try { return await fn(); } finally { fs.chmodSync(impDir, 0o755); } };
    const calls0 = (await subCalls(RO)).length, since = async () => (await subCalls(RO)).slice(calls0).join(" ");
    await post("/workshop/delete-from-source", { items: [await item(RO)] });
    const u1 = await locked(undo);
    await fetch(U + "/workshop/drain", { method: "POST" });
    await sleep(3000);
    const early = { undo: u1, sent: await since(), queued: queue().includes(RO), again: await undo(), back: await kept(), sentAfter: await since() };
    out(early.undo === '[false,["dfs-ro"]]' && early.sent === "" && !early.queued && early.again === "[true,[]]" && early.back && early.sentAfter === "",
      "an Undo that can't put the item back, before its unsubscribe is sent: it never is, and the Undo that works brings it back still subscribed", JSON.stringify(early));
    await post("/workshop/delete-from-source", { items: [await item(RO)] });
    await fetch(U + "/workshop/drain", { method: "POST" });
    const sent = await until(async () => (await since()) === "unsubscribe", 15000);
    await until(async () => { const q = JSON.parse(fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`, "utf8")); return !(q.Pending ?? []).includes(RO); }, 10000);
    const u2 = await locked(undo);
    await sleep(3000);
    const late = { sent, undo: u2, asked: await since(), blocked: queue().includes(RO), again: await undo() };
    late.resub = await until(async () => (await since()) === "unsubscribe subscribe", 15000);
    late.back = await kept(); late.queued = queue().includes(RO);
    out(late.sent && late.undo === '[false,["dfs-ro"]]' && late.asked === "unsubscribe" && late.blocked && late.again === "[true,[]]" && late.resub && late.back && !late.queued,
      "…after Steam unsubscribed it: not subscribed again while it's in the trash, but by the Undo that brings it back", JSON.stringify(late));
  }
  fs.writeFileSync(af, authBefore, { mode: 0o600 });
}
ws.close();
EOF
(cd "$T" && U=$U T=$T ROOT=$ROOT FAKE=$FAKE FAKE_ME=$FAKE_ME FAKE_TOKEN=$FAKE_TOKEN XDG_CONFIG_HOME=$XDG_CONFIG_HOME timeout 300 node drive.mjs) > "$T/drive.log" 2>&1; rc=$?
cat "$T/drive.log" | sed 's/^/      /'
p=$(grep -c '^PASS' "$T/drive.log"); f=$(grep -c '^FAIL' "$T/drive.log")
PASS=$((PASS + p)); FAIL=$((FAIL + f))
[ $rc = 0 ] || bad "drive.mjs exited $rc"
grep -q "steamcommunity.com/sharedfiles/subscribe\|finalizelogin" "$T/backend.log" && bad "the backend log mentions a subscribe / finalizelogin request"
echo "== backend log (workshop lines)"; grep -E "workshop:|steam:|error:" "$T/backend.log" | sed 's/^/      /' | tail -12

stopbe "$BP"; BP=""
fi

echo "== 2b. unsubscribes Steam refuses, items subscribed again on Steam"
privhome "$T/h2b"
mkdir -p "$T/ws2/431960"; : > "$T/xdg-open.urls"
printf '{"WorkshopDownloadMode":"subscribe","WorkshopFolder":"%s","AutoAddWeWallpapersToLibrary":true,"NoAudio":true}\n' \
  "$T/ws2/431960" > "$XDG_CONFIG_HOME/liascape/settings.json"
(umask 077; printf '{"steam-login-secure":"%s||%s"}' "$FAKE_ME" "$FAKE_TOKEN" > "$XDG_CONFIG_HOME/liascape/steam-auth.json")
for phase in first; do
  if [ $phase != down ]; then
    rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
    (cd /tmp && LIASCAPE_TEST_NO_NETWORK=1 LIASCAPE_WORKSHOP_POLL_MS=300 LIASCAPE_STEAM_CM_FIXTURE=$T/cm.json LIASCAPE_STEAM_COMMUNITY=$FAKE \
      exec "$DOTNET" "$DLL" serve >> "$T/backend2b.log" 2>&1) & BP=$!
    for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
    U2=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port" 2>/dev/null)
    for _ in $(seq 1 50); do curl -sf -m 2 "$U2/health" >/dev/null && break; sleep 0.1; done
  fi
  (cd "$T" && U=${U2:-} T=$T FAKE=$FAKE timeout 200 node "$ROOT/scripts/test-fixtures/drive-unsub.mjs" $phase) > "$T/unsub-$phase.log" 2>&1; rc=$?
  sed 's/^/      /' "$T/unsub-$phase.log"
  PASS=$((PASS + $(grep -c '^PASS' "$T/unsub-$phase.log"))); FAIL=$((FAIL + $(grep -c '^FAIL' "$T/unsub-$phase.log")))
  [ $rc = 0 ] || bad "drive-unsub.mjs $phase exited $rc"
  if [ $phase != down ]; then stopbe "$BP"; BP=""; fi
done
echo "== backend 2b log (workshop lines)"; grep -E "workshop:|error:" "$T/backend2b.log" | sed 's/^/      /' | tail -12
if [ "${LIASCAPE_SS_ONLY:-}" = unsub ]; then echo "RESULT pass=$PASS fail=$FAIL"; [ $FAIL = 0 ]; exit; fi

echo "== 3. Workshop download through the Steam client (a FAKE steamclient.so — no Steam)"
CC=${CC:-$(command -v cc || command -v gcc || true)}
if [ -z "$CC" ]; then bad "no C compiler for the fake steamclient.so"; else
"$CC" -shared -fPIC -O1 -o "$T/steamclient.so" "$ROOT/scripts/test-fixtures/fake_steamclient.c" || bad "the fake steamclient.so didn't build"
privhome "$T/h3"
mkdir -p "$T/ws3/431960" "$T/steamlib"
: > "$T/xdg-open.urls"
printf '{"WorkshopDownloadMode":"steamapp","WorkshopFolder":"%s","AutoAddWeWallpapersToLibrary":false,"NoAudio":true}\n' \
  "$T/ws3/431960" > "$XDG_CONFIG_HOME/liascape/settings.json"
# no tail (a 0 ms heartbeat): with no window beating, every Steam-client child lets go right after its operation, so the
# checks below see one connection per operation (how long it is held otherwise: scripts/test-steam-app-hold.sh)
(cd /tmp && LIASCAPE_TEST_NO_NETWORK=1 LIASCAPE_STEAM_APP_BEAT_MS=0 LIASCAPE_WORKSHOP_POLL_MS=300 LIASCAPE_STEAM_CM_FIXTURE=$T/cm.json LIASCAPE_STEAM_COMMUNITY=$FAKE LIASCAPE_STEAM_CLIENT_LIB=$T/steamclient.so FAKE_UGC_DIR=$T/steamlib FAKE_UGC_CLIP=$T/clip.mp4 \
  exec "$DOTNET" "$DLL" serve > "$T/backend3.log" 2>&1) & BP3=$!
for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP3 2>/dev/null || break; sleep 0.1; done
U3=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port" 2>/dev/null)
for _ in $(seq 1 50); do curl -sf -m 2 "$U3/health" >/dev/null && break; sleep 0.1; done
cp "$ROOT/scripts/test-fixtures/drive-steam-client.mjs" "$T/drive3.mjs"
(cd "$T" && U=$U3 T=$T ROOT=$ROOT FAKE=$FAKE XDG_CONFIG_HOME=$XDG_CONFIG_HOME timeout $((420 + 50 * ${FAKE_UGC_OPEN_DELAY_MS:-0} / 1000)) node drive3.mjs) > "$T/drive3.log" 2>&1; rc=$?
sed 's/^/      /' "$T/drive3.log"
p=$(grep -c '^PASS' "$T/drive3.log"); f=$(grep -c '^FAIL' "$T/drive3.log")
PASS=$((PASS + p)); FAIL=$((FAIL + f))
[ $rc = 0 ] || bad "drive3.mjs exited $rc"
echo "== backend 3 log (workshop lines)"; grep -E "workshop:|error:" "$T/backend3.log" | sed 's/^/      /' | tail -8
fi

echo "== 4. steam-selftest against a PRIVATE Secret Service (dbus-run-session + gnome-keyring-daemon — never the session's)"
if command -v secret-tool >/dev/null && command -v gnome-keyring-daemon >/dev/null && command -v dbus-run-session >/dev/null \
   && command -v dbus-send >/dev/null; then
  privhome "$T/h4"; chmod 700 "$XDG_RUNTIME_DIR"
  # its own bus (dbus-run-session's, under /tmp) and its own keyring daemon (HOME / XDG_RUNTIME_DIR private: its keyrings and
  # control socket are this test's); the login keyring created + unlocked with a throwaway password (an empty one makes none)
  (unset DBUS_SESSION_BUS_ADDRESS GNOME_KEYRING_CONTROL SSH_AUTH_SOCK; cd /tmp && timeout 240 dbus-run-session -- bash -c '
    printf "hermetic-test-pw" | gnome-keyring-daemon --foreground --unlock --components=secrets > "$HOME/gkd.log" 2>&1 & K=$!
    for _ in $(seq 1 50); do
      dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.NameHasOwner string:org.freedesktop.secrets 2>/dev/null \
        | grep -q "boolean true" && break; sleep 0.1
    done
    LIASCAPE_TEST_EXPECT_SECRETS=keyring "$0" "$1" steam-selftest; rc=$?
    # after the selftest signed out: nothing of ours left in the keyring
    for n in steam-refresh-token steam-access-token steam-login-secure; do
      secret-tool lookup application liascape name $n >/dev/null 2>&1 && { echo "LEFT IN KEYRING: $n"; rc=1; }
    done
    kill $K; wait $K 2>/dev/null; exit $rc' "$DOTNET" "$DLL") > "$T/selftest4.log" 2>&1; rc=$?
  grep -E "^(ok|FAIL)|LEFT IN KEYRING|secrets:" "$T/selftest4.log" | grep -iE "secret|keyring|FAIL|migration|sign-out|stub" | sed 's/^/      /'
  [ $rc = 0 ] && grep -q "STEAM-SELFTEST PASS" "$T/selftest4.log" && grep -q "secrets: Secret Service" "$T/selftest4.log" \
    && ok "steam-selftest on a private Secret Service (gnome-keyring)" || { bad "steam-selftest on a private Secret Service (rc $rc)"; tail -8 "$T/selftest4.log"; }
  [ -f "$T/h4/.local/share/keyrings/login.keyring" ] && ok "…the private keyring was the one used (\$HOME/.local/share/keyrings/login.keyring)" \
    || bad "…no private login.keyring was created"
else
  echo "      SKIP — needs secret-tool (libsecret), gnome-keyring-daemon, dbus-run-session, dbus-send (the stub-secret-tool part of § 1 still ran)"
fi
# the backends only (LIASCAPE_TEST_NO_NETWORK=1 on their serve lines): steam-selftest checks its own refusals ("no network")
echo "== no real network"
rn=$(lp_real_network "$T/backend.log" "$T/backend3.log")
[ -z "$rn" ] && ok "no call to a real server (none refused, no Steam session)" \
  || { bad "real network: $(awk '{n += $1} END {print n}' <<<"$rn") call(s) to real servers:"; echo "$rn"; }
echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
