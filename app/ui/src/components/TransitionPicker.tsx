import { useEffect, useMemo, useRef, useState } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { useFadeOff } from "./motion";
import { ModalBackdrop } from "./ModalBackdrop";
import { Search, CheckCheck, Star, RefreshCw } from "lucide-react";
import { api, media, type TransitionEffect, type LibraryItem } from "../api/client";
import { useStore } from "../store";
import { preview, type Source } from "./transitionPreview";
import { NumInput } from "./NumInput";

// API: the backend's bounds (TransitionService.PickDuration) — 0 = a cut, the old floor was 50 ms
const TRANSITION_MIN_MS = 0, TRANSITION_MAX_MS = 10000;

// The transition config slice this picker edits (lives on PlaylistSettings or the global AppSettings).
export interface TransitionValue {
  transitionEnabled: boolean;
  transitionEffectIds: string[];
  transitionDurationMs: number;
  transitionDurationMaxMs: number;
  transitionShuffle: boolean;
}

let _catalog: TransitionEffect[] | null = null; // module cache (fetch once per session)
const VIDEO_RE = /\.(mp4|webm|mkv|mov|m4v)$/i;

export function TransitionPicker({
  open, value, onChange, onClose, title = "Transitions",
}: {
  open: boolean; value: TransitionValue;
  onChange: (p: Partial<TransitionValue>) => void; onClose: () => void; title?: string;
}) {
  const fadeOff = useFadeOff(); // motion off: the zoom / rise below becomes a fade in place
  const [effects, setEffects] = useState<TransitionEffect[]>(_catalog ?? []);
  const [q, setQ] = useState("");
  const [hovered, setHovered] = useState<string | null>(null);
  const [ready, setReady] = useState(false);
  const libraryItems = useStore((s) => s.libraryItems);
  const videoScale = useStore((s) => (s.settings?.videoScale as string) ?? "fill");
  const canvasRef = useRef<HTMLCanvasElement>(null);

  const [failed, setFailed] = useState(false), [asks, setAsks] = useState(0);
  useEffect(() => {
    if (!open || _catalog) return;
    let alive = true;
    api.transitions().then((e) => { _catalog = e; setEffects(e); }).catch(() => { if (alive) setFailed(true); });
    return () => { alive = false; setFailed(false); };
  }, [open, asks]);
  // with no list to choose from, "Toggle all" and "Default" would save an empty choice over the user's.
  // Guard: probe-plbar dialog:noEffects
  const known = effects.length > 0;

  // shuffle is always-on now (the toggle was removed) — keep the persisted flag true.
  useEffect(() => { if (open && value.transitionShuffle !== true) onChange({ transitionShuffle: true }); }, [open, value.transitionShuffle]); // eslint-disable-line

  // pick a random pair of the user's wallpapers (video + a thumbnail poster) for the demo.
  const pickSources = (): [Source, Source] => {
    const poster = (i: LibraryItem, idx: number) =>
      i.thumbnailPath ? media(i.thumbnailPath, i.filesVersion) : api.transitionPreviewUrl(idx ? "b" : "a");
    const vids = libraryItems.filter((i) => !i.isScene && VIDEO_RE.test(i.videoPath));
    const pick = [...vids].sort(() => Math.random() - 0.5).slice(0, 2);
    if (pick.length === 2)
      return [{ video: media(pick[0].videoPath, pick[0].filesVersion), poster: poster(pick[0], 0) },
              { video: media(pick[1].videoPath, pick[1].filesVersion), poster: poster(pick[1], 1) }];
    return [{ poster: api.transitionPreviewUrl("a") }, { poster: api.transitionPreviewUrl("b") }];
  };
  const refreshSources = () => { const [x, y] = pickSources(); preview.setSources(x, y); };

  // bind the shared preview engine while the picker is open; retry the GL attach in the background
  // until WebGL is up, then the live shader preview renders.
  useEffect(() => {
    if (!open || !canvasRef.current) return;
    const [x, y] = pickSources();
    let timer: ReturnType<typeof setTimeout>;
    const tryAttach = () => {
      if (!canvasRef.current) return;
      if (preview.attach(canvasRef.current)) {
        preview.setSources(x, y);   // start the GL preview + video streams only once WebGL is up
        preview.setScale(videoScale);
        preview.setDuration(value.transitionDurationMs);
        preview.start(); setReady(true);
      } else {
        setReady(false);            // WebGL not up yet → retry quickly (Electron 42 has it ready instantly)
        timer = setTimeout(tryAttach, 250);
      }
    };
    tryAttach();
    return () => { clearTimeout(timer); setReady(false); preview.detach(); };
  }, [open]); // eslint-disable-line

  const sel = new Set(value.transitionEffectIds);
  const previewId = hovered ?? value.transitionEffectIds.find((id) => effects.some((e) => e.id === id)) ?? effects[0]?.id ?? null;
  const previewName = effects.find((e) => e.id === previewId)?.name;

  // drive the preview's effect + duration
  useEffect(() => {
    if (!ready || !previewId) return;
    const e = effects.find((x) => x.id === previewId);
    preview.setEffect(previewId, e?.uniforms ?? []);
  }, [previewId, ready, effects]);
  useEffect(() => { if (ready) preview.setDuration(value.transitionDurationMs); }, [value.transitionDurationMs, ready]);
  useEffect(() => { if (ready) preview.setScale(videoScale); }, [videoScale, ready]);

  const toggle = (id: string) => {
    const next = new Set(sel); if (next.has(id)) next.delete(id); else next.add(id);
    onChange({ transitionEffectIds: [...next] });
  };
  const setIds = (ids: string[]) => onChange({ transitionEffectIds: ids });

  // group filtered effects into category sections (sorted)
  const sections = useMemo(() => {
    const f = effects.filter((e) => q === "" || e.name.toLowerCase().includes(q.toLowerCase()) || e.id.toLowerCase().includes(q.toLowerCase()));
    const byCat = new Map<string, TransitionEffect[]>();
    for (const e of f) (byCat.get(e.category) ?? byCat.set(e.category, []).get(e.category)!).push(e);
    return [...byCat.entries()].sort((a, b) => a[0].localeCompare(b[0]));
  }, [effects, q]);

  const en = value.transitionEnabled;
  const rangeOn = value.transitionDurationMaxMs > value.transitionDurationMs;

  return (
    <AnimatePresence>
      {open && (
        <ModalBackdrop onClick={onClose}>
          <motion.div className="modal tr-modal" {...fadeOff({ initial: { scale: 0.96, opacity: 0 }, animate: { scale: 1, opacity: 1 },
            exit: { scale: 0.96, opacity: 0 }, transition: { type: "spring", stiffness: 320, damping: 28 } })}
            onClick={(e) => e.stopPropagation()}>
            <div className="modal-body tr-body">
              <div className="tr-head">
                <h2>{title}</h2>
                <div className="tr-head-right">
                  <label className="ck big"><input type="checkbox" checked={en}
                    onChange={(e) => onChange({ transitionEnabled: e.target.checked })} /> Enable transitions</label>
                  <button className="btn accent tr-done" onClick={onClose}>Done</button>
                </div>
              </div>

              <div className={en ? "" : "dim"}>
                {/* 16:9 live preview slot */}
                <div className="tr-preview">
                  <canvas ref={canvasRef} width={1280} height={720} className="tr-prev-canvas" />
                  <span className="tr-prev-cap">{previewName ?? "hover an effect to preview"}</span>
                  <button className="tr-refresh mini" title="Try different wallpapers" disabled={!en}
                    onClick={refreshSources}><RefreshCw size={15} /></button>
                </div>

                <div className="tr-row">
                  <span className="field-label">DURATION</span>
                  {/* 0 ms = a plain cut (the backend sends no effect); 1–49 ms = the effect, that fast */}
                  <NumInput min={TRANSITION_MIN_MS} max={TRANSITION_MAX_MS} step={50} disabled={!en}
                    title="0 = a cut (no effect)"
                    value={value.transitionDurationMs}
                    onChange={(v) => onChange(rangeOn && value.transitionDurationMaxMs < v ? { transitionDurationMs: v, transitionDurationMaxMs: v } : { transitionDurationMs: v })} /><span>ms</span>
                  <button type="button" className={`tr-toggle${rangeOn ? " on" : ""}`} disabled={!en}
                    onClick={() => onChange({ transitionDurationMaxMs: rangeOn ? 0 : value.transitionDurationMs + 400 })}>
                    Random range</button>
                  {rangeOn && (<>
                    <span>to</span>
                    <NumInput min={value.transitionDurationMs} max={TRANSITION_MAX_MS} step={50} disabled={!en}
                      value={value.transitionDurationMaxMs}
                      onChange={(v) => onChange({ transitionDurationMaxMs: v })} /><span>ms</span>
                  </>)}
                </div>

                <div className="tr-row">
                  <div className="tr-search"><Search size={14} />
                    <input placeholder="Search effects…" value={q} disabled={!en} onChange={(e) => setQ(e.target.value)} /></div>
                  <span className="tr-count">{sel.size} selected</span>
                  <button className="btn ghost ico" disabled={!en || !known}
                    onClick={() => setIds(sel.size >= effects.length ? [] : effects.map((e) => e.id))}>
                    <CheckCheck size={14} />Toggle all</button>
                  <button className="btn ghost ico" disabled={!en || !known} onClick={() => setIds(effects.filter((e) => e.defaultOn).map((e) => e.id))}><Star size={14} />Default</button>
                </div>

                {/* sections: category label + text-label chips */}
                <div className="tr-list scroll">
                  {sections.map(([cat, list]) => (
                    <div key={cat} className="tr-sec">
                      <div className="tr-sec-label">{cat}</div>
                      <div className="tr-chips">
                        {list.map((e) => (
                          <button key={e.id} className={`tr-chip${sel.has(e.id) ? " on" : ""}${previewId === e.id ? " hov" : ""}`}
                            disabled={!en} onMouseEnter={() => setHovered(e.id)} onClick={() => toggle(e.id)}>
                            {e.name}</button>
                        ))}
                      </div>
                    </div>
                  ))}
                  {sections.length === 0 && (known || failed) && <div className="tr-empty">{known ? "No effects match."
                    : <>Couldn't load the effects. <button className="mini" onClick={() => setAsks((n) => n + 1)}>Retry</button></>}</div>}
                </div>
              </div>
            </div>
          </motion.div>
        </ModalBackdrop>
      )}
    </AnimatePresence>
  );
}
