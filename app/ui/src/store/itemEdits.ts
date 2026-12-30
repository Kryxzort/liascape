import type { LibraryItem } from "../api/client.ts";

// What the page changed on a library item, against a library read that doesn't know it yet: a read asked before the change
// was saved answers with the value from before it, and would put that back on the card and in the sidebar until the next read
// (closing the sidebar reads the library while a slider's last value still waits to be saved). Reads are counted: `read` is
// the number of the newest one asked. Apart from the store so `npm run lint` checks it (lint/item-edits.mjs).
interface Held { value: unknown; n: number; upTo: number } // reads numbered up to `upTo` are older than it

export function itemEdits() {
  const held = new Map<string, Map<string, Held>>();
  let count = 0;
  return {
    // `unsaved`: every read is older than it until its save (`saving`) has answered; else those asked so far
    note(path: string, patch: Partial<LibraryItem>, read: number, unsaved = false) {
      const of = held.get(path) ?? new Map<string, Held>();
      held.set(path, of);
      for (const [field, value] of Object.entries(patch)) of.set(field, { value, n: ++count, upTo: unsaved ? Infinity : read });
    },
    // a save of what `path` was changed to so far goes out → what to call with its answer: `read` null = it wasn't saved
    saving(path: string) {
      const upToHere = count;
      return (read: number | null) => {
        const of = held.get(path);
        for (const [field, h] of of ?? []) if (h.n <= upToHere) { if (read === null) of!.delete(field); else h.upTo = Math.min(h.upTo, read); }
      };
    },
    // the answer of read number `read`, with what is newer than it
    over(items: LibraryItem[], read: number): LibraryItem[] {
      const newer = new Map<string, Partial<LibraryItem>>();
      for (const [path, of] of held) {
        for (const [field, h] of of) if (h.upTo < read) of.delete(field);
        if (of.size) newer.set(path, Object.fromEntries([...of].map(([field, h]) => [field, h.value])) as Partial<LibraryItem>); else held.delete(path);
      }
      return newer.size ? items.map((i) => { const p = newer.get(i.videoPath); return p ? { ...i, ...p } : i; }) : items;
    },
  };
}
