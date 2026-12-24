import { useMemo } from "react";
import { RotateCw } from "lucide-react";
import { useStore } from "../store";
import { useLinger } from "../hooks/useLinger";
import { useMotion } from "./motion";

// how long a leaving line stays mounted: its .2 s fade (index.css .grid-msg.out)
const OUT_MS = 220;

// Why Browse's list couldn't be read (the store's "browse:grid" notice), in the grid: a search or a source that failed says
// it where the cards would be (`empty`); a next page (or a Refresh of the shown list) on a strip that keeps to the bottom of
// the view until the end of the cards scrolls up to it, the placeholders gone meanwhile. "Try again" asks the same again.
// A Workshop list says its own (WorkshopSocial.tsx WsListNote), Steam's cooldown its own. Guard: probe-libops
// notice:browseGrid, notice:browseMore
export function GridMsg({ empty }: { empty: boolean }) {
  const motion = useMotion();
  const text = useStore((s) => s.notices["browse:grid"]?.text ?? null);
  const now = useMemo(() => (text == null ? null : { text, alone: empty }), [text, empty]);
  const { value, closing } = useLinger(now, OUT_MS, motion);
  if (!value) return null;
  return (
    <div className={`grid-msg${value.alone ? " alone" : ""}${closing ? " out" : ""}`} data-grid-msg={value.alone ? "alone" : "end"} role="status" inert={closing}>
      <span>{value.text}</span>
      <button className="btn ghost ico" data-retry onClick={() => useStore.getState().retryBrowse()}><RotateCw size={14} />Try again</button>
    </div>
  );
}
