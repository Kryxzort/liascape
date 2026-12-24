import { memo, useId, useRef } from "react";
import { AlertTriangle, ChevronDown, Compass, LoaderCircle } from "lucide-react";
import { useShallow } from "zustand/react/shallow";
import { shownSources, useStore } from "../store";
import { api, type Source } from "../api/client";
import { usePresence } from "../hooks/usePresence";
import { EaseNumber } from "./EaseNumber";
import { useLinger } from "../hooks/useLinger";
import { FADE_EXIT_MS, useMotion } from "./motion";
import { sourceWarn } from "./sourceWarn";

// Browse's Sources section, at the head of its filter column (docs/decisions.md § "Merge Browse's sources into one grid that
// never moves a card you saw"): a row per source Settings switches on, in Settings' order — its tick (the grid merges every
// ticked source), its name (a click shows only it; the same click again brings the other ticks back), how many of its cards
// the grid shows (cross-fading with the spinner while its first page is on its way), and a warning while it is slow or failed (its reason in
// the tooltip; a failed one's warning asks it again). A source switched on or off in Settings joins or leaves through
// usePresence. While one of the Workshop's own views shows (a Yours row's set, a creator's or a scene's list) the grid
// shows the Workshop alone: the other rows dim with the reason and keep their ticks.
// Guard: probe-filters src:rows, src:only, src:slow, src:fail, src:join, src:wsMode, text:srcCount
export const SourcesSection = memo(function SourcesSection({ counts }: { counts: Record<number, number> }) {
  const sources = useStore(useShallow((s) => shownSources(s)));
  const collapsed = useStore((s) => s.filterCollapsed.includes("sources"));
  const toggle = useStore((s) => s.toggleFilterGroup);
  const bodyId = useId();
  const boxRef = useRef<HTMLDivElement>(null);
  const { list } = usePresence(sources, keyOfSource, boxRef, useMotion());
  return (
    <section className="wf-grp wf-sources" data-wf-group="sources" data-wf-collapsed={collapsed || undefined} role="group" aria-label="Sources">
      <div className="wf-head">
        <button type="button" className="wf-head-btn" data-wf-head="sources" aria-expanded={!collapsed} aria-controls={bodyId} onClick={() => toggle("sources")}>
          <ChevronDown size={14} className="wf-chev" />
          <span className="wf-gico" data-wf-gico="sources" aria-hidden="true"><Compass size={14} /></span>Sources
        </button>
      </div>
      {!collapsed && (
        <div className="wf-body wf-src-rows" id={bodyId} ref={boxRef}>
          {list.map((x) => <SourceRow key={x.name} x={x} count={counts[x.index] ?? 0} />)}
        </div>
      )}
    </section>
  );
});
const keyOfSource = (x: Source) => x.name;

const SourceRow = memo(function SourceRow({ x, count }: { x: Source; count: number }) {
  const ticked = useStore((s) => s.browseOn.includes(x.name));
  // dimmed while the Workshop's own view shows it alone (the reason), its tick kept
  const why = useStore((s) => (x.supportsTagFilter ? null : s.workshopMode()));
  // the stream's state, as one string (a stream object is new on every page)
  const st = useStore((s) => {
    const t = s.streams.find((y) => y.src === x.index);
    return !t ? "" : t.error ? "error" : t.slow ? "slow" : t.loading && t.page === 0 ? "first" : "ok";
  });
  const reason = useStore((s) => sourceWarn(s, x)?.why ?? null), again = useStore((s) => sourceWarn(s, x)?.retry ?? false);
  const tick = useStore((s) => s.tickSource), only = useStore((s) => s.onlySource), retry = useStore((s) => s.retrySources);
  const id = useId();
  const first = st === "first", spin = useLinger(first ? "spin" : null, FADE_EXIT_MS, useMotion());
  // API: the Workshop's row hovered or focused: Steam's anonymous session connects ahead of its page (api.steamWarm).
  // Guard: probe-steam browse:warm
  const warm = x.supportsTagFilter ? { onPointerEnter: api.steamWarm, onFocus: api.steamWarm } : null;
  const warn = reason && again ? `${reason} Click to try again.` : reason;
  return (
    <div className={`wf-srow${ticked ? " inc" : ""}`} data-key={x.name} data-wf-source={x.name} data-wf-src-state={st || undefined}
      data-wf-off={why ? "" : undefined} title={why ?? undefined} {...warm}>
      <label className="ck wf-src-ck">
        <input type="checkbox" checked={ticked} disabled={!!why} aria-labelledby={id} onChange={(e) => tick(x.name, e.target.checked)} />
      </label>
      <button type="button" className="wf-name wf-sname" id={id} disabled={!!why} onClick={() => only(x.name)}>{x.name}</button>
      {warn && (again
        ? <button type="button" className="s-warn wf-src-warn" data-wf-src-warn={st} title={warn} aria-label={warn} onClick={() => retry([x.index])}><AlertTriangle size={13} /></button>
        : <span className="s-warn wf-src-warn" data-wf-src-warn={st} title={warn} aria-label={warn}><AlertTriangle size={13} /></span>)}
      {ticked && !why && (
        <span className="wf-src-n" data-wf-src-n={first ? "loading" : undefined} aria-label={first ? "Loading" : undefined}>
          <span className="wf-src-num" aria-hidden={first || undefined}><EaseNumber value={count} /></span>
          {/* PERF: the box turns, not the svg: Chromium runs an svg's own animation on the main thread, a main frame every
              refresh, each restyling the 72 placeholders shimmering beside it. Guard: probe-layout perf:skeleton */}
          {spin.value && <span className={`side-sub-spin wf-src-spin${spin.closing ? " closing" : ""}`} aria-hidden="true"><LoaderCircle size={12} /></span>}
        </span>
      )}
    </div>
  );
});
