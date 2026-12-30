// scripts/test-steam-signin.sh § 3: drives a private backend whose "Steam client" is fake_steamclient.c (Helpers/SteamClientUgc.cs)
import fs from "node:fs";
const [U, T] = [process.env.U, process.env.T];
const TOKEN = fs.readFileSync(`${process.env.XDG_CONFIG_HOME}/liascape/serve.token`, "utf8").trim();
const realFetch = globalThis.fetch;
globalThis.fetch = (u, o = {}) => realFetch(u, { ...o, headers: { ...(o.headers || {}), "X-Liascape-Token": TOKEN } });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
// Waits on what the fake Steam client or the backend reports, never on a time: each Steam-client helper is a new process, and
// on a loaded or freshly booted machine it can take seconds to start (FAKE_UGC_OPEN_DELAY_MS replays that). The ceiling only
// ends a run where it never comes. True = it came.
// a race's give-up time (null): unref'd, so a request that answered in time leaves nothing to keep node running at the end
const ceiling = (ms) => new Promise((r) => setTimeout(() => r(null), ms).unref());
const until = async (pred, ms = 60000) => { for (let i = 0; i < ms / 50; i++) { if (await pred()) return true; await sleep(50); } return !!(await pred()); };
const out = (ok, name, extra = "") => console.log(`${ok ? "PASS" : "FAIL"}  ${name}${extra ? " — " + extra : ""}`);
const urls = () => fs.readFileSync(`${T}/xdg-open.urls`, "utf8").trim().split("\n").filter(Boolean);
const ev = {}; // page URL → its download-progress payloads
const todo = []; // WS steam-todo payloads (the Steam to-do — Web/SteamTodo.cs)
const ws = new WebSocket(U.replace("http", "ws") + "/events?token=" + encodeURIComponent(TOKEN));
ws.onmessage = (m) => { const e = JSON.parse(m.data); if (e.type === "download-progress") (ev[e.payload.id] ??= []).push(e.payload);
  if (e.type === "steam-todo") todo.push(e.payload); };
const post = (p, body) => fetch(U + p, { method: "POST", headers: { "Content-Type": "application/json" }, body: body === undefined ? undefined : JSON.stringify(body) });
await new Promise((r) => { ws.onopen = r; });
const sources = await (await fetch(U + "/sources")).json();
const src = sources.find((s) => s.supportsTagFilter)?.index ?? sources.findIndex((s) => s.supportsTagFilter);
const pageUrl = (id) => `https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`;
const result = (id) => ({ title: `ws-${id}`, thumbnailUrl: "", pageUrl: pageUrl(id), workshopId: id, isScene: false, trailerKnown: true });
const download = (id, signal) => fetch(U + "/download", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ source: src, result: result(id), apply: false }), signal });
const lib = async () => (await (await fetch(U + "/library")).json());
const alive = (pid) => { try { process.kill(pid, 0); return true; } catch { return false; } };
const childPid = () => +fs.readFileSync(`${T}/steamlib/child.pid`, "utf8").trim();
const released = () => fs.existsSync(`${T}/steamlib/released`) ? fs.readFileSync(`${T}/steamlib/released`, "utf8").split("\n").filter(Boolean) : [];

const statuses = (id) => (ev[pageUrl(id)] ?? []).map((e) => e.status).filter(Boolean);
const waitUrl = async (id, from, ms = 5000) => { for (let i = 0; i < ms / 50; i++) { if (urls().slice(from).some((x) => x.includes(id))) return true; await sleep(50); } return false; };
const NOTE = "Opened in Steam: subscribe there and it downloads here"; // a download waiting on its page (WorkshopDownloader.OpenedInSteam)

// a. the Steam client does it
let n0 = urls().length;
let r = await Promise.race([download("710000001"), ceiling(60000)]);
let body = r ? await r.json() : null;
out(r?.status === 200 && body?.workshopId === "710000001", "through the Steam client: the download finishes", r ? `${r.status} ${JSON.stringify(body).slice(0, 140)}` : "timed out");
const pct = (ev[pageUrl("710000001")] ?? []).filter((e) => e.value > 0 && e.value < 1).map((e) => +e.value.toFixed(3));
out(new Set(pct).size >= 2 && pct.every((v, i) => i === 0 || v >= pct[i - 1]), "a real percent between 0 and 1 (Steam's bytes), climbing", `[${pct.slice(0, 8)}]`);
const sts = [...new Set((ev[pageUrl("710000001")] ?? []).map((e) => e.status).filter(Boolean))];
const seq = (ev[pageUrl("710000001")] ?? []).map((e) => e.status).filter(Boolean);
const firstBytes = seq.indexOf("Steam is downloading it…");
out(sts.includes("Subscribing through Steam…") && firstBytes >= 0 && !seq.slice(firstBytes).includes("Waiting for Steam…"),
  "the steps: Subscribing through Steam… → Steam is downloading it…, never back to waiting", sts.join(" | "));
out(urls().length === n0, "nothing opened in the Steam app", `${urls().length - n0} opened`);
out((await lib()).some((i) => i.workshopId === "710000001"), "/library has it (from the folder Steam reported — not the Workshop folder)");
await until(() => !alive(childPid()) && released().includes("user") && released().includes("pipe"));
let rel = released();
out(!alive(childPid()) && rel.includes("user") && rel.includes("pipe"), "the helper released its Steam user + pipe and exited", `pid ${childPid()} alive ${alive(childPid())}, released [${rel}]`);

// a2. a Steam app download during Steam's cooldown: the client's subscribe never reaches steamcommunity.com, so nothing holds
// it (Helpers/SteamCooldownHold.cs holds only a step the cooldown refuses). The cooldown is tripped by an Author lookup of a
// profile link (its XML read through SteamGate) that the fake community answers 429 (Retry-After 6 s); the checks after this
// one start once it has ended.
{
  await realFetch(process.env.FAKE + "/__ratelimit?after=6");
  await fetch(U + "/workshop/author?q=" + encodeURIComponent("https://steamcommunity.com/id/cooldown-trip"));
  const cool = (await (await fetch(U + "/steam/status")).json()).cooldownMs ?? 0;
  const r2 = await Promise.race([download("710000010"), ceiling(60000)]);
  const b2 = r2 ? await r2.json().catch(() => null) : null;
  const left = (await (await fetch(U + "/steam/status")).json()).cooldownMs ?? 0;
  const heldSeen = statuses("710000010").filter((s) => /Held|downloads before it/.test(s));
  out(cool > 0 && left > 0 && r2?.status === 200 && b2?.workshopId === "710000010" && heldSeen.length === 0,
    "a Steam app download during a cooldown: never held, it finishes through the Steam client while the cooldown is still on",
    `cooldown ${cool} ms, ${left} ms left after | ${r2?.status} | ${statuses("710000010").join(" | ")}`);
  await until(async () => ((await (await fetch(U + "/steam/status")).json()).cooldownMs ?? 0) === 0, 15000);
  await until(() => !alive(childPid()));
}

// b. Steam refuses (not running / WE not owned) and no sign-in here → the fallback order's last step: the item's page through
// the Steam to-do, with its note (never a failure while a step is left); Stop ends the download as skipped
fs.writeFileSync(`${T}/steamlib/fail-init`, "");
n0 = urls().length;
const pB = download("710000002");
const openedB = await waitUrl("710000002", n0, 60000);
await until(() => statuses("710000002").includes(NOTE), 5000);
const todoB = await (await fetch(U + "/steam-todo")).json();
out(openedB && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/710000002" && statuses("710000002").includes(NOTE) && todoB.current?.id === "710000002",
  "Steam refused the helper, no sign-in → the item's page opens through the Steam to-do, its status says \"" + NOTE + "\"",
  `opened ${urls().slice(n0).join(" ")} | ${statuses("710000002").join(" | ")} | to-do ${JSON.stringify(todoB).slice(0, 120)}`);
fs.rmSync(`${T}/steamlib/fail-init`);
await post("/steam-todo/stop");
r = await Promise.race([pB, ceiling(10000)]);
body = r ? await r.json().catch(() => null) : null;
out(body?.skipped === true, "…Stop in the to-do ends that download as skipped", JSON.stringify(body));

