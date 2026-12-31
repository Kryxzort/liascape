import { afterFailedTrash, keepFailed } from "./trashKeep.ts";
import type { PlaylistSettings } from "../api/client.ts";

// Whose playlist the bar shows, and every read and save of it. "all" or a screen's id: each screen with its own wallpaper has a
// bar of its own, a screen following All shows All's (the store's barTarget). The store holds one bar at a time (`barOf` + its
// list, settings and name), so the rules that keep an edit in the bar it was made in live here, apart from the store and
// checked without a page (`npm run lint`: lint/playlist-bar.mjs; in the app: probe-screens screens:bar:*, probe-plbar
// bar:heldRead, bar:waitingEdit, bar:oldRead, bar:lateSave):
// - the shown bar changes only in `take`, `store`, `name` and a trash; a switch sends a waiting save first, so a save always
//   carries the list of the bar it names;
// - until the picked screen's list is here the old bar stays, under its own name: an edit made meanwhile is that bar's;
// - an answer applies only while its bar is still the one wanted and nothing newer was taken; asking waits for that bar's
//   saves, so an answer never predates an edit already sent;
// - what was edited since it was asked is newer than the answer and stays, the rest of the answer applies, and the bar is read
//   again once that edit is saved;
// - one bar's saves go out one after the other;
// - a save that fails is kept (`due`, with what came after it) and laid over every answer until it is in: it goes out again
//   with the next edit, read or waiting action (the socket back up reads the bar) and by a timer that backs off, and is said
//   once if that takes long. One the backend refuses (4xx) is said and dropped, and the bar read again as last saved.
//   Guard: probe-plbar bar:saveFails.
interface Bar { videoPaths: string[]; settings: PlaylistSettings | null; name: string | null }
type Shown = Bar & { of: string };
interface BarHost {
  target(): string; // the bar the carousel's selection shows
  shown(): Shown;
  show(b: Shown): void;
  read(of: string): Promise<Bar | null>; // null: never saved
  save(of: string, bar: Partial<Bar>): Promise<unknown>; // what it leaves out stays as saved
  // said to the user: a save keeps failing (`kept`: it is tried again), or was refused and its edit dropped
  failed(e: unknown, kept: boolean): void;
}
type Answer = { of: string; n: number; edits: number; itemEdits: number; bar: Bar | null };
// a delete under way (`n`: the how-manieth): what goes, and each bar shown meanwhile that held some of it, as it was
type Trash = { n: number; gone: ReadonlySet<string>; bars: Map<string, { before: string[]; name: string; loads: number }> };
// one bar's: the changes made to it on this page, those of its items, the times another playlist replaced it; its save on its
// way and what that holds (`out`), what is still to be sent (`due`), and why the last one failed, until one is in
interface Track {
  edits: number; itemEdits: number; loads: number;
  saving: Promise<void> | null; out: Partial<Bar> | null; due: Partial<Bar> | null; failed: { e: unknown } | null;
}
// a retry can't cure it (408 and 429 say to try again)
function refused(e: unknown) {
  const status = (e as { status?: unknown } | null)?.status;
  return typeof status === "number" && status >= 400 && status < 500 && status !== 408 && status !== 429;
}
// newer than what the backend holds
const unsaved = (t: Track): Partial<Bar> | null => (t.out || t.due ? { ...t.out, ...t.due } : null);

