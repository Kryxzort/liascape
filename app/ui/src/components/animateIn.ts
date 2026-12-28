// Element.animate for a block that may leave the page while it still moves (a sidebar row whose lookup fails mid-cascade):
// its animation is cancelled in the task that removes it, before the next frame.
// PERF: a script animation on an element out of the document keeps running, can't run on the compositor, and asks for a
// main frame (a whole-page Layerize) on every refresh until its end. The page is watched only while one of these runs.
// Guard: probe-sidebar side:open:rowLeaves
const running = new Map<Animation, Element>();
let watch: MutationObserver | null = null, timer = 0, until = 0;

function sweep() {
  for (const [a, el] of running) {
    if (a.playState === "finished" || a.playState === "idle") running.delete(a);
    else if (!el.isConnected) { running.delete(a); a.cancel(); }
  }
  if (!running.size) { watch?.disconnect(); watch = null; }
}
// one timer for them all, past the longest one's end: an event listener each would wake the page at every end
function check() {
  timer = 0;
  sweep();
  if (running.size) timer = window.setTimeout(check, Math.max(250, until - performance.now()));
}

export function animateIn(el: Element, keyframes: Keyframe[], timing: KeyframeAnimationOptions): Animation {
  const a = el.animate(keyframes, timing);
  running.set(a, el);
  until = Math.max(until, performance.now() + (Number(timing.duration) || 0) + 100);
  // an element React only moves is back in the document by the time this is told (a microtask)
  if (!watch) {
    watch = new MutationObserver((rs) => { if (rs.some((r) => r.removedNodes.length)) sweep(); });
    watch.observe(document.body, { childList: true, subtree: true });
  }
  if (!timer) timer = window.setTimeout(check, until - performance.now());
  return a;
}
