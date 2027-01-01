// The item sidebar on both tabs (components/ItemSide.tsx: one component, the same parts, order and actions for the same item)
// and the hidden cards — `scripts/test-ui-matrix.sh --probe probe-hidden.js` (the matrix's hermetic stack).
// docs/decisions.md § "One sidebar for an item, the same on both tabs", § "Left click does the tab's main action,
// right click opens the item sidebar".
// Hide, Unhide and Undo go to the stack's own backend (GET / POST /hidden, POST /library/undo: its hidden.json); the
// Workshop's list (with the library's scene s1 among its results), the subscription state, every apply, unsubscribe and
// delete, and the Workshop's community pieces are answered by a script injected before the page's own (recorded, never
// reaching the stack's backend: its library and its player stay as they are, but for undo:*, whose deletes are real and
// undone). Real input: right-clicks, clicks, Ctrl-clicks
// and keys through webContents.sendInputEvent.
//   menu:none        a real right-click on a Library card and on a Workshop card opens the sidebar on it and NO menu at the
//                    pointer (sampled for 500 ms), requests nothing
//   same:parts       the library's Workshop scene s1 opened in the Library and in Browse: the sidebar's blocks in the same order,
//                    the one skeleton (the info pills, the action area, Made by, Presets, About, the tiles, Playback, Scene
//                    properties, Comments), the info pills (facts only) in the same order; Browse's "Show in Library" is an
//                    icon under the close button, never a chip. Shots hidden-same-lib.png, hidden-same-browse.png (side by side)
//   same:actions     s1 in both: one split button, Play | Unsubscribe (its right-click: "Unsubscribe without deleting"), the
//                    same tiles with the same words (no Favourite tile: the favourites pill is the toggle), no subscription
//                    card, no line under the buttons; its Unsubscribe posts the Library's own /workshop/delete-from-source
//                    [s1] from either tab. A Workshop result the library doesn't hold: "Subscribe and apply" and "Subscribe"
//                    (their right-click: the one-off download), no Unsubscribe, no card, no line under them
//   same:play        s1 in both: Play and a click on the picture each apply it (POST /apply {s1's path})
//   unsub:browse     a Workshop result Steam keeps subscribed that the library doesn't hold: "Download and apply" / "Download"
//                    and an Unsubscribe → POST /workshop/unsubscribe {940000}; one not subscribed: Subscribe, no Unsubscribe
//   unsub:signedOut  signed out under "Subscribe with Steam login": both tabs' Unsubscribe are on, with no reason, and
//                    post the same unsubscribe
//   unsub:undo       the Library's and Browse's Unsubscribe of an item the library holds: the top bar's Undo shows from the
//                    unsubscribe's own answer (its `undo`), and an older count read afterwards doesn't take it away
//   unsub:failed     Browse's Unsubscribe of an item whose files the trash didn't take (ws-1, which the page doesn't know is in
//                    the library, and the library's s1): the error modal says it couldn't be deleted, that it stays in the
//                    library and stays subscribed, the whole sentence on screen until it's dismissed; no Undo; its card is
//                    still in the Library. Shots hidden-unsub-failed-*.png
//   unsub:readFails  the same two unsubscribed for good while every later GET /library fails: the status bar says
//                    "Unsubscribing from …. Undo brings it back.", never "Couldn't unsubscribe", with Undo, and the error
//                    modal says the library couldn't be read
//   unsub:bar        the same two unsubscribed while the backend takes s1 off the playlist: the page's bar follows, and its next
//                    save doesn't bring s1 back
//   bar:elsewhere    a delete and its Undo asked outside the page (another window, a script): the open page's bar loses the tile
//                    and gets it back in its place; with k3 taken off the bar just before the delete, the page's save keeps that
//                    edit and never brings the deleted item back as an empty tile
//   bar:leaving      a tile leaving the bar for a delete, made here or outside the page, keeps its title and picture in every
//                    frame of its exit; a saved playlist that names a deleted wallpaper, loaded, leaves no empty tile and
//                    Undo puts it where that playlist has it. Shot hidden-bar-leaving.png
//   bar:twice        one wallpaper deleted twice. k1 again while its first delete is still on its way: that one failing never
//                    shows its tile again, and Undo puts it back where it was. k2 deleted, undone before that delete's answer,
//                    k3 taken off the bar, k2 deleted and undone again: it is on the bar, shown and saved, before and after the late answer
//   undo:heldReads   every answer to the page's GET /library and /library/undo-depth held back: a delete of two cards at once
//                    and of one each bring up the top bar's Undo, and Undo takes it away again; then the held answers
//                    arrive, the oldest last (Undo to offer, the cards gone): no Undo comes back and no card leaves. While they are
//                    held: the deleted cards are gone, and the status bar says "Deleted …" (through the now-playing line's
//                    refresh, as when the deleted item played); after the Undo they are back, with "Restored …"
//   undo:cards       a library read asked before a delete, answered after it, doesn't bring the card back; a delete's answer
//                    that comes after the Undo of that delete takes no card away
//   undo:readFails   GET /library fails after a delete of one, its Undo, and a delete of two of which one stays: "Deleted: …"
//                    / "Restored: …" in the status bar with the read's own error in the modal, under "Couldn't delete …" for
//                    the one that stayed, each sentence whole on screen, Undo there; the one that stayed is back in its place on the playlist bar and in the saved playlist, the other
//                    off it. Shot hidden-undo-readfails.png
//   undo:fails       the library's folder read-only when k1's delete is undone (a real failure of the stack's backend): the
//                    error modal says k1 is still in the trash, whole on screen; no "Restored", no card, k1 not on the
//                    playlist bar, Undo still there. Dismissed, a second try says it alone; writable again, Undo brings k1
//                    back in its place, with no modal. Shot hidden-undo-fails.png
//   undo:taken       another item in the library under k1's name when k1's delete is undone: the error modal says so, whole on
//                    screen; that one gone, Undo brings k1 back. Shot hidden-undo-taken.png
//   trash:restore    k1 and k2 deleted for real, then Settings → Housekeeping → "Deleted wallpapers and playlists" counts them and its dialog
//                    lists them newest first with a picture, when and how big; k1 ticked and restored: its row fades out through
//                    in-between opacities, its card and its place on the bar are back, the dialog says so, k2 stays; the top bar's
//                    Undo then brings k2 alone. Its bg-live fill lets the wallpaper through. Shots hidden-trash-*.png
//   trash:taken      a wallpaper put in the library under deleted k1's name: its row has no tick and says why, Select all takes
//                    the other alone; the folder in the library keeps its bytes. Shot hidden-trash-taken.png
//   trash:empty      the last one restored: the empty list's words come, the row's button says "Nothing deleted" and is off;
//                    Escape closes the dialog. Motion off (:off): the row and the dialog fade, nothing moves
//   trash:unread     the deleted wallpapers' list slow, then a 500: the row's button never says "Nothing deleted", it says it is
//                    reading, then that it couldn't, and a click reads again and shows how many there are
//   trash:playlist   a saved playlist and k1 deleted: the button and the dialog count both, the playlist's row stands apart (its own
//                    mark in the accent, "Playlist", how many wallpapers); restored, its row fades out through in-between
//                    opacities, the dialog says so, it is saved byte for byte, its Undo step is gone and k1's stays; with
//                    Settings open the page's own delete of it and that delete's Undo move the count, with no reload. bg-live. Shots hidden-trash-playlist-*.png
//   trash:playlist:off    the same restore with motion off: the row fades, nothing moves
//   trash:playlistKept    one whose name is saved again and one that can't be read: no tick, each says why; Select all and Restore
//                    bring the third alone; both files stay. Shot hidden-trash-playlist-kept.png
//   trash:playlistSmall   the same three in a 560 × 430 window: the dialog, its buttons and every row's words within it. Shot
//                    hidden-trash-playlist-small.png
//   bar:failed       the request itself fails (a 500; no answer): a delete, a delete whose answer comes late with the bar edited
//                    meanwhile, an unsubscribe, "Unsubscribe without deleting" and an Undo each say so, the first three in the
//                    item's sidebar too, whose Retry works once the backend does; every card stays, the bar shown and the one saved
//                    keep every wallpaper in its place and the edit. A delete done all the same (its answer lost) leaves no
//                    empty tile. Browse's Unsubscribe says so on its card. Shots hidden-bar-failed-*.png
//   error:keys       the error modal takes the keyboard from the Undo that failed: Enter answers it and asks for no second Undo, the
//                    button has the focus back. One that comes while the search field is typed in: Enter leaves it up, Escape
//                    closes it, the field has the focus back
//   error:behind     an error that comes while the deleted wallpapers' dialog covers it: the focus stays in that dialog, Enter dismisses
//                    nothing unseen; Escape closes the dialog, then the error
//   hide:undoHeld    /library/undo-depth never answers: Hide still brings up Undo, and Undo brings the card back and goes
//   hide:lib         the sidebar's Hide on a Library card: the card leaves (fading, per frame), the sidebar closes, the status
//                    says "Hidden: k1. Undo brings it back.", the stack's /hidden holds its path, a reload keeps it hidden; the
//                    top bar's Undo brings it back ("Unhidden: k1", /hidden empty). Shot hidden-hide-lib.png (mid-leave)
//   hide:look        the Hide tile in the tiles' material: a fill of its own and an accent icon glow; no-glow: no glow; bg-live:
//                    its own fill over the wallpaper; motion off: a hover moves nothing. Shots hidden-tile*.png
//   hide:multi       three Ctrl-selected cards: the sidebar of one of them says "Hide 3" and hides all three (one Undo brings
//                    all three back); a card outside the selection: "Hide"
//   hide:filter      the Library's filter column has no Hidden row until a card is hidden; then Yours → Hidden: ✓ shows only
//                    the hidden card, its sidebar says "Unhide", which shows it in the grid again (/hidden empty), and the
//                    view says "No wallpapers match these filters"; ✕ / off leave hidden cards out. Shot hidden-filter.png
//   hide:browse      the Workshop: Hide leaves the card out of the list; the column's Hidden row ✓ shows it (no /browse
//                    request) with Unhide in its sidebar; off: the list again without it
//   hide:web         a web source alone: Browse's column has no Hidden row until one of its cards is hidden; then the Sources
//                    section and Yours → Hidden alone (Browse's own rows, over every source), ✓ shows the card; Unhide and the
//                    row off: the Hidden row goes again
//   text:hideTile    the Hide tile's words in place as the selection holding its card grows (components/SwapText.tsx,
//                    EaseNumber.tsx): "Hide" → "Hide 2" swaps (motion on the old words leave upwards, the new rise in; off a
//                    cross-fade, nothing moves), "Hide 2" → "Hide 3" rolls the number alone; picture hidden-text-hidetile.png
//   text:selNote     the sidebar head's "applies to N selected": a Ctrl-click that adds a card rolls N in place (off: a
//                    cross-fade), the words around it stay. 1 ↔ 2 selected: the note rises in and fades out through in-between
//                    opacities and the panel's body glides with the head (off: the note only fades, the body takes its place
//                    at once); a card taken off and put back while the note fades keeps it and moves nothing. Pictures
//                    hidden-text-selnote-in.png, -out.png
// Screenshots: <LIASCAPE_OUT>/hidden-*.png. Exit 1 on any FAIL. LIASCAPE_ONLY = a regex over the cell names.
const { app, BrowserWindow } = require("electron");
const MO = require("./motion-off"); // SwapText / EaseNumber frames (SWAP_SAMPLE, judgeSwap)
const { cellGate } = require("./thermal-gate"); // each cell waits while the system SSD is hot (test-ui-matrix.sh). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");
const path = require("path");

const E = process.env;
const U = E.LIASCAPE_URL;
const { withToken, authHeaders } = require("./api-auth"); // the backend's API token (.claude/rules/backend/api.md § Security)
const OUT = E.LIASCAPE_OUT;
const { warnReads } = require("./warn-contrast"); // every warning readable in every theme
const ONLY = require("./cell-filter")(E); // --only, and on a parallel stack its share of the cells (cell-filter.js)
const BS = require("./browse-source"); // Browse's sources: the /browse/many shim over this probe's /browse stub, only(name)
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const J = JSON.stringify;
app.setPath("userData", path.join(OUT, "electron-user-data"));

async function http(method, p, body) {
  const r = await fetch(U + p, { method, headers: authHeaders({ "Content-Type": "application/json" }), body: body === undefined ? undefined : J(body) });
  let json = null; try { json = await r.json(); } catch { /* empty */ }
  return { status: r.status, json };
}
const setSettings = (patch) => http("POST", "/settings", patch); // a partial body merges (PATCH)
// nothing hidden on the stack's backend (each cell starts from it)
async function unhideAll() {
  const h = (await http("GET", "/hidden")).json ?? { library: {}, browse: {} };
  for (const scope of ["library", "browse"]) {
    const keys = Object.keys(h[scope] ?? {});
    if (keys.length) await http("POST", "/hidden", { scope, unhide: keys });
  }
}

// the facts the library's s1 and its Workshop result share (the stack's index has none of them: /library is patched)
const S1 = { description: "A scene for the probe", tags: ["Anime", "Everyone"], resolution: "1920 x 1080" };

// runs in the page before its own scripts (every load)
const STUB = `(() => {
  const st = { calls: [], browses: 0 };
  window.__st = st;
  const status = JSON.parse(localStorage.getItem("__probe_hid_status") || "null")
    ?? { signedIn: true, rejected: false, accountName: "probe", daysLeft: 200, mode: "subscribe", usable: true };
  const OrigWS = window.WebSocket, sockets = [];
  window.WebSocket = class extends OrigWS { constructor(...a) { super(...a); sockets.push(this); } };
  window.__fakeWs = (type, payload) => { let n = 0; for (const s of sockets) if (s.readyState === 1 && s.onmessage) { s.onmessage({ data: JSON.stringify({ type, payload }) }); n++; } return n; };
  const S1 = ${J(S1)};
  const items = Array.from({ length: 6 }, (_, i) => ({ title: "ws-" + (i + 1), thumbnailUrl: "", animatedThumbnailUrl: null,
    pageUrl: "https://steamcommunity.com/sharedfiles/filedetails/?id=" + (940000 + i), resolution: "1920 x 1080", isScene: false,
    workshopId: String(940000 + i), addedAt: null, description: "fake", authorName: "probe", fileSizeBytes: 1000,
    subscriptions: 10 + i, favorites: 5 + i, tags: ["Anime"], trailerKnown: true }));
  // the library's Workshop scene s1 as a Workshop result (the same item on both tabs: same:*)
  items.push({ title: "s1", thumbnailUrl: "", animatedThumbnailUrl: null, pageUrl: "https://steamcommunity.com/sharedfiles/filedetails/?id=900000001",
    isScene: true, workshopId: "900000001", addedAt: null, authorName: "probe", authorId: "76561190000000007", fileSizeBytes: 2000,
    subscriptions: 11, favorites: 6, trailerKnown: true, ...S1 });
  const f = window.fetch.bind(window);
  // while a cell sets window.__hold, the answers to the page's library reads wait here for __release (the oldest last): each
  // read whole first, so none keeps one of the page's 6 connections to the API
  const held = [];
  const late = (r) => r.text().then((t) => new Promise((go) => {
    const answer = () => go(new Response(t, { status: r.status, headers: r.headers }));
    if (window.__hold) held.push(answer); else answer(); }));
  window.__held = () => held.length;
  window.__releaseOldest = () => held.shift()?.();
  window.__release = async () => { window.__hold = false; const n = held.length;
    while (held.length) { held.pop()(); await new Promise((s) => setTimeout(s, 50)); } return n; };
  window.fetch = (u, o = {}) => {
    const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0];
    const m = (o.method || "GET").toUpperCase();
    const res = (b, s = 200) => Promise.resolve(new Response(b == null ? "" : JSON.stringify(b), { status: s, headers: b == null ? {} : { "Content-Type": "application/json" } }));
    if (p === "/steam/status") return res(status);
    if (p === "/steam-todo") return res({ finished: true });
    // the Workshop's list (a web source's comes from the stack's own fixture); every list read counted
    if (p === "/browse" && m === "POST") { st.browses++; const b = JSON.parse(o.body); if (b.filter) return res(b.page > 1 || b.list ? [] : items); }
    // the subscription state a cell sets (window.__wsState), every apply, unsubscribe and delete recorded, never reaching the backend
    if (p === "/workshop/state" && m === "POST") {
      const ids = JSON.parse(o.body).ids || [], s = window.__wsState || {}, r = {};
      st.calls.push({ p, body: { ids } });
      for (const id of ids) r[id] = s[id] ?? { subscribed: false, pending: null, inLibrary: false, onDisk: false };
      return res(r);
    }
    // a removal's or an Undo's request that fails, __reqFail: "away" = no answer, "lost" = done but no answer, else a 500 with
    // these words; __reqLate holds it back until __reqGo()
    const no = window.__reqFail;
    if (no && m === "POST" && ["/library/trash", "/library/undo", "/workshop/delete-from-source", "/workshop/unsubscribe", "/workshop/unsubscribe-keep"].includes(p)) return (async () => {
      if (no === "lost") await f(u, o);
      if (window.__reqLate) await new Promise((go) => { window.__reqGo = go; });
      if (no === "away" || no === "lost") throw new TypeError("Failed to fetch");
      return res({ error: no }, 500);
    })();
    // a real trash, but for the titles in __trashFail: those stay, and the answer names them; __trashLate holds its answer
    // until __trashGo()
    if (p === "/library/trash" && window.__realTrash) return (async () => {
      const its = JSON.parse(o.body).items, no = window.__trashFail || [];
      const a = await (await f(u, { ...o, body: JSON.stringify({ items: its.filter((i) => !no.includes(i.title)) }) })).json();
      if (window.__trashLate) await new Promise((go) => { window.__trashGo = go; });
      return res({ ...a, failed: its.filter((i) => no.includes(i.title)).map((i) => ({ videoPath: i.videoPath, title: i.title })) });
    })();
    // the deleted wallpapers' list: __probe_hid_trash "hold" = no answer until __trashRead(), "fail" = a 500
    if (p === "/library/trash" && m === "GET") {
      const how = () => localStorage.getItem("__probe_hid_trash");
      const answer = () => how() === "fail" ? res({ error: "what you deleted can't be read" }, 500) : f(u, o);
      return how() === "hold" ? new Promise((go) => { (window.__trashReads ??= []).push(go); }).then(answer) : answer();
    }
    if (p === "/library/undo-depth") return window.__noDepth ? new Promise(() => {}) : f(u, o).then(late);
    if ((p === "/workshop/unsubscribe" || p === "/workshop/delete-from-source" || p === "/workshop/drain" || p === "/library/trash" || p === "/apply" || p === "/download") && m === "POST") {
      st.calls.push({ p, body: o.body ? JSON.parse(o.body) : null });
      const undo = window.__undo; // the Undo stack a cell has the answer carry: the item was in the library
      if (window.__unsubFail && p !== "/workshop/drain") { // the trash failed for it: nothing trashed, the answer names it
        const failed = p.endsWith("source") ? JSON.parse(o.body).items.map((i) => ({ videoPath: i.videoPath, title: i.title })) : window.__unsubFail;
        return res({ inLibrary: true, batch: "x", unsubscribeInMs: 5000, failed, undo });
      }
      return res(p.endsWith("source") ? { batch: "", unsubscribeInMs: 5000, undo } : p.endsWith("unsubscribe") ? { inLibrary: !!undo, batch: null, unsubscribeInMs: 5000, undo } : p === "/apply" ? null : { batch: "" });
    }
    if (p === "/hidden" && m === "POST") st.calls.push({ p, body: JSON.parse(o.body) });
    // the Workshop's community pieces: a creator, counts, the favourite, no comments
    if (p === "/workshop/creator") return res({ steamId: "76561190000000007", name: "Probe Creator", avatar: null });
    if (p === "/workshop/counts") return res({ subscriptions: 11, favorites: 6 });
    if (p === "/workshop/favorite" && m === "GET") return res({ signedIn: true, favorited: false });
    if (p === "/workshop/comments") return res({ signedIn: true, owner: "76561190000000007", total: 0, start: 0, comments: [] });
    if (p === "/workshop/one-off") return res({ route: "steamapp", missing: null });
    // the library: s1 on the Workshop with S1's facts; which Workshop items Steam keeps subscribed: __probe_hid_sub = { workshopId: true }
    if (p === "/library" && m === "GET") {
      st.libs = (st.libs || 0) + 1;
      if (window.__libFail) return res({ error: window.__libFail }, 500);
      const sub = JSON.parse(localStorage.getItem("__probe_hid_sub") || "{}");
      return f(u, o).then((r) => r.json()).then((list) => res(list.map((x) => {
        let y = x.workshopId === "900000001" ? { ...x, ...S1, offWorkshop: false } : x;
        if (x.workshopId && x.workshopId in sub) y = { ...y, subscribed: sub[x.workshopId] };
        return y; }))).then(late);
    }
    if (p === "/detail" && m === "POST") return res({ title: "x", previewUrl: "", downloadUrl: "" });
    return f(u, o);
  };
})();`;