// c. cancel from the page mid-download: the child releases Steam and exits, nothing imported
const r0 = released().length;
const ac = new AbortController();
const pc = download("710000003", ac.signal).catch(() => "aborted");
await until(() => (ev[pageUrl("710000003")] ?? []).some((e) => e.value > 0));
ac.abort(); await pc; await until(() => !alive(childPid()) && released().length >= r0 + 2);
const pid3 = childPid();
out(!alive(pid3) && released().length >= r0 + 2 && !(await lib()).some((i) => i.workshopId === "710000003"),
  "cancelled mid-download: the child released Steam + exited, nothing imported", `pid ${pid3} alive ${alive(pid3)}, released +${released().length - r0}`);
// d. "Subscribe with Steam login" signed out: straight to the page even though the Steam client would answer — the client
// never stands in for that mode, no helper started
const settings = await (await fetch(U + "/settings")).json();
await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ...settings, workshopDownloadMode: "subscribe" }) });
const pidBefore = childPid();
n0 = urls().length;
const pd = download("710000004");
let u = null;
for (let i = 0; i < 100 && !u; i++) { await sleep(100); u = urls().slice(n0).find((x) => x.includes("710000004")) ?? null; }
out(u === "steam://url/CommunityFilePage/710000004" && childPid() === pidBefore, "Subscribe with Steam login, signed out: the page opens, the Steam-client helper isn't used", `${u ?? "nothing opened"}, helper pid ${childPid() === pidBefore ? "unchanged" : "NEW"}`);
const st4 = (ev[pageUrl("710000004")] ?? []).map((e) => e.status).filter(Boolean);
out(st4.includes(NOTE), "…its status says \"" + NOTE + "\"", st4.join(" | "));
const d4 = `${T}/ws3/431960/710000004`; fs.mkdirSync(d4, { recursive: true });
fs.copyFileSync(`${T}/clip.mp4`, `${d4}/v.mp4`); fs.writeFileSync(`${d4}/project.json`, JSON.stringify({ type: "video", file: "v.mp4", title: "ws-710000004" }));
r = await Promise.race([pd, ceiling(60000)]);
out(r?.status === 200, "…and finishes once Steam has it", r ? String(r.status) : "timed out");
await post("/steam-todo/next"); // the Steam to-do's entry waits for the user's Next even after Steam delivered
// e. no duplicate copy: the WE folder setting names Steam's folder THROUGH A SYMLINK, the Steam client
// reports the real folder → still linked into the library (local/<id>), never copied (workshop/<id>)
fs.symlinkSync(`${T}/steamlib`, `${T}/wslink`);
const cur = await (await fetch(U + "/settings")).json();
await fetch(U + "/settings", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ ...cur, workshopDownloadMode: "steamapp", workshopFolder: `${T}/wslink` }) });
r = await Promise.race([download("710000005"), ceiling(60000)]);
body = r ? await r.json() : null;
const vp = body?.videoPath ?? "";
const linked = /\/library\/local\/710000005(\/|$)/.test(vp) && fs.lstatSync(vp.replace(/\/[^/]*$/, "")).isSymbolicLink();
out(r?.status === 200 && linked, "a Workshop folder setting through a symlink: the item is LINKED (local/), not copied", vp || (r ? String(r.status) : "timed out"));
// f. Delete from source under "Use the Steam app" → the Steam client unsubscribes itself; nothing opens in the Steam app
const unsub = []; ws.addEventListener("message", (m) => { const e = JSON.parse(m.data); if (e.type === "unsub-progress") unsub.push(e.payload); });
const item = async (id) => (await lib()).find((i) => i.workshopId === id);
const queue = async () => (await (await fetch(U + "/workshop/queue")).json()).pending;
const dropAndDrain = async (id) => {
  const it = await item(id); if (!it) return false;
  await fetch(U + "/workshop/delete-from-source", { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ items: [it] }) });
  unsub.length = 0;
  await fetch(U + "/workshop/drain", { method: "POST" });
  await until(() => unsub.some((e) => e.finished));
  return true;
};
n0 = urls().length;
const had = fs.existsSync(`${T}/steamlib/sub-710000005`);
const ok5 = await dropAndDrain("710000005");
out(ok5 && had && !fs.existsSync(`${T}/steamlib/sub-710000005`) && urls().length === n0 && !(await queue()).includes("710000005"),
  "Delete from source under Use the Steam app: Steam unsubscribes it, nothing opens, the queue is empty",
  `was subscribed ${had}, still ${fs.existsSync(`${T}/steamlib/sub-710000005`)}, opened ${urls().length - n0}, finished ${JSON.stringify(unsub.at(-1) ?? null)}`);
// the user's own unsubscribe reports its progress (the toast), counted 0 of 1 then 1 of 1
out(unsub.some((e) => !e.finished && e.total === 1 && e.done === 0 && e.currentId === "710000005") && unsub.some((e) => !e.finished && e.total === 1 && e.done === 1),
  "…and reports its progress (0 of 1, then 1 of 1): unsub-progress stays for the user's own unsubscribes", JSON.stringify(unsub));
// Steam unreachable, no sign-in → the fallback order's last step: its page through the Steam to-do, pending until Next
fs.writeFileSync(`${T}/steamlib/fail-init`, "");
n0 = urls().length; todo.length = 0;
const ok1 = await dropAndDrain("710000001");
const pageMsg = unsub.find((e) => e.message)?.message ?? "";
await waitUrl("710000001", n0);
out(ok1 && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/710000001" && (await queue()).includes("710000001")
  && todo.at(-1)?.action === "unsubscribe" && pageMsg === "Click Unsubscribe on the page Steam opened, then Next.",
  "…Steam unreachable, no sign-in: its page opens through the Steam to-do, pending until Next, the status says what to click", `opened ${urls().slice(n0).join(" ")} | ${pageMsg}`);
fs.rmSync(`${T}/steamlib/fail-init`);
// Steam reachable again → the to-do's "Let the Steam app do all 1" unsubscribes it through the Steam client
await post("/steam-todo/use-steam-app");
await until(async () => !fs.existsSync(`${T}/steamlib/sub-710000001`) && !(await queue()).includes("710000001"));
out(!fs.existsSync(`${T}/steamlib/sub-710000001`) && !(await queue()).includes("710000001"),
  "…and \"Let the Steam app do all 1\" (Steam back) unsubscribes it through the Steam client", `still subscribed ${fs.existsSync(`${T}/steamlib/sub-710000001`)}`);

// g. Undo after Steam already
// unsubscribed → subscribed again, by the fallback order. 710000001 is the latest batch (the Steam client unsubscribed it from
// the to-do), 710000005 the one before (the Steam client unsubscribed it).
const undo = async () => (await (await fetch(U + "/library/undo", { method: "POST" })).json());
// 710000001: Steam reachable → the Steam client subscribes it again
const relBefore = released().length;
await undo();
await until(() => fs.existsSync(`${T}/steamlib/sub-710000001`));
// the re-subscribe's helper runs until Steam reports it installed — let it finish before Steam goes "unreachable" below
await until(() => released().length >= relBefore + 2);
out(fs.existsSync(`${T}/steamlib/sub-710000001`) && !(await queue()).includes("710000001") && !!(await item("710000001")),
  "Undo after Steam unsubscribed it: subscribed again through the Steam client, back in the library, off the queue",
  `subscribed ${fs.existsSync(`${T}/steamlib/sub-710000001`)}, in library ${!!(await item("710000001"))}`);
// 710000005 with Steam unreachable, no sign-in → the undo happens (back in the library) and the re-subscribe takes the order's
// last step: its page through the Steam to-do; the status bar says what to click
fs.writeFileSync(`${T}/steamlib/fail-init`, "");
n0 = urls().length; unsub.length = 0;
await undo();
await until(() => unsub.some((e) => e.message));
const msg = unsub.find((e) => e.message)?.message ?? "";
await waitUrl("710000005", n0);
out(urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/710000005" && /^Undone\. To keep it subscribed, click Subscribe on the page Steam opened/.test(msg) && !!(await item("710000005")),
  "…Steam unreachable, no sign-in: back in the library, the re-subscribe opens its page through the Steam to-do", `opened ${urls().slice(n0).join(" ")} | ${msg}`);
await post("/steam-todo/stop");
fs.rmSync(`${T}/steamlib/fail-init`);

