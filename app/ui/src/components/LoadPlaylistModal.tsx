import { useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { Check, Pencil, Trash2, X } from "lucide-react";
import { ApiError } from "../api/client";
import { usePresence } from "../hooks/usePresence";
import { playlistRowKey, useStore } from "../store";
import { FADE, useFadeOff, useMotion } from "./motion";
import { ModalBackdrop } from "./ModalBackdrop";
import { FolderFlap } from "./icons";
import { magnetRef } from "./magnet";

type Row = { key: string; name: string };
const keyOfRow = (r: Row) => r.key;

// Load Playlist modal — pick a saved playlist; Load stays disabled until a selection; "No saved playlists" empty state.
// Each row renames in place (the pencil; Enter or the check saves, Escape or the × leaves it) and deletes into the trash (the top
// bar's Undo brings it back). A deleted row fades as the others close the gap, a renamed one glides to its place in the
// alphabet: it keeps its key (the store's `playlistRows`). A refused rename says why beside the heading and stays open.
// Guard: probe-plbar dialog:*, matrix plDelete, plRename
export function LoadPlaylistModal({
  open, names, onLoad, onDelete, onRename, onClose,
}: { open: boolean; names: string[]; onLoad: (name: string) => void; onDelete: (name: string) => Promise<void>;
  onRename: (name: string, newName: string) => Promise<void>; onClose: () => void }) {
  const fadeOff = useFadeOff(); // motion off: the zoom / rise below becomes a fade in place
  const motionOn = useMotion();
  const rowKeys = useStore((s) => s.playlistRows);
  const rows = useMemo(() => names.map((name): Row => ({ name, key: playlistRowKey(rowKeys, name) })), [names, rowKeys]);
  const box = useRef<HTMLDivElement>(null);
  const { list, leaving } = usePresence(rows, keyOfRow, box, motionOn, "self");
  const [sel, setSel] = useState<string | null>(null); // a row's key: a rename keeps it picked
  const [edit, setEdit] = useState<{ key: string; text: string; error: string | null } | null>(null);
  const [error, setError] = useState<string | null>(null); // a delete's
  const [room, setRoom] = useState(0); // the rows it opened with: the list keeps their height
  const busy = useRef(false);
  // each opening starts with nothing picked or edited (reset during render on the change — no frame shows the old pick)
  const [wasOpen, setWasOpen] = useState(open);
  if (open !== wasOpen) { setWasOpen(open); if (open) { setSel(null); setEdit(null); setError(null); setRoom(names.length); } }
  const picked = rows.find((r) => r.key === sel);
  const load = (name: string) => { onLoad(name); onClose(); };
  const why = (e: unknown) => (e instanceof ApiError && e.status === 409 ? "Another playlist has that name." : e instanceof Error ? e.message : String(e));

  const once = async (act: () => Promise<void>, failed: (why: string) => void) => {
    if (busy.current) return; // one at a time: a second press while the first is out would name a playlist that's gone
    busy.current = true;
    try { await act(); } catch (e) { failed(why(e)); } finally { busy.current = false; }
  };
  const startEdit = (r: Row) => { setError(null); setEdit({ key: r.key, text: r.name, error: null }); };
  // the keyboard goes back to the row an edit came from, and to a deleted one's neighbour: never to the page behind the dialog
  // (one typing another row's name meanwhile keeps it)
  const focusRow = (key: string) => {
    const typing = document.activeElement?.closest(".pl-rename")?.closest<HTMLElement>("[data-key]");
    if (typing && typing.dataset.key !== key) return;
    box.current?.querySelector<HTMLElement>(`[data-key="${CSS.escape(key)}"] .pl-name`)?.focus({ preventScroll: true });
  };
  const endEdit = (key: string) => { setEdit((e) => (e?.key === key ? null : e)); focusRow(key); };
  const rename = (r: Row) => {
    const text = edit?.text.trim() ?? "";
    if (!text) return;
    if (text === r.name) { endEdit(r.key); return; }
    void once(async () => { await onRename(r.name, text); endEdit(r.key); },
      (error) => setEdit((e) => (e?.key === r.key ? { ...e, error } : e)));
  };
  const remove = (r: Row) => {
    setError(null);
    const i = rows.indexOf(r), next = (rows[i + 1] ?? rows[i - 1])?.key;
    void once(async () => { await onDelete(r.name); if (next !== undefined) focusRow(next); }, setError);
  };
  const onEditKey = (e: KeyboardEvent, r: Row) => {
    if (e.key === "Enter") { e.preventDefault(); rename(r); }
    // Escape leaves the edit only: the page's own (a selection, the sidebar) isn't its
    else if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); endEdit(r.key); }
  };
  const note = edit?.error ?? error;
  return (
    <AnimatePresence>
      {open && (
        <ModalBackdrop onClick={onClose}>
          <motion.div className="modal pl-modal" {...fadeOff({ initial: { scale: 0.96, opacity: 0 }, animate: { scale: 1, opacity: 1 },
            exit: { scale: 0.96, opacity: 0 }, transition: { type: "spring", stiffness: 320, damping: 28 } })}
            onClick={(e) => e.stopPropagation()}>
            <div className="modal-body">
              <h2>Load Playlist</h2>
              <div className="field-label with-note">PLAYLIST
                <AnimatePresence>
                  {note && <motion.span key={note} className="pl-note" role="alert" title={note} {...FADE}>{note}</motion.span>}
                </AnimatePresence>
              </div>
              <div className={`pl-names manage${Math.max(room, names.length) > 6 ? " scrolls" : ""}`} ref={box} style={{ "--rows": Math.max(room, names.length) } as CSSProperties}>
                {list.length === 0
                  ? <motion.p className="muted" data-empty="saved-playlists" {...FADE}>No saved playlists yet. Save keeps the bar's list under a name, to load here later.</motion.p>
                  : list.map((r) => {
                    const editing = edit?.key === r.key && !leaving(r.key);
                    return (
                      <div key={r.key} className="pl-row" data-key={r.key} data-name={r.name}>
                        <button className={`pl-name${r.key === sel ? " sel" : ""}`} tabIndex={editing ? -1 : undefined}
                          onClick={() => setSel(r.key)} onDoubleClick={() => load(r.name)}>{r.name}</button>
                        <AnimatePresence>
                          {editing && (
                            <motion.span className="pl-rename" {...FADE}>
                              <input className="text" autoFocus aria-label={`New name for ${r.name}`} aria-invalid={!!edit.error} value={edit.text}
                                onFocus={(e) => e.target.select()} onKeyDown={(e) => onEditKey(e, r)}
                                onChange={(e) => setEdit({ key: r.key, text: e.target.value, error: null })} />
                            </motion.span>
                          )}
                        </AnimatePresence>
                        <span className="pl-acts">
                          <AnimatePresence initial={false}>
                            {editing
                              ? <motion.span key="edit" {...FADE}>
                                <button className="mini ico" aria-label="Save the name" disabled={!edit.text.trim()} onClick={() => rename(r)}><Check size={16} /></button>
                                <button className="mini ico" aria-label="Keep the old name" onClick={() => endEdit(r.key)}><X size={16} /></button>
                              </motion.span>
                              : <motion.span key="row" {...FADE}>
                                <button className="mini ico" aria-label={`Rename ${r.name}`} onClick={() => startEdit(r)}><Pencil size={14} /></button>
                                <button className="mini ico pl-del" aria-label={`Delete ${r.name}`} onClick={() => remove(r)}><Trash2 size={14} /></button>
                              </motion.span>}
                          </AnimatePresence>
                        </span>
                      </div>
                    );
                  })}
              </div>
              <div className="modal-actions">
                <button className="btn ghost" onClick={onClose}>Cancel</button>
                <button className="btn accent ico" ref={magnetRef} disabled={!picked} onClick={() => picked && load(picked.name)}><FolderFlap size={15} /> Load</button>
              </div>
            </div>
          </motion.div>
        </ModalBackdrop>
      )}
    </AnimatePresence>
  );
}
