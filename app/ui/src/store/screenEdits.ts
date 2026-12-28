import type { ScreensView } from "../api/client.ts";

// The settings popover's edits (components/ScreenPopover.tsx): each screen's own fields and the rules on All, shown at once
// and saved for the screen they were made on. Apart from the store and checked without a page (`npm run lint`:
// lint/screen-edits.mjs; in the app: probe-screens screens:pop:*):
// - an edit names its screen, never "the open popover's": one saved later goes there whatever is open or selected by then;
// - a drag ("drag") is previewed on that screen while it moves (throttled, the last value always sent) and saved once it
//   rests; a number being stepped or typed ("step") is saved once it rests; anything else ("now") at once;
// - until its save is answered an edit lies over every view the backend sends (`over`): one made before it never puts the
//   control back under the pointer;
// - one screen's saves go out one after the other, after its last preview: an answer in between never undoes a later one;
// - a return to All goes after the edits made before it; a screen the backend says is back on All drops its waiting volume,
//   mute, speed and frame rate: they are All's there, and would be refused; so is the scene frame rate on a part of one picture.
type ScreenPatch = Partial<{ name: string; use: boolean; follow: true; fit: string | null; fpsCap: number | null; sceneFps: number | null; volume: number | null;
  muted: boolean; speed: number | null; allowScenes: boolean; x: number; y: number }>;
type AllPatch = Partial<Pick<ScreensView, "keybinds" | "soundFrom" | "span" | "spanFit">>;
type How = "now" | "step" | "drag";
interface EditsHost {
  save(id: string, patch: ScreenPatch): Promise<unknown>;
  saveAll(patch: AllPatch): Promise<unknown>; // the rules on All: edits of the id "all"
  preview(id: string, v: { volume?: number; speed?: number }): Promise<unknown>;
  show(): void; // an edit was made, or one is over: the view shown is `over` it again
  refused(id: string, why: string): void; // a save the backend refused, or never got
}
// what is a screen's own only while it has its own wallpaper
const OWN_ONLY = ["volume", "muted", "speed", "fpsCap"];

type Edit = { value: unknown; dead?: true; timer?: ReturnType<typeof setTimeout> };
type Preview = { at: number; timer?: ReturnType<typeof setTimeout>; next: Record<string, number>; sent: Promise<unknown> };

export function screenEdits(host: EditsHost, saveMs = 250, previewMs = 90) {
  const edits = new Map<string, Map<string, Edit>>();
  const chains = new Map<string, Promise<void>>();
  const previews = new Map<string, Preview>();
  const of = (id: string) => { let m = edits.get(id); if (!m) edits.set(id, m = new Map()); return m; };
  const drop = (id: string, field: string, e = edits.get(id)?.get(field)) => {
    if (!e || edits.get(id)?.get(field) !== e) return;
    clearTimeout(e.timer);
    e.dead = true;
    edits.get(id)!.delete(field);
  };

  function sendPreview(id: string) {
    const p = previews.get(id)!;
    p.timer = undefined; p.at = Date.now();
    const next = p.next; p.next = {};
    if (Object.keys(next).length) p.sent = host.preview(id, next).catch(() => {});
  }
  function preview(id: string, patch: Record<string, unknown>) {
    let p = previews.get(id);
    if (!p) previews.set(id, p = { at: 0, next: {}, sent: Promise.resolve() });
    Object.assign(p.next, patch);
    const wait = previewMs - (Date.now() - p.at);
    if (wait <= 0) { clearTimeout(p.timer); sendPreview(id); } else p.timer ??= setTimeout(() => sendPreview(id), wait);
  }

  function send(id: string, fields: string[]) {
    const was = fields.flatMap((f) => { const e = edits.get(id)?.get(f); return e ? [[f, e] as const] : []; });
    if (!was.length) return;
    for (const [f, e] of was) { clearTimeout(e.timer); e.timer = undefined; delete previews.get(id)?.next[f]; } // the save says it
    const p: Promise<void> = (chains.get(id) ?? Promise.resolve()).then(() => previews.get(id)?.sent).then(async () => {
      const patch = Object.fromEntries(was.filter(([, e]) => !e.dead).map(([f, e]) => [f, e.value]));
      if (!Object.keys(patch).length) return;
      let why: string | null = null;
      try { await (id === "all" ? host.saveAll(patch) : host.save(id, patch)); } catch (e) { why = e instanceof Error ? e.message : String(e); }
      for (const [f, e] of was) drop(id, f, e);
      if (why !== null) host.refused(id, why);
    }).then(() => { if (chains.get(id) === p) chains.delete(id); });
    chains.set(id, p);
  }

  function edit(id: string, patch: ScreenPatch | AllPatch, how: How = "now") {
    if ("follow" in patch) flush();
    // what was edited together is saved together (a place's x and y), less a field edited again since
    const m = of(id), fields = Object.keys(patch), mine: Record<string, Edit> = {};
    for (const [f, value] of Object.entries(patch)) {
      drop(id, f); // one still waiting, or waiting its turn behind another save, is replaced
      m.set(f, mine[f] = { value, timer: how === "now" ? undefined : setTimeout(() => send(id, fields.filter((g) => m.get(g) === mine[g] && mine[g].timer !== undefined)), saveMs) });
    }
    host.show();
    if (how === "drag") preview(id, patch);
    else if (how === "now") send(id, fields);
  }

  // every edit still waiting for its rest goes out now (something else is about to change what plays there)
  function flush() { for (const [id, m] of edits) send(id, [...m].filter(([, e]) => e.timer !== undefined).map(([f]) => f)); }
  // on "all": every screen's, what plays there next covers them all
  async function saved(id: string) { flush(); await (id === "all" ? Promise.all(chains.values()) : chains.get(id)); }
  // something is about to play on `target` (most recent wins): once it does, call the answer, and a return to All asked before
  // it no longer covers it; one asked since stays
  function taking(target: string) { const e = edits.get(target)?.get("follow"); return () => { if (e && target !== "all") drop(target, "follow", e); }; }

  // the view with the edits not answered yet over it
  function over(v: ScreensView): ScreensView {
    if (![...edits.values()].some((m) => m.size)) return v;
    const all = Object.fromEntries([...edits.get("all") ?? []].map(([f, e]) => [f, e.value]));
    return { ...v, ...all, screens: v.screens.map((x) => {
      const m = edits.get(x.id);
      if (!m?.size) return x;
      const p = previews.get(x.id);
      if (p && (x.follows || !x.connected)) p.next = {}; // nothing of its own there to move
      if (x.follows) for (const f of OWN_ONLY) drop(x.id, f);
      if (x.part) drop(x.id, "sceneFps"); // the one picture's, there
      const mine = [...m].filter(([f]) => f !== "follow").map(([f, e]) => [f, e.value]);
      return { ...x, ...Object.fromEntries(mine), follows: x.follows || m.has("follow") };
    }) };
  }

  return { edit, flush, saved, taking, over };
}