// h. the Steam to-do: one page at a time, app-wide; the user's Next moves on — nothing is detected,
// and the page route never connects to the Steam client (no steam-ugc child) unless "Let the Steam app do all N" is clicked
const setMode = async (mode) => { const c = await (await fetch(U + "/settings")).json(); await post("/settings", { ...c, workshopDownloadMode: mode }); };
const helpersLog = () => fs.existsSync(`${T}/steamlib/helpers.log`) ? fs.readFileSync(`${T}/steamlib/helpers.log`, "utf8").split("\n").filter(Boolean) : [];
const lastTodo = () => todo.at(-1) ?? null;
const waitTodo = async (pred, ms = 5000) => { for (let i = 0; i < ms / 50 && !pred(lastTodo()); i++) await sleep(50); return lastTodo(); };
const dropItem = (id) => { const d = `${T}/steamlib/${id}`; /* the WE folder setting is $T/wslink → steamlib since e. */ fs.mkdirSync(d, { recursive: true });
  fs.copyFileSync(`${T}/clip.mp4`, `${d}/v.mp4`); fs.writeFileSync(`${d}/project.json`, JSON.stringify({ type: "video", file: "v.mp4", title: `ws-${id}` })); };
const settle = (p, ms = 15000) => Promise.race([p.then(async (r) => ({ status: r.status, body: await r.json().catch(() => null) })), ceiling(ms)]);

await setMode("subscribe"); // signed out here: every download goes to its page
let h0 = helpersLog().length;
n0 = urls().length; todo.length = 0;
const ids3 = ["720000001", "720000002", "720000003"];
// started one after another (each in the to-do before the next request): concurrent requests reach the to-do in any order
const dl3 = [];
for (const [k, id] of ids3.entries()) { dl3.push(download(id)); await waitTodo((x) => x?.total === k + 1); }
let t = await waitTodo((x) => x?.total === 3);
await sleep(800);
out(urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/720000001",
  "bulk download of 3 by the page: only the FIRST page opens", urls().slice(n0).join(" ") || "nothing opened");
out(t?.action === "subscribe" && t.index === 1 && t.total === 3 && t.remaining === 3 && t.current?.id === "720000001" && t.current?.title === "ws-720000001",
  "…WS steam-todo: subscribe, 1 of 3, the first item's id + title", JSON.stringify(t));
out(statuses("720000002").at(-1)?.includes("Steam to-do") && statuses("720000003").at(-1)?.includes("Steam to-do") && statuses("720000001").at(-1) === NOTE,
  "…the queued ones say \"In the Steam to-do\", the current one \"" + NOTE + "\"", ids3.map((id) => statuses(id).at(-1)).join(" | "));
out(t?.autoNext === true, "…item 1 wasn't on disk when its page opened → autoNext", JSON.stringify(t));
dropItem("720000001"); // Steam delivers item 1 (the user clicked Subscribe)
const r1 = await settle(dl3[0]);
out(r1?.status === 200 && r1.body?.workshopId === "720000001", "…item 1 arrives in the Workshop folder → its download finishes", JSON.stringify(r1)?.slice(0, 120));
// files that weren't there when its page opened = Steam downloading
// it = subscribed → the to-do moves on by itself, no POST /steam-todo/next
const opened2 = await waitUrl("720000002", n0);
t = await waitTodo((x) => x?.current?.id === "720000002");
out(opened2 && urls().length === n0 + 2 && t?.index === 2 && t?.total === 3 && t?.remaining === 2,
  "Steam delivered item 1 after its page opened → the second page opens by itself (no Next), 2 of 3", `${urls().slice(n0).join(" ")} | ${JSON.stringify(t)}`);
const tSkip = Date.now();
await post("/steam-todo/skip");
const r2 = await settle(dl3[1], 5000);
const opened3 = await waitUrl("720000003", n0);
out(opened3 && urls().length === n0 + 3 && lastTodo()?.current?.id === "720000003" && lastTodo()?.index === 3, "Skip → the third page opens, 3 of 3", urls().slice(n0).join(" "));
out(r2?.status === 200 && r2.body?.skipped === true && Date.now() - tSkip < 3000 && !(await item("720000002")),
  "…the skipped item's /download ends at once as skipped (not after 10 min), nothing imported", `${JSON.stringify(r2)} in ${Date.now() - tSkip} ms`);
await post("/steam-todo/stop");
const r3 = await settle(dl3[2], 5000);
t = await waitTodo((x) => x?.finished);
await sleep(300);
out(r3?.body?.skipped === true && t?.finished === true && urls().length === n0 + 3, "Stop → the rest ends as skipped, the to-do finished, nothing more opens", `${JSON.stringify(r3)} | ${JSON.stringify(t)}`);
out(helpersLog().length === h0, "…the page route never started a Steam-client helper", `${helpersLog().length - h0} helper log lines`);

// Delete from source of 3 (by the page, signed out): the two Steam has in its Workshop folder (720000001 dropped there, 710000001
// installed by the fake during g.) get their pages, one at a time; 710000004 has no folder in any Steam root now (it came from
// $T/ws3, not the WE folder setting since e. — like an owned one-off copy, never a subscription) →
// no page, blocked at once. Next = unsubscribed (blocked), Skip = kept subscribed (out of pending + blocked).
const delItems = [await item("720000001"), await item("710000004"), await item("710000001")].filter(Boolean);
h0 = helpersLog().length; n0 = urls().length; todo.length = 0; unsub.length = 0;
await post("/workshop/delete-from-source", { items: delItems });
await post("/workshop/drain");
await waitTodo((x) => x?.total >= 2);
await sleep(600);
out(delItems.length === 3 && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/720000001" && lastTodo()?.action === "unsubscribe" && lastTodo()?.total === 2,
  "bulk Delete from source of 3 (signed out, by the page): ONE page — the first item's, never the subscriptions list; Unsubscribe 1 of 2", `${urls().slice(n0).join(" ")} | ${JSON.stringify(lastTodo())}`);
out(!(await queue()).includes("710000004") && !urls().slice(n0).some((x) => x.includes("710000004")),
  "…the one with no Steam folder (an owned one-off copy): no page, no entry, off pending");
out((await queue()).includes("720000001"), "…the current one's id stays pending until Next");
await post("/steam-todo/next");
out(await waitUrl("710000001", n0) && !(await queue()).includes("720000001") && lastTodo()?.index === 2,
  "Next → unsubscribed (off pending) + the second page opens, 2 of 2", urls().slice(n0).join(" "));
await post("/steam-todo/skip");
t = await waitTodo((x) => x?.finished);
out(t?.finished === true && !(await queue()).includes("710000001"), "Skip → kept subscribed: off pending (and blocked), the to-do finished");
out(helpersLog().length === h0, "…no Steam-client helper for the page route's unsubscribes either");

// "Let the Steam app do all N": the remaining entries go through the (fake) Steam client — the saved mode stays subscribe.
// First with Steam unreachable: the panel says so and the to-do stays as it was.
n0 = urls().length; todo.length = 0;
const idsU = ["730000001", "730000002"];
const dlU = idsU.map((id) => download(id));
await waitTodo((x) => x?.total === 2);
fs.writeFileSync(`${T}/steamlib/fail-init`, "");
let ru = await (await post("/steam-todo/use-steam-app")).json();
t = await waitTodo((x) => !!x?.message && !x.busy);
out(!!ru.error && t?.total === 2 && t?.remaining === 2 && /couldn't be reached/.test(t?.message ?? ""),
  "Let the Steam app do all 2 — Steam unreachable: the panel says so, the to-do stays as it was", `${JSON.stringify(ru)} | ${JSON.stringify(t)}`);
fs.rmSync(`${T}/steamlib/fail-init`);
ru = await (await post("/steam-todo/use-steam-app")).json();
const ra = await Promise.all(dlU.map((p) => settle(p, 60000)));
out(!ru.error && ra.every((x, i) => x?.status === 200 && x.body?.workshopId === idsU[i]) && idsU.every((id) => fs.existsSync(`${T}/steamlib/sub-${id}`)),
  "…Steam reachable: both downloads finish through the Steam client (subscribed there)", JSON.stringify(ra.map((x) => x?.status)));
out(lastTodo()?.finished === true && urls().length === n0 + 1, "…the to-do finished, no further page opened", JSON.stringify(lastTodo()));
out(idsU.some((id) => statuses(id).includes("Waiting for the Steam app…")), "…one waited its turn: \"Waiting for the Steam app…\"",
  idsU.map((id) => statuses(id).join(" > ")).join(" || "));
