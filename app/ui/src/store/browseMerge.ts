import type { Wallpaper } from "../api/client";

// Browse's one grid over every ticked source (docs/decisions.md § "Merge Browse's sources into one grid that never
// moves a card you saw"). Each source streams its pages in on its own (POST /browse/many, one NDJSON line per source's page)
// into a buffer of its own; `drain` moves cards from the buffers to the grid's end in the sort's order.
//  - Newest: the sources whose cards carry a date (the Workshop's made time, Wallhaven's upload, the local folder's) merge
//    by date into one stream; a source without dates (the scraped sites) joins that stream by rank, as Popular does.
//  - Popular: each source in its own popular order, interleaved by rank weighted by its page size, so every source's pages
//    run out at the same pace (one of each in turn when their pages are alike).
// The merge can't place a card past a source whose next card it doesn't know yet (its page still on its way, or not asked):
// it waits for it, at most HOLD_MS from the ask; past that the source is `slow` and its row warns. An empty grid has nothing to
// look at meanwhile: it waits FIRST_MS from the first answer, long enough that sources answering together come out merged as a
// Refresh would merge them, and goes on without the rest, `late` until they answer. A late or slow source's page, when it lands,
// merges in the same order into the part of the grid that has never been on screen (store/index.ts joinLate): a block of its
// own at the end would be no merge, and a card the user saw never moves. Where its cards would themselves wait for another source's
// next page under a grid seen to its end, that source is late in its turn. A source whose page failed is skipped until it is
// asked again (its row's warning, a click retries it), then late. Guard: probe-filters src:merge, src:slow, src:fail, src:first

export const HOLD_MS = 2000, FIRST_MS = 300;

export type MergeMode = "newest" | "popular";

export interface Stream {
  src: number;              // the source's index (BrowseSources.All)
  page: number;             // the last page it answered (0: none yet)
  hasMore: boolean;         // more pages to ask
  loading: boolean;         // a page on its way
  here: boolean;            // …that has come and waits for the grid's paint (store/index.ts onLine): nothing is owed
  slow: boolean;            // its page is past the hold: skipped until it lands
  error: string | null;     // its last page failed: skipped until asked again
  cooled: boolean;          // …refused for Steam's cooldown (asked again at its end)
  buf: Wallpaper[];         // answered, not in the grid yet
  shown: number;            // its cards the grid holds
  late: boolean;            // the grid went on without its page: skipped until it lands (store/index.ts joinLate)
  base: number;             // a late source's start in the interleave (where the part seen ends as it comes in)
  dated: boolean | null;    // its cards carry a date (null: no card yet)
  size: number;             // its page size: its weight in the interleave
}

export const newStream = (src: number, size: number): Stream =>
  ({ src, page: 0, hasMore: true, loading: false, here: false, slow: false, error: null, cooled: false, buf: [], shown: 0, late: false, base: 0, dated: null, size: Math.max(1, size) });

const dateOf = (w: Wallpaper): number => {
  const t = Date.parse(w.createdAt ?? w.addedAt ?? "");
  return Number.isFinite(t) ? t : NaN;
};

// in the merge: with a card to give (one it answered before its next page failed or fell behind counts), or one to come
const live = (s: Stream) => s.buf.length > 0 || (!s.error && !s.slow && !s.late && (s.loading || s.hasMore));
// where a stream (or the dated group) is in the interleave: its next card's rank over its weight
const rank = (shown: number, base: number, size: number) => (shown + base + 0.5) / size;

// how far the merge has come, as the interleave counts it (a late stream starts from here)
export function frontier(streams: readonly Stream[]): number {
  let f = 0;
  for (const s of streams) if (s.shown) f = Math.max(f, (s.shown + s.base) / s.size);
  return f;
}

