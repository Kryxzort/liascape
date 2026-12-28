import type { ReactNode } from "react";
import { RotateCcw } from "lucide-react";
import { rangeFill } from "./sidePreview";

// A setting with a global value and one of its own: the item sidebar's Playback rows (a wallpaper's own volume and speed,
// ItemSide.tsx) and the screen settings popover's (a screen's own, ScreenPopover.tsx). The name, tagged "global" while the
// value is that one, the value under it, the control, and Global to go back to it while it is its own. `reason`: it can't be
// set here now, and why (the row's tooltip). `extra` sits at the control's end (a mute chip). Guard: probe-screens
// screens:pop:look (both places' rows line up the same)
type Own = { own: boolean; onReset: () => void; reason?: string; from?: keyof typeof FROM };
// whose value it is while it has none of its own: on a wallpaper set per screen (itemPlace.ts) not only the global one
const FROM = { global: { tag: "global", back: "Global" }, wallpaper: { tag: "wallpaper's", back: "Wallpaper's" }, screen: { tag: "screen's", back: "Screen's" } };

export function GlobalRow({ name, row, value, own, onReset, reason, from = "global", title, off, extra, children }: Own & {
  name: string; row: string; value?: string; title?: string; extra?: ReactNode; children: ReactNode;
  off?: boolean; // its control rests while the `extra` beside it stays live (muted: the chip is the way back)
}) {
  return (
    <div className={`srow${reason || off ? " disabled" : ""}${off && !reason ? " live-chip" : ""}`} data-side-row={row} title={reason ?? title}>
      <div className="slabel"><span className="slabel-row">{name}{!own && <span className="side-global">{FROM[from].tag}</span>}</span>{value !== undefined && <span className="side-val">{value}</span>}</div>
      <div className="sctl">{children}
        {own && !reason && <button className="mini ico" onClick={onReset}><RotateCcw size={13} /> {FROM[from].back}</button>}{extra}</div>
    </div>
  );
}

type Slider = Own & { value: number; onChange: (v: number) => void };

// `silent`: why nothing of it is heard whatever its volume, said beside the value
export function VolumeRow({ value, onChange, silent, ...row }: Slider & { silent?: string; off?: boolean; extra?: ReactNode }) {
  return (
    <GlobalRow name="Volume" row="volume" value={`${value}${silent ? ", silent" : ""}`} title={silent} {...row}>
      <input type="range" aria-label="Volume" min={0} max={100} value={value} disabled={!!row.reason || row.off} style={rangeFill(value, 0, 100)} onChange={(e) => onChange(+e.target.value)} />
    </GlobalRow>
  );
}

export function SpeedRow({ value, onChange, ...row }: Slider) {
  return (
    <GlobalRow name="Speed" row="speed" value={`${value}×`} {...row}>
      <input type="range" aria-label="Speed" min={0.1} max={4} step={0.1} value={value} disabled={!!row.reason} style={rangeFill(value, 0.1, 4)} onChange={(e) => onChange(+e.target.value)} />
    </GlobalRow>
  );
}