// `retry`: the first wait and the longest between tries, and how long saves fail before it is said (ms)
export function playlistBars(host: BarHost, saveMs = 200, retry = { first: 1000, most: 60_000, tellAfter: 5000 }) {
  const tracks = new Map<string, Track>();
  const track = (of: string) => {
    let t = tracks.get(of);
    if (!t) tracks.set(of, (t = { edits: 0, itemEdits: 0, loads: 0, saving: null, out: null, due: null, failed: null }));
    return t;
  };
  let timer: ReturnType<typeof setTimeout> | undefined; // the shown bar has an edit whose save hasn't gone out
  let asked = 0, taken = 0;
  let loading: { of: string; done: Promise<void> } | null = null;
  const trashes = new Set<Trash>();
  let deletes = 0;
  // The newest delete of an item that is settled: it went with it, or an Undo asked after it brought it back. That one and
  // every older one have no say about the item any more, however late they answer
  const over = new Map<string, number>();
  const settle = (p: string, n: number) => { over.set(p, Math.max(n, over.get(p) ?? 0)); };
  const holds = (t: Trash, p: string) => t.gone.has(p) && (over.get(p) ?? 0) < t.n;
  const took = new Map<string, Trash>(); // the delete each item went with, for its places on the bars once an Undo brings it back

  function changed(of: string, items: boolean) { const t = track(of); t.edits++; if (items) t.itemEdits++; }
  let retryTimer: ReturnType<typeof setTimeout> | undefined, wait = retry.first; // runs only while a failed save is kept
  let failingSince: number | null = null, told = false;
  let refusals = 0, refusal: unknown;
  function send(of: string, bar: Partial<Bar>) { const t = track(of); t.due = { ...t.due, ...bar }; push(of); }
  function push(of: string) {
    const t = track(of), at = Date.now();
    if (t.saving || !t.due) return;
    t.out = t.due; t.due = null;
    t.saving = host.save(of, t.out).then(() => landed(of), (e: unknown) => missed(of, e, at));
  }
  // both leave `saving` as it now is: who waits for the saves (`settled`) looks at it again
  function landed(of: string) {
    const t = track(of), late = !!t.failed;
    t.saving = t.out = t.failed = null;
    push(of);
    calm();
    // the backend may have changed what it took meanwhile (an item trashed, a playlist renamed)
    if (late && !t.saving && host.shown().of === of && host.target() === of) void load(of);
  }
  function missed(of: string, e: unknown, at: number) {
    const t = track(of), newer = !!t.due;
    t.saving = null;
    if (refused(e)) {
      t.out = t.failed = null; refusals++; refusal = e;
      push(of);
      calm();
      host.failed(e, false);
      if (host.shown().of === of && host.target() === of) void sync();
      return;
    }
    t.due = unsaved(t); t.out = null; t.failed = { e };
    failingSince ??= at;
    if (!told && Date.now() - failingSince >= retry.tellAfter) { told = true; host.failed(e, true); }
    if (newer) push(of); // edited since: worth a try at once
    if (retryTimer === undefined) { retryTimer = setTimeout(() => { retryTimer = undefined; again(); }, wait); wait = Math.min(wait * 2, retry.most); }
  }
  // no failed save is left: nothing to try again, and the next failure is a new one
  function calm() {
    if ([...tracks.values()].some((t) => t.failed)) return;
    clearTimeout(retryTimer); retryTimer = undefined; wait = retry.first; failingSince = null; told = false;
  }
  // every save kept from a failure goes out again
  function again() { for (const of of tracks.keys()) push(of); }
  function flush() {
    if (timer === undefined) return;
    clearTimeout(timer); timer = undefined;
    const { of, videoPaths, settings, name } = host.shown();
    // what a delete under way took off it is saved too, where it was: whether it goes is the backend's to say, which leaves
    // out what is in its trash and keeps that place for the Undo. Saved without it, an item that stays or that an Undo has
    // already brought back would be off the playlist for good
    let whole = videoPaths;
    for (const t of trashes) whole = placed(t, of, whole, new Set([...t.gone].filter((p) => holds(t, p))));
    send(of, { videoPaths: whole, settings, name });
  }
  // the shown bar was changed in the store: saved once the edits pause. `items` false: only its settings or name
  function edited(items = true) { changed(host.shown().of, items); clearTimeout(timer); timer = setTimeout(flush, saveMs); }
  async function settled(of: string) { for (let s = track(of).saving; s; s = track(of).saving) await s; }
  const allSettled = () => Promise.all([...tracks.keys()].map(settled));
  // every edit so far, of every bar, is with the backend; throws why one isn't, after one try (what would be done next is done
  // to the bars as the backend has them)
  async function saved() {
    const was = refusals;
    flush(); again(); await allSettled();
    if (refusals !== was) throw refusal;
    for (const t of tracks.values()) if (t.due && t.failed) throw t.failed.e;
  }

  // an edit still waiting is sent first. The edits known here are counted before the wait for the saves: one made during it may
  // go out after the read, so it counts as newer than the answer. What couldn't be saved is laid over the answer, and does
  // without one when it is the whole bar
  async function ask(of: string): Promise<Answer> {
    flush(); again();
    const { edits, itemEdits } = track(of), n = ++asked;
    await settled(of);
    const kept = unsaved(track(of)), { videoPaths, settings, name } = kept ?? {};
    const whole = videoPaths && settings !== undefined && name !== undefined ? { videoPaths, settings, name } : null;
    const bar = await host.read(of).catch((e: unknown) => { if (whole) return whole; throw e; });
    return { of, n, edits, itemEdits, bar: kept ? { ...(bar ?? { videoPaths: [], settings: null, name: null }), ...kept } : bar };
  }
  function without(t: Trash, of: string, paths: string[], name: string | null) {
    if (!paths.some((p) => holds(t, p))) return paths;
    const { loads } = track(of);
    if (t.bars.get(of)?.loads !== loads) t.bars.set(of, { before: paths, name: name || "", loads });
    return paths.filter((p) => !holds(t, p));
  }
  // `paths` with these items where `t` took them off `of`'s bar, unless another playlist was loaded into it since
  function placed(t: Trash, of: string, paths: string[], items: ReadonlySet<string>) {
    const b = t.bars.get(of);
    return b && b.loads === track(of).loads ? keepFailed(b.before, paths, items) : paths;
  }
  // false: some of it is older than an edit made since, so the bar has to be read again
  function take(a: Answer): boolean {
    if (a.n <= taken || a.of !== host.target()) return true;
    const was = host.shown(), here = a.of === was.of, t = track(a.of), fresh = a.edits === t.edits;
    if (!fresh && (!here || a.itemEdits !== t.itemEdits)) return false;
    if (!here) flush(); // (here and edited since: the save still waiting carries what is shown now)
    const name = a.bar?.name ?? null;
    if (fresh && here && (name || "") !== (was.name || "")) t.loads++; // another playlist loaded elsewhere
    let videoPaths = a.bar?.videoPaths ?? [];
    for (const x of trashes) videoPaths = without(x, a.of, videoPaths, name);
    taken = a.n;
    if (!fresh) { host.show({ ...was, videoPaths }); return false; }
    host.show({ of: a.of, videoPaths, settings: a.bar?.settings ?? null, name });
    return true;
  }
  // read until no edit made meanwhile is newer than the answer; one that fails leaves the shown bar (the next read brings it)
  async function read(of: string) {
    try { while (!take(await ask(of))); } catch { /* as above */ }
  }
  // over once the bar is here, brought by this read or by one that replaced it
  function load(of: string) {
    const mine: { of: string; done: Promise<void> } = { of, done: read(of).then(() => (loading && loading !== mine ? loading.done : undefined)).finally(() => { if (loading === mine) loading = null; }) };
    loading = mine;
    return mine.done;
  }
  // an answer asked for by a pass that applies it with its other reads
  function bring(a: Answer) { if (!take(a)) void load(a.of); }
  // the selection or what a screen follows may have changed: the bar goes to the one they want now
  async function follow() {
    const of = host.target();
    // a read on its way for a bar no longer wanted isn't waited for should it be wanted again: that bar may change meanwhile
    if (of === host.shown().of) loading = null;
    else await (loading?.of === of ? loading.done : load(of));
  }
  // the backend changed the bar (another client, a rename, a delete, an Undo): what was asked before is out of date, though no
  // edit here says so
  function sync() { taken = asked; return load(host.target()); }

  // `of`'s bar gets this content, shown or not
  function put(of: string, bar: Bar) {
    track(of).loads++;
    if (host.shown().of === of) { host.show({ ...bar, of }); edited(); return; }
    changed(of, true); send(of, bar);
    if (host.target() === of) void sync();
  }
  // the shown bar as it is now, for a `name` that comes later
  function here() { const { of } = host.shown(); return { of, loads: track(of).loads }; }
  // that bar was saved as `name`, unless another playlist was loaded into it since; nothing else of it changes
  function name(at: { of: string; loads: number }, to: string) {
    if (track(at.of).loads !== at.loads) return;
    const s = host.shown();
    if (s.of === at.of) { host.show({ ...s, name: to }); edited(false); return; }
    changed(at.of, false); send(at.of, { name: to });
    if (host.target() === at.of) void sync();
  }
  // `of`'s bar as it is now, shown or not; throws when it can't be read
  async function barFor(of: string): Promise<Bar> {
    const s = host.shown();
    return s.of === of ? s : (await ask(of)).bar ?? { videoPaths: [], settings: null, name: null };
  }

  // A delete takes its items off the bar before the backend answers, and off any bar shown until then. An edit made just before
  // it is saved first, whole: the backend's Undo puts the items back where its bar had them.
  async function trashStart(gone: ReadonlySet<string>): Promise<Trash> {
    flush(); again();
    const t: Trash = { n: ++deletes, gone, bars: new Map() }, s = host.shown();
    trashes.add(t);
    host.show({ ...s, videoPaths: without(t, s.of, s.videoPaths, s.name) });
    await allSettled();
    return t;
  }
  // What a delete that failed puts back: not what was deleted again or undone since, nor what another delete still under way
  // holds. That one gets the places instead: it never saw the items on the bars, and puts them back should it fail too
  function stayed(t: Trash, failed: ReadonlySet<string>): Set<string> {
    const back = new Set([...failed].filter((p) => holds(t, p)));
    for (const x of trashes) {
      const theirs = new Set([...back].filter((p) => x !== t && holds(x, p)));
      if (!theirs.size) continue;
      for (const [of, b] of t.bars) {
        const own = x.bars.get(of);
        if (!own || own.loads < b.loads) x.bars.set(of, { ...b });
        else if (own.loads === b.loads) own.before = keepFailed(b.before, own.before, theirs);
      }
      for (const p of theirs) back.delete(p);
    }
    return back;
  }
  // …its request failed: its items are back on the shown bar at once, around what was edited since, until `trashEnd` knows which
  // did go
  function trashBack(t: Trash) {
    trashes.delete(t);
    const back = stayed(t, t.gone), s = host.shown(), b = t.bars.get(s.of), r = b && afterFailedTrash(b.before, s.videoPaths, back, track(s.of).loads === b.loads);
    if (r?.save) { host.show({ ...s, videoPaths: r.bar }); edited(); }
  }
  // …and once `library` says what it holds, `trashEnd` with those. That read may be as old as the request's failure: an Undo or
  // another delete of the same item since is newer, so it says what may go back (`stayed`), never what to take off
  async function trashFailed(t: Trash, library: () => Promise<ReadonlySet<string>>) {
    trashBack(t);
    if (!t.gone.size) return;
    const left = await library().catch(() => null);
    await ended(t, new Set([...t.gone].filter((p) => !left || left.has(p))));
  }
  // …and it is done: the backend's bar, with the items that stayed in the library back in every bar they were taken off
  async function trashEnd(t: Trash, failed: ReadonlySet<string>) {
    // an edit still unsaved may hold what went, unless it is back since. (Not after a failed request: its library read may be
    // older than an Undo)
    const stays = (b: Partial<Bar> | null) => (b?.videoPaths ? { ...b, videoPaths: b.videoPaths.filter((p) => !holds(t, p) || failed.has(p)) } : b);
    for (const x of tracks.values()) { x.out = stays(x.out); x.due = stays(x.due); }
    await ended(t, failed);
  }
  async function ended(t: Trash, failed: ReadonlySet<string>) {
    trashes.delete(t);
    for (const p of t.gone) if (!failed.has(p)) { if (holds(t, p) && t.bars.size) took.set(p, t); settle(p, t.n); }
    await sync();
    if (!stayed(t, failed).size) return;
    for (const [of, b] of t.bars) {
      let now: Bar | null = host.shown().of === of ? host.shown() : (await ask(of).catch(() => null))?.bar ?? null;
      const shown = host.shown().of === of;
      if (shown) now = host.shown(); // picked while it was read
      if (!now) continue;
      // asked anew: `failed` may be older than another delete or an Undo by now
      const r = afterFailedTrash(b.before, now.videoPaths, stayed(t, failed), track(of).loads === b.loads && (shown || (now.name || "") === b.name));
      if (!r.save) continue;
      if (shown) { host.show({ ...host.shown(), videoPaths: r.bar }); edited(); continue; }
      changed(of, true); send(of, { videoPaths: r.bar });
      if (host.target() === of) void sync();
    }
  }
  // An Undo, once every bar's saves are in (it throws as `saved` does). What it brought back is no longer any delete's that was
  // asked before it, one whose answer is still on its way too, and is on the shown bar again at once: an edit made before the
  // bar is read again (`sync`, the caller's) would be saved without it
  async function undo<R extends { kind?: string; paths?: string[] }>(post: () => Promise<R>): Promise<R> {
    await saved();
    const n = deletes, { of } = host.shown(), { itemEdits } = track(of);
    const r = await post();
    if (r.kind === "screens") return r; // its `paths` never left the library
    const s = host.shown();
    let videoPaths = s.videoPaths;
    for (const p of r.paths ?? []) {
      const under = [...trashes], went = took.get(p);
      if ((over.get(p) ?? 0) > n || under.some((t) => t.n > n && t.gone.has(p))) continue; // deleted again since it was asked
      for (const t of went ? [...under, went] : under) if (t.gone.has(p)) videoPaths = placed(t, s.of, videoPaths, new Set([p]));
      took.delete(p); settle(p, n);
    }
    if (videoPaths.length !== s.videoPaths.length) {
      host.show({ ...s, videoPaths });
      if (s.of === of && track(of).itemEdits !== itemEdits) edited(); // one made meanwhile may be saved without it already
    }
    return r;
  }
  // A restore from the trash's list, once every bar's saves are in, as an Undo. The backend puts each onto the bars it chose: no
  // delete asked before it hides the item any more, one still on its way too, and its places here are no Undo's
  async function restore<R extends { restored: { videoPath: string }[] }>(post: () => Promise<R>): Promise<R> {
    await saved();
    const n = deletes, r = await post();
    for (const { videoPath: p } of r.restored) {
      if ((took.get(p)?.n ?? 0) <= n) took.delete(p); // not a newer delete's
      settle(p, n);
    }
    return r;
  }

  return { edited, saved, ask, bring, follow, sync, put, here, name, barFor, trashStart, trashFailed, trashEnd, undo, restore };
}