// A page landed: it joins its stream's buffer (cards the grid or the buffer already holds dropped: two sources' pages, or a
// source's own pages, can overlap).
export function landed(st: Stream, items: readonly Wallpaper[], page: number, more: boolean, mode: MergeMode, have: ReadonlySet<string>): Stream {
  const inBuf = new Set(st.buf.map((w) => w.pageUrl));
  let fresh = items.filter((w) => !have.has(w.pageUrl) && !inBuf.has(w.pageUrl));
  const dated = st.dated ?? (items.length ? items.every((w) => Number.isFinite(dateOf(w))) : null);
  // a dated page Newest merges by its date: newest first (the local folder lists in its own order)
  if (mode === "newest" && dated) fresh = [...fresh].sort((a, b) => dateOf(b) - dateOf(a));
  return { ...st, buf: [...st.buf, ...fresh], page, hasMore: more && items.length > 0, loading: false, here: false, slow: false, late: false, error: null, cooled: false, dated };
}

// The grid's cards past what has been on screen go back to their buffers, to be placed again with a late source's
export const unplaced = (streams: readonly Stream[], cards: readonly Wallpaper[]): Stream[] => streams.map((s) => {
  const back = cards.filter((w) => w.src === s.src);
  return back.length ? { ...s, shown: s.shown - back.length, buf: [...back, ...s.buf] } : s;
});

// Move what can be placed from the buffers to the grid's end, in order. `streams` in the Sources' order (a tie goes to the
// first); `have`: the grid's cards (a card already there is dropped, not shown twice).
export function drain(streams: readonly Stream[], mode: MergeMode, have: ReadonlySet<string>): { out: Wallpaper[]; streams: Stream[] } {
  const ss = streams.map((s) => ({ ...s, buf: s.buf }));
  const take = (s: Stream) => { const w = s.buf[0]; s.buf = s.buf.slice(1); return w; };
  const seen = new Set(have);
  const out: Wallpaper[] = [];
  for (let guard = 0; guard < 100_000; guard++) {
    const ls = ss.filter(live);
    if (!ls.length) break;
    // the groups the interleave takes turns between: under Newest the dated streams are one (merged by date)
    type G = { members: Stream[]; key: number; order: number };
    const groups: G[] = [];
    const dated = mode === "newest" ? ls.filter((s) => s.dated === true) : [];
    if (dated.length) {
      const shown = dated.reduce((n, s) => n + s.shown, 0), base = dated.reduce((n, s) => n + s.base, 0);
      groups.push({ members: dated, key: rank(shown, base, dated.reduce((n, s) => n + s.size, 0)), order: ss.indexOf(dated[0]) });
    }
    for (const s of ls) if (!dated.includes(s)) groups.push({ members: [s], key: rank(s.shown, s.base, s.size), order: ss.indexOf(s) });
    groups.sort((a, b) => a.key - b.key || a.order - b.order);
    const g = groups[0];
    // its next card isn't known yet: nothing goes past it
    if (g.members.some((s) => !s.buf.length)) break;
    const from = g.members.length === 1 ? g.members[0]
      : g.members.reduce((a, b) => (dateOf(b.buf[0]) > dateOf(a.buf[0]) ? b : a));
    const w = take(from);
    if (seen.has(w.pageUrl)) continue;
    seen.add(w.pageUrl); from.shown++; out.push(w);
  }
  return { out, streams: ss };
}

// a stream the grid wants the next page of: its buffer under a page, more to come, nothing on its way, not failed
export const wantsPage = (s: Stream) => !s.error && !s.loading && s.hasMore && s.buf.length < s.size;
// the sources the merge stopped for while others' cards wait behind them: out of cards, more to come
export const holding = (streams: readonly Stream[]) =>
  (streams.some((s) => live(s) && s.buf.length) ? streams.filter((s) => live(s) && !s.buf.length) : []);
// The sources a merge stopped for while others' cards wait behind them, with less than a page of theirs placed: a short list,
// whose next page usually only says that there is no more.
export const stoppedShort = (streams: readonly Stream[], placed: number) => holding(streams).filter((s) => placed < s.size);
// the merge still has something to show or to wait for (the grid's placeholders)
export const pending = (streams: readonly Stream[]) => streams.some((s) => !s.error && (s.loading || s.hasMore || s.buf.length > 0));
