// scripts/test-steam-signin.sh § 2b: what becomes of an unsubscribe Steam refuses, and of an item subscribed again on Steam. The
// sign-in's calls go to fake-steam-community.mjs; the test plays Steam's part on disk.
import fs from "node:fs";
const { U, T, FAKE, FAKE_ME, FAKE_TOKEN, XDG_CONFIG_HOME: CFG, XDG_DATA_HOME: DATA } = process.env;
const phase = process.argv[2];
const WS = `${T}/ws2/431960`, LOCAL = `${DATA}/liascape/library/local`, queueFile = `${CFG}/liascape/workshop_unsub.json`, auth = `${CFG}/liascape/steam-auth.json`;
const REFUSED = "710000001", BACK = "710000002", BACK_CLOSED = "710000003", ONE_OFF = "710000004", MINE = "710000005", UNDONE = "710000006",
  MOVED = "710000007", COPYING = "710000008", NO = "710000010";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const until = async (pred, ms) => { for (let i = 0; i < ms / 100; i++) { if (await pred()) return true; await sleep(100); } return !!(await pred()); };
const out = (ok, name, extra = "") => console.log(`${ok ? "PASS" : "FAIL"}  ${name}${extra ? " — " + extra : ""}`);
const queue = () => { try { const q = JSON.parse(fs.readFileSync(queueFile, "utf8")); return { pending: q.Pending ?? [], blocked: q.Blocked ?? [] }; } catch { return { pending: [], blocked: [] }; } };
const TOKEN = fs.readFileSync(`${CFG}/liascape/serve.token`, "utf8").trim();
const call = async (path, body) => {
  const r = await fetch(U + path, { method: body === undefined ? "GET" : "POST", headers: { "Content-Type": "application/json", "X-Liascape-Token": TOKEN }, body: body === undefined ? undefined : JSON.stringify(body) });
  const t = await r.text(); let b = null; try { b = JSON.parse(t); } catch { /* no body */ }
  return { status: r.status, body: b };
};
const ends = []; // the drains' finishing events
const ws = new WebSocket(U.replace("http", "ws") + "/events?token=" + encodeURIComponent(TOKEN));
ws.onmessage = (m) => { const e = JSON.parse(m.data); if (e.type === "unsub-progress" && e.payload.finished) ends.push(e.payload); };
await new Promise((r) => { ws.onopen = r; });
const sent = async (id) => (await (await fetch(FAKE + "/__log")).json()).filter((e) => /^\/sharedfiles\/(un)?subscribe$/.test(e.path) && e.form.id === id).map((e) => e.path.slice(13)).join(" ");
const refuseNext = (code) => fetch(`${FAKE}/__subanswer?code=${code}`);
const urls = () => (fs.existsSync(`${T}/xdg-open.urls`) ? fs.readFileSync(`${T}/xdg-open.urls`, "utf8").split("\n").filter(Boolean) : []);
const steamHas = (id) => { fs.mkdirSync(`${WS}/${id}`, { recursive: true }); fs.copyFileSync(`${T}/clip.mp4`, `${WS}/${id}/v.mp4`);
  fs.writeFileSync(`${WS}/${id}/project.json`, JSON.stringify({ type: "video", file: "v.mp4", title: `item ${id}` })); };
const steamRemoves = (id) => fs.rmSync(`${WS}/${id}`, { recursive: true, force: true });
const sync = () => call("/library/sync", {});
const inLib = async (id) => (await call("/library")).body.some((i) => i.workshopId === id);
const state = async (id) => (await call("/workshop/state", { ids: [id] })).body[id];
const unsubscribe = (id) => call("/workshop/unsubscribe", { workshopId: id, title: `item ${id}` });
const done = (id) => until(() => { const q = queue(); return !q.pending.includes(id) && q.blocked.includes(id); }, 12000);
const show = async (id) => JSON.stringify({ sent: await sent(id), queue: queue(), state: await state(id), inLib: await inLib(id) });

