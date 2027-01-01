import { useEffect, useId, useImperativeHandle, useLayoutEffect, useMemo, useRef, useState, type ReactNode, type Ref } from "react";
import { AnimatePresence, LayoutGroupContext, motion } from "framer-motion";
import { ChevronDown, Image as ImageIcon, Layers, RotateCcw, Wand2 } from "lucide-react";
import { api, media, still, type SceneProp, type ScenePropsResp } from "../api/client";
import { useStore } from "../store";
import { Select } from "./Select";
import { saveOut, savesOut, scenePropsCache as cache } from "./scenePropsCache";
import { rangeFill } from "./sidePreview";
import { FADE, NO_LAYOUT_GROUP, useMotion } from "./motion";
import { FolderFlap } from "./icons";
import { hasTexturePicker, pickTexture } from "./importPick";
import { glideFlip, snapFlip, softSpring, type FlipSnap } from "./flipGlide";

// "Scene properties" in the item sidebar (ItemSide): a WE scene's own options (project.json general.properties —
// colours, sliders, toggles, combos, text), applied live to the playing scene (liascape-player) and saved per item.
// Same drag contract as the volume/speed sliders (.claude/rules/ui/design.md): every change → the local value at once +
// a throttled live preview (~90 ms, /library/scene-props/preview — nothing saved) + a debounced persist
// (250 ms after the last tick, /library/scene-props); a toggle / combo / reset persists at once. The persist's
// answer is the new list (overridden flags, condition visibility). Unmount flushes pending persists. A picture slot
// (scenetexture) takes a file from the shell's picker (`SceneFileView`).

