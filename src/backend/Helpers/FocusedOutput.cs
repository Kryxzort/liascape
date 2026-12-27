using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Net.Sockets;
using System.Text;
using System.Text.Json;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Player;

namespace Liascape.Helpers;

// The output that has the focus, asked from the compositor over its own socket ("Keybinds act on: The focused screen",
// `--screen focused`). No Wayland protocol tells a client, so only Hyprland and Sway can say. Their sockets are read here
// and no `hyprctl` / `swaymsg` is started: a key waits for the answer.
//
// Whose compositor: the press's. Its process carries the session's environment and hands it over (`/action {session}`),
// as `serve` may have been started without one, or by a session that has ended.
// Guard: player-selftest FocusedOutputAssertions; adapter IT § "screens: the focused screen"
public static class FocusedOutput
{
    // How the press's session names its compositor's socket: HYPRLAND_INSTANCE_SIGNATURE and SWAYSOCK
    public sealed record Session(string? Hyprland = null, string? Sway = null)
    {
        // null: this process has neither
        public static Session? Own()
        {
            var s = new Session(Environment.GetEnvironmentVariable("HYPRLAND_INSTANCE_SIGNATURE"), Environment.GetEnvironmentVariable("SWAYSOCK"));
            return string.IsNullOrEmpty(s.Hyprland) && string.IsNullOrEmpty(s.Sway) ? null : s;
        }
    }

    // `Output` null: `Why` says why it isn't known
    public sealed record Answer(SeenOutput? Output, string? Why = null);

    public readonly record struct Ipc(bool Sway, string Path);

    // for every socket asked together: a compositor answers in a few ms, and one that hangs must not hold the key up
    private static readonly TimeSpan Deadline = TimeSpan.FromMilliseconds(200);

    public static Answer Ask(Session? pressed)
    {
        var got = Ask(Sockets(pressed, Session.Own(), Environment.GetEnvironmentVariable("XDG_RUNTIME_DIR")), Deadline);
        if (got.Output != null) _known = true;
        return got;
    }

    // Whether a compositor here says which screen has the focus: the UI offers "The focused screen" only then
    // (`/screens {knowsFocus}`). The last answer; asked when there is none yet.
    private static bool? _known;
    public static bool Known => _known ?? Refresh();

    public static bool Refresh()
    {
        bool known = Ask(null).Output != null;
        _known = known;
        return known;
    }

    // The sockets to ask, best first: the press's session, this process's own, then whatever runs here, newest first (a
    // `serve` a service manager started before the session). One left by a compositor that has ended refuses the
    // connection at once, so the next is asked.
    internal static List<Ipc> Sockets(Session? pressed, Session? own, string? runtimeDir)
    {
        var list = new List<Ipc>();
        void Add(bool sway, string path) { if (!list.Contains(new(sway, path))) list.Add(new(sway, path)); }
        string? hypr = string.IsNullOrEmpty(runtimeDir) ? null : Path.Combine(runtimeDir, "hypr");
        foreach (var s in new[] { pressed, own })
        {
            // the signature is one folder's name: a request's never reaches outside hypr/
            if (hypr != null && s?.Hyprland is { Length: > 0 } sig && sig == Path.GetFileName(sig) && sig != "..")
                Add(false, Path.Combine(hypr, sig, ".socket.sock"));
            if (s?.Sway is { Length: > 0 } path) Add(true, path);
        }
        if (hypr == null) return list;
        try
        {
            if (Directory.Exists(hypr))
                foreach (var d in Directory.GetDirectories(hypr).OrderByDescending(d => Directory.GetLastWriteTimeUtc(d)))
                    if (Path.Combine(d, ".socket.sock") is var p && File.Exists(p)) Add(false, p);
            foreach (var p in Directory.GetFiles(runtimeDir!, "sway-ipc.*.sock").OrderByDescending(f => File.GetLastWriteTimeUtc(f))) Add(true, p);
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { }
        return list;
    }

    // the first one that answers
    internal static Answer Ask(IReadOnlyList<Ipc> sockets, TimeSpan deadline)
    {
        if (sockets.Count == 0) return new(null, "only Hyprland and Sway say so, and neither runs here");
        using var cts = new CancellationTokenSource(deadline);
        foreach (var ipc in sockets)
        {
            try
            {
                var json = AskOne(ipc, cts.Token).GetAwaiter().GetResult();
                return Focused(json) is { } o ? new(o) : new(null, $"{Name(ipc)} says no screen has it");
            }
            catch (OperationCanceledException) { return new(null, $"{Name(ipc)} didn't answer within {deadline.TotalMilliseconds:F0} ms"); }
            // it has ended, or what it said is no answer
            catch (Exception e) { Debug.WriteLine($"focused output: {ipc.Path}: {e.Message}"); }
        }
        return new(null, $"{Name(sockets[0])} didn't answer");
    }

    private static string Name(Ipc ipc) => ipc.Sway ? "Sway" : "Hyprland";

    private static async Task<string> AskOne(Ipc ipc, CancellationToken ct)
    {
        using var s = new Socket(AddressFamily.Unix, SocketType.Stream, ProtocolType.Unspecified);
        await s.ConnectAsync(new UnixDomainSocketEndPoint(ipc.Path), ct).ConfigureAwait(false);
        await using var io = new NetworkStream(s);
        if (!ipc.Sway)
        {
            // Hyprland: the command as text, the answer up to the close
            await io.WriteAsync("j/monitors"u8.ToArray(), ct).ConfigureAwait(false);
            using var all = new MemoryStream();
            var part = new byte[8192];
            while (await io.ReadAsync(part, ct).ConfigureAwait(false) is > 0 and var n)
            {
                all.Write(part, 0, n);
                if (all.Length > MaxAnswer) throw new InvalidDataException("too long");
            }
            return Encoding.UTF8.GetString(all.ToArray());
        }
        // Sway (sway-ipc(7)): "i3-ipc", the payload's length, the message type, both u32 in the machine's own byte order
        var ask = new byte[Head];
        "i3-ipc"u8.CopyTo(ask);
        BitConverter.TryWriteBytes(ask.AsSpan(10), GetOutputs);
        await io.WriteAsync(ask, ct).ConfigureAwait(false);
        var head = new byte[Head];
        await io.ReadExactlyAsync(head, ct).ConfigureAwait(false);
        uint length = BitConverter.ToUInt32(head, 6);
        if (!head.AsSpan(0, 6).SequenceEqual("i3-ipc"u8) || length > MaxAnswer) throw new InvalidDataException("no Sway answer");
        var body = new byte[length];
        await io.ReadExactlyAsync(body, ct).ConfigureAwait(false);
        return Encoding.UTF8.GetString(body);
    }

    private const int Head = 14;
    private const uint GetOutputs = 3;
    private const int MaxAnswer = 1 << 20;

    // Both list their outputs with the same names: `name`, `make`, `model`, `serial`, `focused`. Make and model stay as the
    // compositor writes them, the words its wl_output gives the player too.
    private static SeenOutput? Focused(string json)
    {
        using var doc = JsonDocument.Parse(json);
        foreach (var o in doc.RootElement.EnumerateArray())
        {
            string Str(string key) => o.TryGetProperty(key, out var v) && v.ValueKind == JsonValueKind.String ? v.GetString()! : "";
            if (!o.TryGetProperty("focused", out var f) || f.ValueKind != JsonValueKind.True || Str("name").Length == 0) continue;
            var serial = Str("serial").Trim();
            return new SeenOutput(Str("name"), Str("make"), Str("model"), serial == "Unknown" ? "" : serial, 0, 0, 0, 0, 0, 0);
        }
        return null;
    }
}