if (phase === "first") {
  // Steam's refusals whose number starts with a 1 (15: no permission)
  await refuseNext(15);
  const r = await call("/workshop/subscribe", { workshopId: NO, title: "no permission" });
  out((await sent(NO)) === "subscribe" && r.body?.subscribed === false && r.body?.inSteamTodo === true,
    "a subscribe Steam refuses (success 15) isn't called subscribed: its page in the Steam to-do", JSON.stringify(r.body));
  await call("/steam-todo/stop", {});
  steamHas(REFUSED); await sync();
  const had = await inLib(REFUSED);
  await refuseNext(15); ends.length = 0;
  await unsubscribe(REFUSED);
  await until(() => ends.length > 0, 12000); await sleep(300);
  out(had && (await sent(REFUSED)) === "unsubscribe" && queue().pending.includes(REFUSED), "an unsubscribe Steam refuses stays queued, never taken for done", await show(REFUSED));
  out(/didn't take the unsubscribe/.test(ends.at(-1)?.message ?? ""), "…and the user is told", JSON.stringify(ends.at(-1) ?? null));
  await call("/workshop/drain", {});
  out((await done(REFUSED)) && (await sent(REFUSED)) === "unsubscribe unsubscribe", "…the next drain sends it again", await show(REFUSED));

  // subscribed again on Steam itself
  for (const id of [BACK, BACK_CLOSED, MINE, UNDONE]) steamHas(id);
  await sync();
  const start = (await Promise.all([BACK, BACK_CLOSED, MINE, UNDONE].map(inLib))).every(Boolean);
  for (const id of [BACK, BACK_CLOSED, MINE, UNDONE]) await unsubscribe(id);
  await call("/workshop/drain", {});
  const all = start && (await Promise.all([BACK, BACK_CLOSED, MINE, UNDONE].map(done))).every(Boolean);
  if (!all) out(false, "four items imported and unsubscribed (proved nothing)", JSON.stringify(queue()));
  await sync();
  out(all && !(await inLib(BACK)) && (await state(BACK)).subscribed === false, "an unsubscribed item whose folder Steam still has stays out of the library", await show(BACK));
  steamRemoves(BACK); await sync(); steamHas(BACK);
  const st = await state(BACK); await sync();
  out(all && st.subscribed === true && (await inLib(BACK)), "subscribed again on Steam: called subscribed, and the auto-import brings it back", `${JSON.stringify(st)} ${await show(BACK)}`);
  steamRemoves(BACK_CLOSED); steamHas(BACK_CLOSED); await sync();
  out(all && (await inLib(BACK_CLOSED)), "…also when Liascape never saw its folder gone", await show(BACK_CLOSED));
  // its own subscription: a "Download without subscribing" must leave it alone
  const src = (await call("/sources")).body.find((s) => s.supportsTagFilter).index;
  const oneOff = (id) => call("/download", { source: src, result: { title: `item ${id}`, thumbnailUrl: "", pageUrl: `https://steamcommunity.com/sharedfiles/filedetails/?id=${id}`, workshopId: id, isScene: false, trailerKnown: true }, apply: false, oneOff: true });
  steamRemoves(MINE); steamHas(MINE);
  const before = await sent(MINE), r5 = await oneOff(MINE); await sleep(2000);
  out(all && r5.status === 200 && (await sent(MINE)) === before, "\"Download without subscribing\" of an item subscribed again on Steam leaves that subscription alone", `${r5.status} ${await show(MINE)}`);
  // a one-off's own subscription, its state asked all the while (an open sidebar): still let go of, never taken for the user's
  let polling = true; const poll = (async () => { while (polling) { await state(ONE_OFF); await sleep(20); } })();
  const p = oneOff(ONE_OFF);
  await until(async () => (await sent(ONE_OFF)) === "subscribe", 10000);
  steamHas(ONE_OFF);
  const r6 = await p, let6 = await done(ONE_OFF); await sync(); await sleep(300); polling = false; await poll;
  out(r6.status === 200 && let6 && (await sent(ONE_OFF)) === "subscribe unsubscribe" && (await state(ONE_OFF)).subscribed === false && !fs.existsSync(`${LOCAL}/${ONE_OFF}`),
    "a one-off's folder is never taken for a subscription of the user's: unsubscribed after the copy, not imported", await show(ONE_OFF));
  // the Undo of an unsubscribe whose folder Steam has removed since
  const depth = (await call("/library/undo-depth")).body.depth;
  steamRemoves(UNDONE); await sync();
  for (let i = 0; i < depth && !(await sent(UNDONE)).endsWith(" subscribe"); i++) { await call("/library/undo", {}); await sleep(1500); }
  out(all && (await sent(UNDONE)) === "unsubscribe subscribe", "an Undo after Steam removed the folder still subscribes it again", await show(UNDONE));

  // unsubscribed, then its folder moved to another drive before Steam removed it: new folders, the files' own write times
  const WS2 = `${T}/lib2/steamapps/workshop/content/431960`, apps = `${process.env.HOME}/.local/share/Steam/steamapps`;
  for (const id of [MOVED, COPYING]) steamHas(id);
  await sync();
  const had7 = (await Promise.all([MOVED, COPYING].map(inLib))).every(Boolean);
  for (const id of [MOVED, COPYING]) await unsubscribe(id);
  await call("/workshop/drain", {});
  const all7 = had7 && (await Promise.all([MOVED, COPYING].map(done))).every(Boolean);
  if (!all7) out(false, "two items imported and unsubscribed (proved nothing)", JSON.stringify(queue()));
  await sleep(50);
  fs.mkdirSync(WS2, { recursive: true }); fs.mkdirSync(apps, { recursive: true });
  fs.writeFileSync(`${apps}/libraryfolders.vdf`, `"libraryfolders"\n{\n\t"0"\n\t{\n\t\t"path"\t\t"${T}/lib2"\n\t}\n}\n`);
  // under way: the video is being written, nothing else there yet; then its time is set and the project.json comes
  fs.mkdirSync(`${WS2}/${COPYING}`); fs.writeFileSync(`${WS2}/${COPYING}/v.mp4`, "half");
  const half = (await state(COPYING)).subscribed;
  fs.cpSync(`${WS}/${COPYING}`, `${WS2}/${COPYING}`, { recursive: true, preserveTimestamps: true, force: true }); steamRemoves(COPYING);
  fs.cpSync(`${WS}/${MOVED}`, `${WS2}/${MOVED}`, { recursive: true, preserveTimestamps: true }); steamRemoves(MOVED);
  const st7 = await state(MOVED);
  const set = await call("/settings", { WorkshopFolder: WS2 }); await sync();
  out(all7 && st7.subscribed === false && set.status === 200 && !(await inLib(MOVED)), "unsubscribed, then its folder moved to another drive: not called subscribed, stays out of the library", `${JSON.stringify(st7)} ${set.status} ${await show(MOVED)}`);
  out(all7 && half === false && !(await inLib(COPYING)), "…also when asked while the move was still copying it", `${half} ${await show(COPYING)}`);
  fs.rmSync(`${WS2}/${MOVED}`, { recursive: true }); fs.mkdirSync(`${WS2}/${MOVED}`);
  for (const [f, b] of [["v.mp4", fs.readFileSync(`${T}/clip.mp4`)], ["project.json", JSON.stringify({ type: "video", file: "v.mp4", title: "again" })]]) fs.writeFileSync(`${WS2}/${MOVED}/${f}`, b);
  await sync();
  out(all7 && (await inLib(MOVED)), "…and subscribed again on Steam after the move: the auto-import brings it back", await show(MOVED));
}
ws.close();
