import { useLayoutEffect } from "react";
import { motion, useIsPresent, type HTMLMotionProps } from "framer-motion";
import { useFadeOff } from "./motion";

// Every dialog's backdrop: the full-window layer behind its panel, directly inside the dialog's <AnimatePresence>. From the
// moment the dialog starts closing, it and everything in it take no pointer (`data-closing`, index.css): it stays mounted
// until its panel's exit spring ends, over half a second, most of it unseen, and a click on the page would land on it. Set in the
// render that starts the exit, so no frame of the exit takes a click; opened again meanwhile, it takes them again at once.
// Guard: probe-plbar dialog:close:*, dialog:delete:*
export function ModalBackdrop(props: HTMLMotionProps<"div">) {
  const fadeOff = useFadeOff();
  const open = useIsPresent();
  useLayoutEffect(() => { if (!open) dropRepeats(); }, [open]);
  return <motion.div className="modal-backdrop" data-closing={open ? undefined : ""}
    {...fadeOff({ initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 } })} {...props} />;
}

// longer than a double-click's gap (500 ms on every desktop's default)
const REPEAT_MS = 600;
// The second press of a double-click whose first closed the dialog isn't meant for what lies behind it (a Library card plays
// on a click, its trash button deletes): its click is dropped. A press somewhere else, or a later one, starts a new count
// (detail 1) and goes through.
function dropRepeats() {
  const drop = (e: MouseEvent) => {
    if (e.detail <= 1) { done(); return; }
    e.preventDefault(); e.stopImmediatePropagation();
  };
  const done = () => { clearTimeout(timer); removeEventListener("click", drop, true); removeEventListener("dblclick", drop, true); };
  const timer = setTimeout(done, REPEAT_MS);
  addEventListener("click", drop, true); addEventListener("dblclick", drop, true);
}
