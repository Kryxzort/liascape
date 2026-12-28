import { useLayoutEffect, useRef, type RefObject } from "react";
import { glideFlip, glideY, snapFlip } from "../components/flipGlide";

// what a notice block of the item sidebar's body moves as it goes: the body's blocks and the Playback section's own rows
export const NOTE_FLIP = ":scope > *, .side-sec[data-sec=\"playback\"] > *";

// A notice block in the item sidebar's body, or a row of a section there (ItemSide.tsx: an item that can't play, one something failed on), kept mounted
// through its fade out by useLinger (`note`): one arriving pushes what follows down, which glides there, and what follows
// glides back into its room once it has gone. Motion off: it takes and leaves its place at once, only its own fade plays.
// `sel` finds the block in the body. Guard: probe-sidebar lib:preset:needsBase, probe-libops notice:browseFail
export function useNoteGlide(body: RefObject<HTMLDivElement | null>, sel: string, note: { value: string | null; closing: boolean }, motionOn: boolean) {
  const flip = useRef<ReturnType<typeof snapFlip>>(null);
  useLayoutEffect(() => { if (note.closing && motionOn) flip.current = snapFlip(body.current, NOTE_FLIP); }, [body, note.closing, motionOn]);
  const shownRef = useRef(note.value != null);
  useLayoutEffect(() => {
    const shown = note.value != null, was = shownRef.current;
    shownRef.current = shown;
    if (!shown && flip.current) { glideFlip(flip.current, body.current, NOTE_FLIP); flip.current = null; return; }
    if (!shown || was || !motionOn) return;
    const n = body.current?.querySelector<HTMLElement>(sel);
    if (!n) return;
    const h = n.offsetHeight + parseFloat(getComputedStyle(n).marginTop || "0");
    for (let el = n.nextElementSibling; el; el = el.nextElementSibling) glideY(el, -h);
    // a row inside a section: what sits below the section too
    if (n.parentElement !== body.current) for (let el = n.parentElement?.nextElementSibling; el; el = el.nextElementSibling) glideY(el, -h);
  }, [body, sel, note.value, motionOn]);
}