out((await (await fetch(U + "/settings")).json()).workshopDownloadMode === "subscribe", "…the saved mode is unchanged (subscribe)");
// the same for unsubscribes: Delete from source → the to-do → "Let the Steam app do all 2" → the Steam client unsubscribes
todo.length = 0;
await post("/workshop/delete-from-source", { items: [await item("730000001"), await item("730000002")].filter(Boolean) });
await post("/workshop/drain");
await waitTodo((x) => x?.total === 2 && x.action === "unsubscribe");
await post("/steam-todo/use-steam-app");
await until(() => idsU.every((id) => !fs.existsSync(`${T}/steamlib/sub-${id}`)));
await sleep(300);
const qU = await queue();
out(idsU.every((id) => !fs.existsSync(`${T}/steamlib/sub-${id}`) && !qU.includes(id)) && lastTodo()?.finished === true,
  "…Delete from source of 2 → Let the Steam app do all 2: the Steam client unsubscribed both, the queue is empty", `pending [${qU}]`);

// "Use the Steam app" (steamapp) bulk: ONE helper child at a time, app-wide — no two subscribe/unsubscribe helpers connected at once
await setMode("steamapp");
const idsC = ["740000001", "740000002", "740000003"];
const rc = await Promise.all(idsC.map((id) => settle(download(id), 60000)));
out(rc.every((x) => x?.status === 200), "steamapp: 3 downloads at once all finish", JSON.stringify(rc.map((x) => x?.status)));
const spans = {}; const users = new Set();
for (const l of helpersLog()) { const [k, pid, ts] = l.split(" "); if (k === "use") users.add(pid); else (spans[pid] ??= {})[k] = +ts; }
const iv = [...users].map((p) => spans[p]).filter((x) => x?.open && x?.close).sort((a, b) => a.open - b.open);
const overlaps = iv.filter((x, i) => i > 0 && x.open < iv[i - 1].close).length;
out(iv.length >= 3 && overlaps === 0, "…no two Steam-client helpers ever ran at the same time (the fake's start/end log)", `${iv.length} helpers, ${overlaps} overlaps`);
out(idsC.filter((id) => statuses(id).includes("Waiting for the Steam app…")).length >= 2, "…the queued ones said \"Waiting for the Steam app…\"",
  idsC.map((id) => statuses(id).join(" > ")).join(" || "));

// i. the Browse sidebar: Open on Steam opens the Steam client, and a subscribe / unsubscribe button for WE-local and
// Workshop items
const subEv = []; ws.addEventListener("message", (m) => { const e = JSON.parse(m.data); if (e.type === "subscribe-progress") subEv.push(e.payload); });
const state = async (ids) => (await post("/workshop/state", { ids })).json();
const undoDepth = async () => (await (await fetch(U + "/library/undo-depth")).json()).depth;
// the drain ended (its finishing event); each cell waits for its own, so none is left running into the next cell
const unsubDone = () => until(() => unsub.some((e) => e.finished));
// every Steam-client helper so far let go of Steam (a "close" per "open" in the fake's helpers.log) and exited
const helpersDone = () => until(() => { const l = helpersLog(); return l.filter((x) => x.startsWith("open ")).length === l.filter((x) => x.startsWith("close ")).length && !alive(childPid()); });
// Open on Steam → the Steam CLIENT (steam://), its own route; /open stays http(s)-only
n0 = urls().length;
const ro = await post("/steam/open-page", { workshopId: "760000001" });
const bo = await ro.json().catch(() => null);
await waitUrl("760000001", n0, 3000);
out(ro.status === 200 && bo?.ok === true && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/760000001",
  "Open on Steam: POST /steam/open-page opens steam://url/CommunityFilePage/<id> in the Steam app", `${ro.status} ${JSON.stringify(bo)} | ${urls().slice(n0).join(" ")}`);
n0 = urls().length;
const badIds = ["76x", "1;id", "", "https://example.com", "../1", "123456789012345678901234"];
const rb = await Promise.all(badIds.map((id) => post("/steam/open-page", { workshopId: id })));
const rb2 = await post("/open", { url: "steam://url/CommunityFilePage/760000001" });
await sleep(500);
out(rb.every((x) => x.status === 400) && rb2.status === 400 && urls().length === n0,
  "…a non-digit id → 400 and nothing opens; /open still refuses a steam:// URL", `${rb.map((x) => x.status)} /open ${rb2.status}, ${urls().length - n0} opened`);

// Subscribe without importing — steamapp: through the (fake) Steam client
await setMode("steamapp");
let libN = (await lib()).length;
let rs = await post("/workshop/subscribe", { workshopId: "760000002", title: "sub-only 2" });
let bs = await rs.json().catch(() => null);
out(rs.status === 200 && bs?.subscribed === true && fs.existsSync(`${T}/steamlib/sub-760000002`) && (await lib()).length === libN && !(await item("760000002")),
  "Subscribe (Use the Steam app): subscribed through the Steam client, nothing imported into /library", `${rs.status} ${JSON.stringify(bs)}`);
out(subEv.some((e) => e.id === "760000002" && e.done && !e.error), "…WS subscribe-progress ends done", JSON.stringify(subEv.filter((e) => e.id === "760000002").at(-1) ?? null));
let st = await state(["760000002", "799999999", "740000001"]);
out(st["760000002"]?.subscribed === true && st["760000002"].pending === null && st["760000002"].inLibrary === false,
  "/workshop/state: subscribed, not in the library", JSON.stringify(st["760000002"]));
out(st["799999999"]?.subscribed === false && st["799999999"].pending === null && st["799999999"].inLibrary === false,
  "/workshop/state: not subscribed (no folder in any Steam root)", JSON.stringify(st["799999999"]));
out(st["740000001"]?.subscribed === true && st["740000001"].inLibrary === true, "/workshop/state: subscribed + in the library", JSON.stringify(st["740000001"]));
const stBad = await state(["abc", "1;2"]);
out(Object.keys(stBad).length === 0, "/workshop/state ignores non-digit ids", JSON.stringify(stBad));

// Unsubscribe of an item NOT in the library (a WE-local folder): no trash, the Steam client unsubscribes it
let ud = await undoDepth();
unsub.length = 0;
ru = await post("/workshop/unsubscribe", { workshopId: "760000002", title: "sub-only 2" });
let bu = await ru.json().catch(() => null);
await unsubDone();
st = await state(["760000002"]);
out(ru.status === 200 && bu?.inLibrary === false && !fs.existsSync(`${T}/steamlib/sub-760000002`) && (await undoDepth()) === ud && (await lib()).length === libN,
  "Unsubscribe (not in the library): unsubscribed through the Steam client, nothing trashed, no undo batch", `${JSON.stringify(bu)}, sub ${fs.existsSync(`${T}/steamlib/sub-760000002`)}`);
out(st["760000002"]?.subscribed === false && st["760000002"].pending === null && st["760000002"].onDisk === true,
  "…state: not subscribed while its folder lingers (Steam deletes it later)", JSON.stringify(st["760000002"]));

// The Undo window (SteamOps.UnsubUndoWindow, 5 s): a library item's Unsubscribe reaches Steam only after it. An Undo inside it
// never touches Steam: no unsubscribe, no re-subscribe (the fake client's helpers.log gets no new line)
const wid = "740000001", wSub = `${T}/steamlib/sub-${wid}`;
ud = await undoDepth(); unsub.length = 0;
let hw0 = helpersLog().length;
ru = await post("/workshop/unsubscribe", { workshopId: wid, title: "ws-740000001" });
bu = await ru.json().catch(() => null);
await sleep(2000);
const at2 = { sub: fs.existsSync(wSub), queued: (await queue()).includes(wid), inLib: !!(await item(wid)) };
await post("/library/undo");
await sleep(5000); // well past the window
out(bu?.inLibrary === true && bu.unsubscribeInMs === 5000 && at2.sub && at2.queued && !at2.inLib && fs.existsSync(wSub) && !(await queue()).includes(wid)
  && !!(await item(wid)) && helpersLog().length === hw0 && (await undoDepth()) === ud,
  "Undo window: Undo 2 s after an Unsubscribe — back in the library, still subscribed, off the queue, Steam never asked",
  `${JSON.stringify(bu)} at 2 s ${JSON.stringify(at2)} | now sub ${fs.existsSync(wSub)} queued ${(await queue()).includes(wid)} helpers +${helpersLog().length - hw0}`);
