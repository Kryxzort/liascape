import { useEffect, useMemo, useRef, useState, type CSSProperties } from "react";
import { createPortal } from "react-dom";
import { AnimatePresence, motion } from "framer-motion";
import { Film, Layers, ListVideo, Undo2 } from "lucide-react";
import { still } from "../api/client";
import { usePresence } from "../hooks/usePresence";
import { useStore } from "../store";
import { FADE, useFadeOff, useMotion } from "./motion";
import { ModalBackdrop } from "./ModalBackdrop";
import { magnetRef } from "./magnet";
import { fmtSize } from "./sideFormat";
import { countOf, itemKey, plural, trashCount, type TrashEntry } from "./trashEntries";

// The library's trash (Settings → Housekeeping → Deleted wallpapers and playlists): everything deleted, newest first: a wallpaper
// with its picture, its size and when it went, a saved playlist with its own mark, the word and how many wallpapers it holds; the
// ticked ones come back as an Undo of their delete brings them. Undo knows only this run's deletes: this list is read from the
// disk. One that can't come back now (its name is taken, it was downloaded again, or its file can't be read)
// has no tick and says why. Nothing here deletes for good: when the trash is emptied is still open (docs/TODO.md).
// A restored row leaves as the others close the gap; the last one leaves the empty list's words. Escape, Close or a click
// outside closes it. Guard: probe-hidden trash:*
const keyOf = (i: TrashEntry) => i.key;
const whyId = (key: string) => `trash-why-${encodeURIComponent(key)}`; // a title's spaces would make it several ids
const when = (iso: string) => new Date(iso).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });

