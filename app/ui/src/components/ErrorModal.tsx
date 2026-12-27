import { AnimatePresence, motion } from "framer-motion";
import { useFadeOff, useMotion } from "./motion";
import { ModalBackdrop } from "./ModalBackdrop";
import { useStore } from "../store";
import { closeImportFailures, useImportFailures } from "../store/importFailures";
import type { ImportFailure } from "../api/client";

// Dedicated error modal (download failures etc.): the store's error, and the imports that didn't end in the library, as one
// message however many they are (store/importFailures.ts). One that comes while it is up joins it: the modal grows (motion
// off: at once) and the new line fades in.
export function ErrorModal() {
  const fadeOff = useFadeOff(); // motion off: the zoom / rise below becomes a fade in place
  const motionOn = useMotion();
  const error = useStore((s) => s.error);
  const failures = useImportFailures((s) => s.failures);
  const dismissError = useStore((s) => s.dismissError);
  const dismiss = () => { dismissError(); closeImportFailures(); };
  return (
    <AnimatePresence>
      {(error || failures.length > 0) && (
        <ModalBackdrop onClick={dismiss}>
          <motion.div className="modal err-modal" layout={motionOn} {...fadeOff({ initial: { scale: 0.95, y: 10, opacity: 0 }, animate: { scale: 1, y: 0, opacity: 1 },
            exit: { scale: 0.95, opacity: 0 }, transition: { type: "spring", stiffness: 320, damping: 26, layout: { type: "spring", stiffness: 320, damping: 30 } } })}
            onClick={(e) => e.stopPropagation()}>
            <motion.div layout={motionOn ? "position" : false}>
              <h2>Something went wrong</h2>
              {error && <p className="err-text">{error}</p>}
              {failures.length > 0 && <FailedImports failures={failures} />}
              <div className="modal-actions"><button className="btn accent" onClick={dismiss}>OK</button></div>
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