// no Undo: nothing at ~3 s, the unsubscribe after the window (the delete-from-source route the Library uses: the same window)
unsub.length = 0; hw0 = helpersLog().length;
const tU = Date.now();
await post("/workshop/delete-from-source", { items: [await item(wid)] });
await sleep(3000);
const at3 = { sub: fs.existsSync(wSub), helpers: helpersLog().length - hw0 };
await until(() => !fs.existsSync(wSub));
const tGone = Date.now() - tU;
await unsubDone();
out(at3.sub && at3.helpers === 0 && !fs.existsSync(wSub) && tGone >= 5000,
  "Undo window: no Undo — still subscribed at 3 s, then unsubscribed through the Steam client after 5 s", `at 3 s ${JSON.stringify(at3)}, unsubscribed after ${tGone} ms`);
await post("/library/undo");
await until(() => fs.existsSync(wSub));
out(!!(await item(wid)) && fs.existsSync(wSub), "…Undo after the window: back in the library and subscribed again", `in library ${!!(await item(wid))}, sub ${fs.existsSync(wSub)}`);
await helpersDone(); // the re-subscribe's helper lets go

// An Undo the backend accepts always wins over the window's drain (WorkshopUnsubQueue.Claim / Withdraw). The fake's control
// files pin each side of the race in place, so neither depends on timing:
// - the drain has the item but waits for its turn at the Steam client (another helper holds it: a subscribe held at 50 %):
//   an Undo then takes it back and Steam is never asked to unsubscribe (nor to subscribe again)
// - the Steam client is already unsubscribing it (held inside UnsubscribeItem): too late, and the Undo says so instead of
//   showing the item back while the unsubscribe goes out; once it's done, Undo brings it back and subscribes it again
// what the fake Steam client was asked for this item: "subscribe" / "unsubscribe" per call
const callsOf = (id) => (fs.existsSync(`${T}/steamlib/calls`) ? fs.readFileSync(`${T}/steamlib/calls`, "utf8").split("\n") : []).filter((l) => l.endsWith(` ${id}`)).map((l) => l.split(" ")[0]);
const logSince = (n) => fs.readFileSync(`${T}/backend3.log`, "utf8").slice(n);
const waitUnsub = async (pred, ms) => { for (let i = 0; i < ms / 50 && !unsub.some(pred); i++) await sleep(50); return unsub.some(pred); };
fs.writeFileSync(`${T}/steamlib/hold-install`, "");
const busy = settle(post("/workshop/subscribe", { workshopId: "760000009", title: "busy" }), 60000);
await until(() => fs.existsSync(`${T}/steamlib/sub-760000009`));
let c0 = callsOf(wid).length, log0 = fs.readFileSync(`${T}/backend3.log`, "utf8").length;
unsub.length = 0;
await post("/workshop/delete-from-source", { items: [await item(wid)] });
const drainHasIt = await waitUnsub((e) => !e.finished && e.currentId === wid, 60000); // past the window: the drain picked it up
const rw = await (await post("/library/undo")).json().catch(() => null);
const backAtUndo = !!(await item(wid));
fs.rmSync(`${T}/steamlib/hold-install`);
const busyR = await busy;
await waitUnsub((e) => e.finished, 60000);
await sleep(1500); // what the drain would send once its turn comes
out(drainHasIt && rw?.ok === true && backAtUndo && busyR?.status === 200 && callsOf(wid).length === c0 && fs.existsSync(wSub) && !(await queue()).includes(wid),
  "Undo window: an Undo while the drain waits for the Steam client — back in the library, Steam never asked to unsubscribe or subscribe again",
  `drain had it ${drainHasIt}, undo ${JSON.stringify(rw)}, back ${backAtUndo}, busy ${busyR?.status}, Steam asked [${callsOf(wid).slice(c0)}], sub ${fs.existsSync(wSub)} | ${logSince(log0).split("\n").filter((l) => l.includes(wid)).join(" / ")}`);
// too late: the Steam client is unsubscribing it
fs.writeFileSync(`${T}/steamlib/hold-unsub`, "");
c0 = callsOf(wid).length; log0 = fs.readFileSync(`${T}/backend3.log`, "utf8").length;
ud = await undoDepth(); unsub.length = 0;
await post("/workshop/delete-from-source", { items: [await item(wid)] });
await until(() => fs.existsSync(`${T}/steamlib/unsub-held`));
const held = fs.existsSync(`${T}/steamlib/unsub-held`);
const rl = await post("/library/undo"); const bl = await rl.json().catch(() => null);
const lateState = { inLib: !!(await item(wid)), depth: await undoDepth() };
fs.rmSync(`${T}/steamlib/hold-unsub`);
await waitUnsub((e) => e.finished, 60000);
await until(() => !fs.existsSync(wSub));
const after = { sub: fs.existsSync(wSub), inLib: !!(await item(wid)), queued: (await queue()).includes(wid) };
out(held && rl.status === 200 && bl?.ok === false && /too late/i.test(bl?.message ?? "") && !lateState.inLib && lateState.depth === ud + 1
  && !after.sub && !after.inLib && !after.queued && callsOf(wid).slice(c0).join() === "unsubscribe",
  "Undo window: an Undo while the Steam client is unsubscribing it — too late and says so, the item stays out (never shown back while the unsubscribe goes out)",
  `held ${held}, undo ${rl.status} ${JSON.stringify(bl)}, then ${JSON.stringify(lateState)}, after ${JSON.stringify(after)}, Steam asked [${callsOf(wid).slice(c0)}] | ${logSince(log0).split("\n").filter((l) => l.includes(wid)).join(" / ")}`);
fs.rmSync(`${T}/steamlib/unsub-held`, { force: true });
const rAgain = await (await post("/library/undo")).json().catch(() => null);
await until(() => fs.existsSync(wSub));
out(rAgain?.ok === true && !!(await item(wid)) && fs.existsSync(wSub) && (await undoDepth()) === ud,
  "…Undo again once it's done: back in the library and subscribed again", `${JSON.stringify(rAgain)}, in library ${!!(await item(wid))}, sub ${fs.existsSync(wSub)}`);
await helpersDone(); // the re-subscribe's helper lets go

// Unsubscribe of a library item = Delete from source: trashed + unsubscribed, undoable; Undo subscribes it again
ud = await undoDepth();
unsub.length = 0;
ru = await post("/workshop/unsubscribe", { workshopId: "740000001", title: "ws-740000001" });
bu = await ru.json().catch(() => null);
await unsubDone();
out(bu?.inLibrary === true && !!bu.batch && !(await item("740000001")) && !fs.existsSync(`${T}/steamlib/sub-740000001`) && (await undoDepth()) === ud + 1 && bu.undo?.depth === ud + 1,
  "Unsubscribe (in the library): trashed like Delete from source + unsubscribed through the Steam client, one undo batch, which its answer counts", `${JSON.stringify(bu)}, sub ${fs.existsSync(`${T}/steamlib/sub-740000001`)}`);
await post("/library/undo");
await until(() => fs.existsSync(`${T}/steamlib/sub-740000001`));
out(!!(await item("740000001")) && fs.existsSync(`${T}/steamlib/sub-740000001`) && !(await queue()).includes("740000001"),
  "…Undo: back in the library and subscribed again through the Steam client", `in library ${!!(await item("740000001"))}, sub ${fs.existsSync(`${T}/steamlib/sub-740000001`)}`);
await helpersDone(); // the re-subscribe's helper lets go before the mode changes

// Unsubscribe WITHOUT deleting (the Unsubscribe button's right-click menu; WorkshopSubOps.UnsubscribeKeepAsync). Its own route:
// nothing trashed or deleted. A local/<id> LINK into Steam's folder (which Steam removes after an unsubscribe) becomes the
// library's own copy at the same path BEFORE the unsubscribe is queued; a copy that fails unsubscribes nothing.
const kid = "740000003", kIt = await item(kid);
const kLink = kIt ? kIt.videoPath.replace(/\/[^/]*$/, "") : "", kSteam = `${T}/steamlib/${kid}`;
const filesOf = (d) => (fs.existsSync(d) ? fs.readdirSync(d).sort().map((f) => `${f}:${fs.statSync(`${d}/${f}`).size}`).join(",") : null);
const isLink = (p) => { try { return fs.lstatSync(p).isSymbolicLink(); } catch { return false; } };
const steamBefore = filesOf(kSteam);
out(!!kIt && isLink(kLink) && /\/library\/local\/740000003$/.test(kLink) && fs.existsSync(`${T}/steamlib/sub-${kid}`) && !!steamBefore && kIt.subscribed === true,
  "unsubscribe-keep setup: a subscribed library item linked into Steam's folder (local/<id>), /library says subscribed", `${kLink} link ${isLink(kLink)} files ${steamBefore} subscribed ${kIt?.subscribed}`);