export function TrashDialog({ open, items, reread, onClose }: { open: boolean; items: TrashEntry[]; reread: () => Promise<void>; onClose: () => void }) {
  const fadeOff = useFadeOff();
  const motionOn = useMotion();
  const restoreTrashed = useStore((s) => s.restoreTrashed);
  const box = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  const { list, leaving } = usePresence(items, keyOf, box, motionOn, "self");
  const [ticked, setTicked] = useState<ReadonlySet<string>>(new Set());
  const [why, setWhy] = useState<Record<string, string>>({}); // a refused restore's reason, on its row
  const [note, setNote] = useState<{ text: string; error: boolean } | null>(null);
  const [busy, setBusy] = useState(false);
  const [room, setRoom] = useState(0); // the rows it opened with: the list keeps their height
  // each opening starts clean (reset during render on the change: no frame shows the last one's ticks)
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) { setWasOpen(open); if (open) { setTicked(new Set()); setWhy({}); setNote(null); setRoom(items.length); } }

  const free = useMemo(() => items.filter((i) => !i.blocked), [items]);
  const picked = free.filter((i) => ticked.has(keyOf(i)));
  const bytes = items.reduce((n, i) => n + (i.kind === "wallpaper" ? i.diskBytes : 0), 0);
  const holdsWallpapers = items.some((i) => i.kind === "wallpaper");
  const tick = (key: string, on: boolean) => setTicked((t) => { const n = new Set(t); if (on) n.add(key); else n.delete(key); return n; });
  const restore = async () => {
    if (busy || !picked.length) return; // one at a time: a double click asks once
    setBusy(true); setNote(null);
    try {
      const r = await restoreTrashed(picked.flatMap((i) => i.kind === "wallpaper" ? [{ batch: i.batch, source: i.source, key: i.folder }] : []),
        picked.flatMap((i) => i.kind === "playlist" ? [i.batch] : []));
      const kept = r.failed.filter((f) => !f.gone), keptLists = r.failedPlaylists.filter((f) => !f.gone);
      const waits = r.restored.filter((x) => x.waits).length, lists = r.restoredPlaylists.length, came = r.restored.length + lists;
      setWhy(Object.fromEntries([...kept.map((f) => [itemKey(f), f.reason]), ...keptLists.map((f) => [f.batch, f.reason])]));
      setTicked(new Set());
      const back = came > 1 ? `${countOf(r.restored.length, lists)} are back${lists ? "" : " in your library"}`
        : lists ? `The playlist "${r.restoredPlaylists[0].name}" is back` : `${r.restored[0]?.title} is back in your library`;
      setNote(kept.length + keptLists.length ? { text: `${came ? `${back}. ` : ""}${countOf(kept.length, keptLists.length)} stayed here`, error: true }
        : came ? { text: !waits ? back : lists ? `${back}. Steam still has to download ${plural(waits, "wallpaper")} again` : `${back}, once Steam has downloaded ${waits === 1 ? "it" : "them"} again`, error: false } : null);
    } catch (e) {
      setNote({ text: `Couldn't restore: ${e instanceof Error ? e.message : String(e)}`, error: true });
    }
    await reread();
    setBusy(false);
    // the ticked box went with its row: the keyboard stays in the dialog, never on the page behind it
    if (panel.current && !panel.current.contains(document.activeElement)) panel.current.focus({ preventScroll: true });
  };

  useEffect(() => {
    if (!open) return;
    const back = document.activeElement as HTMLElement | null;
    panel.current?.focus({ preventScroll: true });
    const onKey = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); onClose(); } };
    addEventListener("keydown", onKey, true);
    return () => { removeEventListener("keydown", onKey, true); back?.focus({ preventScroll: true }); };
  }, [open, onClose]);

  return createPortal(
    <AnimatePresence>
      {open && (
        <ModalBackdrop onClick={onClose}>
          <motion.div className="modal trash-modal" role="dialog" aria-label="Deleted wallpapers and playlists" data-trash-dialog tabIndex={-1} ref={panel}
            {...fadeOff({ initial: { scale: 0.96, opacity: 0 }, animate: { scale: 1, opacity: 1 },
              exit: { scale: 0.96, opacity: 0 }, transition: { type: "spring", stiffness: 320, damping: 28 } })}
            onClick={(e) => e.stopPropagation()}>
            <h2>Deleted wallpapers and playlists</h2>
            <label className={`ck trash-all${free.length ? "" : " off"}`}>
              <input type="checkbox" data-trash-all checked={free.length > 0 && picked.length === free.length} disabled={!free.length || busy}
                onChange={(e) => setTicked(new Set(e.target.checked ? free.map(keyOf) : []))} />
              <span>Select all</span>
              <span className="trash-sum" data-trash-sum>{items.length ? `${trashCount(items)}${holdsWallpapers ? `, ${bytes > 0 ? fmtSize(bytes) : "no space"}` : ""}` : ""}</span>
            </label>
            <div className="trash-list" ref={box} style={{ "--rows": Math.max(room, 1) } as CSSProperties}>
              {list.length === 0
                ? <motion.p className="muted" data-empty="trash" {...FADE}>Nothing here. A wallpaper or saved playlist you delete can be brought back from here, also after a restart.</motion.p>
                : list.map((i) => {
                  const key = keyOf(i), gone = leaving(key), reason = i.blocked ?? why[key];
                  const wall = i.kind === "wallpaper" ? i : null, about = reason ?? wall?.note;
                  const pic = wall && (wall.thumbnailPath ?? wall.animatedThumbnailPath);
                  return (
                    <label key={key} className={`ck trash-row${i.blocked ? " off" : ""}`} data-key={key} data-kind={i.kind} data-title={i.title} data-blocked={i.blocked ? "" : undefined}>
                      <input type="checkbox" checked={!i.blocked && ticked.has(key)} disabled={!!i.blocked || gone || busy} onChange={(e) => tick(key, e.target.checked)}
                        aria-label={wall ? i.title : `Playlist ${i.title}`} aria-describedby={about ? whyId(key) : undefined} />
                      <span className="trash-pic" aria-hidden="true">
                        {!wall ? <ListVideo size={20} /> : wall.isScene ? <Layers size={18} /> : <Film size={18} />}
                        {pic && <img src={still(pic, 160, wall.filesVersion)} alt="" loading="lazy" decoding="async" onError={(e) => { e.currentTarget.hidden = true; }} />}
                      </span>
                      <span className="trash-text">
                        <span className="trash-title" title={i.title}>{i.title}</span>
                        <span className="trash-meta">{i.kind === "playlist" ? <><b>Playlist</b>{i.count || !i.blocked ? ` · ${plural(i.count, "wallpaper")}` : ""} · {when(i.deletedAt)}</>
                          : <>{when(i.deletedAt)} · {i.link ? "only a link" : fmtSize(i.diskBytes)}</>}</span>
                        {about && <span id={whyId(key)} className={`trash-why${reason ? " refused" : ""}`} data-trash-why>{about}</span>}
                      </span>
                    </label>
                  );
                })}
            </div>
            <div className="modal-actions">
              <span className="trash-note" role="status">
                <AnimatePresence mode="popLayout" initial={false}>
                  {note && <motion.span key={note.text} className={note.error ? "refused" : undefined} data-trash-note {...FADE}>{note.text}</motion.span>}
                </AnimatePresence>
              </span>
              <button className="btn ghost" data-trash-close onClick={onClose}>Close</button>
              <button className="btn accent ico" ref={magnetRef} data-trash-restore disabled={!picked.length || busy} onClick={() => void restore()}>
                <Undo2 size={15} /> {picked.length > 1 ? `Restore ${picked.length}` : "Restore"}</button>
            </div>
          </motion.div>
        </ModalBackdrop>
      )}
    </AnimatePresence>, document.body);
}
