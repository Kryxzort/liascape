import type { ScenePropsResp } from "../api/client";

// The last answer per scene for this app session (ScenePropsEditor): a revisit shows at once — the Library sidebar's body
// waits for it, so nothing pops in — and the fresh read replaces it. Every answer that lands refreshes it.
export const scenePropsCache = new Map<string, ScenePropsResp>();

// The saves still out, by the cache's key: a sidebar closed with one and opened again waits for it before it reads, so an
// answer from before the save never shows. Guard: probe-sidebar lib:propsClose
const out = new Map<string, Set<Promise<unknown>>>();
export const savesOut = (key: string) => [...(out.get(key) ?? [])];
export function saveOut(key: string, p: Promise<unknown>) {
  const s = out.get(key) ?? new Set();
  out.set(key, s.add(p));
  const done = () => { s.delete(p); if (!s.size && out.get(key) === s) out.delete(key); };
  p.then(done, done);
}
