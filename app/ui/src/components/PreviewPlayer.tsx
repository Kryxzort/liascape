import { useEffect, useRef, useState } from "react";
import { useMotion } from "./motion";
import { scrollingFast } from "./fastScroll";

// A card's preview video, and the hand-over between two of them without a visible seam (components/MotionThumb.tsx): a
// clip → the wallpaper's own file on hover and back, the 10 s stand-in → the full clip, a narrower clip → a wider one. All
// of them share the video's timeline (a clip is the video from its start), so the new one starts where the old one is:
// it loads hidden under the old one, seeks a little ahead of it (LEAD: what its seek takes), starts as the old one reaches
// that moment, and shows only once a frame of its own has come out within a frame or two of the old one's time (its
// playbackRate nudged meanwhile if it drifts). Until then the old one plays on screen. Motion off: a plain swap.
// Guard: matrix clip:hoverHandoff, clip:shortToFull.

// PERF: an unmounted <video> doesn't stop loading: Chromium keeps a detached element that still has network activity
// alive, with its decoder and its HTTP connection (one of the 6 to the backend) — a few hovers and scrolls later no
// other video loads at all. Drop the source on the way out, which aborts the load at once. Guard: matrix
// appear:videoThumbs (the scrolled-away videos).
function useReleaseOnUnmount(ref: React.RefObject<HTMLVideoElement | null>) {
  useEffect(() => {
    const v = ref.current;
    return () => { if (v) { v.removeAttribute("src"); v.load(); } };
  }, [ref]);
}
function Layer({ src, shown, play, gif, vref, onError, onFrame }: { src: string; shown: boolean; play: boolean; gif?: boolean;
  vref: (v: HTMLVideoElement | null) => void; onError?: () => void; onFrame?: () => void }) {
  const ref = useRef<HTMLVideoElement>(null);
  useReleaseOnUnmount(ref);
  const set = (v: HTMLVideoElement | null) => { ref.current = v; vref(v); };
  // the incoming layer isn't `.anim` (what the page and its probes read as the card's video) and sits under the shown one
  return <video ref={set} className={shown ? "thumb anim" : "thumb"} data-gif={gif ? "" : undefined} src={src} muted loop autoPlay={play}
    playsInline preload="auto"
    style={shown ? undefined : { position: "absolute", inset: 0 }} onError={onError} onLoadedData={onFrame} />;
}

// what a seek has taken lately (s), per kind of file, starting from what was measured: a 1080p-4K wallpaper's own file
// 40-215 ms (median 86), a clip 2-8 ms
const seekCost = { real: 0.15, clip: 0.02 };
const FRAME = 1 / 30; // the clips' coarsest frame step (Low is 24 fps: a frame and a half of tolerance covers it)
// PERF: how often the hand-over looks at the two videos. A timer, not requestAnimationFrame: it reads media times and sets a
// playback rate, nothing drawn, and a rAF loop asks for a main frame on every refresh, which during the item sidebar's
// open (its picture hands over to the wallpaper's own file) made each of them a full one (measured with
// scripts/bench-live-ui.mjs sidebar). Guard: matrix clip:hoverHandoff, clip:shortToFull (the hand-over still meets)
const TICK_MS = 8;