// the copy can't be made (its staging folder, under the library's trash, unwritable): an error, the link and the subscription
// as they were, nothing queued, no file gone
const trashDir = kLink.replace(/\/local\/[^/]*$/, "/.trash");
fs.mkdirSync(trashDir, { recursive: true }); fs.chmodSync(trashDir, 0o500);
ud = await undoDepth(); libN = (await lib()).length;
let rk = await post("/workshop/unsubscribe-keep", { workshopId: kid, title: "ws-740000003" });
let bk = await rk.json().catch(() => null);
await sleep(800);
fs.chmodSync(trashDir, 0o755);
out(rk.status === 500 && /keep a copy/.test(bk?.error ?? "") && isLink(kLink) && filesOf(kSteam) === steamBefore && fs.existsSync(`${T}/steamlib/sub-${kid}`)
  && !(await queue()).includes(kid) && (await lib()).length === libN && (await undoDepth()) === ud,
  "unsubscribe-keep, the copy fails: an error, still linked + subscribed, nothing queued, nothing trashed or deleted", `${rk.status} ${JSON.stringify(bk)}`);
// the copy works: unsubscribed through the Steam client, the item kept at its path as a folder of its own with Steam's files,
// Steam's folder left alone, no undo batch, nothing else in the library touched
unsub.length = 0;
rk = await post("/workshop/unsubscribe-keep", { workshopId: kid, title: "ws-740000003" });
bk = await rk.json().catch(() => null);
await unsubDone();
let kAfter = await item(kid);
out(rk.status === 200 && bk?.inLibrary === true && bk.kept === 1 && kAfter?.videoPath === kIt.videoPath && !isLink(kLink) && fs.statSync(kLink).isDirectory()
  && filesOf(kLink) === steamBefore && !fs.existsSync(`${T}/steamlib/sub-${kid}`) && (await undoDepth()) === ud && (await lib()).length === libN,
  "unsubscribe-keep: unsubscribed through the Steam client, kept at the same path as the library's own copy, no undo batch", `${rk.status} ${JSON.stringify(bk)} | ${kLink} link ${isLink(kLink)} files ${filesOf(kLink)}`);
out(filesOf(kSteam) === steamBefore, "…Steam's own folder untouched by us (Steam removes it)", String(filesOf(kSteam)));
out(!!kAfter && Math.abs(Date.parse(kAfter.addedAt) - Date.parse(kIt.addedAt)) < 1000, "…its date added kept (the copy's files are new)", `${kIt?.addedAt} → ${kAfter?.addedAt}`);
st = await state([kid]);
out(st[kid]?.subscribed === false && st[kid].inLibrary === true && st[kid].pending === null, "…state: not subscribed, still in the library", JSON.stringify(st[kid]));
// the Library's Delete of it is a plain one from now on (views/Library.tsx doTrash reads /library `subscribed`)
out(kAfter?.subscribed === false, "…/library: no longer subscribed (the library's own copy)", String(kAfter?.subscribed));
// Steam removes its folder: the item stays and its file is still there; a library sync doesn't drop it
fs.rmSync(kSteam, { recursive: true });
await post("/library/sync");
kAfter = await item(kid);
out(!!kAfter && fs.existsSync(kAfter.videoPath) && fs.statSync(kAfter.videoPath).size > 0, "…Steam's folder gone: the item stays in the library, its file there", kAfter?.videoPath ?? "gone");
// again on the library's own copy: nothing to copy, nothing deleted, just the (already done) unsubscribe queued
unsub.length = 0;
rk = await post("/workshop/unsubscribe-keep", { workshopId: kid, title: "ws-740000003" });
bk = await rk.json().catch(() => null);
await unsubDone();
out(rk.status === 200 && bk?.kept === 0 && filesOf(kLink) === steamBefore && !!(await item(kid)), "…a second keep of its own copy: nothing copied, nothing deleted", JSON.stringify(bk));
const rkb = await post("/workshop/unsubscribe-keep", { workshopId: "1;rm", title: "x" });
out(rkb.status === 400, "unsubscribe-keep: a non-digit id → 400", String(rkb.status));

// Subscribe the library's own copy again (the Library sidebar's Subscribe), auto-import on: subscribed, and the copy stays as it
// is, one library item, once Steam has delivered its folder too
await post("/settings", { autoAddWeWallpapersToLibrary: true });
const kBefore = await item(kid), wasOwn = !isLink(kLink) && fs.existsSync(kLink), ownFiles = filesOf(kLink);
rs = await post("/workshop/subscribe", { workshopId: kid, title: "ws-740000003" });
bs = await rs.json().catch(() => null);
await until(() => filesOf(kSteam) === steamBefore);
await post("/library/sync"); await sleep(1000);
const kNow = (await lib()).filter((i) => i.workshopId === kid);
out(wasOwn && rs.status === 200 && bs?.subscribed === true && !!kBefore && kBefore.subscribed === false && filesOf(kSteam) === steamBefore
  && !isLink(kLink) && filesOf(kLink) === ownFiles && kNow.length === 1 && kNow[0].videoPath === kBefore.videoPath && kNow[0].subscribed === true,
  "subscribing its own copy again (auto-import on): the copy stays at its path — one item, subscribed",
  `own before ${wasOwn} ${rs.status} ${JSON.stringify(bs)} | link ${isLink(kLink)} Steam's ${filesOf(kSteam)} items ${JSON.stringify(kNow.map((i) => [i.videoPath, i.subscribed]))}`);
await post("/settings", { autoAddWeWallpapersToLibrary: false });

// "Subscribe with Steam login" signed out: the toggle goes through the Steam to-do — never the Steam client
await setMode("subscribe");
h0 = helpersLog().length; todo.length = 0;
n0 = urls().length;
ru = await post("/workshop/unsubscribe", { workshopId: "740000002", title: "ws-740000002" });
t = await waitTodo((x) => x?.current?.id === "740000002", 9000); // after the Undo window
// the page opens through a detached xdg-open (WorkshopDownloader.OpenInSteamApp): its stub may write after the to-do's event
for (let i = 0; i < 30 && !urls().slice(n0).includes("steam://url/CommunityFilePage/740000002"); i++) await sleep(100);
st = await state(["740000002"]);
out(t?.action === "unsubscribe" && urls().slice(n0).includes("steam://url/CommunityFilePage/740000002") && st["740000002"]?.pending === "unsubscribe",
  "Unsubscribe (signed out, by the page): a Steam to-do unsubscribe entry, its page opened, state pending unsubscribe", `${JSON.stringify(t)} | ${JSON.stringify(st["740000002"])} | opened ${JSON.stringify(urls().slice(n0))}`);
await post("/steam-todo/next");
t = await waitTodo((x) => x?.finished);
st = await state(["740000002"]);
out(t?.finished === true && !(await queue()).includes("740000002") && st["740000002"]?.subscribed === false && st["740000002"].pending === null,
  "…Next → unsubscribed (off pending), state not subscribed", JSON.stringify(st["740000002"]));

// Subscribe (signed out, by the page): a to-do subscribe entry without a download; Next finishes it, nothing imported
libN = (await lib()).length; n0 = urls().length; todo.length = 0;
rs = await post("/workshop/subscribe", { workshopId: "760000003", title: "sub-only 3" });
bs = await rs.json().catch(() => null);
t = await waitTodo((x) => x?.current?.id === "760000003");
await waitUrl("760000003", n0); // the stub xdg-open runs detached (setsid) — its line lands a moment later
st = await state(["760000003"]);
out(rs.status === 200 && bs?.inSteamTodo === true && bs.subscribed === false && t?.action === "subscribe" && t?.autoNext === true
  && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/760000003" && st["760000003"]?.pending === "subscribe",
  "Subscribe (signed out, by the page): a Steam to-do subscribe entry (no download), its page opened, state pending subscribe", `${JSON.stringify(bs)} | ${JSON.stringify(t)}`);
