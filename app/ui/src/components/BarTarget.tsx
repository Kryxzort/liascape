import { useLayoutEffect, useMemo, useRef } from "react";
import { usedScreens, useStore } from "../store";
import { useLinger } from "../hooks/useLinger";
import { softSpringCss } from "./flipGlide";
import { useMotion } from "./motion";

// how long the chip takes to fade out (index.css .pl-target.out: .2 s)
const OUT_MS = 220;
const GAP = 10; // the head's gap (index.css .playlist-bar-head)
// a name longer than this may be cut by the chip's width: its tooltip has it whole
const LONG = 14;

// Whose list the playlist bar shows, beside its PLAYLIST label (multi-monitor): "All screens" or a screen's name (store
// `barOf`; a screen following All shows All's, and the tooltip says so). With one screen in use there is none. Every name sits
// in one grid cell (.xfade), so the widest sets the width and a switch rolls the name over in place, moving nothing beside it.
// When a second screen comes or the last one but one goes, the controls after it glide over to their new places.
// Guard: probe-screens screens:bar:follows, screens:bar:look
export function BarTarget() {
  const screens = useStore((s) => s.screens);
  const barOf = useStore((s) => s.barOf);
  const selected = useStore((s) => s.selected);
  const motion = useMotion();
  const names = useMemo(() => {
    const used = usedScreens(screens);
    return used.length > 1 ? [{ id: "all", name: "All screens" }, ...used.map((x) => ({ id: x.id, name: x.name }))] : null;
  }, [screens]);
  const { value: shown, closing } = useLinger(names, OUT_MS, motion);

  const at = useRef<HTMLSpanElement>(null), room = useRef({ here: false, known: false, closing: false, w: 0 });
  const here = !!shown, known = !!screens;
  useLayoutEffect(() => {
    const slot = at.current, was = room.current;
    // PERF: measured only when the chip comes or goes while the bar shows, never as the page opens; the kept page's effects run
    // again each time its tab is shown, with nothing changed. Guard: probe-layout perf:tabs
    if (was.here === here && was.known === known && was.closing === closing) return;
    const wide = here && slot && was.known ? slot.getBoundingClientRect().width : 0, w = wide && wide + GAP;
    room.current = { here, known, closing, w };
    if (closing) return; // the room it leaves once it is gone
    if (!slot || !was.known || !motion || Math.abs(w - was.w) < 0.5) return;
    const { e, ms } = softSpringCss();
    for (let n = slot.nextElementSibling; n && !n.classList.contains("pl-tip-slot"); n = n.nextElementSibling)
      n.animate([{ translate: `${was.w - w}px 0` }, { translate: "0px 0" }], { duration: ms, easing: e });
  }, [here, known, closing]); // eslint-disable-line

  const on = shown?.find((x) => x.id === barOf) ?? shown?.[0];
  const follower = barOf === "all" && selected !== "all" ? shown?.find((x) => x.id === selected) : undefined;
  return (
    <span className="pl-target-slot" ref={at}>
      {shown && on && (
        <span className={`pl-target${closing ? " out" : ""}`} data-bar-of={on.id} data-own={on.id !== "all" || undefined}
          title={follower ? `${follower.name} follows All` : on.name.length > LONG ? on.name : undefined}>
          <span className="xfade">
            {shown.map((x) => <span key={x.id} data-name-of={x.id} data-off={x.id === on.id ? undefined : ""} aria-hidden={x.id !== on.id}><span className="pl-target-name">{x.name}</span></span>)}
          </span>
        </span>
      )}
    </span>
  );
}
