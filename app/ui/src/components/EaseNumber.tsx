import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { useMotion } from "./motion";
import { softSpring } from "./flipGlide";
import { SwapText } from "./SwapText";

// COOL: a count that changes in place without popping (design.md § Motion: numbers ease). A change of a few steps is the
// number rolling: the old one leaves and the new rises in (SwapText); a bigger jump counts through the numbers between on
// the soft spring's curve (held at the target, never past it: a count that overshoots reads wrong), the digits written
// into the one text node a frame, never through React. Motion off: SwapText's cross-fade, a jump simply shows its end.
// Never for a number the user drags or types: that one follows their hand (a plain number). `format` writes a count in
// words ("1,204"). `roll={false}`: a number that steps many times a second (a progress, a running count) never rolls: every
// change counts on from what shows towards the latest value (a step of one flips over at the curve's middle, a run of ticks
// reads as one glide); motion off it shows the new number at once. It renders one text node and writes the digits into it
// itself, so a tick re-renders this alone, never a swap. Guards: probe-plbar text:count:<on|off|reduced>, probe-libops
// text:opCount, probe-steam text:dlLine
const COUNT_FROM = 3; // a change of at least this many steps counts through its numbers

export function EaseNumber({ value, format = String, className, roll = true }: {
  value: number; format?: (n: number) => string; className?: string; roll?: boolean;
}) {
  const motion = useMotion();
  const [counting, setCounting] = useState<number | null>(null); // the number it counts from
  const txt = useRef<HTMLSpanElement>(null);
  const cur = useRef(value), asked = useRef(value), raf = useRef(0);

  useLayoutEffect(() => {
    if (value === asked.current) return;
    const from = cur.current; asked.current = value;
    cancelAnimationFrame(raf.current);
    // the one text node React rendered (written in place: a textContent write would swap it for a node React doesn't know)
    const write = (n: number) => { const t = txt.current?.firstChild; if (t) t.nodeValue = format(Math.round(n)); };
    if (!roll && !motion) { cur.current = value; return; }
    if (roll && (!motion || (counting === null && Math.abs(value - from) < COUNT_FROM))) { cur.current = value; setCounting(null); return; } // (a count under way carries on to the new end)
    if (roll) setCounting(Math.round(from));
    else write(from); // React drew the new end: what shows until the first frame is still where the count is
    const { ease, ms } = softSpring(), t0 = performance.now();
    const step = (now: number) => {
      const k = Math.min(1, (now - t0) / ms);
      cur.current = from + (value - from) * Math.min(1, ease(k));
      write(cur.current);
      if (k < 1) raf.current = requestAnimationFrame(step);
      else { cur.current = value; if (roll) setCounting(null); }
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
