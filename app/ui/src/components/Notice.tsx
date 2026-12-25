import { useMemo } from "react";
import { useStore, type NoticeSlot } from "../store";
import { useLinger } from "../hooks/useLinger";
import { useMotion } from "./motion";
import { isSingle, opLabel, useShownOps } from "./libraryOps";

// how long a leaving notice stays mounted: its .2 s sink and fade (index.css .notice.out)
const OUT_MS = 220;

type Shown = { id: string; text: string; error?: boolean };

// Feedback beside the control it is about, outside the Library (whose words are the playlist bar's line, BarStatus.tsx): a
// result (store notify: "Settings are back to their defaults", Steam's sign-in error), or the library's background work that
// row started (`ops`: "Making Low previews 2 / 6"), the work first while it runs. In the control's own row (a Settings row: on its label's line), one line
// that gives way (ellipsis) before anything beside it does, so its words coming or going move nothing; it rises in and sinks
// out (motion off: a fade in place). `tab`: the tab it shows on, for a notice one tab leaves to the item's own card;
// `off`: said elsewhere here (it fades out, never gone at once). Guard: probe-libops notice:settings, notice:look
export function Notice({ slot, ops, tab, off }: { slot?: NoticeSlot; ops?: string[]; tab?: string; off?: boolean }) {
  const motion = useMotion();
  const said = useStore((s) => (slot ? s.notices[slot] : undefined));
  const note = said && !off && !(tab && said.not === tab) ? said : undefined;
  const all = useShownOps();
  const op = ops ? all.find((o) => ops.includes(o.id)) : undefined;
  const id = op ? `op:${op.id}` : note && slot ? slot : null, error = !op && !!note?.error;
  const text = op ? (isSingle(op) ? `${opLabel(op)}…` : `${opLabel(op)} ${op.done} / ${op.total}`) : note?.text ?? "";
  const now = useMemo<Shown | null>(() => (id ? { id, text, error } : null), [id, text, error]); // useLinger follows its identity
  const { value, closing } = useLinger(now, OUT_MS, motion);
  if (!value) return null;
  return (
    <span className={`notice${value.error ? " err" : ""}${closing ? " out" : ""}`} data-notice={value.id} role="status">{value.text}</span>
  );
}