await post("/steam-todo/next");
t = await waitTodo((x) => x?.finished);
for (let i = 0; i < 40 && !subEv.some((e) => e.id === "760000003" && e.done); i++) await sleep(50);
st = await state(["760000003"]);
out(t?.finished === true && subEv.some((e) => e.id === "760000003" && e.done && !e.skipped) && st["760000003"]?.subscribed === true
  && (await lib()).length === libN && helpersLog().length === h0,
  "…Next finishes it: subscribed, nothing imported, no Steam-client helper", JSON.stringify(st["760000003"]));

// a subscribe-only entry moves on by itself when its folder appears
todo.length = 0; n0 = urls().length;
await post("/workshop/subscribe", { workshopId: "760000004", title: "sub-only 4" });
t = await waitTodo((x) => x?.current?.id === "760000004");
const absentFirst = t?.autoNext === true;
await sleep(400);
fs.mkdirSync(`${T}/steamlib/760000004`, { recursive: true }); // Steam starts downloading it
t = await waitTodo((x) => x?.finished, 5000);
out(absentFirst && t?.finished === true, "Subscribe-only: its Steam folder appears after its page opened → the to-do moves on by itself (no Next)", JSON.stringify(t));
// …and one whose folder was there before its turn (a lingering folder) does NOT: it waits for Next even after Steam delivers
const pre = `${T}/steamlib/760000005`; fs.mkdirSync(pre, { recursive: true });
fs.writeFileSync(`${pre}/project.json`, JSON.stringify({ type: "video", file: "v.mp4", title: "ws-760000005" })); // no media yet
todo.length = 0;
const d5 = download("760000005");
t = await waitTodo((x) => x?.current?.id === "760000005");
const autoFlag = t?.autoNext;
fs.copyFileSync(`${T}/clip.mp4`, `${pre}/v.mp4`);
const r5 = await settle(d5);
await sleep(1500);
t = lastTodo();
out(autoFlag === false && r5?.status === 200 && t?.current?.id === "760000005" && t?.delivered === true,
  "…a download whose folder existed before its turn: delivered, but the to-do waits for Next (no proof)", `${JSON.stringify(r5)?.slice(0, 80)} | ${JSON.stringify(t)}`);
await post("/steam-todo/next");
t = await waitTodo((x) => x?.finished);
out(t?.finished === true, "…Next moves on");

// j. "Download without subscribing" under "Use the Steam app": the running client's DownloadItem fetches the item without a
// subscription (WorkshopDownloader.AcquireOneOffAsync); the library gets its own workshop/<id> copy, the lingering Steam folder
// is blocked from auto-import and isn't called subscribed. A client that won't download an unsubscribed item → subscribe, copy,
// unsubscribe, all through the client. An item already subscribed stays subscribed. Steam unreachable → fails with the reason.
await setMode("steamapp");
const unsubFile = `${process.env.XDG_CONFIG_HOME}/liascape/workshop_unsub.json`;
const blockedIds = () => { try { return JSON.parse(fs.readFileSync(unsubFile, "utf8")).Blocked ?? []; } catch { return []; } };
const fakeLines = (f) => fs.existsSync(`${T}/steamlib/${f}`) ? fs.readFileSync(`${T}/steamlib/${f}`, "utf8").split("\n").filter(Boolean) : [];
const oneOff = (id) => post("/download", { source: src, result: result(id), apply: false, oneOff: true });
const ownCopy = (b, id) => { const d = `${process.env.XDG_DATA_HOME ?? `${process.env.HOME}/.local/share`}/liascape/library/workshop/${id}`;
  return (b?.videoPath ?? "").includes(`/library/workshop/${id}/`) && fs.existsSync(b.videoPath) && !fs.lstatSync(b.videoPath.replace(/\/[^/]*$/, "")).isSymbolicLink() ? true : `${b?.videoPath} (want ${d})`; };
const route1 = await (await fetch(U + "/workshop/one-off")).json();
out(route1.route === "steamapp" && route1.missing == null, "one-off route (Use the Steam app): the Steam client's own", JSON.stringify(route1));
n0 = urls().length; h0 = helpersLog().length;
const unsub0 = fakeLines("unsubscribed").length;
let ro1 = await settle(oneOff("770000001"), 60000);
const own1 = ownCopy(ro1?.body, "770000001");
out(ro1?.status === 200 && own1 === true, "one-off (Use the Steam app): the library's own workshop/<id> copy", `${JSON.stringify(ro1)?.slice(0, 160)} | ${own1}`);
out(fakeLines("downloads").includes("770000001") && !fs.existsSync(`${T}/steamlib/sub-770000001`) && fakeLines("unsubscribed").length === unsub0,
  "…fetched by the client's DownloadItem, never subscribed (no subscribe, no unsubscribe)", `downloads [${fakeLines("downloads")}] sub ${fs.existsSync(`${T}/steamlib/sub-770000001`)}`);
out(statuses("770000001").includes("Steam is downloading it…") && urls().length === n0 && !todo.some((x) => x.current?.id === "770000001"),
  "…\"Steam is downloading it…\", nothing opened in the Steam app, nothing in the to-do", statuses("770000001").join(" > "));
st = await state(["770000001"]);
out(st["770000001"]?.subscribed === false && st["770000001"].onDisk === true && blockedIds().includes("770000001") && !(await queue()).includes("770000001"),
  "…Steam's folder for it lingers: not called subscribed, kept out of auto-import (blocked), no unsubscribe queued", JSON.stringify(st["770000001"]));
// an item the user is subscribed to: the client's copy is copied, the subscription untouched
await post("/workshop/subscribe", { workshopId: "770000002", title: "ws-770000002" });
await helpersDone(); // the subscribe's helper lets go
const sub2 = fs.existsSync(`${T}/steamlib/sub-770000002`);
let ro2 = await settle(oneOff("770000002"), 60000);
st = await state(["770000002"]);
out(sub2 && ro2?.status === 200 && ownCopy(ro2.body, "770000002") === true && fs.existsSync(`${T}/steamlib/sub-770000002`) && st["770000002"]?.subscribed === true
  && !blockedIds().includes("770000002") && fakeLines("unsubscribed").length === unsub0,
  "one-off of a subscribed item (Use the Steam app): its own copy, still subscribed, nothing blocked or unsubscribed", `${sub2} ${JSON.stringify(ro2)?.slice(0, 120)} | ${JSON.stringify(st["770000002"])}`);
// the client won't download an unsubscribed item: subscribe → copy → unsubscribe through the client, no Undo window
fs.writeFileSync(`${T}/steamlib/refuse-download`, "");
unsub.length = 0;
let ro3 = await settle(oneOff("770000003"), 60000);
const t3 = Date.now(); // copied: an Undo window would hold the unsubscribe ≥ 5 s from here
await until(() => !fs.existsSync(`${T}/steamlib/sub-770000003`));
// when the backend started the unsubscribe's helper (the fake's "start" stamp, before any FAKE_UGC_OPEN_DELAY_MS): the
// subscribe, the download and the helper's own connect are not part of the window
const tUnsub3 = Math.round(+(helpersLog().filter((l) => l.startsWith("start ")).at(-1)?.split(" ")[2] ?? Infinity) * 1000 - t3);
await unsubDone();
st = await state(["770000003"]);
out(ro3?.status === 200 && ownCopy(ro3.body, "770000003") === true && !fakeLines("downloads").includes("770000003"),
  "one-off, the client refuses DownloadItem: the library's own copy all the same", JSON.stringify(ro3)?.slice(0, 160));
// its unsubscribe is part of the download: no progress for the top bar's "Unsubscribing" count, only the finishing event
out(unsub.some((e) => e.finished) && !unsub.some((e) => !e.finished),
  "…its unsubscribe sends no unsub-progress, only the finishing event", JSON.stringify(unsub));
out(!fs.existsSync(`${T}/steamlib/sub-770000003`) && fakeLines("unsubscribed").length === unsub0 + 1 && tUnsub3 < 4500 && !(await queue()).includes("770000003")
  && blockedIds().includes("770000003") && st["770000003"]?.subscribed === false && urls().length === n0,
  "…subscribed and unsubscribed again through the client (no 5 s Undo window), blocked, not subscribed, nothing opened",
  `sub ${fs.existsSync(`${T}/steamlib/sub-770000003`)} unsubscribed +${fakeLines("unsubscribed").length - unsub0} after ${tUnsub3} ms | ${JSON.stringify(st["770000003"])}`);
