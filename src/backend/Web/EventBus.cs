using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.Net.WebSockets;
using System.Text;
using System.Text.Json;
using System.Threading;
using Liascape.Helpers;

namespace Liascape.Web;

// API: pushes backend events (PlayerHelper callbacks, download/unsub progress) to all connected
// renderers over WebSocket /events. One message shape: {"type": "...", "payload": {...}}.
public static class EventBus
{
    private static readonly ConcurrentDictionary<Guid, (WebSocket Sock, SemaphoreSlim Gate)> _clients = new();

    public static void Add(Guid id, WebSocket ws) => _clients[id] = (ws, new SemaphoreSlim(1, 1));
    public static void Remove(Guid id) => _clients.TryRemove(id, out _);

    // the hidden `steam-selftest` listens here (every event as sent: its type + the JSON)
    internal static Action<string, string>? Tap;

    public static void Broadcast(string type, object? payload = null)
    {
        // camelCase, as the same type in an HTTP answer: a page drops an event whose fields it can't find.
        // Guard: probe-screens screens:car:single
        var json = JsonSerializer.Serialize(new { type, payload }, JsonSerializerOptions.Web);
        Tap?.Invoke(type, json);
        var bytes = Encoding.UTF8.GetBytes(json);
        foreach (var (id, c) in _clients)
        {
            if (c.Sock.State != WebSocketState.Open) { _clients.TryRemove(id, out _); continue; }
            // PERF: serialize sends per socket — concurrent SendAsync on one socket throws.
            _ = SendAsync(id, c, bytes);
        }
    }

    // WS `library-item-changed` {path, …}: only the fields that changed, each named by LibraryItem's own (`nameof`), a null one
    // sent as null: a page lays them over its copy, so a field that didn't change must never be there.
    public static void ItemChanged(string path, params (string Field, object? Value)[] fields) => ItemChangedBy(null, path, fields);

    // `client`: the page whose own save it was (X-Liascape-Client), which leaves it out: it may have moved on since
    public static void ItemChangedBy(string? client, string path, params (string Field, object? Value)[] fields)
    {
        var payload = new Dictionary<string, object?> { ["path"] = path };
        if (client != null) payload["client"] = client;
        foreach (var (field, value) in fields) payload[Wire(field)] = value;
        Broadcast("library-item-changed", payload);
    }

    // a C# property's name as the JSON carries it
    internal static string Wire(string property) => JsonNamingPolicy.CamelCase.ConvertName(property);

    private static async System.Threading.Tasks.Task SendAsync(Guid id, (WebSocket Sock, SemaphoreSlim Gate) c, byte[] bytes)
    {
        await c.Gate.WaitAsync();
        try { await c.Sock.SendAsync(bytes, WebSocketMessageType.Text, true, CancellationToken.None); }
        catch { _clients.TryRemove(id, out _); }
        finally { c.Gate.Release(); }
    }

    // The backend is stopping: tell a connected page so (1001 going away; it reconnects, app/ui/src/api/events.ts) instead
    // of waiting for it to close first, which an open page never does. Through the socket's send gate (a broadcast may be
    // mid-send); a page that doesn't read within `ms` gets no frame, and its socket is cut by the caller.
    public static async System.Threading.Tasks.Task CloseForStopAsync(Guid id, WebSocket sock, int ms)
    {
        _clients.TryRemove(id, out var c);
        using var cts = new CancellationTokenSource(ms);
        var gate = c.Gate;
        try
        {
            if (gate != null) await gate.WaitAsync(cts.Token);
            try { await sock.CloseOutputAsync(WebSocketCloseStatus.EndpointUnavailable, "backend stopping", cts.Token); }
            finally { gate?.Release(); }
        }
        catch { }
    }

    // Wires PlayerHelper's wallpaper-changed / scene-crashed / … callbacks to fan out
    // to the UI over WS.
    public static void WirePlayer()
    {
        PlayerHelper.OnWallpaperChanged = (p, screen) => Broadcast("wallpaper-changed", new Events.WallpaperChanged(p, screen));
        PlayerHelper.OnSceneCrashed = p => Broadcast("scene-crashed", new Events.SceneCrashed(p));
        PlayerHelper.OnSceneVramStoppedCb = (p, used, limit, msg) => Broadcast("scene-vram-stopped", new Events.SceneVramStopped(p, used, limit, msg));
        PlayerHelper.OnScenesBlockedCb = r => Broadcast("scenes-blocked", new Events.ScenesBlocked(r));
        PlayerHelper.OnVramHoldCb = m => Broadcast("vram-hold", new Events.VramHold(m));
        Liascape.Player.LiascapePlayerScreens.OnChanged = v => Broadcast("screens-changed", v);
    }
}
