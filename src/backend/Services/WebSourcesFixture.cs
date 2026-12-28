using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Models;

namespace Liascape.Services;

// LIASCAPE_WEB_SOURCES_FIXTURE=<file.json> (hermetic tests: the UI matrix): Browse's web sources (Services/WebSource.cs:
// motionbgs, moewalls, desktophut, wallhaven) answer /browse from this file instead of their sites — `{"<source name>":
// [<WallpaperResult as /browse returns it>, …]}`, one page of everything (page 2 on is empty, a query matches titles); a
// source not in it lists nothing. A source's entry may also be `{"items": […], "delayMs": n, "error": "…"}`: its answer
// comes `delayMs` late, or fails with `error` (Browse's slow and failing sources: scripts/test-browse-stream.sh, the
// probes' Sources cells). The file is read at every ask, so a test changes a source's answer between asks. Without it
// every test page would scrape a real site. LIASCAPE_WEB_SOURCES_ASKS=<file> appends one line per ask, `<name> <page>
// <query>`, so a test counts what each source was asked. The Workshop has its own (LIASCAPE_STEAM_CM_FIXTURE "@query",
// Helpers/SteamWorkshopDetails.cs) and the local WE folder is files already.
public static class WebSourcesFixture
{
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);
    private static readonly object AskLog = new();

    // null = no fixture (the source's own scraper answers)
    public static Task<List<WallpaperResult>>? Page(WebSource p, int page, string? query, CancellationToken ct)
    {
        if (Environment.GetEnvironmentVariable("LIASCAPE_WEB_SOURCES_FIXTURE") is not { Length: > 0 } file) return null;
        if (Environment.GetEnvironmentVariable("LIASCAPE_WEB_SOURCES_ASKS") is { Length: > 0 } asks)
            lock (AskLog) File.AppendAllText(asks, $"{p.Name} {page} {query?.Trim()}\n");
        List<WallpaperResult> all = [];
        int delay = 0;
        string? error = null;
        try
        {
            using var doc = JsonDocument.Parse(File.ReadAllText(file));
            if (doc.RootElement.TryGetProperty(p.Name, out var e))
            {
                var arr = e;
                if (e.ValueKind == JsonValueKind.Object)
                {
                    if (e.TryGetProperty("delayMs", out var d) && d.TryGetInt32(out var ms)) delay = ms;
                    if (e.TryGetProperty("error", out var er) && er.ValueKind == JsonValueKind.String) error = er.GetString();
                    e.TryGetProperty("items", out arr);
                }
                if (arr.ValueKind == JsonValueKind.Array) all = arr.Deserialize<List<WallpaperResult>>(Json) ?? [];
            }
        }
        catch (Exception e) { Console.WriteLine($"browse: LIASCAPE_WEB_SOURCES_FIXTURE unreadable ({e.GetType().Name}) — {p.Name} lists nothing"); }
        var got = page > 1 ? [] : string.IsNullOrWhiteSpace(query) ? all
            : all.Where((r) => r.Title.Contains(query.Trim(), StringComparison.OrdinalIgnoreCase)).ToList();
        return Answer(got, delay, error, ct);
    }

    private static async Task<List<WallpaperResult>> Answer(List<WallpaperResult> got, int delay, string? error, CancellationToken ct)
    {
        if (delay > 0) await Task.Delay(delay, ct);
        return error != null ? throw new InvalidDataException(error) : got;
    }
}