let win;
const js = (code) => win.webContents.executeJavaScript(code);
const page = (code) => js(`(async () => { ${code} })()`);
const send = (e) => win.webContents.sendInputEvent(e);
async function key(k, mods = []) { send({ type: "keyDown", keyCode: k, modifiers: mods }); send({ type: "keyUp", keyCode: k, modifiers: mods }); await sleep(80); }
async function shot(name) { const img = await win.webContents.capturePage(); fs.writeFileSync(path.join(OUT, `hidden-${name}.png`), img.toPNG()); }
const mvTo = async (x, y, ms = 0) => { send({ type: "mouseMove", x: Math.round(x), y: Math.round(y) }); if (ms) await sleep(ms); };
const clickAt = async (x, y, button = "left", modifiers = []) => {
  await mvTo(x, y, 60);
  send({ type: "mouseDown", x: Math.round(x), y: Math.round(y), button, clickCount: 1, modifiers }); await sleep(40);
  send({ type: "mouseUp", x: Math.round(x), y: Math.round(y), button, clickCount: 1, modifiers });
};
const calls = () => js(`window.__st.calls`);
async function waitFor(fn, ms = 3000) { const t0 = Date.now(); let v; while (Date.now() - t0 < ms) { v = await fn(); if (v) return v; await sleep(60); } return v; }
// how many samples lie strictly between the first and the last value (an animation passes through them; a jump doesn't)
const between = (xs, eps = 1.5) => { const ys = xs.filter((x) => x != null); if (ys.length < 2) return 0; const a = ys[0], b = ys.at(-1);
  const lo = Math.min(a, b) + eps, hi = Math.max(a, b) - eps; return ys.filter((y) => y > lo && y < hi).length; };

// a fresh page: the filters as a new install has them (no Hidden row on), the status a cell wants, the libraries' subscriptions
async function load({ status = null, sub = null } = {}) {
  await js(`for (const k of ["libFilter", "browseFilter", "weLocalFilter", "webFilter", "libFilterHidden", "browseFilterHidden"]) localStorage.removeItem("liascape." + k);
    localStorage.setItem("liascape.libFilterHidden", "true"); localStorage.setItem("liascape.browseFilterHidden", "true");
    ${status ? `localStorage.setItem("__probe_hid_status", ${J(J(status))});` : `localStorage.removeItem("__probe_hid_status");`}
    ${sub ? `localStorage.setItem("__probe_hid_sub", ${J(J(sub))});` : `localStorage.removeItem("__probe_hid_sub");`} true`).catch(() => {});
  await win.loadURL(withToken(U + "/"));
  for (let i = 0; i < 100; i++) { if (await js(`document.querySelectorAll('.tab').length`) >= 3) break; await sleep(100); }
  for (let i = 0; i < 50; i++) { if (await js(`window.__fakeWs ? window.__fakeWs("noop", null) : 0`) > 0) break; await sleep(100); }
  await sleep(300);
}
async function tab(name) { await page(`[...document.querySelectorAll(".tab")].find((e) => e.textContent.trim() === ${J(name)})?.click();`); await sleep(600); }
const GRID = (lib) => (lib ? ".lib-scroll" : ".scroll:not(.lib-scroll)");
const cardBox = (t, lib = true) => page(`const c = [...document.querySelectorAll("${GRID(lib)} .card:not([data-leaving]):not(.skel-card)")].find((x) => x.querySelector('[data-title="${t}"]'));
  if (!c) return null; c.scrollIntoView({ block: "center" }); await new Promise((r) => setTimeout(r, 120));
  const r = c.querySelector(".thumb-wrap").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 3 };`);