fs.rmSync(`${T}/steamlib/refuse-download`);
// Steam unreachable: fails with the reason, nothing imported, nothing blocked
fs.writeFileSync(`${T}/steamlib/fail-init`, "");
let ro4 = await settle(oneOff("770000004"), 60000);
fs.rmSync(`${T}/steamlib/fail-init`);
out(ro4 && ro4.status >= 400 && /Couldn't use the Steam app/.test(ro4.body?.error ?? "") && !(await item("770000004")) && !blockedIds().includes("770000004") && urls().length === n0,
  "one-off, Steam unreachable (Use the Steam app): fails with the reason, nothing imported, opened or blocked", JSON.stringify(ro4)?.slice(0, 200));

// k. a preset brings its base scene through the Steam client too (Web/PresetDownloads.cs): a download subscribes the preset,
// then its base; a one-off DownloadItems both; a Subscribe of a preset subscribes its base; unsubscribing the preset never
// unsubscribes the base. The fake installs each from $FAKE_UGC_DIR/template-<id>/: the fixtures' presets
// (scripts/test-fixtures/presets/, real Workshop ids with their real bases) and a minimal scene for each base.
await setMode("steamapp");
{
  const FIX = `${process.env.ROOT}/scripts/test-fixtures/presets`;
  for (const id of ["3583880694", "3420428971", "3009121253"]) fs.cpSync(`${FIX}/${id}`, `${T}/steamlib/template-${id}`, { recursive: true });
  for (const id of ["3354740764", "3419466417", "2932157836"]) {
    const d = `${T}/steamlib/template-${id}`; fs.mkdirSync(d, { recursive: true });
    fs.writeFileSync(`${d}/project.json`, JSON.stringify({ type: "scene", title: `base-${id}`, file: "scene.json" }));
    fs.writeFileSync(`${d}/scene.pkg`, Buffer.alloc(16));
  }
  const presetResult = (id) => ({ ...result(id), isScene: true, isPreset: true });
  const dl = (id, oneOff = false) => post("/download", { source: src, result: presetResult(id), apply: false, oneOff });
  const PLAYS = null; // a preset's presetReason once its base scene is here: it plays
  const calls = () => fakeLines("calls");
  n0 = urls().length;
  const rk = await settle(dl("3583880694"), 60000);
  await until(async () => (await item("3354740764")) && (await item("3583880694"))?.presetReason === PLAYS, 60000);
  const c1 = calls();
  out(rk?.status === 200 && c1.includes("subscribe 3583880694") && c1.indexOf("subscribe 3354740764") > c1.indexOf("subscribe 3583880694")
    && !!(await item("3354740764")) && (await item("3583880694"))?.presetReason === PLAYS && urls().length === n0,
    "preset (Use the Steam app): the client subscribes the preset, then its base; both imported, nothing opened", `${rk?.status} | ${c1.filter((l) => /33547|35838/.test(l)).join(", ")}`);
  const rk2 = await settle(dl("3420428971", true), 60000);
  await until(async () => (await item("3419466417")) && fakeLines("downloads").includes("3419466417"), 60000);
  await helpersDone();
  const dls = fakeLines("downloads");
  // a scene's item path is its folder: the library's own workshop/<id> copy, not a link into Steam's folder
  const ownDir = (id, p) => p === `${process.env.XDG_DATA_HOME ?? `${process.env.HOME}/.local/share`}/liascape/library/workshop/${id}` && fs.existsSync(p) && !fs.lstatSync(p).isSymbolicLink();
  const pk2 = (await item("3420428971"))?.videoPath, bk2 = (await item("3419466417"))?.videoPath;
  out(rk2?.status === 200 && dls.includes("3420428971") && dls.includes("3419466417") && !fs.existsSync(`${T}/steamlib/sub-3420428971`)
    && !fs.existsSync(`${T}/steamlib/sub-3419466417`) && ownDir("3420428971", pk2) && ownDir("3419466417", bk2),
    "…one-off: the client's DownloadItem fetches the preset and its base, each the library's own copy, neither subscribed", `${rk2?.status} | downloads [${dls}] | ${pk2} ${bk2}`);
  const rk3 = await post("/workshop/subscribe", { workshopId: "3009121253", title: "preset" });
  await until(() => calls().includes("subscribe 2932157836"), 60000);
  await helpersDone();
  out(rk3.status === 200 && calls().includes("subscribe 3009121253") && calls().includes("subscribe 2932157836"),
    "Subscribe of a preset (Use the Steam app): its base is subscribed through the client too", calls().filter((l) => /3009121253|2932157836/.test(l)).join(", "));
  unsub.length = 0;
  await post("/workshop/delete-from-source", { items: [await item("3583880694")] });
  await until(() => calls().includes("unsubscribe 3583880694"), 60000);
  await unsubDone(); await helpersDone();
  out(calls().includes("unsubscribe 3583880694") && !calls().includes("unsubscribe 3354740764") && fs.existsSync(`${T}/steamlib/sub-3354740764`) && !!(await item("3354740764")),
    "Delete from source of a preset (Use the Steam app): its base stays subscribed and in the library", calls().filter((l) => /33547|35838/.test(l)).join(", "));

  // by its page (signed out), then the Steam to-do's "Let the Steam app do all 1": the user's switch for that batch. The client's
  // subscribe shows no required-items prompt, so the base goes through the client right after its preset — never its own page,
  // never a wait for a base nobody asked Steam for. Made-up preset ids, each a fixture with its base id rewritten (cm.json).
  const presetTpl = (id, fixture, dep) => {
    const d = `${T}/steamlib/template-${id}`; fs.cpSync(`${FIX}/${fixture}`, d, { recursive: true });
    const pj = JSON.parse(fs.readFileSync(`${d}/project.json`, "utf8")); fs.writeFileSync(`${d}/project.json`, JSON.stringify({ ...pj, dependency: dep }));
    const b = `${T}/steamlib/template-${dep}`; fs.mkdirSync(b, { recursive: true });
    fs.writeFileSync(`${b}/project.json`, JSON.stringify({ type: "scene", title: `base-${dep}`, file: "scene.json" }));
    fs.writeFileSync(`${b}/scene.pkg`, Buffer.alloc(16));
  };
  presetTpl("910000101", "3009121253", "900000001");
  presetTpl("910000104", "3520333138", "900000006");
  await setMode("subscribe"); // signed out: by the page
  const after = (l, a, b) => l.includes(`subscribe ${a}`) && l.indexOf(`subscribe ${b}`) > l.indexOf(`subscribe ${a}`);
  n0 = urls().length; todo.length = 0;
  const pT = settle(dl("910000101"), 60000);
  await waitTodo((x) => x?.total === 1 && x.current?.id === "910000101");
  await post("/steam-todo/use-steam-app");
  const rT = await pT;
  await until(async () => (await item("900000001")) && (await item("910000101"))?.presetReason === PLAYS, 30000);
  const cT = calls();
  out(rT?.status === 200 && after(cT, "910000101", "900000001") && !!(await item("900000001")) && (await item("910000101"))?.presetReason === PLAYS
    && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/910000101",
    "preset (by its page → Let the Steam app do all 1): the client subscribes the preset, then its base; both imported, only the preset's page opened",
    `${rT?.status} | ${cT.filter((l) => /910000101|900000001/.test(l)).join(", ")} | ${(await item("910000101"))?.presetReason} | ${urls().slice(n0).join(" ")}`);
  n0 = urls().length; todo.length = 0;
  const rT2 = await post("/workshop/subscribe", { workshopId: "910000104", title: "preset" });
  await waitTodo((x) => x?.total === 1 && x.current?.id === "910000104");
  await post("/steam-todo/use-steam-app");
  await until(() => calls().includes("subscribe 900000006"), 30000);
  await helpersDone();
  out(rT2.status === 200 && after(calls(), "910000104", "900000006") && urls().slice(n0).join(" ") === "steam://url/CommunityFilePage/910000104",
    "Subscribe of a preset (by its page → Let the Steam app do all 1): its base is subscribed through the client right after it, no page for it",
    `${calls().filter((l) => /910000104|900000006/.test(l)).join(", ")} | ${urls().slice(n0).join(" ")}`);
}
ws.close();
