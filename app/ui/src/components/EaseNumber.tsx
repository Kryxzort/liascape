import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useMotion } from "./motion";
import { softSpring } from "./flipGlide";
import { SwapText } from "./SwapText";

// COOL: a count that changes in place without popping (design.md § Motion: numbers ease). A change of a few steps is the
// number rolling: the old one leaves and the new rises in (SwapText); a bigger jump counts through the numbers between on
// the soft spring's curve and is done the first time it reaches its end (the spring's swing past it and back under it reads
// as a wrong number), the digits written into the one text node a frame, never through React. Motion off: SwapText's
// cross-fade, a jump simply shows its end.
// Never for a number the user drags or types: that one follows their hand (a plain number). `format` writes a count in
// words ("1,204"). `roll={false}`: a number that steps many times a second (a progress, a running count) never rolls: every
// change counts on from what shows towards the latest value (a step of one flips over at the curve's middle, a run of ticks
// reads as one glide); motion off it shows the new number at once. It renders one text node and writes the digits into it
// itself, so a tick re-renders this alone, never a swap. Motion turned off with a count under way: it stands at its end at
// once. Guards: probe-plbar text:count:<on|off|reduced>, probe-libops text:opCount, probe-steam text:dlLine
const COUNT_FROM = 3; // a change of at least this many steps counts through its numbers

export function EaseNumber({ value, format = String, className, roll = true }: {
  value: number; format?: (n: number) => string; className?: string; roll?: boolean;
}) {
  const motion = useMotion();
  const [counting, setCounting] = useState<number | null>(null); // the number it counts from
  const txt = useRef<HTMLSpanElement>(null);
  const cur = useRef(value), asked = useRef(value), raf = useRef(0);

  // PERF: a jump counts from this very render: one commit with the new number in SwapText would start its roll, a style and
  // a layout pass over whatever else came with the number (Browse's new page of cards), only for the count to replace it.
  // Guard: probe-filters src:first
  const [seen, setSeen] = useState(value);
  if (seen !== value) { setSeen(value); if (motion && roll && counting === null && Math.abs(value - seen) >= COUNT_FROM) setCounting(seen); }
  if (!motion && counting !== null) setCounting(null); // motion went off under a count: this render already shows its end

  useLayoutEffect(() => {
    // the one text node React rendered (written in place: a textContent write would swap it for a node React doesn't know)
    const draw = (words: string) => { const t = txt.current?.firstChild; if (t && t.nodeValue !== words) t.nodeValue = words; };
    const write = (n: number) => draw(format(Math.round(n)));
    if (!motion) { // before the unchanged-value guard: motion turned off under a running count ends it here, at its end
      cancelAnimationFrame(raf.current);
      asked.current = cur.current = value;
      if (!roll) draw(format(value)); // the digits a count left in the node: React sees no change to write when its words are the same
      return;
    }
    if (value === asked.current) return;
    const from = cur.current; asked.current = value;
    cancelAnimationFrame(raf.current);
    if (roll && counting === null && Math.abs(value - from) < COUNT_FROM) { cur.current = value; return; } // (a count under way carries on to the new end)
    if (roll) setCounting(Math.round(from));
    else write(from); // React drew the new end: what shows until the first frame is still where the count is
    const { ease, ms } = softSpring(), t0 = performance.now();
    const step = (now: number) => {
      const k = (now - t0) / ms, e = k < 1 ? ease(k) : 1;
      cur.current = e < 1 ? from + (value - from) * e : value;
      write(cur.current);
      if (e < 1) raf.current = requestAnimationFrame(step);
      else if (roll) setCounting(null);
    };
    raf.current = requestAnimationFrame(step);
  }, [value, motion]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => () => cancelAnimationFrame(raf.current), []);

  return (
    <span className={`easenum${className ? ` ${className}` : ""}`}>
      {!roll ? <span ref={txt}>{format(value)}</span>
        : counting !== null ? <span ref={txt}>{format(counting)}</span> : <SwapText value={format(value)} />}
    </span>
  );
}