// `paused`: hold on the frame it shows (a gif preview played as a video while the window is inactive, or under the hovered
// card's video: components/MotionThumb.tsx); unpaused it goes on from that frame. A new source waits until it plays again: a
// hand-over meets a moving video. `gif`: marks its <video> (`data-gif`) for the probes. `onShown`: a frame of it is on screen.
export function PreviewPlayer({ src, real, paused = false, gif, onError, onShown }:
  { src: string; real: boolean; paused?: boolean; gif?: boolean; onError?: () => void; onShown?: () => void }) {
  const motion = useMotion();
  const [shownSrc, setShownSrc] = useState(src);
  const [next, setNext] = useState<{ src: string; real: boolean } | null>(null);
  // the shown one has a frame on screen (else there is nothing to keep seamless)
  const [curReady, setCurReady] = useState(false);
  const cur = useRef<HTMLVideoElement | null>(null);
  const inc = useRef<HTMLVideoElement | null>(null);
  // a new source: hand over to it (or, motion off or nothing shown yet, swap at once); back to what shows: drop the hand-over
  if (paused) { if (next) setNext(null); }
  else if (src !== shownSrc && next?.src !== src) {
    if (!motion || !curReady) { setShownSrc(src); setCurReady(false); if (next) setNext(null); }
    else setNext({ src, real });
  } else if (src === shownSrc && next) setNext(null);
  // held or playing; unheld it goes on from its own frame (autoPlay only starts a fresh one). Guard: matrix appear:gifVideo
  const held = useRef(false);
  useEffect(() => {
    const v = cur.current;
    if (!v) return;
    if (paused) { held.current = true; v.pause(); }
    else if (held.current) { held.current = false; void v.play().catch(() => {}); }
  }, [paused, shownSrc]);
  const shownCb = useRef(onShown);
  useEffect(() => { shownCb.current = onShown; });
  useEffect(() => { if (curReady) shownCb.current?.(); }, [curReady, shownSrc]);

  useEffect(() => {
    if (!next) return;
    const a = cur.current, b = inc.current;
    if (!a || !b) return;
    const kind = next.real ? "real" : "clip";
    let timer = 0, target = -1, armedAt = 0, close = 0, presented = -1, tries = 0, done = false, playedAt = 0;
    const lead = () => Math.min(2, seekCost[kind] * 1.5 + 0.05);
    const promote = () => { done = true; b.playbackRate = 1; setShownSrc(next.src); setCurReady(b.readyState >= 2); setNext(null); };
    const arm = () => {
      const end = Math.min(a.duration || Infinity, b.duration || Infinity);
      const t = a.currentTime + lead();
      // the new one is shorter than where the old one is (the stand-in clip under a long file): no moment to meet at
      if (a.currentTime >= (b.duration || Infinity) - 0.1) { promote(); return; }
      // too close to the loop's end: meet after the old one wraps
      if (t > end - 0.15) { target = -1; return; }
      if (++tries > 8) { promote(); return; }
      b.pause(); target = t; armedAt = performance.now(); b.currentTime = t; close = 0; presented = -1; playedAt = 0;
    };
    const onSeeked = () => { if (armedAt) { const s = (performance.now() - armedAt) / 1000; seekCost[kind] = seekCost[kind] * 0.6 + s * 0.4; armedAt = 0; } };
    b.addEventListener("seeked", onSeeked);
    // a frame of the new one actually came out: its media time (the reveal waits for one near the old one's time)
    const watchFrames = () => {
      if (done || !b.requestVideoFrameCallback) return;
      b.requestVideoFrameCallback((_n, m) => { presented = m.mediaTime; watchFrames(); });
    };
    watchFrames();
    const tick = () => {
      if (done) return;
      timer = window.setTimeout(tick, TICK_MS);
      // a list scrolls fast: no preview starts or stops until it slows (components/fastScroll.ts), then the two meet afresh.
      // Guard: probe-layout perf:glideHold:native
      if (scrollingFast()) { target = -1; return; }
      if (b.readyState < 1) return;
      const now = a.currentTime;
      // the old one stands still (stalled, paused): nothing moves to stay in step with
      if (a.paused) { if (!b.seeking && b.readyState >= 2) promote(); return; }
      if (target < 0) { arm(); return; }
      if (b.paused) {
        if (b.seeking) return;
        // the old one ran past the meeting point while the new one sought: meet later, with more lead
        if (now > target + FRAME) { seekCost[kind] = Math.max(seekCost[kind], (now - target) + lead()); arm(); return; }
        if (now >= target - FRAME / 2 && b.readyState >= 2) { playedAt = performance.now(); void b.play().catch(() => {}); }
        return;
      }
      const drift = b.currentTime - now;
      // the old one wrapped (a stand-in loops at 10 s) or the new one fell far behind: meet again
      if (Math.abs(drift) > 0.5) { arm(); return; }
      b.playbackRate = Math.min(1.25, Math.max(0.8, 1 - drift * 2));
      // a frame of its own near the old one's time; where the browser reports none for a covered video, playing in step
      // for a while is the proof
      const framed = presented >= 0 ? Math.abs(presented - now) < FRAME * 2 : !b.requestVideoFrameCallback || performance.now() - playedAt > 400;
      close = Math.abs(drift) < FRAME * 1.5 && framed ? close + 1 : 0;
      if (close >= 2) promote();
    };
    timer = window.setTimeout(tick, TICK_MS);
    return () => { done = true; clearTimeout(timer); b.removeEventListener("seeked", onSeeked); };
  }, [next]);

  return (
    <>
      {next && <Layer key={next.src} src={next.src} shown={false} play={false} gif={gif} vref={(v) => { inc.current = v; }}
        onError={() => { setNext(null); if (!next.real) onError?.(); }} />}
      <Layer key={shownSrc} src={shownSrc} shown play={!paused} gif={gif} vref={(v) => { cur.current = v; }} onError={onError}
        onFrame={() => setCurReady(true)} />
    </>
  );
}
