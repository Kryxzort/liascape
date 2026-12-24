// longer than a double-click's gap (500 ms on every desktop's default)
const REPEAT_MS = 600;
// The second press of a double-click whose first closed the dialog isn't meant for what lies behind it (a Library card plays
// on a click, its trash button deletes): its click is dropped. A press somewhere else, or a later one, starts a new count
// (detail 1) and goes through.
export function dropRepeats() {
  const drop = (e: MouseEvent) => {
    if (e.detail <= 1) { done(); return; }
    e.preventDefault(); e.stopImmediatePropagation();
  };
  const done = () => { clearTimeout(timer); removeEventListener("click", drop, true); removeEventListener("dblclick", drop, true); };
  const timer = setTimeout(done, REPEAT_MS);
  addEventListener("click", drop, true); addEventListener("dblclick", drop, true);
}
