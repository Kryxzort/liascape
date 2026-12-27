import { create } from "zustand";
import { api, type ImportFailure } from "../api/client";

// API: the imports from this PC that didn't end in the library, as the backend keeps them until a page has shown them
// (Web/ImportFailures.cs): an import goes on after its dialog and even its page are gone, so they are the app's, not the
// dialog's. The error modal shows them (components/ErrorModal.tsx) on every open page; closing it in one takes them off all.
// Guard: probe-import import:failed:*
export const useImportFailures = create<{ failures: ImportFailure[] }>(() => ({ failures: [] }));

// grows with every list taken in and every read begun: a read an event overtook applies nothing
let changes = 0;
export function setImportFailures(failures: ImportFailure[]) { changes++; useImportFailures.setState({ failures }); }
export async function readImportFailures() {
  const mine = ++changes;
  const r = await api.importFailures().catch(() => null);
  if (r && mine === changes) setImportFailures(r.failures);
}
// closed: only what was shown here is seen; one that came meanwhile stays the backend's to send (its next `import-failures`)
export function closeImportFailures() {
  const shown = useImportFailures.getState().failures;
  if (!shown.length) return;
  setImportFailures([]);
  api.importFailuresSeen(shown.map((f) => f.path)).catch(() => {}); // not heard: the next page tells them again
}