const titles = (lib = true) => page(`return [...document.querySelectorAll("${GRID(lib)} .card:not([data-leaving]):not(.skel-card) [data-title]")].map((e) => e.dataset.title).sort();`);
const MENU = "[data-ctx-menu]";
const SIDE = ".side-panel:not(.closing)";
const sideTitle = () => js(`document.querySelector("${SIDE} [data-side-title]")?.textContent.trim() ?? null`);
// what the user is told: the Library's line, on the other tabs the notice under the screen carousel
const status = () => js(`(() => { const l = document.querySelector(".status"); return (l?.getClientRects().length ? l : document.querySelector(".topbar > [data-notice=screens]"))?.textContent ?? ""; })()`);
const hidden = async () => (await http("GET", "/hidden")).json;
// a real right-click on card `t`: its sidebar (waited for)
async function openSide(t, lib = true) {
  const b = await cardBox(t, lib); if (!b) return null;
  await clickAt(b.x, b.y, "right");
  await waitFor(async () => (await sideTitle()) === t && await js(`!!document.querySelector("${SIDE} .side-body:not(.wait)")`), 3000);
  await sleep(250);
  return b;
}
// a real click on the sidebar's element `sel` (scrolled into view first)
async function sideClick(sel, button = "left") {
  const r = await page(`const e = document.querySelector("${SIDE} ${sel}"); if (!e) return null; e.scrollIntoView({ block: "center" });
    await new Promise((r) => setTimeout(r, 150)); const b = e.getBoundingClientRect(); return { x: b.x + b.width / 2, y: b.y + b.height / 2 };`);
  if (!r) return false;
  await clickAt(r.x, r.y, button); await sleep(450);
  return true;
}
const hideTile = () => js(`document.querySelector("${SIDE} [data-side-hide]")?.textContent.trim() ?? null`);
const menuItems = () => js(`[...document.querySelectorAll("${MENU}:not(.closing) [role=menuitem]")].map((b) => b.dataset.ctxItem)`);
const undoBtn = () => js(`(() => { const b = document.querySelector('.topbar button[aria-label="Undo"]'); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
const modalText = () => js(`document.querySelector(".err-modal .err-text")?.textContent ?? null`);
// The sentence that starts with `head`, wherever the page says it, and whether the user can read all of it: every word inside
// the window, opaque, and hit where it's drawn (an ellipsis's cut-off end, a scrolled-away line or a panel over it isn't)
const readable = (head) => js(`(() => {
  const head = ${JSON.stringify(head)}, walk = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT);
  let best = null;
  for (let n; (n = walk.nextNode());) {
    const at = n.data.indexOf(head); if (at < 0) continue;
    const end = n.data.indexOf("\\n\\n", at), text = n.data.slice(at, end < 0 ? undefined : end), el = n.parentElement;
    let op = 1; for (let e = el; e; e = e.parentElement) op *= +getComputedStyle(e).opacity;
    const cut = [];
    for (const m of text.matchAll(/\\S+/g)) {
      const r = document.createRange(); r.setStart(n, at + m.index); r.setEnd(n, at + m.index + m[0].length);
      const rects = [...r.getClientRects()];
      const seen = rects.some((b) => b.width > 0 && b.height > 0) && rects.every((b) => [b.left + 1, b.right - 1].every((x) => { const h = document.elementFromPoint(x, b.top + b.height / 2); return !!h && (h === el || el.contains(h)); }));
      if (!seen) cut.push(m[0]);
    }
    const got = { text, whole: !cut.length && op > 0.99, cut: cut.join(" "), op, w: el.clientWidth, win: innerWidth };
    if (!best || got.whole) best = got;
  }
  return best;
})()`);
// `want` whole on screen (the modal's own zoom over), else what's wrong with it
const unreadable = async (want, head = want.slice(0, 24)) => {
  let r = null;
  if (await waitFor(async () => { r = await readable(head); return r?.whole && r.text === want; }, 3000)) return null;
  return !r ? `nothing on screen says "${head}…"` : `${r.whole ? "" : `can't be read whole (${r.w} px wide in a ${r.win} px window, opacity ${r.op}, unseen: "${r.cut}")`}${r.text === want ? "" : ` it says ${JSON.stringify(r.text)} (want ${JSON.stringify(want)})`}`;
};
const dismissModal = async () => { await page(`document.querySelector(".err-modal .btn")?.click();`); return waitFor(async () => (await modalText()) === null, 4000); };
// a click on card `t`'s own Delete
const delCard = (t) => page(`[...document.querySelectorAll(".lib-scroll .card:not([data-leaving])")].find((c) => c.querySelector('[data-title="${t}"]')).querySelector(".del").click();`);
const barShown = () => js(`[...document.querySelectorAll(".pl-item:not([data-leaving])")].map((e) => e.dataset.title)`);
// the bar's × on tile `t`
const offBar = (t) => page(`[...document.querySelectorAll(".pl-item:not([data-leaving])")].find((e) => e.dataset.title === "${t}").querySelector(".pl-remove").click();`);
// the library's cards back as they were: every Undo step the cell's deletes left taken
async function undoAll() { while (((await http("GET", "/library/undo-depth")).json?.depth ?? 0) > 0) if (!(await http("POST", "/library/undo")).json?.ok) break; }
async function openFilters(lib) { await page(`const t = document.querySelector('[data-sortsplit] [data-wf-toggle][data-wf-page="${lib ? "library" : "browse"}"]'); if (t && t.getAttribute("aria-expanded") !== "true") t.click();`); await sleep(500); }
async function closeFilters(lib) { await page(`const t = document.querySelector('[data-sortsplit] [data-wf-toggle][data-wf-page="${lib ? "library" : "browse"}"]'); if (t && t.getAttribute("aria-expanded") === "true") t.click();`); await sleep(500); }
const hiddenRow = () => js(`(() => { const r = [...document.querySelectorAll(".wf-col:not(.closing) .wf-row")].find((x) => x.dataset.wfTag === "@hidden"); return r ? { text: r.textContent.trim() } : null; })()`);
// Yours' rows: Browse's own ("shared": Hidden, over every source) and the Workshop section's (In my library, Favourites)
const yoursRows = () => js(`[...document.querySelectorAll('.wf-col:not(.closing) :is([data-wf-group="shared"], [data-wf-group="yours"]) .wf-row')].map((x) => x.dataset.wfTag)`);
const seg = async (s) => { await page(`[...document.querySelectorAll(".wf-col:not(.closing) .wf-row")].find((x) => x.dataset.wfTag === "@hidden")?.querySelector('[data-seg="${s}"]')?.click();`); await sleep(600); };
async function browseSource(pred) {
  const srcs = (await http("GET", "/sources")).json;
  const s = srcs.find(pred);
  if (!s) return null;
  await tab("Browse");
  await page(`await ${BS.only(J(s.name))};`);
  await waitFor(() => page(`return document.querySelectorAll("${GRID(false)} .card:not(.skel-card):not([data-leaving])").length > 0;`), 6000);
  await sleep(400);
  return s;
}
const WS = (s) => s.supportsTagFilter && s.available;
const WEB = (s) => !s.supportsTagFilter && !s.supportsLocalFilter && s.available;

// the open sidebar as the parity cells compare it: its body's blocks, the hero's chips, the actions' words
const SIDE_SHAPE = `(() => { const b = document.querySelector("${SIDE} .side-body"); if (!b) return null;
  const part = (k) => k.dataset.sidePart ?? (k.matches(".side-hero") ? "hero" : k.matches(".ws-creator-row") && k.querySelector("[data-ws-creator]") || k.matches("[data-ws-creator]") ? "creator"
    : k.matches("[data-ws-presets]") || k.querySelector("[data-ws-presets]") ? "presets" : k.matches("[data-ws-base]") || k.querySelector("[data-ws-base]") ? "base"
    : k.matches("[data-side-crash]") ? "crash" : k.matches("[data-preset-note]") ? "notice" : k.matches("[data-sec]") ? k.dataset.sec
    : k.matches("[data-scene-props]") ? "props" : k.matches("[data-ws-comments]") ? "comments" : k.matches("[data-side-sub]") ? "subcard" : k.matches("[data-tip]") ? "tip" : "?" + k.className);
  const chip = (e) => e.matches("[data-in-library]") ? "inlib" : e.matches("[data-side-looping]") ? "looping" : e.matches(".side-chip") ? "type"
    : e.dataset.sideStat ?? e.dataset.sideRow ?? (e.matches("[data-side-author]") ? "author" : null);
  const hero = b.querySelector(":scope > .side-hero");
  const chips = hero ? [...hero.querySelectorAll(".side-chip, .side-pill, [data-in-library]")].filter((e) => !e.parentElement.closest("[data-in-library]") && getComputedStyle(e).display !== "none")
    .map(chip).filter((x) => x) : [];
  // a control's shown words (a two-faced one's hidden faces, data-off, left out)
  const words = (sel) => [...b.querySelectorAll(sel)].map((e) => { const c = e.cloneNode(true); for (const x of c.querySelectorAll("[data-off]")) x.remove(); return c.textContent.trim(); });
  return { parts: [...b.children].map(part), chips, cta: words(".side-cta .side-go"), tiles: words('[data-side-part="tiles"] > *'),
    subCard: !!b.querySelector("[data-side-sub]"), line: !!b.querySelector("[data-side-get-hint], [data-side-get-why], .side-cta-note"),
    play: !!document.querySelector("${SIDE} [data-side-play]"), showInLib: !!document.querySelector("${SIDE} .side-head-tools [data-show-in-library]"),
    favToggle: !!b.querySelector(":scope > .side-hero button[data-side-stat=favorites][data-ws-fav]") }; })()`;
// the one skeleton (docs/decisions.md § "One sidebar for an item, the same on both tabs")
const ORDER = ["hero", "crash", "notice", "cta", "tip", "creator", "presets", "base", "about", "tiles", "playback", "tip", "props", "comments"];
// in ORDER's order, each block at most where ORDER has it (a one-time tip sits under the action area or under Playback)
const inOrder = (xs) => { let at = -1; for (const x of xs) { at = ORDER.indexOf(x, at + 1); if (at < 0) return false; } return true; };

app.whenReady().then(async () => {
  win = new BrowserWindow({ show: true, useContentSize: true, width: 1400, height: 900, webPreferences: { backgroundThrottling: false } });
  await win.loadURL("about:blank");
  win.webContents.debugger.attach("1.3");
  await win.webContents.debugger.sendCommand("Page.enable");
  await win.webContents.debugger.sendCommand("Page.addScriptToEvaluateOnNewDocument", { source: BS.SHIM + STUB });
  const results = [];
  const { listing } = require("./cell-list");
  const cell = async (name, fn) => {
    if (listing(name)) return;
    if (ONLY && !ONLY.test(name)) return;
    await cellGate();
    let v;
    await unhideAll();
    try { v = await Promise.race([fn(), sleep(90000).then(() => ["ERROR the cell took over 90 s"])]); } catch (e) { v = [`ERROR ${e.message}`]; }
    await unhideAll();
    results.push({ name, v });
    console.log(`${v.length ? "FAIL" : "PASS"}  ${name}`);
    for (const x of v) console.log(`        - ${x}`);
  };
  const SIGNED_OUT = { signedIn: false, rejected: false, accountName: "", daysLeft: null, mode: "subscribe", usable: false };
  // the web sources' lists (the stack's fixture file, read per request; emptied again at the end): four cards each
  const FIX = E.LIASCAPE_WEB_SOURCES_FIXTURE;
  // s1 in the Library and in Browse: the sidebar's shape on each (a fresh page per tab)
  const bothTabs = async (opts = {}) => {
    await load(opts); await tab("Library");
    if (!(await openSide("s1"))) return { err: "no sidebar on the Library's s1 — proved nothing" };
    await sleep(900);
    const lib = await js(SIDE_SHAPE);
    await shot("same-lib");
    await load(opts);
    if (!(await browseSource(WS))) return { err: "no Workshop source — proved nothing" };
    if (!(await openSide("s1", false))) return { err: "no sidebar on Browse's s1 — proved nothing" };
    await sleep(900);
    const br = await js(SIDE_SHAPE);
    await shot("same-browse");
    return { lib, br };
  };
  try {
    const webs = ((await http("GET", "/sources")).json ?? []).filter(WEB);
    if (FIX) fs.writeFileSync(FIX, J(Object.fromEntries(webs.map((s, k) => [s.name, [1, 2, 3, 4].map((i) => ({ title: `web-${k}-${i}`, thumbnailUrl: "",
      pageUrl: `https://web-${k}.invalid/w/${i}`, isScene: false, resolution: "1920 x 1080" }))]))));
    // the app's own origin first: load() keeps its switches in that origin's localStorage
    await win.loadURL(withToken(U + "/"));
    await setSettings({ morphs: true, glows: true, liveWallpaperBehindAllTabs: false, autoAddWeWallpapersToLibrary: true, workshopDownloadMode: "subscribe", settingsLevel: "standard" });

    await cell("menu:none", async () => {
      const v = [];
      await load(); await tab("Library");
      for (const [t, lib] of [["k1", true], ["ws-1", false]]) {
        if (!lib && !(await browseSource(WS))) { v.push("no Workshop source — Browse unproved"); break; }
        const b = await cardBox(t, lib);
        if (!b) { v.push(`no ${t} card — proved nothing`); continue; }
        const n0 = (await calls()).length;
        const seen = js(`new Promise((res) => { let n = 0; const t0 = performance.now(); const f = () => { if (document.querySelector(${J(MENU)})) n++;
          if (performance.now() - t0 < 500) requestAnimationFrame(f); else res(n); }; requestAnimationFrame(f); })`);
        await sleep(20);
        await clickAt(b.x, b.y, "right");
        const n = await seen;
        await sleep(300);
        const got = (await calls()).slice(n0).map((c) => c.p).filter((p) => p !== "/workshop/state");
        console.log(`        ${t}: sidebar "${await sideTitle()}", a menu in ${n} frames, requests ${J(got)}`);
        if (n) v.push(`${t}: a right-click opened a menu at the pointer (${n} frames)`);
        if (await sideTitle() !== t) v.push(`${t}: the right-click didn't open its sidebar (${await sideTitle()})`);
        if (got.length) v.push(`${t}: the right-click sent ${J(got)}`);
        await key("Escape"); await sleep(300);
      }
      return v;
    });

    await cell("same:parts", async () => {
      const v = [];
      const r = await bothTabs({ sub: { "900000001": true } });
      if (r.err) return [r.err];
      const { lib, br } = r;
      console.log(`        Library: ${J(lib.parts)} | ${J(lib.chips)}`);
      console.log(`        Browse:  ${J(br.parts)} | ${J(br.chips)}`);
      if (J(lib.parts) !== J(br.parts)) v.push(`the blocks differ: Library ${J(lib.parts)}, Browse ${J(br.parts)}`);
      for (const [k, x] of [["Library", lib], ["Browse", br]]) {
        if (!inOrder(x.parts)) v.push(`${k}: the blocks out of order ${J(x.parts)} (want ${J(ORDER)})`);
        for (const want of ["hero", "creator", "cta", "about", "tiles", "playback", "props", "comments"])
          if (!x.parts.includes(want)) v.push(`${k}: no ${want} block (${J(x.parts)})`);
        if (!x.favToggle) v.push(`${k}: the favourites pill isn't the favourite's toggle`);
      }
      if (J(lib.chips) !== J(br.chips)) v.push(`the info pills differ: Library ${J(lib.chips)}, Browse ${J(br.chips)}`);
      if (lib.showInLib || !br.showInLib) v.push(`Show in Library: Library ${lib.showInLib}, Browse ${br.showInLib} (want Browse's head alone)`);
      const CHIPS = ["type", "looping", "duration", "resolution", "age", "subscribers", "favorites", "workshop-id", "author", "size"];
      if (!br.chips.every((c, i) => CHIPS.includes(c) && (i === 0 || CHIPS.indexOf(br.chips[i - 1]) < CHIPS.indexOf(c)))) v.push(`the chips out of order ${J(br.chips)} (want ${J(CHIPS)})`);
      for (const want of ["type", "resolution", "age", "subscribers", "favorites", "workshop-id"]) if (!lib.chips.includes(want)) v.push(`no ${want} chip (${J(lib.chips)})`);
      return v;
    });

    await cell("same:actions", async () => {
      const v = [];
      const r = await bothTabs({ sub: { "900000001": true } });
      if (r.err) return [r.err];
      const { lib, br } = r;
      console.log(`        Library: cta ${J(lib.cta)} tiles ${J(lib.tiles)} card ${lib.subCard} line ${lib.line}`);
      console.log(`        Browse:  cta ${J(br.cta)} tiles ${J(br.tiles)} card ${br.subCard} line ${br.line}`);
      for (const [k, x] of [["Library", lib], ["Browse", br]]) {
        if (J(x.cta) !== J(["Play", "Unsubscribe"])) v.push(`${k}: the action area ${J(x.cta)} (want the split Play | Unsubscribe)`);
        if (x.subCard || x.line) v.push(`${k}: a subscription card (${x.subCard}) or a line under the buttons (${x.line})`);
      }
      if (J(lib.tiles) !== J(br.tiles)) v.push(`the tiles differ: Library ${J(lib.tiles)}, Browse ${J(br.tiles)}`);
      if (J(lib.tiles) !== J(["Open in file manager", "Open on Steam", "Hide"])) v.push(`the tiles ${J(lib.tiles)}`);
      // the Unsubscribe tile's right-click menu and its plain click, from either tab: the Library's own unsubscribe
      for (const t of ["Library", "Browse"]) {
        await load({ sub: { "900000001": true } });
        if (t === "Library") await tab("Library"); else if (!(await browseSource(WS))) { v.push("no Workshop source"); continue; }
        if (!(await openSide("s1", t === "Library"))) { v.push(`${t}: no sidebar on s1`); continue; }
        await sideClick("[data-unsubscribe]", "right"); await sleep(200);
        const m = await menuItems();
        if (J(m) !== J(["keep"])) v.push(`${t}: the Unsubscribe tile's menu ${J(m)} (want "Unsubscribe without deleting")`);
        await key("Escape"); await sleep(300);
        const n0 = (await calls()).length;
        await sideClick("[data-unsubscribe]"); await sleep(600);
        const got = (await calls()).slice(n0).filter((c) => c.p !== "/workshop/drain" && c.p !== "/workshop/state");
        console.log(`        ${t} Unsubscribe: ${J(got.map((c) => [c.p, c.body?.items?.map((i) => i.title)]))} | "${await status()}"`);
        if (got.length !== 1 || got[0].p !== "/workshop/delete-from-source" || J(got[0].body?.items?.map((i) => i.title)) !== J(["s1"])) v.push(`${t}: Unsubscribe posted ${J(got)}`);
      }
      // a Workshop result the library doesn't hold: Subscribe and apply / Subscribe, their one-off menu, no Unsubscribe or card
      await load();
      if (!(await browseSource(WS))) return [...v, "no Workshop source"];
      if (!(await openSide("ws-1", false))) return [...v, "no sidebar on ws-1"];
      await sleep(500);
      const x = await js(SIDE_SHAPE);
      console.log(`        ws-1: cta ${J(x.cta)} tiles ${J(x.tiles)} card ${x.subCard}`);
      if (J(x.cta) !== J(["Subscribe and apply", "Subscribe"])) v.push(`ws-1's buttons ${J(x.cta)} (want "Subscribe and apply", "Subscribe")`);
      if (x.subCard || x.line) v.push(`ws-1: a subscription card (${x.subCard}) or a line under the buttons (${x.line})`);
      if (x.play) v.push("ws-1: its picture plays (nothing to play)");
      await sideClick("[data-side-get=only]", "right"); await sleep(300);
      const m = await menuItems();
      if (J(m) !== J(["oneoff"])) v.push(`Subscribe's menu ${J(m)} (want the one-off download)`);
      await key("Escape");
      return v;
    });

    await cell("same:play", async () => {
      const v = [];
      for (const t of ["Library", "Browse"]) {
        for (const how of ["[data-side-apply]", "[data-side-play]"]) {
          await load({ sub: { "900000001": true } });
          if (t === "Library") await tab("Library"); else if (!(await browseSource(WS))) { v.push("no Workshop source"); continue; }
          if (!(await openSide("s1", t === "Library"))) { v.push(`${t}: no sidebar on s1`); continue; }
          // s1's own path, as the library lists it
          const want = (await http("GET", "/library")).json?.find((x) => x.title === "s1")?.videoPath;
          const n0 = (await calls()).length;
          if (!(await sideClick(how))) { v.push(`${t}: no ${how}`); continue; }
          await sleep(400);
          const got = (await calls()).slice(n0).filter((c) => c.p === "/apply");
          console.log(`        ${t} ${how}: ${J(got.map((c) => c.body?.path))} | "${await status()}"`);
          if (!want || got.length !== 1 || got[0].body?.path !== want) v.push(`${t}: ${how} applied ${J(got)} (want s1's path ${J(want)} once)`);
        }
      }
      return v;
    });

    await cell("unsub:browse", async () => {
      const v = [];
      await load();
      if (!(await browseSource(WS))) return ["no Workshop source — proved nothing"];
      await js(`window.__wsState = { "940000": { subscribed: true, pending: null, inLibrary: false, onDisk: true } }; true`);
      if (!(await openSide("ws-1", false))) return ["no sidebar on ws-1"];
      await sleep(500);
      let x = await js(SIDE_SHAPE);
      if (!x) return [`ws-1's sidebar shows no body (panels ${J(await js(`[...document.querySelectorAll(".side-panel")].map((e) => e.className)`))}, title ${J(await sideTitle())})`];
      console.log(`        subscribed: cta ${J(x.cta)}`);
      if (J(x.cta) !== J(["Download and apply", "Download", "Unsubscribe"])) v.push(`a subscribed item's actions ${J(x.cta)} (want Download and an Unsubscribe: being offered Subscribe says it isn't subscribed)`);
      const n0 = (await calls()).length;
      await sideClick("[data-unsubscribe-steam]"); await sleep(500);
      const un = (await calls()).slice(n0).filter((c) => c.p === "/workshop/unsubscribe").map((c) => c.body?.workshopId);
      if (J(un) !== J(["940000"])) v.push(`Unsubscribe posted ${J(un)} (want one /workshop/unsubscribe 940000)`);
      await key("Escape"); await sleep(300);
      if (!(await openSide("ws-2", false))) return [...v, "no sidebar on ws-2"];
      await sleep(500);
      x = await js(SIDE_SHAPE);
      if (J(x.cta) !== J(["Subscribe and apply", "Subscribe"])) v.push(`an item not subscribed: ${J(x.cta)}`);
      return v;
    });

    await cell("unsub:signedOut", async () => {
      const v = [];
      for (const t of ["Library", "Browse"]) {
        await load({ status: SIGNED_OUT, sub: { "900000001": true } });
        if (t === "Library") await tab("Library"); else if (!(await browseSource(WS))) { v.push("no Workshop source"); continue; }
        if (!(await openSide("s1", t === "Library"))) { v.push(`${t}: no sidebar on s1`); continue; }
        const tl = await js(`(() => { const e = document.querySelector("${SIDE} [data-unsubscribe]"); return e ? { off: e.getAttribute("aria-disabled"), text: e.textContent.trim() } : null; })()`);
        if (!tl || tl.off) v.push(`${t} signed out: the Unsubscribe tile ${J(tl)}`);
        const n0 = (await calls()).length;
        await sideClick("[data-unsubscribe]"); await sleep(600);
        if (!(await calls()).slice(n0).some((c) => c.p === "/workshop/delete-from-source")) v.push(`${t}'s Unsubscribe signed out posted ${J((await calls()).slice(n0))}`);
      }
      await shot("unsub-signedout");
      return v;
    });

    await cell("unsub:undo", async () => {
      const v = [];
      for (const [t, title, btn] of [["Library", "s1", "[data-unsubscribe]"], ["Browse", "ws-1", "[data-unsubscribe-steam]"]]) {
        await load({ sub: { "900000001": true } });
        if (t === "Library") await tab("Library"); else if (!(await browseSource(WS))) { v.push("no Workshop source"); continue; }
        // newer than any count the stack's own backend (whose stack stays empty) answers
        await js(`window.__undo = { depth: 1, version: 9e15 }; window.__wsState = { "940000": { subscribed: true, pending: null, inLibrary: false, onDisk: true } }; true`);
        if (await undoBtn()) { v.push(`${t}: Undo shows before anything was removed — proved nothing`); continue; }
        if (!(await openSide(title, t === "Library"))) { v.push(`${t}: no sidebar on ${title}`); continue; }
        await sleep(500);
        const n0 = (await calls()).length;
        if (!(await sideClick(btn))) { v.push(`${t}: no ${btn}`); continue; }
        if (!(await waitFor(async () => (await calls()).slice(n0).some((c) => c.p === "/workshop/unsubscribe" || c.p === "/workshop/delete-from-source"), 8000))) { v.push(`${t}: nothing posted — proved nothing`); continue; }
        if (!(await waitFor(undoBtn, 8000))) { v.push(`${t}: no Undo after the unsubscribe`); continue; }
        await sleep(1000); // the reads after it answer 0, with an older version
        if (!(await undoBtn())) v.push(`${t}: an older count took Undo away`);
      }
      return v;
    });

    await cell("undo:heldReads", async () => {
      const v = [];
      await load(); await tab("Library");
      const all = await titles();
      const onDisk = async () => (await http("GET", "/library")).json.map((x) => x.title).sort();
      const want = await onDisk();
      if (!["k1", "k2", "k3"].every((t) => all.includes(t))) return [`the Library shows ${J(all)} — proved nothing`];
      if (await undoBtn()) return ["Undo shows before anything was removed — proved nothing"];
      await js(`window.__realTrash = true; window.__hold = true; true`);
      try {
        for (const del of [["k2", "k3"], ["k1"]]) {
          if (del.length > 1) for (const t of del) { const b = await cardBox(t); await clickAt(b.x, b.y, "left", ["control"]); await sleep(150); }
          await delCard(del[0]);
          const gone = J(want.filter((t) => !del.includes(t)));
          if (!(await waitFor(async () => J(await onDisk()) === gone, 8000))) return [...v, `deleting ${J(del)} left ${J(await onDisk())} — proved nothing`];
          const u = await waitFor(undoBtn, 8000);
          if (!u) return [...v, `no Undo after deleting ${J(del)} while the library read is held`];
          const n = del.length, words = [n > 1 ? `Deleted ${n} wallpapers` : `Deleted: ${del[0]}`, n > 1 ? `Restored ${n} wallpapers` : `Restored: ${del[0]}`];
          if (!(await waitFor(async () => (await status()) === words[0], 2000))) v.push(`deleting ${J(del)} with the library read held: the status bar says "${await status()}" (want "${words[0]}")`);
          await js(`window.__fakeWs("wallpaper-changed", { path: null })`); await sleep(150); // a playing item's delete
          if ((await status()) !== words[0]) v.push(`the now-playing line took the place of "${words[0]}": "${await status()}"`);
          const left = await titles();
          if (del.some((t) => left.includes(t))) v.push(`deleting ${J(del)} with the library read held: the grid still shows ${J(left)}`);
          await clickAt(u.x, u.y);
          if (!(await waitFor(async () => (await status()) === words[1], 4000))) v.push(`the Undo of ${J(del)} with the library read held: the status bar says "${await status()}" (want "${words[1]}")`);
          if (!(await waitFor(async () => J(await titles()) === J(all), 2000))) v.push(`the Undo of ${J(del)} with the library read held: the grid shows ${J(await titles())}, want ${J(all)}`);
          if (!(await waitFor(async () => J(await onDisk()) === J(want), 8000))) return [...v, `Undo of ${J(del)} left ${J(await onDisk())}`];
          if (!(await waitFor(async () => !(await undoBtn()), 8000))) return [...v, `Undo of ${J(del)} still offers Undo while the library read is held`];
        }
        await sleep(500); // the last Undo's own reads are in
        const n = await js(`window.__release()`);
        if (n < 8) v.push(`only ${n} answers were held (two deletes and two Undos read both each time) — proved nothing`);
        await sleep(1000);
        if (await undoBtn()) v.push("an older count arriving last brought Undo back with nothing to undo");
        const now = await titles();
        console.log(`        ${n} answers let go, the oldest last: cards ${J(now)}`);
        if (J(now) !== J(all)) v.push(`an older library arriving last: the grid shows ${J(now)}, want ${J(all)}`);
        return v;
      } finally {
        await js(`window.__release()`).catch(() => {});
        await undoAll();
      }
    });

    await cell("undo:cards", async () => {
      const v = [];
      await load(); await tab("Library");
      const onDisk = async () => (await http("GET", "/library")).json.map((x) => x.title);
      if (!(await titles()).includes("k1")) return ["no k1 card — proved nothing"];
      try {
        // a read asked (its answer whole) before the delete
        await js(`window.__realTrash = true; window.__hold = true; window.__fakeWs("library-synced", { count: 0 }); true`);
        const n0 = await waitFor(() => js(`window.__held() >= 2 && window.__held()`), 8000); // the library and the Undo count
        if (!n0) return ["the read before the delete was never held — proved nothing"];
        await delCard("k1");
        if (!(await waitFor(async () => !(await onDisk()).includes("k1"), 8000))) return ["the delete never reached the backend — proved nothing"];
        if (!(await waitFor(async () => !(await titles()).includes("k1"), 4000))) v.push("k1's card is still there while the library read is held");
        await js(`for (let i = 0; i < ${n0}; i++) window.__releaseOldest(); true`); await sleep(1000);
        if ((await titles()).includes("k1")) v.push("a library read from before the delete brought k1's card back");
        await js(`window.__release()`); await undoAll();
        if (!(await waitFor(async () => (await titles()).includes("k1"), 8000))) return [...v, "k1's card never came back — the rest unproved"];
        // the delete's answer held until its Undo (another window's) is known here; the reads after it held too
        await sleep(500);
        await js(`window.__trashLate = true; true`);
        await delCard("k1");
        if (!(await waitFor(async () => !(await onDisk()).includes("k1") && await js(`!!window.__trashGo`), 8000))) return [...v, "the held delete never reached the backend — proved nothing"];
        if (!(await waitFor(undoBtn, 8000))) return [...v, "the page never heard of the delete's Undo step — proved nothing"];
        await undoAll();
        if (!(await waitFor(async () => (await titles()).includes("k1") && !(await undoBtn()), 8000))) return [...v, "the page never followed the Undo — proved nothing"];
        await sleep(500);
        const asked = await js(`window.__hold = true; const n = window.__st.libs; window.__trashGo(); n`);
        if (!(await waitFor(() => js(`window.__st.libs > ${asked}`), 8000))) return [...v, "the late answer asked for no library read — proved nothing"];
        await sleep(500);
        if (!(await titles()).includes("k1")) v.push("a delete's answer older than its Undo took the restored card away");
        return v;
      } finally {
        await js(`window.__trashLate = false; window.__trashGo?.(); window.__release()`).catch(() => {});
        await undoAll();
      }
    });

    await cell("undo:readFails", async () => {
      const v = [];
      const was = (await http("GET", "/playlist/state")).json;
      const lib = (await http("GET", "/library")).json, pathOf = (t) => lib.find((x) => x.title === t)?.videoPath;
      const saved = async () => ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).map((p) => lib.find((x) => x.videoPath === p)?.title ?? p);
      const WHY = "the probe's library can't be read", READ = `Couldn't read your library: ${WHY}.`;
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: ["k1", "k2", "k3"].map(pathOf) });
        await load(); await tab("Library");
        if (J(await barShown()) !== J(["k1", "k2", "k3"])) return [`the playlist bar shows ${J(await barShown())} — proved nothing`];
        await js(`window.__realTrash = true; window.__libFail = ${J(WHY)}; true`);
        const said = async (want, what, failed) => {
          const modal = failed ? `${failed}\n\n${READ}` : READ;
          const ok = await waitFor(async () => (await status()) === want && (await modalText()) === modal, 4000);
          console.log(`        ${what}: "${await status()}" | modal "${await modalText()}"`);
          if (!ok) v.push(`${what}: the status bar says "${await status()}" (want "${want}"), the modal ${J(await modalText())} (want ${J(modal)})`);
          for (const s of failed ? [failed, READ] : [READ]) { const no = await unreadable(s); if (no) v.push(`${what}: ${no}`); }
          await shot(`undo-readfails-${what.replace(/\W+/g, "-")}`);
          if (await modalText() !== null && !(await dismissModal())) v.push(`${what}: the modal didn't close`);
        };
        await delCard("k1");
        await said("Deleted: k1", "delete k1");
        if ((await titles()).includes("k1")) v.push("k1's card is still in the grid");
        let u = await waitFor(undoBtn, 4000);
        if (!u) return [...v, "no Undo after deleting k1"];
        await clickAt(u.x, u.y);
        await said("Restored: k1", "its Undo");
        if (!(await waitFor(async () => J(await barShown()) === J(["k1", "k2", "k3"]), 4000))) v.push(`after the Undo the bar shows ${J(await barShown())}`);
        if (!(await titles()).includes("k1")) v.push("k1's card isn't back after its Undo");
        // two at once, one of which stays
        await js(`window.__trashFail = ["k2"]; true`);
        for (const t of ["k2", "k3"]) { const b = await cardBox(t); await clickAt(b.x, b.y, "left", ["control"]); await sleep(150); }
        await delCard("k2");
        await said("Deleted: k3", "delete k2 and k3", "Couldn't delete k2: Liascape couldn't move it to the trash, so it stays in your library. The disk may be full, or its folder read-only.");
        if (!(await waitFor(async () => J(await barShown()) === J(["k1", "k2"]), 4000))) v.push(`the bar shows ${J(await barShown())} (want k2 kept, k3 gone)`);
        await sleep(800); // the bar's debounced save
        if (J(await saved()) !== J(["k1", "k2"])) v.push(`the saved playlist holds ${J(await saved())} (want k1, k2)`);
        const now = await titles();
        if (!now.includes("k2") || now.includes("k3")) v.push(`the grid shows ${J(now)} (want k2 kept, k3 gone)`);
        if (!(await undoBtn())) v.push("no Undo for the one that was deleted");
        return v;
      } finally {
        await js(`window.__libFail = null; true`).catch(() => {});
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("undo:fails", async () => {
      const v = [];
      const was = (await http("GET", "/playlist/state")).json;
      const lib = (await http("GET", "/library")).json, pathOf = (t) => lib.find((x) => x.title === t)?.videoPath;
      const dir = path.dirname(path.dirname(pathOf("k1"))), mode = fs.statSync(dir).mode;
      const want = "Couldn't restore k1: Liascape couldn't move it back into your library, so it's still in the trash. The disk may be full, or your library folder read-only. Undo tries again, until Liascape closes.";
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: ["k1", "k2"].map(pathOf) });
        await load(); await tab("Library");
        await js(`window.__realTrash = true; true`);
        await delCard("k1");
        if (!(await waitFor(async () => (await undoBtn()) && !(await titles()).includes("k1") && J(await barShown()) === J(["k2"]), 8000))) return ["k1's delete never showed — proved nothing"];
        fs.chmodSync(dir, 0o555);
        for (const n of ["the first Undo", "the second"]) {
          const u = await waitFor(undoBtn, 4000);
          if (!u) return [...v, `${n}: no Undo in the top bar`];
          await clickAt(u.x, u.y);
          const no = await unreadable(want);
          console.log(`        ${n}: status "${await status()}" | modal "${await modalText()}"`);
          if (no) v.push(`${n}: ${no}`);
          if (await modalText() !== want) v.push(`${n}: the modal says ${J(await modalText())}, want that sentence alone`);
          if (n === "the first Undo") await shot("undo-fails");
          if (/Restored/.test(await status())) v.push(`${n}: the status bar says "${await status()}"`);
          await sleep(800); // the reads after it
          if ((await titles()).includes("k1")) v.push(`${n}: k1's card is back though its files are in the trash`);
          if (J(await barShown()) !== J(["k2"])) v.push(`${n}: the bar shows ${J(await barShown())}, want k2 alone`);
          if (await modalText() !== null && !(await dismissModal())) v.push(`${n}: the modal didn't close`);
        }
        fs.chmodSync(dir, mode);
        const u = await waitFor(undoBtn, 4000);
        if (!u) return [...v, "no Undo once the folder is writable again"];
        await clickAt(u.x, u.y);
        if (!(await waitFor(async () => (await status()) === "Restored: k1", 4000))) v.push(`writable again: the status bar says "${await status()}"`);
        if (!(await waitFor(async () => (await titles()).includes("k1") && J(await barShown()) === J(["k1", "k2"]), 8000))) v.push(`writable again: cards ${J(await titles())}, bar ${J(await barShown())}`);
        if (await modalText() !== null) v.push(`writable again: the modal says ${J(await modalText())}`);
        if (!(await waitFor(async () => !(await undoBtn()), 8000))) v.push("Undo still shows with nothing to undo");
        return v;
      } finally {
        fs.chmodSync(dir, mode);
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("undo:taken", async () => {
      const v = [], lib = (await http("GET", "/library")).json, pathOf = (t) => lib.find((x) => x.title === t)?.videoPath;
      const dir = path.dirname(pathOf("k1"));
      let held = false;
      const want = "Couldn't restore k1: another wallpaper in your library has its name now, so it's still in the trash. Delete that one and Undo brings it back, until Liascape closes.";
      try {
        await load(); await tab("Library");
        await js(`window.__realTrash = true; true`);
        await delCard("k1");
        if (!(await waitFor(async () => (await undoBtn()) && !(await titles()).includes("k1") && !fs.existsSync(dir), 8000))) return ["k1's delete never showed — proved nothing"];
        fs.mkdirSync(dir); held = true; fs.copyFileSync(pathOf("k2"), path.join(dir, path.basename(pathOf("k1"))));
        let u = await waitFor(undoBtn, 4000);
        if (!u) return ["no Undo in the top bar"];
        await clickAt(u.x, u.y);
        const no = await unreadable(want);
        if (no) v.push(no);
        if (await modalText() !== want) v.push(`the modal says ${J(await modalText())}, want that sentence alone`);
        await shot("undo-taken");
        if (/Restored/.test(await status())) v.push(`the status bar says "${await status()}"`);
        if (await modalText() !== null && !(await dismissModal())) v.push("the modal didn't close");
        fs.rmSync(dir, { recursive: true }); held = false;
        u = await waitFor(undoBtn, 4000);
        if (!u) return [...v, "no Undo once the name is free"];
        await clickAt(u.x, u.y);
        if (!(await waitFor(async () => (await status()) === "Restored: k1" && (await titles()).includes("k1"), 8000))) v.push(`the name free again: status "${await status()}", cards ${J(await titles())}`);
        return v;
      } finally {
        if (held) fs.rmSync(dir, { recursive: true, force: true });
        await undoAll();
      }
    });

    // Settings → Deleted wallpapers and playlists (components/TrashDialog.tsx)
    const TD = "[data-trash-dialog]";
    const trashList = async () => (await http("GET", "/library/trash")).json?.items ?? [];
    // titles deleted through the stack's own backend, one request (one Undo step)
    const deleteReal = async (...ts) => {
      const lib = (await http("GET", "/library")).json, items = ts.map((t) => lib.find((x) => x.title === t));
      if (items.some((x) => !x)) throw new Error(`${ts} not in the library`);
      return http("POST", "/library/trash", { items });
    };
    // whatever a cell left in the trash back in the library
    const trashBack = async () => { await undoAll(); const items = (await trashList()).map(({ batch, source, key }) => ({ batch, source, key })); if (items.length) await http("POST", "/library/trash/restore", { items }); };
    const rows = () => js(`[...document.querySelectorAll("${TD} .trash-row:not([data-leaving])")].map((r) => ({ t: r.dataset.title, blocked: "blocked" in r.dataset, off: r.querySelector("input").disabled,
      on: r.querySelector("input").checked, why: r.querySelector("[data-trash-why]")?.textContent ?? null, meta: r.querySelector(".trash-meta").textContent, pic: !!r.querySelector("img:not([hidden])")?.naturalWidth }))`);
    const openButton = () => js(`(() => { const b = document.querySelector("[data-trash-open]"); if (!b) return null; const shown = [...b.querySelectorAll(".xfade > :not([data-off])")].map((x) => x.textContent).join("|"); return { n: +b.dataset.trashN, off: b.disabled, shown, said: b.getAttribute("aria-label") }; })()`);
    const openTrash = async (n) => {
      await tab("Settings");
      const b = await waitFor(async () => { const x = await openButton(); return x?.n === n ? x : null; }, 5000);
      if (!b) throw new Error(`Settings' button counts ${J(await openButton())}, want ${n}`);
      await page(`const b = document.querySelector("[data-trash-open]"); b.scrollIntoView({ block: "center" }); await new Promise((r) => setTimeout(r, 200)); b.click();`);
      if (!(await waitFor(() => js(`!!document.querySelector("${TD}")`), 3000))) throw new Error("the dialog never opened");
      await sleep(700); // its zoom over
      return b;
    };
    // a real click on part `sel` of the dialog
    const inDialog = async (sel) => {
      const at = await js(`(() => { const e = document.querySelector(${J(`${TD} ${sel}`)}); if (!e) return null; const r = e.getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2 }; })()`);
      if (!at) throw new Error(`no ${sel} in the dialog`);
      await clickAt(at.x, at.y); await sleep(120);
    };
    // `sel` per frame for `ms`: its opacity (its ancestors' too) and where it is
    const frames = (sel, ms) => js(`new Promise((res) => { const e = document.querySelector(${J(sel)}), out = [], t0 = performance.now(); if (!e) return res(out);
      const f = () => { if (!e.isConnected) return res(out); let o = 1; for (let x = e; x; x = x.parentElement) o *= +getComputedStyle(x).opacity; const r = e.getBoundingClientRect(); out.push({ o, x: r.x, y: r.y, w: r.width });
        if (performance.now() - t0 < ${ms}) requestAnimationFrame(f); else res(out); }; f(); })`);
    const moved = (fs) => Math.max(0, ...["x", "y", "w"].map((k) => { const v = fs.filter((f) => f.o > 0.02).map((f) => f[k]); return v.length ? Math.max(...v) - Math.min(...v) : 0; }));

    await cell("trash:restore", async () => {
      const v = [], was = (await http("GET", "/playlist/state")).json;
      const pathOf = ((lib) => (t) => lib.find((x) => x.title === t)?.videoPath)((await http("GET", "/library")).json);
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: ["k1", "k2", "k3"].map(pathOf) });
        await trashBack();
        await deleteReal("k1", "k2");
        await setSettings({ liveWallpaperBehindAllTabs: true });
        await load();
        const b = await openTrash(2);
        if (b.off || b.shown !== "Show 2" || b.said !== "Show 2 wallpapers") v.push(`the button is ${J(b)}, want "Show 2", read out as "Show 2 wallpapers"`);
        const list = await waitFor(async () => { const r = await rows(); return r.length === 2 && r.every((x) => x.pic) ? r : null; }, 5000) ?? await rows();
        console.log(`        rows ${J(list)}`);
        if (J(list.map((r) => r.t).sort()) !== J(["k1", "k2"])) v.push(`the list shows ${J(list.map((r) => r.t))}`);
        if (list.some((r) => r.blocked || r.off || r.on || !/\d.* · .*(KB|MB|GB|only a link)/.test(r.meta))) v.push(`a row isn't free, or its line isn't a time and a size: ${J(list)}`);
        if (!list.every((r) => r.pic)) v.push("a row has no picture though its files hold one");
        const fill = await js(`getComputedStyle(document.querySelector("${TD}")).backgroundColor`);
        if (!/\/ 0?\.\d|rgba\(.*0?\.\d+\)/.test(fill)) v.push(`over a live wallpaper the dialog's fill is ${fill}, not translucent`);
        await shot("trash-list");
        if (!(await js(`document.querySelector("${TD} [data-trash-restore]").disabled`))) v.push("Restore is on with nothing ticked");
        await inDialog(`.trash-row[data-title="k1"]`);
        const run = frames(`${TD} .trash-row[data-title="k1"]`, 6000);
        await inDialog("[data-trash-restore]");
        await waitFor(async () => (await js(`!!document.querySelector('${TD} .trash-row[data-leaving]')`)), 4000); await shot("trash-leaving");
        const mid = between((await run).map((f) => f.o), 0.05);
        if (mid < 2) v.push(`the restored row left through ${mid} in-between opacities`);
        const note = await waitFor(() => js(`document.querySelector("${TD} [data-trash-note]")?.textContent ?? null`), 4000);
        if (note !== "k1 is back in your library") v.push(`the dialog says ${J(note)}`);
        if (J((await rows()).map((r) => r.t)) !== J(["k2"])) v.push(`left in the list: ${J(await rows())}`);
        if (!(await js(`document.querySelector("${TD}").contains(document.activeElement)`))) v.push("the keyboard left the dialog with the row");
        await key("Escape");
        if (!(await waitFor(() => js(`!document.querySelector("${TD}")`), 3000))) v.push("Escape didn't close the dialog");
        await tab("Library");
        if (!(await waitFor(async () => (await titles()).includes("k1") && !(await titles()).includes("k2") && J(await barShown()) === J(["k1", "k3"]), 6000))) v.push(`after it: cards ${J(await titles())}, bar ${J(await barShown())}`);
        const u = await waitFor(undoBtn, 3000);
        if (!u) v.push("no Undo left for k2");
        else {
          await clickAt(u.x, u.y);
          if (!(await waitFor(async () => (await titles()).includes("k2") && J(await barShown()) === J(["k1", "k2", "k3"]), 8000))) v.push(`the Undo: cards ${J(await titles())}, bar ${J(await barShown())}`);
          if (!(await waitFor(async () => (await status()) === "Restored: k2", 3000))) v.push(`the Undo says "${await status()}"`);
        }
        return v;
      } finally {
        await setSettings({ liveWallpaperBehindAllTabs: false });
        await trashBack();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("trash:taken", async () => {
      const v = [], lib = (await http("GET", "/library")).json, pathOf = (t) => lib.find((x) => x.title === t)?.videoPath;
      const file = pathOf("k1"), dir = path.dirname(file);
      let held = false, held2 = null;
      try {
        await trashBack();
        const theirs = fs.readFileSync(pathOf("k3"));
        await deleteReal("k1", "k2");
        if (fs.existsSync(dir)) return ["k1's folder is still there — proved nothing"];
        fs.mkdirSync(dir); held = true; fs.writeFileSync(file, theirs);
        await load(); await openTrash(2);
        const k1 = (await rows()).find((r) => r.t === "k1");
        console.log(`        k1's row ${J(k1)}`);
        if (!k1?.blocked || !k1.off || !/in your library/.test(k1.why ?? "")) v.push(`k1's row doesn't say its name is taken: ${J(k1)}`);
        await inDialog(".trash-all");
        const on = (await rows()).filter((r) => r.on).map((r) => r.t);
        if (J(on) !== J(["k2"])) v.push(`Select all ticked ${J(on)}, want k2`);
        await shot("trash-taken");
        // k2's name taken once it is ticked: the restore is refused, on the row and in the dialog's line
        const dir2 = path.dirname(pathOf("k2"));
        fs.mkdirSync(dir2); held2 = dir2; fs.writeFileSync(path.join(dir2, path.basename(pathOf("k2"))), theirs);
        await inDialog("[data-trash-restore]");
        if (!(await waitFor(() => js(`!!document.querySelector("${TD} [data-trash-note].refused")`), 6000))) v.push("a refused restore isn't said in the dialog's line");
        await sleep(300);
        v.push(...await warnReads(win, "trash", { "a refused restore's reason": `${TD} .trash-why.refused`, "the dialog's refusal": `${TD} [data-trash-note].refused` }));
        fs.rmSync(dir2, { recursive: true, force: true }); held2 = null;
        await load(); await openTrash(2); await inDialog(".trash-all");
        await inDialog("[data-trash-restore]");
        if (!(await waitFor(async () => J((await rows()).map((r) => r.t)) === J(["k1"]), 6000))) v.push(`left: ${J(await rows())}`);
        await sleep(400);
        v.push(...await warnReads(win, "trash-back", { "a restore's words": `${TD} [data-trash-note]:not(.refused)` }, { lightOnly: true }));
        // the solid red button on the same page: armed, judged, never pressed
        await key("Escape");
        await waitFor(() => js(`!document.querySelector("${TD}")`), 3000);
        await page(`[...document.querySelectorAll(".settings .btn.danger")].find((b) => b.textContent === "Reset Settings").click();`);
        if (!(await waitFor(() => js(`!!document.querySelector(".settings .btn.danger.solid")`), 6000))) v.push("Reset Settings never armed");
        else {
          v.push(...await warnReads(win, "danger-solid", { "the solid red button's letters": ".settings .btn.danger.solid" }));
          await page(`const b = document.querySelector(".settings .btn.danger.solid"); [...b.parentElement.querySelectorAll(".btn.ghost")].find((x) => x.textContent === "Cancel").click();`);
        }
        if (!fs.readFileSync(file).equals(theirs)) v.push("the wallpaper in the library under k1's name was changed");
        return v;
      } finally {
        if (held) fs.rmSync(dir, { recursive: true, force: true });
        if (held2) fs.rmSync(held2, { recursive: true, force: true });
        await trashBack();
      }
    });

    for (const [name, on] of [["trash:empty", true], ["trash:empty:off", false]])
      await cell(name, async () => {
        const v = [];
        try {
          await trashBack();
          await deleteReal("k1");
          await setSettings({ morphs: on });
          await load(); await openTrash(1);
          await inDialog(`.trash-row[data-title="k1"]`);
          const run = frames(`${TD} .trash-row`, 6000);
          await inDialog("[data-trash-restore]");
          const fr = await run, mid = between(fr.map((f) => f.o), 0.05);
          if (mid < 2) v.push(`the row left through ${mid} in-between opacities`);
          if (!on && moved(fr) > 0.5) v.push(`motion off: the leaving row moved ${moved(fr).toFixed(1)} px`);
          if (!(await waitFor(() => js(`!!document.querySelector('${TD} [data-empty="trash"]')`), 3000))) v.push("no words in the empty list");
          await sleep(300); await shot(on ? "trash-empty" : "trash-empty-off");
          const out = frames(TD, 3000);
          await key("Escape");
          const of = await out;
          if (between(of.map((f) => f.o), 0.05) < 2) v.push("the dialog closed without a fade");
          if (!on && moved(of) > 0.5) v.push(`motion off: the closing dialog moved ${moved(of).toFixed(1)} px`);
          const b = await waitFor(async () => { const x = await openButton(); return x?.off ? x : null; }, 3000) ?? await openButton();
          if (!b?.off || b.shown !== "Nothing deleted") v.push(`the button is ${J(b)}, want it off, "Nothing deleted"`);
          return v;
        } finally {
          await setSettings({ morphs: true });
          await trashBack();
        }
      });

    await cell("trash:unread", async () => {
      const v = [], mode = (m) => js(m ? `localStorage.setItem("__probe_hid_trash", "${m}"); true` : `localStorage.removeItem("__probe_hid_trash"); true`);
      const says = async (want, off, what) => {
        const b = await waitFor(async () => { const x = await openButton(); return x?.shown === want ? x : null; }, 4000) ?? await openButton();
        if (b?.shown !== want || b.off !== off) v.push(`${what}: the button is ${J(b)}, want "${want}", ${off ? "off" : "on"}`);
      };
      try {
        await trashBack();
        await deleteReal("k1");
        await mode("hold");
        await load(); await tab("Settings");
        if (!(await waitFor(() => js(`(window.__trashReads ?? []).length`), 4000))) return ["the list was never asked for — proved nothing"];
        await says("Reading…", true, "while the first read is out");
        await mode("fail");
        await js(`window.__trashReads.forEach((go) => go()); true`);
        await says("Unreadable, retry", false, "after a read that failed");
        await page(`document.querySelector("[data-trash-open]").scrollIntoView({ block: "center" }); await new Promise((r) => setTimeout(r, 1500));`);
        await shot("trash-unread");
        await mode(null);
        await page(`document.querySelector("[data-trash-open]").click();`);
        await says("Show 1", false, "read again by a click");
        if (await js(`!!document.querySelector("${TD}")`)) v.push("the click that read again opened the dialog too");
        return v;
      } finally { await mode(null); await trashBack(); }
    });

    // saved playlists in the same list; their files are the stack's own (its data folder), so a cell leaves none behind
    const playlistRig = async () => {
      const lib = (await http("GET", "/library")).json, file = lib.find((x) => x.title === "k1").videoPath;
      const root = file.slice(0, file.lastIndexOf("/library/")), bin = path.join(root, "library/.trash"), saved = (n) => path.join(root, "playlists", `${n}.json`);
      const clean = () => { if (fs.existsSync(bin)) for (const d of fs.readdirSync(bin)) if (d.startsWith("pl-")) fs.rmSync(path.join(bin, d), { recursive: true, force: true });
        for (const n of ["Probe Evening", "Probe Taken", "Probe Torn"]) fs.rmSync(saved(n), { force: true }); };
      const save = (name, ...ts) => http("POST", "/playlist/save", { name, playlist: { name, videoPaths: ts.map((t) => lib.find((x) => x.title === t).videoPath) } });
      const del = async (name) => { const a = await http("POST", "/playlist/delete", { name }); if (a.status !== 200) throw new Error(`the delete of ${name}: ${J(a)}`); };
      const deleted = async () => (await http("GET", "/library/trash")).json?.playlists ?? [];
      return { bin, saved, clean, save, del, deleted };
    };
    const plRow = (t) => js(`(() => { const r = document.querySelector(${J(`${TD} .trash-row[data-kind="playlist"][data-title="${t}"]`)}); if (!r) return null; const p = r.querySelector(".trash-pic");
      return { meta: r.querySelector(".trash-meta").textContent, why: r.querySelector("[data-trash-why]")?.textContent ?? null, off: r.querySelector("input").disabled, on: r.querySelector("input").checked,
        mark: !!p.querySelector("svg.lucide-list-video"), colour: getComputedStyle(p).color, plain: getComputedStyle(document.querySelector("${TD} .trash-sum")).color }; })()`);

    for (const [name, on] of [["trash:playlist", true], ["trash:playlist:off", false]])
      await cell(name, async () => {
        const v = [], rig = await playlistRig();
        try {
          await trashBack(); rig.clean();
          await rig.save("Probe Evening", "k3", "k1", "k2");
          const bytes = fs.readFileSync(rig.saved("Probe Evening"));
          await rig.del("Probe Evening"); await deleteReal("k1");
          await setSettings({ morphs: on, liveWallpaperBehindAllTabs: true });
          await load();
          const b = await openTrash(2);
          if (b.shown !== "Show 2" || b.said !== "Show 1 wallpaper and 1 playlist") v.push(`the button is ${J(b)}, want "Show 2", read out as "Show 1 wallpaper and 1 playlist"`);
          const order = await js(`[...document.querySelectorAll("${TD} .trash-row")].map((r) => r.dataset.kind)`);
          if (J(order) !== J(["wallpaper", "playlist"])) v.push(`the rows are ${J(order)}, want the newest first`);
          const row = await plRow("Probe Evening");
          console.log(`        row ${J(row)}`);
          if (!row || !/^Playlist · 3 wallpapers · .*\d/.test(row.meta) || !row.mark || row.off || row.colour === row.plain) v.push(`the playlist's row doesn't stand apart: ${J(row)}`);
          const sum = await js(`document.querySelector("${TD} [data-trash-sum]").textContent`);
          if (!sum.startsWith("1 wallpaper and 1 playlist, ")) v.push(`the dialog counts "${sum}"`);
          const fill = await js(`getComputedStyle(document.querySelector("${TD}")).backgroundColor`);
          if (!/\/ 0?\.\d|rgba\(.*0?\.\d+\)/.test(fill)) v.push(`over a live wallpaper the dialog's fill is ${fill}, not translucent`);
          await shot(on ? "trash-playlist-list" : "trash-playlist-off");
          const at = `.trash-row[data-title="Probe Evening"]`;
          await inDialog(at);
          const run = frames(`${TD} ${at}`, 6000);
          await inDialog("[data-trash-restore]");
          await waitFor(() => js(`!!document.querySelector('${TD} .trash-row[data-leaving]')`), 4000); await shot(on ? "trash-playlist-leaving" : "trash-playlist-off-leaving");
          const fr = await run, mid = between(fr.map((f) => f.o), 0.05);
          if (mid < 2) v.push(`the restored row left through ${mid} in-between opacities`);
          if (!on && moved(fr) > 0.5) v.push(`motion off: the leaving row moved ${moved(fr).toFixed(1)} px`);
          const note = await waitFor(() => js(`document.querySelector("${TD} [data-trash-note]")?.textContent ?? null`), 4000);
          if (note !== 'The playlist "Probe Evening" is back') v.push(`the dialog says ${J(note)}`);
          if (!fs.existsSync(rig.saved("Probe Evening")) || !fs.readFileSync(rig.saved("Probe Evening")).equals(bytes)) v.push("the playlist isn't saved as it was");
          await key("Escape");
          if ((await http("GET", "/library/undo-depth")).json?.depth !== 1) v.push("the Undo steps left aren't k1's alone");
          if (!on) return v;
          // deleted and undone while the Settings page is open: the button follows without the library changing or a reload. The
          // page's own delete (only its own changes the Undo stack it knows): the Load playlist dialog, opened on the Library,
          // stays mounted behind Settings
          await waitFor(() => js(`!document.querySelector("${TD}")`), 3000);
          const DEL = `document.querySelector('.pl-row:not([data-leaving]) [aria-label="Delete Probe Evening"]')`;
          await tab("Library");
          await page(`document.querySelector('.playlist-bar-head [title="Load playlist"]').click();`);
          if (!(await waitFor(() => js(`!!${DEL}`), 4000))) return [...v, "the restored playlist isn't in the Load playlist dialog: its live delete proved nothing"];
          await tab("Settings");
          const n = async (when, want) => { if (!(await waitFor(async () => { const x = await openButton(); return x?.said === want && x.shown === `Show ${x.n}`; }, 5000)))
            v.push(`${when}: the button is ${J(await openButton())}, want its count, read out as "${want}" (${(await rig.deleted()).length} playlist(s) in the trash, ${(await http("GET", "/library/undo-depth")).json?.depth} Undo steps)`); };
          await n("restored in the dialog", "Show 1 wallpaper");
          await js(`window.__noReload = true; ${DEL}.click(); true`);
          if (!(await waitFor(async () => (await rig.deleted()).length === 1, 4000))) v.push("the page's delete never reached the trash: proved nothing");
          await n("deleted from the page", "Show 1 wallpaper and 1 playlist");
          const u = await waitFor(undoBtn, 3000);
          if (!u) v.push("no Undo for the playlist's delete");
          else {
            // by script, as the delete: the Load playlist dialog's backdrop still lies over the window and would take a real click
            await js(`document.querySelector('.topbar button[aria-label="Undo"]').click(); true`); await n("undone", "Show 1 wallpaper"); }
          if (!(await js(`window.__noReload === true`))) v.push("the page was loaded again meanwhile: proved nothing");
          return v;
        } finally {
          await setSettings({ morphs: true, liveWallpaperBehindAllTabs: false });
          await trashBack(); rig.clean();
        }
      });

    for (const [name, small] of [["trash:playlistKept", false], ["trash:playlistSmall", true]])
      await cell(name, async () => {
        const v = [], rig = await playlistRig(), size = win.getContentSize();
        try {
          await trashBack(); rig.clean();
          for (const t of ["Probe Torn", "Probe Taken", "Probe Evening"]) { await rig.save(t, "k1", "k2"); await rig.del(t); }
          const list = await rig.deleted(), of = (t) => path.join(rig.bin, list.find((p) => p.name === t).batch, "playlist.json");
          const torn = of("Probe Torn"), taken = of("Probe Taken");
          fs.writeFileSync(torn, '{"VideoPa');
          await rig.save("Probe Taken", "k3");
          const theirs = fs.readFileSync(rig.saved("Probe Taken"));
          if (small) { win.setContentSize(560, 430); await sleep(600); }
          await load(); await openTrash(3);
          const rowsOf = { torn: await plRow("Probe Torn"), taken: await plRow("Probe Taken") };
          console.log(`        ${J(rowsOf)}`);
          if (!rowsOf.torn?.off || !/can't be read/.test(rowsOf.torn.why ?? "")) v.push(`the unreadable one: ${J(rowsOf.torn)}`);
          if (!rowsOf.taken?.off || !/"Probe Taken"/.test(rowsOf.taken.why ?? "")) v.push(`the one whose name is taken: ${J(rowsOf.taken)}`);
          if (small) {
            const out = await js(`(() => { const d = document.querySelector("${TD}"), w = innerWidth, h = innerHeight, bad = [];
              for (const e of [d, ...d.querySelectorAll(".modal-actions button, h2")]) { const r = e.getBoundingClientRect(); if (r.left < 0 || r.top < 0 || r.right > w + 0.5 || r.bottom > h + 0.5) bad.push(e.textContent.slice(0, 30) + " leaves the window"); }
              const list = d.querySelector(".trash-list"); if (list.scrollWidth > list.clientWidth + 1) bad.push("the list scrolls sideways");
              for (const e of d.querySelectorAll(".trash-meta, .trash-why")) { const r = e.getBoundingClientRect(), l = list.getBoundingClientRect(); if (r.right > l.right + 0.5 || e.scrollWidth > e.clientWidth + 1) bad.push(e.textContent + " is cut"); }
              return bad; })()`);
            v.push(...out);
            await shot("trash-playlist-small");
            return v;
          }
          await inDialog(".trash-all");
          if ((await plRow("Probe Torn"))?.on !== false || (await plRow("Probe Taken"))?.on !== false || !(await plRow("Probe Evening"))?.on) v.push("Select all didn't tick the free one alone");
          await shot("trash-playlist-kept");
          await inDialog("[data-trash-restore]");
          if (!(await waitFor(async () => (await rows()).length === 2, 6000))) v.push(`left: ${J(await rows())}`);
          if (!fs.existsSync(rig.saved("Probe Evening"))) v.push("the free one isn't back");
          if (!fs.readFileSync(rig.saved("Probe Taken")).equals(theirs) || !fs.existsSync(taken) || fs.readFileSync(torn, "utf8") !== '{"VideoPa') v.push("a file of the two that stay was changed");
          return v;
        } finally {
          if (small) { win.setContentSize(...size); await sleep(600); }
          await trashBack(); rig.clean();
        }
      });

    // Browse's Unsubscribe of ws-1 (not in the library as the page knows it: POST /workshop/unsubscribe) and of the library's
    // s1 (Delete from source), after `prep`: `check` judges each once its request is out
    const browseUnsubs = async (prep, check) => {
      const v = [];
      for (const [t, btn, route] of [["ws-1", "[data-unsubscribe-steam]", "/workshop/unsubscribe"], ["s1", "[data-unsubscribe]", "/workshop/delete-from-source"]]) {
        await load({ sub: { "900000001": true } });
        if (!(await browseSource(WS))) { v.push("no Workshop source"); break; }
        await js(`window.__wsState = { "940000": { subscribed: true, pending: null, inLibrary: true, onDisk: true } }; true`);
        if (!(await openSide(t, false))) { v.push(`${t}: no sidebar`); continue; }
        await sleep(500);
        await js(`${prep} true`);
        const n0 = (await calls()).length;
        if (!(await sideClick(btn))) { v.push(`${t}: no ${btn}`); continue; }
        if (!(await waitFor(async () => (await calls()).slice(n0).some((c) => c.p === route), 8000))) { v.push(`${t}: no ${route} sent — proved nothing`); continue; }
        await check(t, v);
      }
      return v;
    };

    await cell("unsub:failed", () => browseUnsubs(
      `window.__unsubFail = [{ videoPath: "/lib/ws-1", title: "ws-1" }]; window.__undo = { depth: 0, version: 9e15 }; window.__libs0 = window.__st.libs;`,
      async (t, v) => {
        const want = `Couldn't delete ${t}: Liascape couldn't move it to the trash, so it stays in your library and you're still subscribed to it. The disk may be full, or its folder read-only.`;
        const no = await unreadable(want);
        console.log(`        ${t}: status "${await status()}" | modal "${await modalText()}"`);
        if (no) v.push(`${t}: ${no}`);
        await shot(`unsub-failed-${t}`);
        if (/^Unsubscribing/.test(await status())) v.push(`${t}: the status bar says "${await status()}" though it's still subscribed`);
        await sleep(5500); // longer than the status line's messages last
        if (!(await readable(want.slice(0, 24)))?.whole) v.push(`${t}: the sentence left before it was dismissed`);
        if (await modalText() !== null && !(await dismissModal())) v.push(`${t}: the modal didn't close`);
        if (await undoBtn()) v.push(`${t}: Undo shows with nothing removed`);
        if (!(await waitFor(() => js(`window.__st.libs > window.__libs0`), 4000))) v.push(`${t}: the library wasn't read again, so the page doesn't learn it holds the item`);
        if (t !== "s1") return;
        await tab("Library");
        if (!(await titles()).includes("s1")) v.push("s1's card left the Library though its files are still there");
      }));

    await cell("unsub:readFails", () => browseUnsubs(
      `window.__undo = { depth: 1, version: 9e15 }; window.__libFail = "the probe's library can't be read";`,
      async (t, v) => {
        const want = `Unsubscribing from ${t}. Undo brings it back.`, read = "Couldn't read your library: the probe's library can't be read.";
        const ok = await waitFor(async () => (await status()) === want && (await modalText()) === read, 3000);
        console.log(`        ${t}: "${await status()}" | modal "${await modalText()}"`);
        if (!ok) v.push(`${t}: the status bar says "${await status()}" (want "${want}"), the modal ${J(await modalText())} (want "${read}")`);
        if (!(await undoBtn())) v.push(`${t}: no Undo`);
      }));

    await cell("error:keys", async () => {
      const v = [];
      await load(); await tab("Library");
      // a delete that brings up Undo, and an Undo that restores nothing: neither reaches the backend
      await js(`(() => { window.__asks = 0; const f = window.fetch, undo = { depth: 1, version: 1e9 };
        window.fetch = (u, o) => { const p = String(u).split("?")[0];
          if (p.endsWith("/library/trash")) return Promise.resolve(Response.json({ batch: "x", undo }));
          if (p.endsWith("/library/undo")) { window.__asks++; return Promise.resolve(Response.json({ ok: false, count: 0, title: "k1", failed: [{ videoPath: "k1", title: "k1" }], undo })); }
          return f(u, o); }; return true; })()`);
      await delCard("k1");
      if (!(await waitFor(undoBtn, 4000))) return ["no Undo after the delete — proved nothing"];
      const UNDO = `document.querySelector('.topbar button[aria-label="Undo"]')`;
      const enter = async () => { for (const e of [{ type: "keyDown", keyCode: "Return" }, { type: "char", keyCode: "\r" }, { type: "keyUp", keyCode: "Return" }]) send(e); await sleep(700); };
      const asks = () => js(`window.__asks`), up = async () => (await modalText()) !== null && !(await js(`!!document.querySelector(".modal-backdrop[data-closing]")`));
      await page(`${UNDO}.focus(); ${UNDO}.click();`);
      if (!(await waitFor(up, 4000)) || (await asks()) !== 1) return [`the Undo that fails brought no error (${await asks()} asked) — proved nothing`];
      await sleep(400); await enter();
      if ((await asks()) !== 1) v.push(`Enter pressed the Undo behind the error again (${await asks()} asked)`);
      if (await up()) { v.push("Enter doesn't answer the error"); await dismissModal(); }
      if (!(await js(`document.activeElement === ${UNDO}`))) v.push("the focus isn't back on the button");
      // typing when it comes
      await sleep(600);
      const field = `document.querySelector(".tsearch input")`;
      await page(`${UNDO}.click(); ${field}.focus();`);
      if (!(await waitFor(up, 4000))) return [...v, "the second Undo brought no error — proved nothing"];
      await sleep(400); await enter();
      if (!(await up())) v.push("Enter meant for the field dismissed the error");
      await key("Escape");
      if (!(await waitFor(async () => !(await up()), 2000))) { v.push("Escape doesn't close the error"); await dismissModal(); }
      if (!(await js(`document.activeElement === ${field}`))) v.push("the search field hasn't the focus back");
      return v;
    });

    await cell("error:behind", async () => {
      const v = [];
      try {
        await trashBack(); await deleteReal("k1"); await load(); await tab("Library");
        // an Undo that restores nothing, its answer held until the dialog is open; it never reaches the backend
        await js(`(() => { const f = window.fetch; window.fetch = (u, o) => String(u).split("?")[0].endsWith("/library/undo")
          ? new Promise((go) => { window.__undoGo = () => go(Response.json({ ok: false, count: 0, title: "k1", failed: [{ videoPath: "k1", title: "k1" }], undo: { depth: 1, version: 1e9 } })); }) : f(u, o); return true; })()`);
        const u = await waitFor(undoBtn, 4000); if (!u) return ["no Undo after the delete — proved nothing"];
        await clickAt(u.x, u.y);
        if (!(await waitFor(() => js(`!!window.__undoGo`), 3000))) return ["the Undo was never asked — proved nothing"];
        await openTrash(1);
        await js(`window.__undoGo(); true`);
        const up = () => js(`!!document.querySelector(".modal-backdrop:not([data-closing]) > .err-modal")`), over = () => js(`!!document.querySelector(".modal-backdrop:not([data-closing]) > ${TD}")`);
        if (!(await waitFor(up, 4000)) || !(await over())) return ["no error behind the dialog — proved nothing"];
        await sleep(500);
        const hit = await js(`(() => { const r = document.querySelector(".err-modal .btn").getBoundingClientRect(); return !!document.elementFromPoint(r.x + r.width / 2, r.y + r.height / 2)?.closest(".err-modal"); })()`);
        if (hit) return ["the error isn't covered by the dialog — proved nothing"];
        if (!(await js(`document.querySelector("${TD}").contains(document.activeElement)`))) v.push("the error behind the dialog took the focus out of it");
        for (const e of [{ type: "keyDown", keyCode: "Return" }, { type: "char", keyCode: "\r" }, { type: "keyUp", keyCode: "Return" }]) send(e);
        await sleep(700);
        if (!(await up())) return [...v, "Enter dismissed the error nobody could see"];
        await key("Escape");
        if (!(await waitFor(async () => !(await over()), 2000))) v.push("Escape doesn't close the dialog on top");
        if (!(await up())) v.push("Escape closed the error under the dialog");
        await sleep(700); await key("Escape");
        if (!(await waitFor(async () => !(await up()), 2000))) v.push("the second Escape doesn't close the error");
      } finally { await trashBack(); await load(); }
      return v;
    });

    await cell("bar:failed", async () => {
      const FULL = "the probe's disk is full", AWAY = "Liascape's backend isn't answering", BAR = ["k1", "s1", "k2", "k3"];
      const v = [], was = (await http("GET", "/playlist/state")).json, lib = (await http("GET", "/library")).json;
      const pathOf = (t) => lib.find((x) => x.title === t)?.videoPath, nameOf = (p) => lib.find((x) => x.videoPath === p)?.title ?? p;
      const saved = async () => ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).map(nameOf);
      // the bar shown and the one saved, once every save on its way is in; `cards`: what the Library must still show
      const both = async (want, what, cards = want) => {
        await waitFor(async () => J(await barShown()) === J(want) && J(await saved()) === J(want), 4000);
        await sleep(500);
        const a = await barShown(), b = await saved(), now = await titles(), gone = cards.filter((t) => !now.includes(t));
        console.log(`        ${what}: shown ${J(a)}, saved ${J(b)}`);
        if (J(a) !== J(want) || J(b) !== J(want)) v.push(`${what}: the bar shows ${J(a)}, saved ${J(b)}, want ${J(want)}`);
        if (gone.length) v.push(`${what}: ${gone.join(", ")} left the Library`);
      };
      const says = async (want, what, name, undo = false) => {
        const no = await unreadable(want);
        console.log(`        ${what}: modal "${await modalText()}" | status "${await status()}"`);
        if (no) v.push(`${what}: ${no}`);
        if (/^(Deleted|Unsubscribing)/.test(await status())) v.push(`${what}: the status line says "${await status()}"`);
        if (!!(await undoBtn()) !== undo) v.push(`${what}: ${undo ? "no Undo though it was done" : "Undo shows with nothing removed"}`);
        if (name) await shot(`bar-failed-${name}`);
        if (await modalText() !== null) await dismissModal();
      };
      const failNow = (why, late = false) => js(`window.__reqFail = ${J(why)}; window.__reqLate = ${late}; window.__reqGo = null; true`);
      const sideSays = async (t, want) => {
        if (!(await openSide(t))) { v.push(`no sidebar on ${t}`); return; }
        const text = await waitFor(() => js(`document.querySelector("${SIDE} [data-side-failed] .side-crash-text")?.textContent ?? null`), 2000);
        if (text !== want) v.push(`${t}'s sidebar says ${J(text)}, want ${J(want)}`);
      };
      const undoNow = async (what) => { const u = await waitFor(undoBtn, 4000); if (u) await clickAt(u.x, u.y); else v.push(`${what}: no Undo`); return !!u; };
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: BAR.map(pathOf) });
        await load({ sub: { "900000001": true } }); await tab("Library");
        if (!(await waitFor(async () => J(await barShown()) === J(BAR), 4000))) return [`the bar shows ${J(await barShown())}, want ${J(BAR)} — proved nothing`];
        await js(`window.__realTrash = true; true`);
        await failNow(FULL); await delCard("k1");
        await says(`Couldn't delete k1: ${FULL}.`, "k1's delete, a 500", "500");
        await both(BAR, "k1's delete, a 500");
        // no answer, and that late: the bar's save of an edit made meanwhile goes out before it
        await failNow("away", true); await delCard("k1");
        if (!(await waitFor(() => js(`!!window.__reqGo`), 4000))) return [...v, "the held delete was never asked — proved nothing"];
        await offBar("k3"); await sleep(600);
        await js(`window.__reqGo(); true`);
        await says(`Couldn't delete k1: ${AWAY}.`, "k1's delete, no answer", "away");
        await both(["k1", "s1", "k2"], "k1's delete, no answer, k3 taken off the bar meanwhile", BAR);
        await sideSays("k1", `Couldn't delete it: ${AWAY}`); await sleep(500); await shot("bar-failed-side");
        // s1: Unsubscribe (Delete from source), then "Unsubscribe without deleting"
        await failNow("away");
        if (!(await openSide("s1")) || !(await sideClick("[data-unsubscribe]"))) v.push("no Unsubscribe on s1");
        await says(`Couldn't unsubscribe from s1: ${AWAY}.`, "s1's unsubscribe");
        await sideSays("s1", `Couldn't unsubscribe from it: ${AWAY}`);
        await sideClick("[data-unsubscribe]", "right");
        const keep = await js(`(() => { const r = document.querySelector("[data-ctx-item=keep]")?.getBoundingClientRect(); return r ? { x: r.x + r.width / 2, y: r.y + r.height / 2 } : null; })()`);
        if (keep) { await clickAt(keep.x, keep.y); if (!(await waitFor(async () => (await status()) === `Couldn't unsubscribe from s1: ${AWAY}`, 3000))) v.push(`"Unsubscribe without deleting": the status line says "${await status()}"`); } else v.push("no \"Unsubscribe without deleting\"");
        await both(["k1", "s1", "k2"], "s1's unsubscribes", BAR);
        // the backend answers again: the item's own Retry
        await failNow(null);
        await openSide("k1");
        if (!(await sideClick("[data-side-failed] [data-retry]"))) v.push("no Retry in k1's sidebar");
        await both(["s1", "k2"], "k1's Retry");
        if ((await titles()).includes("k1")) v.push("k1 is still in the Library after its Retry");
        // an Undo that fails changes nothing, and the next one works
        await failNow("away");
        if (await undoNow("a failed Undo")) {
          if (!(await waitFor(async () => (await status()) === `Couldn't undo: ${AWAY}`, 3000))) v.push(`a failed Undo: the status line says "${await status()}"`);
          await shot("bar-failed-undo");
          await both(["s1", "k2"], "a failed Undo");
          await failNow(null);
          if (await undoNow("the next Undo")) await both(["k1", "s1", "k2"], "the next Undo");
        }
        // done all the same, only its answer lost
        await failNow("lost"); await delCard("k2");
        await says(`Couldn't delete k2: ${AWAY}.`, "k2's delete, its answer lost", null, true);
        await both(["k1", "s1"], "k2's delete, its answer lost");
        // Browse's own Unsubscribe: on its card
        await failNow(null);
        await js(`window.__wsState = { "940000": { subscribed: true, pending: null, inLibrary: false, onDisk: false } }; true`);
        if (!(await browseSource(WS)) || !(await openSide("ws-1", false))) { v.push("no sidebar on Browse's ws-1"); return v; }
        await sleep(500); await failNow("away");
        if (!(await sideClick("[data-unsubscribe-steam]"))) { v.push("no Unsubscribe on Browse's ws-1"); return v; }
        const NOTE = `[...document.querySelectorAll("${GRID(false)} .card")].find((c) => c.querySelector('[data-title="ws-1"]'))?.querySelector("[data-card-failed]")`;
        const card = await waitFor(() => js(`${NOTE}?.textContent ?? null`), 3000);
        if (!card?.startsWith(`Couldn't unsubscribe: ${AWAY}`)) v.push(`ws-1's card says ${J(card)}`);
        await sleep(400); await shot("bar-failed-browse");
        const cut = await js(`(() => { const t = ${NOTE}.querySelector(".dl-failed-text"); return t.scrollHeight - t.clientHeight; })()`);
        if (cut > 1) v.push(`ws-1's card cuts its reason off (${cut} px of it)`);
        await failNow(null);
        const n0 = (await calls()).length;
        await page(`${NOTE}?.querySelector("[data-retry]").click();`);
        if (!(await waitFor(async () => (await calls()).slice(n0).some((c) => c.p === "/workshop/unsubscribe"), 3000))) v.push("the card's Retry asked nothing");
        if (!(await waitFor(() => js(`!${NOTE}`), 3000))) v.push("the card still says it failed after its Retry worked");
        return v;
      } finally {
        await js(`window.__reqFail = null; window.__reqLate = false; window.__reqGo?.(); true`).catch(() => {});
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    // the request made to take s1 off the stack's own bar, as the real route does, saved as this page's own (no event tells it)
    await cell("unsub:bar", async () => {
      const was = (await http("GET", "/playlist/state")).json, lib = (await http("GET", "/library")).json;
      const pathOf = (t) => lib.find((x) => x.title === t)?.videoPath, set = (l) => http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: l.map(pathOf) });
      const saved = async () => ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).map((p) => lib.find((x) => x.videoPath === p)?.title ?? p);
      try {
        await set(["k1", "s1", "k2"]);
        return await browseUnsubs(String.raw`{ const f = window.fetch.bind(window); window.fetch = async (u, o = {}) => { const s = String(u?.url ?? u);
            if (o.method === "POST" && /\/workshop\/(unsubscribe|delete-from-source)(\?|$)/.test(s)) await f(s.replace(/\/workshop\/[a-z-]+/, "/playlist/state"), { method: "POST", headers: o.headers, body: ${J(J({ videoPaths: ["k1", "k2"].map(pathOf) }))} });
            return f(u, o); }; }`,
          async (t, v) => {
            await waitFor(async () => J(await saved()) === J(["k1", "k2"]), 3000);
            await tab("Library");
            if (!(await waitFor(async () => J(await barShown()) === J(["k1", "k2"]), 3000))) v.push(`${t}: the bar shows ${J(await barShown())} (want k1, k2: s1 is off the playlist)`);
            if (!(await barShown()).includes("k2")) { v.push(`${t}: no k2 on the bar to take off: its next save is unproved`); await set(["k1", "s1", "k2"]); return; }
            await offBar("k2");
            await sleep(700);
            if (J(await saved()) !== J(["k1"])) v.push(`${t}: the bar's next save has ${J(await saved())} (want k1)`);
            await set(["k1", "s1", "k2"]);
          });
      } finally { await http("POST", "/playlist/state", was ?? { videoPaths: [] }); }
    });

    await cell("bar:elsewhere", async () => {
      const BAR = ["k1", "s1", "k2", "k3"], v = [], was = (await http("GET", "/playlist/state")).json, lib = (await http("GET", "/library")).json;
      const of = (t) => lib.find((x) => x.title === t);
      const saved = async () => ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).map((p) => lib.find((x) => x.videoPath === p)?.title ?? p);
      const both = async (want, what) => {
        const ok = async () => J(await barShown()) === J(want) && J(await saved()) === J(want);
        await waitFor(ok, 4000); await sleep(600); // (a late save would undo it)
        const a = await barShown(), b = await saved();
        console.log(`        ${what}: shown ${J(a)}, saved ${J(b)}`);
        if (J(a) !== J(want) || J(b) !== J(want)) v.push(`${what}: the bar shows ${J(a)}, saved ${J(b)}, want ${J(want)}`);
      };
      const trash = async (t) => { const r = await http("POST", "/library/trash", { items: [of(t)] }); if (r.status !== 200 || r.json?.failed?.length) v.push(`the delete of ${t} failed: ${J(r)}`); };
      const undo = async () => { const r = await http("POST", "/library/undo"); if (!r.json?.ok) v.push(`the Undo failed: ${J(r)}`); };
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: BAR.map((t) => of(t).videoPath) });
        await load(); await tab("Library");
        if (!(await waitFor(async () => J(await barShown()) === J(BAR), 4000))) return [`the bar shows ${J(await barShown())}, want ${J(BAR)} — proved nothing`];
        await trash("k2"); await both(["k1", "s1", "k3"], "k2 deleted elsewhere");
        await undo(); await both(BAR, "its Undo elsewhere");
        await offBar("k3"); await trash("k1"); // the page's save is still waiting, k1 in its list
        await both(["s1", "k2"], "k3 off the bar, then k1 deleted elsewhere");
        await undo(); await both(["k1", "s1", "k2"], "that one's Undo");
        return v;
      } finally {
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("bar:twice", async () => {
      const BAR = ["k1", "s1", "k2", "k3"], v = [], was = (await http("GET", "/playlist/state")).json, lib = (await http("GET", "/library")).json;
      const pathOf = (t) => lib.find((x) => x.title === t)?.videoPath;
      const saved = async () => ((await http("GET", "/playlist/state")).json?.videoPaths ?? []).map((p) => lib.find((x) => x.videoPath === p)?.title ?? p);
      const onDisk = async (t) => (await http("GET", "/library")).json.some((x) => x.title === t);
      const both = async (want, what) => {
        const ok = await waitFor(async () => J(await barShown()) === J(want) && J(await saved()) === J(want), 6000);
        console.log(`        ${what}: shown ${J(await barShown())}, saved ${J(await saved())}`);
        if (!ok) v.push(`${what}: the bar shows ${J(await barShown())}, saved ${J(await saved())}, want ${J(want)}`);
        return ok;
      };
      const undoNow = async (what) => { const u = await waitFor(undoBtn, 6000); if (u) await clickAt(u.x, u.y); else v.push(`${what}: no Undo`); return !!u; };
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: BAR.map(pathOf) });
        await load(); await tab("Library");
        if (!(await waitFor(async () => J(await barShown()) === J(BAR), 4000))) return [`the bar shows ${J(await barShown())}, want ${J(BAR)} — proved nothing`];
        // k1's first delete held, to fail; its second done, its answer held
        await js(`window.__realTrash = true; window.__reqFail = "the probe's disk is full"; window.__reqLate = true; window.__reqGo = null; window.__trashGo = null; true`);
        await delCard("k1");
        if (!(await waitFor(() => js(`!!window.__reqGo`), 4000))) return ["the first delete was never asked — proved nothing"];
        await js(`window.__first = window.__reqGo; window.__reqFail = null; window.__reqLate = false; window.__trashLate = true; true`);
        await delCard("k1");
        if (!(await waitFor(() => js(`!!window.__trashGo`), 8000)) || await onDisk("k1")) return ["the second delete never reached the backend — proved nothing"];
        if (!(await waitFor(() => js(`!document.querySelector('.pl-item[data-title="k1"]')`), 4000))) return ["k1's tile never left — proved nothing"];
        await js(`window.__again = 0; window.__see = new MutationObserver((ms) => { for (const m of ms) for (const n of m.addedNodes) if (n.nodeType === 1 && (n.matches('.pl-item[data-title="k1"]') || n.querySelector('.pl-item[data-title="k1"]'))) window.__again++; });
          window.__see.observe(document.body, { childList: true, subtree: true }); window.__first(); true`);
        if (!(await waitFor(async () => (await modalText())?.startsWith("Couldn't delete k1"), 4000))) v.push("the first delete's failure was never said — proved nothing");
        if (await modalText() !== null) await dismissModal();
        await js(`window.__trashLate = false; window.__trashGo(); true`);
        await both(["s1", "k2", "k3"], "k1 deleted again while its first delete fails");
        const again = await js(`(window.__see.disconnect(), window.__again)`);
        if (again) v.push(`k1's tile came back ${again} time(s) while its second delete was under way`);
        if (await undoNow("k1")) await both(BAR, "k1's Undo");
        if (!(await waitFor(async () => (await titles()).includes("k1") && !(await undoBtn()), 6000))) return [...v, "k1 never came back to the Library — the rest unproved"];
        // k2's first delete done, its answer held until everything else is over
        await js(`window.__trashLate = true; window.__trashGo = null; true`);
        await delCard("k2");
        if (!(await waitFor(() => js(`!!window.__trashGo`), 8000))) return [...v, "k2's delete never reached the backend — proved nothing"];
        await js(`window.__first = window.__trashGo; window.__trashLate = false; true`);
        if (!(await waitFor(async () => !(await titles()).includes("k2"), 6000)) || !(await undoNow("k2's first delete"))) return [...v, "the page never heard of k2's delete — proved nothing"];
        if (!(await waitFor(async () => (await titles()).includes("k2") && !(await undoBtn()), 6000))) return [...v, "k2 never came back to the Library — proved nothing"];
        await both(BAR, "k2 undone before its delete's answer");
        await offBar("k3"); await both(["k1", "s1", "k2"], "k3 taken off the bar");
        await delCard("k2"); await both(["k1", "s1"], "k2 deleted again");
        if (await undoNow("k2's second delete")) await both(["k1", "s1", "k2"], "k2's second Undo");
        const reads = await js(`window.__st.libs`);
        await js(`window.__first(); true`);
        if (!(await waitFor(() => js(`window.__st.libs > ${reads}`), 6000))) v.push("the first delete's late answer asked for no library read — proved nothing");
        await both(["k1", "s1", "k2"], "the first delete's answer in at last");
        return v;
      } finally {
        await js(`window.__see?.disconnect(); window.__reqFail = null; window.__reqLate = false; window.__trashLate = false; window.__first?.(); window.__reqGo?.(); window.__trashGo?.(); true`).catch(() => {});
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("bar:leaving", async () => {
      const v = [], was = (await http("GET", "/playlist/state")).json, lib = (await http("GET", "/library")).json, NAME = "bar-leaving";
      const of = (t) => lib.find((x) => x.title === t), paths = (l) => l.map((t) => of(t).videoPath);
      const shows = (want, what) => waitFor(async () => J(await barShown()) === J(want), 4000).then(async (ok) => { if (!ok) v.push(`${what}: the bar shows ${J(await barShown())}, want ${J(want)}`); });
      // every frame's tiles until frames(): its title, whether it is leaving, whether its picture is there
      const watch = () => js(`(() => { const w = window.__bar = { on: true, frames: [] }; const step = () => { if (!w.on) return;
        w.frames.push([...document.querySelectorAll(".pl-item")].map((e) => ({ t: e.dataset.title ?? "", gone: e.hasAttribute("data-leaving"), pic: !!e.querySelector("img, video, canvas") }))); requestAnimationFrame(step); }; step(); return true; })()`);
      const leaves = async (what) => {
        await sleep(500);
        const all = await js(`(window.__bar.on = false, window.__bar.frames)`), left = all.flatMap((f) => f.filter((x) => x.gone));
        const bare = left.filter((x) => !x.t || !x.pic).length;
        console.log(`        ${what}: ${left.length} frames of a leaving tile, ${bare} without its title or picture`);
        if (!left.length) v.push(`${what}: no tile was seen leaving — proved nothing`);
        if (bare) v.push(`${what}: the leaving tile has no title or picture in ${bare} of ${left.length} frames`);
      };
      try {
        await http("POST", "/playlist/state", { ...(was ?? {}), videoPaths: paths(["k1", "k2", "k3"]) });
        await http("POST", "/playlist/save", { name: NAME, playlist: { ...(was ?? {}), videoPaths: paths(["k3", "k2", "k1"]), name: NAME } });
        await load(); await tab("Library"); await shows(["k1", "k2", "k3"], "at first");
        await js(`window.__realTrash = true; true`);
        await sleep(500); await watch(); await delCard("k1");
        await waitFor(() => js(`!!document.querySelector(".pl-item[data-leaving]")`), 3000); await sleep(60); await shot("bar-leaving");
        await leaves("deleted here"); await shows(["k2", "k3"], "k1 deleted here");
        await watch(); await http("POST", "/library/trash", { items: [of("k2")] });
        await shows(["k3"], "k2 deleted elsewhere"); await leaves("deleted elsewhere");
        await page(`document.querySelector('.playlist-bar-head [title="Load playlist"]').click();`);
        if (!(await waitFor(() => js(`!!document.querySelector('.pl-row[data-name="${NAME}"] .pl-name')`), 3000))) return [...v, "no saved playlist in the dialog — proved nothing"];
        await sleep(500); await page(`document.querySelector('.pl-row[data-name="${NAME}"] .pl-name').dispatchEvent(new MouseEvent("dblclick", { bubbles: true }));`);
        await sleep(1500); await shows(["k3"], "a playlist with k1 and k2 loaded after their delete");
        await http("POST", "/library/undo"); await shows(["k3", "k2"], "k2's Undo");
        await http("POST", "/library/undo"); await shows(["k3", "k2", "k1"], "k1's Undo");
        return v;
      } finally {
        // the saved playlist stays: its delete is a step on the Undo stack too, and later cells need Undo gone
        await undoAll();
        await http("POST", "/playlist/state", was ?? { videoPaths: [] });
      }
    });

    await cell("hide:undoHeld", async () => {
      const v = [];
      await undoAll(); await load(); await tab("Library");
      await js(`window.__noDepth = true; true`);
      if (await undoBtn()) return ["Undo shows before the Hide — proved nothing"];
      if (!(await openSide("k1"))) return ["no sidebar on k1 — proved nothing"];
      await sideClick("[data-side-hide]");
      if (!(await waitFor(async () => Object.keys((await hidden()).library).length === 1, 8000))) return ["the Hide never reached the backend — proved nothing"];
      if (!(await waitFor(async () => !(await titles()).includes("k1"), 8000))) return ["the Hide left k1 in the grid — its return would prove nothing"];
      const u = await waitFor(undoBtn, 8000);
      if (!u) return ["no Undo after the Hide while /library/undo-depth doesn't answer"];
      await clickAt(u.x, u.y);
      if (!(await waitFor(async () => (await titles()).includes("k1"), 8000))) v.push("Undo didn't bring k1 back");
      if (!(await waitFor(async () => !(await undoBtn()), 8000))) v.push("Undo still shows with nothing to undo");
      return v;
    });

    await cell("hide:lib", async () => {
      const v = [];
      await load(); await tab("Library");
      if (!(await openSide("k1"))) return ["no sidebar on k1 — proved nothing"];
      if (await hideTile() !== "Hide") return [`k1's Hide tile says ${J(await hideTile())} — proved nothing`];
      const n0 = (await calls()).length;
      const SEL = `[...document.querySelectorAll(".lib-scroll .card")].find((c) => c.querySelector('[data-title="k1"]'))`;
      const ops = js(`new Promise((res) => { const out = []; const t0 = performance.now(); const f = () => { const c = ${SEL};
        out.push(c ? +getComputedStyle(c).opacity : null); if (performance.now() - t0 < 1100) requestAnimationFrame(f); else res(out); }; requestAnimationFrame(f); })`);
      await sleep(20);
      await sideClick("[data-side-hide]"); await shot("hide-lib");
      const o = await ops;
      await sleep(300);
      const posted = (await calls()).slice(n0).filter((c) => c.p === "/hidden");
      const h = await hidden();
      const keys = Object.keys(h.library);
      console.log(`        hide: posted ${J(posted.map((c) => c.body))}, /hidden ${J(keys)}, status "${await status()}", opacity ${J(o.filter((x) => x != null).slice(0, 12))}`);
      if (posted.length !== 1 || posted[0].body.scope !== "library" || posted[0].body.hide?.length !== 1 || posted[0].body.hide[0].title !== "k1") v.push(`Hide posted ${J(posted)}`);
      if (keys.length !== 1 || !/k1/.test(keys[0])) v.push(`the backend holds ${J(keys)} (want k1's path)`);
      if ((await titles()).includes("k1")) v.push("k1 still shows in the grid");
      if (between(o, 0.05) < 2) v.push(`k1 didn't fade out (opacity per frame ${J(o.slice(0, 12))})`);
      if ((await status()) !== "Hidden: k1. Undo brings it back.") v.push(`the status says "${await status()}"`);
      if (await sideTitle()) v.push(`the sidebar stays open on ${await sideTitle()}`);
      // a reload keeps it hidden
      await load(); await tab("Library");
      if ((await titles()).includes("k1")) v.push("after a reload k1 shows again");
      // the top bar's Undo brings it back
      const u = await undoBtn();
      if (!u) return [...v, "no Undo in the top bar after the Hide"];
      await clickAt(u.x, u.y); await sleep(900);
      if (!(await titles()).includes("k1")) v.push("Undo didn't bring k1 back");
      if (Object.keys((await hidden()).library).length) v.push(`after Undo the backend still holds ${J(Object.keys((await hidden()).library))}`);
      if ((await status()) !== "Unhidden: k1") v.push(`after Undo the status says "${await status()}"`);
      return v;
    });

    await cell("hide:look", async () => {
      const v = [];
      const TILE = `(() => { const e = document.querySelector("${SIDE} [data-side-hide]"); if (!e) return null; const i = e.querySelector(".side-tile-ico"), cs = getComputedStyle(e);
        return { bg: cs.backgroundColor, tr: cs.transform, scale: cs.scale, glow: getComputedStyle(i).boxShadow, html: document.documentElement.className }; })()`;
      try {
        for (const [k, s] of [["on", { glows: true, liveWallpaperBehindAllTabs: false, morphs: true }], ["off", { glows: false, liveWallpaperBehindAllTabs: true, morphs: false }]]) {
          await setSettings(s);
          await load(); await tab("Library");
          if (!(await openSide("k2"))) { v.push(`${k}: no sidebar on k2`); continue; }
          const r = await page(`const e = document.querySelector("${SIDE} [data-side-hide]"); e?.scrollIntoView({ block: "center" }); await new Promise((r) => setTimeout(r, 200));
            const b = e?.getBoundingClientRect(); return b ? { x: b.x + b.width / 2, y: b.y + b.height / 2 } : null;`);
          if (!r) { v.push(`${k}: no Hide tile`); continue; }
          await mvTo(r.x, r.y, 450);
          const t = await js(TILE);
          console.log(`        ${k}: ${J(t)}`);
          if (/rgba\(0, 0, 0, 0\)|transparent/.test(t.bg)) v.push(`${k}: the tile has no fill of its own (${t.bg})`);
          // the glow: a coloured shadow outside the chip (its inset ring is the no-glow look)
          const glows = t.glow.split(/,(?![^(]*\))/).filter((x) => !/inset|none/.test(x) && !/rgba\(0, 0, 0/.test(x));
          if (k === "on" && !glows.length) v.push(`on: the tile's icon has no glow (${t.glow})`);
          if (k === "off") {
            if (!/no-glow/.test(t.html) || !/bg-live/.test(t.html) || !/no-motion/.test(t.html)) v.push(`the toggles didn't apply: "${t.html}" — proved nothing`);
            if (glows.length) v.push(`no-glow: the tile's icon still glows (${t.glow})`);
            if (t.tr !== "none" || (t.scale && t.scale !== "none")) v.push(`motion off: the hovered tile moved (transform ${t.tr}, scale ${t.scale})`);
          }
          await shot(`tile-${k}`);
          await mvTo(5, 5, 100);
        }
      } finally { await setSettings({ glows: true, liveWallpaperBehindAllTabs: false, morphs: true }); }
      return v;
    });

    await cell("hide:multi", async () => {
      const v = [];
      await load(); await tab("Library");
      for (const t of ["k2", "k3", "k4"]) { const b = await cardBox(t); if (!b) { v.push(`no card ${t}`); continue; } await clickAt(b.x, b.y, "left", ["control"]); await sleep(200); }
      const nSel = await js(`document.querySelectorAll(".lib-scroll .card:not([data-leaving]).selected").length`);
      if (nSel !== 3) return [...v, `Ctrl-clicks selected ${nSel} cards — proved nothing`];
      // a card outside the selection: its own Hide
      await openSide("k1");
      if (await hideTile() !== "Hide") v.push(`a card outside the selection: ${J(await hideTile())} (want its own "Hide")`);
      await openSide("k3");
      console.log(`        on the selection: ${J(await hideTile())} | ${await js(`document.querySelectorAll(".lib-scroll .card.selected").length`)} selected`);
      if (await hideTile() !== "Hide 3") v.push(`the selection's tile: ${J(await hideTile())} (want "Hide 3")`);
      await sideClick("[data-side-hide]"); await sleep(400);
      const left = await titles();
      if (["k2", "k3", "k4"].some((t) => left.includes(t)) || !left.includes("k1")) v.push(`after Hide 3 the grid shows ${J(left)}`);
      if (Object.keys((await hidden()).library).length !== 3) v.push(`the backend holds ${J(Object.keys((await hidden()).library))}`);
      if ((await status()) !== "Hidden: 3 wallpapers. Undo brings them back.") v.push(`the status says "${await status()}"`);
      const u = await undoBtn();
      if (u) { await clickAt(u.x, u.y); await sleep(900); }
      const back = await titles();
      if (!["k2", "k3", "k4"].every((t) => back.includes(t))) v.push(`one Undo brought back ${J(back)}`);
      return v;
    });

    // the selection grows under an open sidebar (Ctrl-clicks on its cards): k2's sidebar, then k2, k3, k4 Ctrl-clicked in turn.
    // `sample(sel)` starts frames of `sel` (SWAP_SAMPLE) before the Ctrl-click on `t`; `num` keeps only a frame's number
    const growSel = async (motion, steps) => {
      await setSettings({ morphs: motion }); await load(); await tab("Library");
      if ((await js(`document.documentElement.classList.contains("no-motion")`)) === motion) return { err: ":root.no-motion doesn't follow the setting — proved nothing" };
      if (!(await openSide("k2"))) return { err: "no sidebar on k2 — proved nothing" };
      const out = [];
      for (const [t, sel, inner] of steps) {
        const b = await cardBox(t); if (!b) return { err: `no card ${t}` };
        await sleep(300);
        const fr = sel ? js(MO.SWAP_SAMPLE(`${SIDE} ${sel}`, 1100, { inner })) : null;
        if (sel) await sleep(150);
        await clickAt(b.x, b.y, "left", ["control"]);
        if (sel && motion && !out.some((x) => x)) { await sleep(110); await shot(`text-${steps.tag}`); }
        out.push(fr ? await fr : null);
      }
      return { out };
    };
    const num = (fr) => (fr ?? []).map((x) => x[1] == null ? x : [x[0], String(x[1]).replace(/\D+/g, ""), ...x.slice(2)]);

    await cell("text:hideTile", async () => {
      const v = [];
      try {
        for (const motion of [true, false]) {
          const m = motion ? "on" : "off", steps = [["k2", null], ["k3", "[data-side-hide]"], ["k4", "[data-side-hide]", true]];
          steps.tag = "hidetile";
          const r = await growSel(motion, steps);
          if (r.err) return [...v, `motion ${m}: ${r.err}`];
          const [, two, three] = r.out;
          console.log(`        ${m}: ${[two, three].map((f) => (f ?? []).map((x) => x[1]).filter((x, i, a) => x !== a[i - 1]).join(" > ")).join(" | ")}`);
          v.push(...MO.judgeSwap(`motion ${m}: "Hide" → "Hide 2"`, two, "Hide", "Hide 2", { motion }));
          v.push(...MO.judgeSwap(`motion ${m}: "Hide 2" → "Hide 3", the number`, num(three), "2", "3", { motion, morph: false }));
          if ((await hideTile()) !== "Hide 3") v.push(`motion ${m}: at the end the tile reads ${J(await hideTile())}, want "Hide 3"`);
        }
        return v;
      } finally { await setSettings({ morphs: true }); }
    });

    await cell("text:selNote", async () => {
      const v = [];
      try {
        for (const motion of [true, false]) {
          const m = motion ? "on" : "off", steps = [["k2", null], ["k3", null], ["k4", ".side-sub"]];
          steps.tag = "selnote";
          const r = await growSel(motion, steps);
          if (r.err) return [...v, `motion ${m}: ${r.err}`];
          const fr = r.out[2];
          console.log(`        ${m}: ${(fr ?? []).map((x) => x[1]).filter((x, i, a) => x !== a[i - 1]).join(" > ")}`);
          if (!(fr ?? []).some((x) => /^applies to 3 selected$/.test(x[1] ?? ""))) v.push(`motion ${m}: the note never read "applies to 3 selected" (${J((fr ?? []).at(-1)?.[1])}) — proved nothing`);
          v.push(...MO.judgeSwap(`motion ${m}: applies to 2 → 3 selected, the number`, num(fr), "2", "3", { motion, morph: false }));
          // the note itself: k4 and k3 taken off (3 → 2 → 1), k3 put back and taken off again. The body sampled as drawn
          const PARTS = { note: `${SIDE} .side-sub`, body: `${SIDE} .side-scroll` };
          const step = async (t, pic) => {
            const b = await cardBox(t); if (!b) return null;
            await sleep(300);
            if (!(await page(`return !!document.elementFromPoint(${b.x}, ${b.y})?.closest(".card")?.querySelector('[data-title="${t}"]')`))) return null; // something lies over the card
            const s = js(MO.SAMPLE(PARTS, 1300)); await sleep(150);
            await clickAt(b.x, b.y, "left", ["control"]);
            if (pic && motion) { await sleep(60); await shot(`text-selnote-${pic}`); }
            return await s;
          };
          if (!(await step("k4")) || !(await js(`document.querySelector("${SIDE} .side-sub")?.textContent === "applies to 2 selected"`))) return [...v, `motion ${m}: k4 off never left "applies to 2 selected" — proved nothing`];
          for (const [what, pic] of [["leave", "out"], ["appear", "in"]]) {
            const s = await step("k3", pic); if (!s) return [...v, `motion ${m}: k3's card is covered or gone — proved nothing`];
            const name = `motion ${m}: the note at ${what === "leave" ? "2 → 1" : "1 → 2"} selected`, ys = s.body.map((x) => x[3]), dist = Math.abs(ys.at(-1) - ys[0]);
            console.log(`        ${m} ${what}: opacity ${MO.brief(s.note)}; body at ${[...new Set(ys)].slice(0, 12).join(" ")}`);
            v.push(...MO.judge(name, s.note, { [what]: true, still: !motion, maxMs: motion ? 450 : 330 }));
            if (dist < 5) v.push(`${name}: the body moved ${dist} px — proved nothing`);
            const mids = new Set(ys.filter((y) => y > Math.min(ys[0], ys.at(-1)) + 1 && y < Math.max(ys[0], ys.at(-1)) - 1)).size;
            if (motion ? mids < 3 : mids > 0) v.push(`${name}: the body went through ${mids} places in between (${J([...new Set(ys)].slice(0, 6))}), want ${motion ? "a glide (≥ 3)" : "its new place at once"}`);
          }
          // off and on again within the fade (in the page: 80 ms apart whatever the machine does)
          const s = js(MO.SAMPLE(PARTS, 900)); await sleep(150);
          await page(`const c = [...document.querySelectorAll(".lib-scroll .card:not([data-leaving])")].find((x) => x.querySelector('[data-title="k3"]')).querySelector(".thumb-wrap");
            const hit = () => c.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, ctrlKey: true })); hit(); await new Promise((r) => setTimeout(r, 80)); hit();`);
          const q = await s, qy = [...new Set(q.body.map((x) => x[3]))];
          console.log(`        ${m} off and on: opacity ${MO.brief(q.note)}; body at ${qy.slice(0, 8).join(" ")}`);
          if (!q.note.some((x) => x[1] != null && x[1] < 0.95)) v.push(`motion ${m}: k3 off and on never started the note's fade — proved nothing`);
          if (q.note.some((x) => x[1] == null) || (q.note.at(-1)[1] ?? 0) < 0.99) v.push(`motion ${m}: k3 off and on within the fade: the note went (${MO.brief(q.note)}), want it to come back from where it was`);
          if (Math.max(...qy) - Math.min(...qy) > 0.75) v.push(`motion ${m}: k3 off and on within the fade moved the body (${J(qy.slice(0, 6))})`);
        }
        return v;
      } finally { await setSettings({ morphs: true }); }
    });

    await cell("hide:filter", async () => {
      const v = [];
      await load(); await tab("Library");
      await openFilters(true);
      const before = await yoursRows();
      if (await hiddenRow()) v.push(`a Hidden row with nothing hidden (Yours ${J(before)})`);
      await closeFilters(true); // the right side's other panel: the sidebar takes it
      await openSide("k2");
      if (!(await sideClick("[data-side-hide]"))) return [...v, "no Hide on k2's sidebar"];
      await openFilters(true);
      const after = await yoursRows();
      console.log(`        Yours before ${J(before)}, after a Hide ${J(after)}`);
      if (!after.includes("@hidden")) return [...v, `no Hidden row after a Hide (Yours ${J(after)})`];
      await seg("inc");
      let t = await titles();
      console.log(`        Hidden ✓: ${J(t)}`);
      if (J(t) !== J(["k2"])) v.push(`Hidden ✓ shows ${J(t)} (want only k2)`);
      await shot("filter");
      await seg("exc");
      t = await titles();
      if (t.includes("k2") || !t.includes("k1")) v.push(`Hidden ✕ shows ${J(t)} (want everything but k2)`);
      await seg("off");
      t = await titles();
      if (t.includes("k2") || !t.includes("k1")) v.push(`Hidden off shows ${J(t)} (want everything but k2)`);
      // ✓ again: Unhide in the sidebar
      await seg("inc");
      await closeFilters(true);
      await openSide("k2");
      console.log(`        a hidden card's tile: ${J(await hideTile())}`);
      if (await hideTile() !== "Unhide") v.push(`a hidden card's tile: ${J(await hideTile())} (want "Unhide")`);
      const n0 = (await calls()).length;
      if (await sideClick("[data-side-hide]")) {
        await sleep(500);
        const posted = (await calls()).slice(n0).filter((c) => c.p === "/hidden");
        if (posted.length !== 1 || J(posted[0].body.unhide?.length) !== "1") v.push(`Unhide posted ${J(posted)}`);
        if (Object.keys((await hidden()).library).length) v.push("the backend still holds k2 after Unhide");
        if ((await titles()).length) v.push(`the Hidden view still shows ${J(await titles())}`);
        if (!(await js(`!!document.querySelector(".lib-scroll [data-wf-none]")`))) v.push("the empty Hidden view says nothing");
        if ((await status()) !== "Unhidden: k2") v.push(`the status says "${await status()}"`);
      } else v.push("no Unhide tile to click");
      // the row off: k2 in the grid again
      await openFilters(true); await seg("off");
      if (!(await titles()).includes("k2")) v.push("after Unhide and the row off, k2 isn't in the grid");
      return v;
    });

    await cell("hide:browse", async () => {
      const v = [];
      await load();
      if (!(await browseSource(WS))) return ["no Workshop source — proved nothing"];
      await openSide("ws-2", false);
      if (!(await sideClick("[data-side-hide]"))) return ["no Hide on ws-2's sidebar"];
      await sleep(300);
      let t = await titles(false);
      const h = await hidden();
      const e = Object.values(h.browse)[0];
      console.log(`        after Hide: ${J(t)} | /hidden ${J(Object.keys(h.browse))} source ${e?.source} card ${e?.card?.workshopId}`);
      if (t.includes("ws-2") || !t.includes("ws-1")) v.push(`after Hide the Workshop shows ${J(t)}`);
      if (Object.keys(h.browse).length !== 1 || e?.card?.workshopId !== "940001") v.push(`the backend holds ${J(h.browse)}`);
      await openFilters(false);
      const rows = await yoursRows();
      if (!rows.includes("@hidden")) return [...v, `no Hidden row in the Workshop's column (${J(rows)})`];
      const b0 = await js(`window.__st.browses`);
      await seg("inc"); await sleep(300);
      t = await titles(false);
      console.log(`        Hidden ✓: ${J(t)}, ${await js(`window.__st.browses`) - b0} list read(s)`);
      if (J(t) !== J(["ws-2"])) v.push(`Hidden ✓ on the Workshop shows ${J(t)} (want only ws-2)`);
      if ((await js(`window.__st.browses`)) !== b0) v.push("Hidden ✓ asked the Workshop for a list");
      if (await js(`document.querySelectorAll(".scroll:not(.lib-scroll) .skel-card").length`)) v.push("placeholders under the Hidden view");
      await closeFilters(false);
      await openSide("ws-2", false);
      if (await hideTile() !== "Unhide") v.push(`the hidden Workshop card's tile: ${J(await hideTile())}`);
      if (!(await sideClick("[data-side-hide]"))) v.push("no Unhide to click");
      await sleep(300);
      if (Object.keys((await hidden()).browse).length) v.push("the backend still holds ws-2 after Unhide");
      await openFilters(false); await seg("off"); await sleep(400);
      t = await titles(false);
      if (!t.includes("ws-2")) v.push(`after Unhide and the row off the Workshop shows ${J(t)}`);
      return v;
    });

    await cell("hide:web", async () => {
      const v = [];
      await load();
      const web = await browseSource(WEB);
      if (!web) return ["no web source — proved nothing"];
      const tog = () => js(`!!document.querySelector('[data-sortsplit] [data-wf-toggle][data-wf-page="browse"]')`);
      await openFilters(false);
      if (await hiddenRow()) v.push(`${web.name}: a Hidden row with nothing hidden`);
      await closeFilters(false);
      const first = (await titles(false))[0];
      await openSide(first, false);
      if (!(await sideClick("[data-side-hide]"))) return [...v, "no Hide to click"];
      await sleep(400);
      if ((await titles(false)).includes(first)) v.push(`${first} still shows after Hide`);
      if (!(await tog())) return [...v, "no filter toggle after a Hide on a web source"];
      await openFilters(false);
      const groups = await js(`[...document.querySelectorAll(".wf-col:not(.closing) [data-wf-group]")].map((g) => g.dataset.wfGroup)`);
      const rows = await yoursRows();
      console.log(`        ${web.name}: groups ${J(groups)}, Yours ${J(rows)}`);
      if (J(groups) !== J(["sources", "shared"]) || J(rows) !== J(["@hidden"])) v.push(`the web source's column: ${J({ groups, rows })} (want Sources, then Yours → Hidden alone)`);
      await seg("inc");
      const t = await titles(false);
      if (J(t) !== J([first])) v.push(`Hidden ✓ shows ${J(t)} (want ${first})`);
      await shot("web");
      await closeFilters(false);
      await openSide(first, false);
      if (!(await sideClick("[data-side-hide]"))) v.push("no Unhide to click");
      await openFilters(false); await seg("off"); await sleep(500);
      if (await hiddenRow()) v.push("the Hidden row stays with nothing hidden and the row off");
      if (!(await tog())) v.push("no filter toggle on Browse");
      if (!(await titles(false)).includes(first)) v.push(`${first} isn't back in the list`);
      return v;
    });
  } catch (e) {
    results.push({ name: "setup", v: [e.message] });
    console.log(`ERROR setup: ${e.message}`);
  }
  await setSettings({ autoAddWeWallpapersToLibrary: false, morphs: true, glows: true, liveWallpaperBehindAllTabs: false }).catch(() => {});
  if (FIX) { try { fs.writeFileSync(FIX, "{}"); } catch { /* the stack is going */ } }
  const fail = results.filter((r) => r.v.length).length;
  console.log(`HIDDEN pass=${results.length - fail} fail=${fail}`);
  fs.writeFileSync(path.join(OUT, "hidden.json"), JSON.stringify(results, null, 1));
  app.exit(fail ? 1 : 0);
});