// a saved colour ("r g b", 0..1), or the one being dragged as the input gave it, "#rrggbb". Guard: probe-sidebar lib:propsColor
const toHex = (v: unknown) => {
  if (typeof v === "string" && /^#[0-9a-f]{6}$/i.test(v)) return v;
  const c = String(v ?? "1 1 1").trim().split(/\s+/).map(Number);
  const b = (x: number) => Math.round(Math.min(1, Math.max(0, Number.isFinite(x) ? x : 1)) * 255).toString(16).padStart(2, "0");
  return `#${b(c[0])}${b(c[1])}${b(c[2])}`;
};

function fmtNum(p: SceneProp, v: unknown) {
  const n = Number(v);
  if (!Number.isFinite(n)) return "";
  if (!p.fraction) return String(Math.round(n));
  const s = n.toFixed(Math.min(4, p.precision ?? 2));
  return s.includes(".") ? s.replace(/\.?0+$/, "") : s; // the zeros after the point, never a whole number's own. Guard: probe-sidebar lib:propsNum
}

// what the header counts: the rows the user sees (a group's heading and a label aren't properties; a condition-hidden one
// isn't shown) — from the same answer the rows render from, so it follows a condition whenever they do
const shownCount = (props: SceneProp[]) => props.filter((p) => p.visible && p.type !== "group" && p.type !== "text").length;
// what sits after the section in the sidebar's body: it glides into / out of the room the fold makes
const BELOW = ":scope > *";
// how long the folded rows stay mounted: past the morph (index.css --spring-soft-dur, 0.5 s). Guard: probe-sidebar lib:propsFold:on
const ROWS_GONE_S = 0.6;
// the morph's timing, read at the first fold (a :root style read: never at a sidebar's mount)
let morphT: { layout: { type: "tween"; duration: number; ease: (t: number) => number } } | undefined;

export type ScenePropsHandle = { saved: () => Promise<void> };
// `onReady` fires once the first answer is in (or the read failed): the sidebar holds its body until then
// `preset`: a preset card, whose defaults are the preset's own values (SceneProperties.ForItem): Default returns to those
// `fv`: the item's filesVersion, a preset's with its base's state (its properties are the base's: they go and come back with
// it); a change reads the properties again. Guard: probe-sidebar lib:preset:needsBase
// `place`: a wallpaper set per screen (itemPlace.ts), the one place shown and changed; null = everywhere. It changes in a
// mounted editor: the rows stay, the new place's values land in them. `onOwn`: a save's answer, whether that place has values
// of its own. `ref.saved()`: every change made here saved (or refused).
export function ScenePropsEditor({ path, place = null, preset = false, fv = null, onReady, onOwn, ref }: { path: string; place?: string | null; preset?: boolean;
  fv?: string | null; onReady?: () => void; onOwn?: (place: string, any: boolean) => void; ref?: Ref<ScenePropsHandle> }) {
  const at = place ?? undefined, key = place == null ? path : `${path}\u001f${place}`;
  const [data, setDataRaw] = useState<ScenePropsResp | null>(() => cache.get(key) ?? null);
  const setData = (r: ScenePropsResp) => { cache.set(key, r); setDataRaw(r); };
  const [local, setLocal] = useState<Record<string, unknown>>({});
  // a picture slot's last refused pick (why, the backend's words) and the slots whose picks are being copied in (each its
  // own: one slot's answer never ends another's wait). Guard: probe-sidebar lib:sceneFile:busy
  const [fileErr, setFileErr] = useState<Record<string, string>>({});
  const [picking, setPicking] = useState<ReadonlySet<string>>(() => new Set());
  // live preview of a drag, at most every 90 ms; one throttle per scene (a pending value goes to the scene it was set on)
  const queuePreview = useMemo(() => throttleByName(90, (name, value) => { api.previewSceneProp(path, name, value, at).catch(() => {}); }), [path, at]);
  const [shownKey, setShownKey] = useState(key);
  if (shownKey !== key) { setShownKey(key); setDataRaw(cache.get(key) ?? data); setLocal({}); setFileErr({}); setPicking(new Set()); }
  // the place shown now: an answer for another one is dropped
  const nowKey = useRef(key);
  const saving = useRef(new Set<Promise<unknown>>());
  const track = <T,>(p: Promise<T>) => { const s = saving.current; s.add(p); const done = () => { s.delete(p); }; p.then(done, done); saveOut(key, p); return p; };
  const settle = useRef(async () => {});
  useImperativeHandle(ref, () => ({ saved: () => settle.current() }), []);
  const persistRef = useRef<Record<string, { tm: number; fn: () => void }>>({});
  const alive = useRef(true);
  // every save / reset answers with the whole list: the newest request issued whose answer has landed. An answer from an
  // older request than that one is behind it (the backend handled it first) and would show stale values until the next
  // change. Guard: probe-sidebar lib:propsStale
  const issued = useRef(0);
  const applied = useRef(0);
  // each row's requests not answered yet, oldest first: the last one sent its local value, or dropped it unsent (a reset)
  const sentBy = useRef<Record<string, number[]>>({});
  // what each request still out sets its row to (`undefined`: its default), for the cache when the sidebar closes on it
  const unsaved = useRef<Record<string, { id: number; value: unknown }>>({});
  // the answer to a save whose row a newer one has set since: shown only if that one is refused
  const passed = useRef<{ id: number; r: ScenePropsResp } | null>(null);
  const readyRef = useRef(onReady);
  useEffect(() => { readyRef.current = onReady; });
  // The item's files changed on disk while its sidebar is open (`fv`, its filesVersion, moves with the backend's
  // library-item-changed: a Workshop update replaced a preset's picture at the same path): read the properties again, once
  // per change, so a picture slot's tile carries the new file's stamp. It counts as a request like a save, so an older answer
  // never lands over a newer one, and it leaves `local` alone: a value still being dragged keeps showing. Guard:
  // probe-sidebar lib:sceneFile:updated
  const fvSeen = useRef(fv);
  useEffect(() => {
    if (fvSeen.current === fv) return;
    fvSeen.current = fv;
    const id = ++issued.current;
    Promise.allSettled(savesOut(key)).then(() => api.sceneProps(path, at)).then((r) => { if (alive.current && nowKey.current === key && id >= applied.current) { applied.current = id; setData(r); } }).catch(() => {});
  }, [fv]); // eslint-disable-line react-hooks/exhaustive-deps

  // COOL: the fold. One remembered choice for every scene (store scenePropsFolded, localStorage), open until the user folds
  // it. Motion on: the card's box morphs (framer `layout`, on the soft spring), its head rides along unscaled, the rows fade
  // in as the box opens / out as it closes (popped out of flow at once, so the box shrinks from the first frame), what sits
  // below glides with it (a FLIP on the same spring). Motion off: the rows fade where they are; the box takes its new size
  // at once (after the fade out when folding), nothing travels. The chevron turns (index.css .sp-chev).
  // PERF: everything is measured on the user's click (the FLIP's before) or in that click's commit (framer's snapshot, the
  // FLIP's after); `layoutDependency` keeps framer from measuring on any other render (a slider's drag re-renders every
  // tick), and a mount measures nothing. Guard: probe-sidebar lib:propsFold:<on|off>, lib:propsFoldKeep, probe-layout perf:sidebar
  const folded = useStore((s) => s.scenePropsFolded);
  const setFolded = useStore((s) => s.setScenePropsFolded);
  const motionOn = useMotion();
  const bodyId = useId();
  const secRef = useRef<HTMLElement>(null);
  const below = useRef<FlipSnap | null>(null);
  const toggle = () => {
    const box = secRef.current?.parentElement;
    if (motionOn && box) below.current = snapFlip(box, BELOW);
    if (!morphT) { const { ease, ms } = softSpring(); morphT = { layout: { type: "tween", duration: ms / 1000, ease } }; }
    setFolded(!folded);
  };
  useLayoutEffect(() => {
    if (!below.current) return;
    glideFlip(below.current, secRef.current?.parentElement ?? null, BELOW); below.current = null;
  }, [folded]);

  useEffect(() => {
    alive.current = true; // a new item remounts (key={path} in the sidebar): its state starts from the cache
    nowKey.current = key;
    if (cache.has(key)) readyRef.current?.();
    const id = ++issued.current;
    Promise.allSettled(savesOut(key)).then(() => api.sceneProps(path, at)).then((r) => { if (alive.current && nowKey.current === key && id >= applied.current) { applied.current = id; setData(r); } }).catch(() => {}).finally(() => { if (alive.current) readyRef.current?.(); });
    const flush = () => { for (const d of Object.values(persistRef.current)) { clearTimeout(d.tm); d.fn(); } persistRef.current = {}; };
    settle.current = async () => { flush(); await Promise.allSettled([...saving.current]); };
    return () => {
      alive.current = false; flush();
      // closed on a change: opened again it shows that, not the value from before it
      const was = cache.get(key), to = unsaved.current; unsaved.current = {}; passed.current = null;
      if (was) cache.set(key, { ...was, props: was.props.map((p) => (!(p.name in to) || (to[p.name].value === undefined && (place != null || p.type === "scenetexture")) ? p // what it goes back to: the read's
        : to[p.name].value === undefined ? { ...p, value: p.default, overridden: false } : { ...p, value: to[p.name].value, overridden: true })) });
    };
  }, [path, place]); // eslint-disable-line react-hooks/exhaustive-deps

  if (!data || data.props.length === 0) return null;

  const nextRequest = () => ++issued.current;
  const sent = (name: string, id: number) => { (sentBy.current[name] ??= []).push(id); };
  const answered = (id: number) => { for (const [n, ids] of Object.entries(sentBy.current)) sentBy.current[n] = ids.filter((x) => x !== id); };
  const newerOut = (name: string, id: number) => !!sentBy.current[name]?.some((x) => x > id);
  const landed = (r: ScenePropsResp, name: string | undefined, id: number) => {
    answered(id);
    if (place != null) onOwn?.(place, r.props.some((p) => p.overridden));
    if (!alive.current || nowKey.current !== key) return;
    // its row was set again since: this answer would flash the older value. Guard: probe-sidebar lib:propsTwice
    if (name != null && newerOut(name, id)) { if (id > (passed.current?.id ?? 0)) passed.current = { id, r }; return; }
    const stale = id < applied.current;
    if (!stale) { applied.current = id; setData(r); }
    // a value the user is still dragging, or sent since, keeps its local copy; a landed one shows what was saved
    const ours = (n: string) => (name == null || n === name) && !newerOut(n, id);
    for (const [n, u] of Object.entries(unsaved.current)) if (u.id <= id && ours(n)) delete unsaved.current[n];
    setLocal((l) => Object.fromEntries(Object.entries(l).filter(([n]) => !ours(n) || !!persistRef.current[n])));
  };
  // a save or a reset the backend refused: said (closed meanwhile too), and what request `id` sent back to the value
  // that holds: a value still being dragged, or sent since, stays. Guard: probe-sidebar lib:propsNotSaved
  const refused = (e: Error, id: number) => {
    const back = new Set(Object.keys(sentBy.current).filter((n) => sentBy.current[n].at(-1) === id));
    answered(id); // no longer newer than an answer still to come. Guard: probe-sidebar lib:propsTwice
    useStore.getState().setError(e.message);
    if (!alive.current || nowKey.current !== key) { cache.delete(key); return; } // it was closed on the refused value: read anew
    for (const [n, u] of Object.entries(unsaved.current)) if (u.id === id) delete unsaved.current[n];
    const p = passed.current;
    if (p && p.id >= applied.current) { applied.current = p.id; setData(p.r); }
    setLocal((l) => Object.fromEntries(Object.entries(l).filter(([n]) => !back.has(n) || !!persistRef.current[n])));
  };
  const persist = (name: string, value: unknown) => { const id = nextRequest(); sent(name, id); unsaved.current[name] = { id, value }; return track(api.setSceneProp(path, name, value, at)).then((r) => landed(r, name, id)).catch((e: Error) => refused(e, id)); };
  const queuePersist = (name: string, value: unknown) => {
    const d = persistRef.current[name];
    if (d) clearTimeout(d.tm);
    const fn = () => { delete persistRef.current[name]; persist(name, value); };
    persistRef.current[name] = { tm: window.setTimeout(fn, 250), fn };
  };
  // drag-like controls: preview live, persist once it settles
  const drag = (name: string, value: unknown) => { setLocal((l) => ({ ...l, [name]: value })); queuePreview(name, value); queuePersist(name, value); };
  // discrete controls: persist (saves + applies live) at once
  const commit = (name: string, value: unknown) => { setLocal((l) => ({ ...l, [name]: value })); persist(name, value); };
  const reset = (name?: string) => {
    const id = nextRequest();
    for (const n of name ? [name] : data.props.filter((p) => p.overridden || p.name in local).map((p) => p.name)) {
      unsaved.current[n] = { id, value: undefined };
      const d = persistRef.current[n];
      if (d) { clearTimeout(d.tm); delete persistRef.current[n]; sent(n, id); }
    }
    setFileErr((e) => (name ? omit(e, name) : {}));
    track(api.resetSceneProp(path, name, at)).then((r) => landed(r, name, id)).catch((e: Error) => refused(e, id));
  };
  // a picture slot: the shell's picker filtered to what the slot takes; the backend copies the file into Liascape's own
  // folder, saves it and sets it live, or answers why it can't go in a scene (shown in the row, the old value kept). A new
  // pick clears the last refusal at once: the row says the copy is under way, and its reset waits for it (the copy's save
  // would land over it). Guard: probe-sidebar lib:sceneFile:reset
  const pickFile = async (p: SceneProp) => {
    const file = await pickTexture(p.accepts ?? []);
    if (!file || !alive.current) return;
    setFileErr((e) => omit(e, p.name));
    setPicking((s) => new Set(s).add(p.name));
    const id = nextRequest();
    track(api.setSceneProp(path, p.name, file, at))
      .then((r) => landed(r, p.name, id))
      .catch((e: Error) => { if (alive.current) setFileErr((x) => ({ ...x, [p.name]: refusal(p.name, e.message) })); })
      .finally(() => { if (alive.current) setPicking((s) => { const n = new Set(s); n.delete(p.name); return n; }); });
  };

  const val = (p: SceneProp) => (p.name in local ? local[p.name] : p.value);
  const anyOverridden = data.props.some((p) => p.overridden);
  const resetBtn = (p: SceneProp) => p.overridden && (
    <button className="mini ico" disabled={picking.has(p.name)} title={place != null ? "Back to the value it has without one for this screen" : preset ? "Back to the preset's value" : "Back to the scene's default"} onClick={() => reset(p.name)}><RotateCcw size={13} /> {place != null ? "Wallpaper's" : "Default"}</button>);

  const row = (p: SceneProp) => {
    if (!p.visible) return null;
    if (p.type === "group") return <div key={p.name} className="sp-group" data-scene-prop={p.name}>{p.label}</div>;
    if (p.type === "text") return <div key={p.name} className="sp-text shint" data-scene-prop={p.name}>{p.label}</div>;
    if (p.type === "scenetexture" && p.editable) {
      const video = (p.accepts ?? []).includes("mp4"), can = hasTexturePicker();
      return (
        <div key={p.name} className="srow sp-file" data-scene-prop={p.name}>
          <div className="slabel">{p.label}</div>
          <div className="sctl">
            <button className="mini ico" data-scene-file-pick disabled={!can || picking.has(p.name)}
              title={can ? `Choose a picture${video ? " or a video" : ""} from your PC for this slot` : "Needs Liascape's own window: its file picker"}
              onClick={() => pickFile(p)}><FolderFlap size={13} /> Browse</button>
            {resetBtn(p)}
          </div>
          <SceneFileView p={p} err={fileErr[p.name]} busy={picking.has(p.name)} />
        </div>);
    }
    if (!p.editable) return (
      <div key={p.name} className="srow disabled" data-scene-prop={p.name} title={p.unsupported ?? ""}>
        <div className="slabel">{p.label}<span className="shint">{p.unsupported}</span></div></div>);
    const v = val(p);
    let ctl: ReactNode = null;
    if (p.type === "bool")
      ctl = <input type="checkbox" checked={v === true} onChange={(e) => commit(p.name, e.target.checked)} />;
    else if (p.type === "slider") {
      const min = p.min ?? 0, max = p.max ?? 1;
      const step = p.step ?? (p.fraction ? (max - min) / 100 || 0.01 : 1);
      ctl = <><span className="shint sp-num">{fmtNum(p, v)}</span>
        <input type="range" min={min} max={max} step={step} value={Number(v)} style={rangeFill(Number(v), min, max)} onChange={(e) => drag(p.name, +e.target.value)} /></>;
    } else if (p.type === "color")
      ctl = <input type="color" className="sp-color" value={toHex(v)} onChange={(e) => drag(p.name, e.target.value)} />;
    else if (p.type === "combo")
      ctl = <Select value={String(v)} options={(p.options ?? []).map((o) => ({ value: o.value, label: o.label }))} onChange={(x) => commit(p.name, x)} />;
    else if (p.type === "textinput")
      ctl = <input type="text" className="sp-textin" value={String(v ?? "")} maxLength={4096} onChange={(e) => { setLocal((l) => ({ ...l, [p.name]: e.target.value })); queuePersist(p.name, e.target.value); }} />;
    return (
      <div key={p.name} className="srow" data-scene-prop={p.name}>
        <div className="slabel">{p.label}</div>
        <div className="sctl">{ctl}{resetBtn(p)}</div>
      </div>);
  };

  const n = shownCount(data.props);
  const morph = morphT;
  // the rows: in once the box has opened a little, out quickly (the box closes over them) and then held, unseen, until the
  // morph has landed: their unmount re-measures the head, and mid-morph that replays a few px of its position
  const fade = motionOn
    ? { initial: { opacity: 0 }, animate: { opacity: 1, transition: { duration: 0.22, delay: 0.06 } },
      exit: { opacity: [1, 0, 0], transition: { duration: ROWS_GONE_S, times: [0, 0.12 / ROWS_GONE_S, 1], ease: "linear" as const } } }
    : FADE;
  return (
    // the corner radius as a style: framer keeps it round while it scales the box (index.css .side-sec has the same 13 px)
    <motion.section ref={secRef} className="scene-props side-sec" data-scene-props data-folded={folded || undefined}
      layout={motionOn} layoutDependency={folded} transition={morph} style={{ borderRadius: 13 }}>
      <motion.div className="sp-head" layout={motionOn ? "position" : false} layoutDependency={folded} transition={morph}>
        {/* the heading holds the toggle (a real button: Enter / Space, aria-expanded); the count sits after the words, so
            neither its arrival nor a new number moves the title, and Reset all appearing moves nothing in the head */}
        <h3 className="side-sec-title sp-title">
          <button type="button" className="sp-fold" data-scene-props-head aria-expanded={!folded} aria-controls={folded ? undefined : bodyId}
            onClick={toggle}>
            <span className="side-sec-ico"><Wand2 size={15} /></span><span className="sp-name">Scene properties</span>{" "}
            <span className="sp-count" data-scene-props-count={n}>· {n}</span>
            <ChevronDown size={15} className="sp-chev" aria-hidden="true" />
          </button>
        </h3>
        {anyOverridden && (
          <button className="mini ico sp-reset" aria-label="Reset all" title="Reset all" disabled={picking.size > 0} onClick={() => reset()}>
            <RotateCcw size={13} /><span className="sp-reset-word">Reset all</span></button>)}
      </motion.div>
      {/* the rows leave outside the app's layout group (motion.ts NO_LAYOUT_GROUP): their unmount would dirty the box and send it back open */}
      <LayoutGroupContext.Provider value={NO_LAYOUT_GROUP}>
        <AnimatePresence initial={false} mode={motionOn ? "popLayout" : "sync"}>
          {!folded && (
            <motion.div key="body" id={bodyId} className="sp-body" data-scene-props-body layout={motionOn} layoutDependency={folded}
              transition={morph} {...fade}>
              {data.props.map(row)}
            </motion.div>
          )}
        </AnimatePresence>
      </LayoutGroupContext.Provider>
    </motion.section>
  );
}

const omit = (o: Record<string, string>, k: string) => { if (!(k in o)) return o; const n = { ...o }; delete n[k]; return n; };
// the backend's "<name>: why" as the row says it: the why, capitalised
const refusal = (name: string, msg: string) => {
  const why = msg.startsWith(name + ": ") ? msg.slice(name.length + 2) : msg;
  return why.charAt(0).toUpperCase() + why.slice(1);
};

// COOL: a picture slot's preview and what it holds, under its label and buttons: the picked (or the preset's) file — its
// picture, a GIF playing as the scene plays it (every frame, the raw file), a video's still — and its name; the scene's own
// texture; nothing (the slot's own); or why the last pick was refused. A box of its own size whatever it holds (nothing
// below moves), and a change cross-fades in place, on opacity alone with motion on or off (`FADE`), between two drawn
// pictures (`useDrawn`). PERF: a JPEG, a video and a GIF's still decode to the box (/still at 2× its 44 px); a PNG comes
// whole (its transparency). A GIF plays over its still only while the window is active: hidden (`visibility`, kept
// mounted) Chromium paints none of its frames, so a backgrounded window decodes nothing (MotionThumb.tsx's rule).
// Guard: probe-sidebar lib:sceneFile:pick, lib:sceneFile:swap:<on|off>, lib:sceneFile:refused, lib:sceneFile:video,
// lib:sceneFile:look (the GIF while inactive), lib:sceneFile:replaced (a file replaced at its path: its `version` in the URL)
function SceneFileView({ p, err, busy }: { p: SceneProp; err?: string; busy: boolean }) {
  const f = p.file ?? null;
  const shown = f?.path && !f.missing ? f.path : null;
  const gif = !!shown && /\.gif$/i.test(shown);
  const fv = f?.version ?? null;
  const url = !shown ? null : f!.kind === "video" || gif || /\.jpe?g$/i.test(shown) ? still(shown, 88, fv) : media(shown, fv);
  const kind = f?.kind ?? null;
  const want = useMemo(() => (url && kind ? { src: url, kind, gif: gif ? media(shown!, fv) : null } : null), [url, kind, gif, shown, fv]);
  const pic = useDrawn(want);
  const active = useStore((s) => s.appActive);
  const text = err ?? (busy ? "Copying it in…" : !f ? "None: the slot's own picture" : f.kind === "scene" ? "The scene's own picture"
    : f.missing ? `${f.name}: the file is gone` : f.name);
  const tone = err ? "refused" : busy ? "busy" : f && f.kind !== "scene" && !f.missing ? f.kind : "none";
  return (
    <div className="sp-file-view" data-scene-file={tone}>
      <span className="sp-thumb">
        <AnimatePresence initial={false}>
          {pic ? (
            <motion.span key={pic.src} className="sp-pic" {...FADE}>
              <img src={pic.src} alt="" draggable={false} data-scene-file-thumb={pic.kind} />
              {pic.gif && <img src={pic.gif} alt="" draggable={false} data-scene-file-gif style={{ visibility: active ? undefined : "hidden" }} />}
            </motion.span>)
            : <motion.span key={f?.kind === "scene" ? "scene" : "none"} className="sp-thumb-none" {...FADE}>
              {f?.kind === "scene" ? <Layers size={16} /> : <ImageIcon size={16} />}</motion.span>}
        </AnimatePresence>
      </span>
      <span className="sp-file-text">
        <AnimatePresence initial={false}>
          <motion.span key={text} className={`sp-file-name ${tone}`} title={text} data-scene-file-text {...FADE}>{text}</motion.span>
        </AnimatePresence>
      </span>
    </div>);
}

// The newest picture once it has loaded (or failed to), else the one the tile shows: a swap fades in a picture that is
// already drawn, never an empty box that pops when its bytes arrive (a /still is made on its first ask). None asked = none
// at once. Guard: probe-sidebar lib:sceneFile:swap:<on|off> (the new picture loaded on its first shown frame)
type Pic = { src: string; kind: string; gif: string | null };
function useDrawn(want: Pic | null): Pic | null {
  const [drawn, setDrawn] = useState(want);
  const [asked, setAsked] = useState(want);
  if (want !== asked) { setAsked(want); if (!want) setDrawn(null); }
  useEffect(() => {
    if (!want) return;
    let live = true;
    const im = new Image();
    im.onload = im.onerror = () => { if (live) setDrawn(want); };
    im.src = want.src;
    return () => { live = false; im.onload = im.onerror = null; };
  }, [want]);
  return drawn;
}

// Coalesce per-name values and send them at most every `ms` (leading edge, then one trailing send with the latest values).
// Module-level on purpose: it reads the clock, which a component body must not (react-hooks/purity).
function throttleByName(ms: number, send: (name: string, value: unknown) => void) {
  let pending: Record<string, unknown> = {}, last = 0, tm: number | null = null;
  const flush = () => {
    tm = null; last = Date.now();
    const out = pending; pending = {};
    for (const [name, value] of Object.entries(out)) send(name, value);
  };
  return (name: string, value: unknown) => {
    pending[name] = value;
    const dt = Date.now() - last;
    if (dt >= ms) flush(); else if (tm == null) tm = window.setTimeout(flush, ms - dt);
  };
}
