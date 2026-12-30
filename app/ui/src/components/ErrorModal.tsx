import { useEffect, useRef } from "react";
import { AnimatePresence, motion } from "framer-motion";
import { shortcutsBlocked } from "../hooks/rangeDrag";
import { topDialog } from "../hooks/gridKeys";
import { useFadeOff, useMotion } from "./motion";
import { ModalBackdrop } from "./ModalBackdrop";
import { useStore } from "../store";
import { closeImportFailures, useImportFailures } from "../store/importFailures";
import type { ImportFailure } from "../api/client";

// Dedicated error modal (download failures etc.): the store's error, and the imports that didn't end in the library, as one
// message however many they are (store/importFailures.ts). One that comes while it is up joins it: the modal grows (motion
// off: at once) and the new line fades in. OK takes the focus: left on the button whose action failed, Enter would press that
// again. It may come while something is being typed: then the panel takes it, so no Enter or Space meant for the field
// dismisses the error unread. What had the focus has it back after. Under
// another dialog it takes none: a key would answer what nobody can see. Guard: probe-hidden error:keys, error:behind
export function ErrorModal() {
  const fadeOff = useFadeOff(); // motion off: the zoom / rise below becomes a fade in place
  const motionOn = useMotion();
  const error = useStore((s) => s.error);
  const failures = useImportFailures((s) => s.failures);
  const dismissError = useStore((s) => s.dismissError);
  const dismiss = () => { dismissError(); closeImportFailures(); };
  const up = !!error || failures.length > 0;
  const panel = useRef<HTMLDivElement>(null), ok = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (!up || !topDialog()?.contains(panel.current)) return;
    const was = document.activeElement as HTMLElement | null;
    (shortcutsBlocked() ? panel : ok).current?.focus({ preventScroll: true });
    return () => was?.focus({ preventScroll: true });
  }, [up]);
  return (
    <AnimatePresence>
      {up && (
        <ModalBackdrop onClick={dismiss}>
          <motion.div ref={panel} tabIndex={-1} role="alertdialog" aria-label="Something went wrong" className="modal err-modal" layout={motionOn} {...fadeOff({ initial: { scale: 0.95, y: 10, opacity: 0 }, animate: { scale: 1, y: 0, opacity: 1 },
            exit: { scale: 0.95, opacity: 0 }, transition: { type: "spring", stiffness: 320, damping: 26, layout: { type: "spring", stiffness: 320, damping: 30 } } })}
            onClick={(e) => e.stopPropagation()}>
            <motion.div layout={motionOn ? "position" : false}>
              <h2>Something went wrong</h2>
              {error && <p className="err-text">{error}</p>}
              {failures.length > 0 && <FailedImports failures={failures} />}
              <div className="modal-actions"><button ref={ok} className="btn accent" onClick={dismiss}>OK</button></div>
            </motion.div>
          </motion.div>
        </ModalBackdrop>
      )}
    </AnimatePresence>
  );
}

// How many, then each by its file's name with why under it; the list scrolls in itself, so OK stays in reach under any number.
// Guard: probe-import import:failed:*
function FailedImports({ failures }: { failures: ImportFailure[] }) {
  const fadeOff = useFadeOff();
  return (
    <>
      <p className="err-imp-head" data-import-failures={failures.length}>
        {failures.length === 1 ? "1 wallpaper couldn't be imported:" : `${failures.length} wallpapers couldn't be imported:`}</p>
      <ul className="err-imp-list">
        <AnimatePresence initial={false}>
          {failures.map((f) => (
            <motion.li key={f.path} title={f.path} data-import-failure={f.path}
              {...fadeOff({ initial: { opacity: 0, y: 4 }, animate: { opacity: 1, y: 0 }, exit: { opacity: 0 }, transition: { duration: 0.16 } })}>
              <span className="err-imp-name">{f.name}</span>
              <span className="err-imp-why">{f.reason}</span>
            </motion.li>
          ))}
        </AnimatePresence>
      </ul>
    </>
  );
}
