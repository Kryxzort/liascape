import { useEffect, useLayoutEffect, useRef } from "react";
import { motion, useIsPresent, type HTMLMotionProps } from "framer-motion";
import { dropRepeats } from "./dropRepeats";
import { useFadeOff } from "./motion";
import { topDialog } from "../hooks/gridKeys";

// Every dialog's backdrop: the full-window layer behind its panel, directly inside the dialog's <AnimatePresence>. From the
// moment the dialog starts closing, it and everything in it take no pointer (`data-closing`, index.css): it stays mounted
// until its panel's exit spring ends, over half a second, most of it unseen, and a click on the page would land on it. Set in the
// render that starts the exit, so no frame of the exit takes a click; opened again meanwhile, it takes them again at once.
// Escape does what a click outside the panel does, for the dialog on top alone (an open dropdown takes it first, and a dialog a
// click outside doesn't close has its own); wherever the focus is, as most dialogs open with it still on the page behind.
// Guard: probe-plbar dialog:close:*, dialog:delete:*, dialog:escape
export function ModalBackdrop(props: HTMLMotionProps<"div">) {
  const fadeOff = useFadeOff();
  const open = useIsPresent();
  const root = useRef<HTMLDivElement>(null);
  const closes = !!props.onClick;
  useEffect(() => {
    if (!open || !closes) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented || document.querySelector(".sel-pop")) return;
      if (topDialog() !== root.current) return;
      e.preventDefault(); root.current?.click();
    };
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [open, closes]);
  useLayoutEffect(() => { if (!open) dropRepeats(); }, [open]);
  return <motion.div ref={root} className="modal-backdrop" data-closing={open ? undefined : ""}
    {...fadeOff({ initial: { opacity: 0 }, animate: { opacity: 1 }, exit: { opacity: 0 } })} {...props} />;
}
