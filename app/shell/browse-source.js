// Browse's sources for the probes: Browse is one view that merges the sources ticked in its filter column's Sources section
// (app/ui/src/components/SourcesSection.tsx), asked in one streamed POST /browse/many (app/ui/src/api/client.ts browseMany).
//
// SHIM — page code for a probe that stubs one source's POST /browse in the page (its own fetch wrapper, by path and body):
// /browse/many is answered by asking /browse once per ask through the page's fetch as it is at that moment (so the probe's stub,
// wrapped round this or under it, sees and answers each ask with the body it always had: {source, page, query, filter, list,
// sort}, the Workshop's filter and list only on its own ask), a line per answer streamed as it comes. What it doesn't stub
// reaches the stack's own /browse. Installing it twice does nothing. The backend's own /browse/many: scripts/test-browse-stream.sh,
// probe-filters src:*.
//
// only(nameJson) — a page expression (await it) that shows only that source, the way a user does: the Browse tab's filter
// column opened if it isn't (and the Sources section unfolded), a click on the source's name, then both put back as they were.
// Nothing is clicked when it already shows alone (a second click would bring the other ticks back). Resolves to whether the
// row was there.
const SHIM = `(() => { if (window.__browseShim) return; window.__browseShim = true; const f0 = window.fetch; let srcs = null;
  window.fetch = async (u, o) => {
    const p = String(u).replace(/^https?:\\/\\/[^/]+/, "").split("?")[0];
    // __probe_many_real: a cell that wants the stack's own /browse/many (its sources' fixtures: probe-filters src:*)
    if (p !== "/browse/many" || (o?.method || "GET").toUpperCase() !== "POST" || localStorage.getItem("__probe_many_real") === "1") return f0(u, o);
    const b = JSON.parse(o.body), base = String(u).replace(/\\/browse\\/many.*$/, ""), hd = o.headers;
    srcs ??= await f0(base + "/sources", { headers: hd }).then((r) => r.json()).catch(() => null);
    const ws = new Set((srcs ?? []).filter((x) => x.supportsTagFilter).map((x) => x.index));
    const enc = new TextEncoder();
    const body = new ReadableStream({ start(c) {
      let left = b.asks.length;
      const put = (l) => { try { c.enqueue(enc.encode(JSON.stringify(l) + "\\n")); } catch { /* closed: aborted */ } };
      const done = () => { if (--left === 0) try { c.close(); } catch { /* aborted */ } };
      if (!left) { c.close(); return; }
      for (const a of b.asks) {
        const one = { source: a.source, page: a.page, query: b.query, sort: b.sort, ...(ws.has(a.source) ? { filter: b.filter, list: b.list } : {}) };
        window.fetch(base + "/browse", { method: "POST", headers: hd, body: JSON.stringify(one), signal: o.signal })
          .then(async (r) => { const j = await r.json().catch(() => null);
            put(r.ok ? { source: a.source, page: a.page, items: j ?? [] }
              : { source: a.source, page: a.page, error: j?.error ?? "HTTP " + r.status, status: r.status, ...(j?.cooldownMs != null ? { cooldownMs: j.cooldownMs } : {}) }); },
            (e) => { if (e?.name === "AbortError") { try { c.error(e); } catch { /* once */ } return; } put({ source: a.source, page: a.page, error: String(e?.message ?? e) }); })
          .finally(done);
      }
    } });
    return new Response(body, { status: 200, headers: { "Content-Type": "application/x-ndjson" } });
  }; })();`;

const only = (nameJson) => `(async (name) => {
  const sl = (ms) => new Promise((r) => setTimeout(r, ms));
  const rows = () => [...document.querySelectorAll(".wf-col:not(.closing) [data-wf-source]")];
  const tog = document.querySelector('[data-wf-toggle][data-wf-page="browse"]');
  const wasOpen = !!document.querySelector(".wf-col:not(.closing) [data-wf-group=sources]");
  if (!wasOpen) { tog?.click(); for (let i = 0; i < 40 && !document.querySelector(".wf-col:not(.closing) [data-wf-group=sources]"); i++) await sl(25); }
  const head = document.querySelector('.wf-col:not(.closing) [data-wf-head="sources"]');
  const folded = head?.getAttribute("aria-expanded") === "false";
  if (folded) { head.click(); for (let i = 0; i < 40 && !rows().length; i++) await sl(25); }
  const row = rows().find((e) => e.dataset.wfSource === name);
  const on = rows().filter((e) => e.classList.contains("inc"));
  if (row && !(on.length === 1 && on[0] === row)) row.querySelector(".wf-sname")?.click();
  if (folded) document.querySelector('.wf-col:not(.closing) [data-wf-head="sources"]')?.click();
  if (!wasOpen) { (document.querySelector(".wf-col:not(.closing) [data-wf-close]") ?? tog)?.click(); for (let i = 0; i < 80 && document.querySelector(".wf-col"); i++) await sl(25); }
  return !!row;
})(${nameJson})`;

module.exports = { SHIM, only };
