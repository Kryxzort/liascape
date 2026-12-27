using System;
using System.IO;
using System.Net.Http;
using System.Text.Json;
using Liascape.Helpers;

namespace Liascape.Web;

// `liascape <name>` (a keybind) is a one-shot process. While the app runs, its `serve`
// backend owns the session — the single-wallpaper history, the in-process timer, the mute state, the
// UI's event socket — so the action is handed to it (`POST /action`) instead of being run here against
// a stale copy of that state (a keybind next/previous/random switched the wallpaper behind the UI's
// back: the UI kept marking the old one as playing). Run locally only when no backend answers.
//
// One request per press: a keybind should feel instant, and a `/health` round trip ahead of the POST cost a second
// connection and HTTP stack warm-up for nothing. Whether a liascape backend answered is read from the answer itself
// (`ApiSecurity.BackendHeader`, on every answer of a backend, refusals included). scripts/liascape sends the same request
// from bash before this process starts at all (`forward`); this is the path for the rest (a route with an argument, a
// launcher-less run). Guard: scripts/test-keybind-forward.sh
public static class ActionForward
{
    // true = a backend took it (`code`/`message` = its outcome); false = none answered → run it here
    // `screen`: `--screen`'s value (null: the backend applies the keybind reach, so a forwarded press and a local run agree).
    // A command that acts on one screen carries this session's compositor: only the press knows it (FocusedOutput)
    public static bool TryForward(string action, string? screen, out int code, out string? message) =>
        TryPost("/action", ScreenTarget.Commands.Contains(action) ? (object)new { name = action, screen, session = FocusedOutput.Session.Own() } : new { name = action, screen },
            action, out code, out message);

    // the same for a command with an argument (`liascape apply <path>` → POST /apply, `liascape play-playlist <name>` →
    // POST /playlist/play-named): `route` and its JSON body
    public static bool TryPost(string route, object body, string action, out int code, out string? message)
    {
        code = 0; message = null;
        if (ReadPort() is not int port) return false;
        var sw = System.Diagnostics.Stopwatch.StartNew();
        HttpResponseMessage r;
        // outlives the request: the body is read after the headers have said who answered
        using var http = new HttpClient { Timeout = TimeSpan.FromSeconds(30) };
        try
        {
            using var req = new HttpRequestMessage(HttpMethod.Post, $"http://127.0.0.1:{port}{route}")
            {
                // whole, with its length: one write, no chunked framing
                Content = new StringContent(JsonSerializer.Serialize(body), System.Text.Encoding.UTF8, "application/json"),
            };
            // the backend's API token, beside serve.port (.claude/rules/backend/api.md § Security)
            if (ApiSecurity.ReadToken() is string token) req.Headers.Add(ApiSecurity.Header, token);
            // the headers alone: a body that breaks after a backend's headers must not read as "no backend" below
            r = http.Send(req, HttpCompletionOption.ResponseHeadersRead);
        }
        // nothing listens on the port (the port file outlives a crashed backend), or what does isn't HTTP: no backend
        catch (HttpRequestException e) when (e.HttpRequestError is HttpRequestError.ConnectionError or HttpRequestError.InvalidResponse) { return false; }
        // From here a backend may have acted: never fall back to running it here too (a doubled next skips a wallpaper,
        // a doubled toggle undoes itself).
        catch (Exception e)
        {
            code = 1;
            message = $"the running app didn't answer ({e.GetType().Name}) — not run again here";
            return true;
        }
        using (r)
        {
            // something that isn't a backend took the port since one crashed: nothing of ours ran there, whatever it answers
            if (!r.Headers.Contains(ApiSecurity.BackendHeader)) return false;
            if (sw.ElapsedMilliseconds > 1000) // a keybind should feel instant — say where the time went
                Console.Error.WriteLine($"liascape {action}: slow — {route} {sw.ElapsedMilliseconds} ms (process up {(DateTime.Now - System.Diagnostics.Process.GetCurrentProcess().StartTime).TotalMilliseconds:F0} ms)");
            // a body that breaks or never ends only loses the text: the backend took the press either way
            string? field(string name)
            {
                try
                {
                    using var cts = new System.Threading.CancellationTokenSource(TimeSpan.FromSeconds(5));
                    using var doc = JsonDocument.Parse(r.Content.ReadAsStringAsync(cts.Token).GetAwaiter().GetResult());
                    return doc.RootElement.TryGetProperty(name, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString() : null;
                }
                catch { return null; }
            }
            // what the action has to say (toggle-loop-current) → `message` with code 0: the CLI prints it
            if (r.IsSuccessStatusCode) { message = field("message"); return true; }
            code = 1;
            message = field("error") ?? $"the running app answered HTTP {(int)r.StatusCode}";
            return true;
        }
    }

    private static int? ReadPort()
    {
        try
        {
            var f = Path.Combine(AppDirs.Config, "serve.port");
            return int.TryParse(File.ReadAllText(f).Trim(), out var p) && p is > 0 and < 65536 ? p : null;
        }
        catch { return null; }
    }
}
