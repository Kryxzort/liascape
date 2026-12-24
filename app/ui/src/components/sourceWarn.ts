import type { Source } from "../api/client";
import { shownSources, useStore } from "../store";

type State = ReturnType<typeof useStore.getState>;

// why a Browse source's cards aren't all in the grid (its page is late, failed, or refused for Steam's cooldown), null while
// it is fine; `retry`: asking again now can help. The one place for these words: the source's row (SourcesSection.tsx) and,
// while the rows can't be seen, the top bar's filter button (SortFilterButton.tsx).
// Guard: probe-filters src:slow, src:fail, src:mark; probe-steam cool:*
export function sourceWarn(s: State, x: Source): { why: string; retry: boolean } | null {
  const t = s.streams.find((y) => y.src === x.index);
  if (t?.error) return t.cooled && s.steamCoolLeft
    ? { why: `Steam is limiting requests from this connection. ${x.name} asks again in ${s.steamCoolLeft}.`, retry: false }
    : { why: `${x.name} couldn't be read: ${t.error}.`, retry: true };
  return t?.slow ? { why: `Still waiting for ${x.name}. Its wallpapers join when they come.`, retry: false } : null;
}

// every ticked source's reason in the rows' order, "" when all are fine.
// PERF: one string, so a page that streams in renders nothing for it
export const sourcesWarn = (s: State) =>
  s.streams.some((t) => t.error || t.slow)
    ? shownSources(s).flatMap((x) => (s.browseOn.includes(x.name) ? sourceWarn(s, x)?.why ?? [] : [])).join(" ") : "";
