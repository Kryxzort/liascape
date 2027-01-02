using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.RegularExpressions;
using Liascape.Web;

namespace Liascape.Helpers;

// The file systems mounted right now (/proc/self/mountinfo), to tell a file whose drive is away from a deleted one: a watched
// folder's item keeps where the file system of its file was mounted and which one it was (LibMeta.DriveAt / DriveId).
// By mount, not by device number: a btrfs subvolume inside a drive has a number of its own but comes and goes with the drive,
// and a USB drive has another one each time it is plugged in.
// Guard: scripts/test-folder-import.sh § drive
public sealed partial class Mounts
{
    // `At`: the mount point; `Id`: the file system's UUID (its source where it has none: a network share, a FUSE mount) and
    // what of it is mounted there (a subvolume, a bind mount's folder); `Place`: the path on it. `Known`: its id is a UUID, so
    // it names the same file system wherever it is mounted (a device's or a server's name may be another one's next time)
    public sealed record Mount(string At, string Id, string Place, bool Known);

    private readonly List<(string At, string Root, string Source)> _all = [];
    private Dictionary<string, string>? _uuids;

    public static Mounts Now()
    {
        var r = new Mounts();
        try
        {
            foreach (var line in File.ReadLines("/proc/self/mountinfo"))
            {
                // id parent major:minor root at options [optional…] - type source options
                var f = line.Split(' ');
                int dash = Array.IndexOf(f, "-", 6);
                if (dash > 0 && dash + 2 < f.Length) r._all.Add((Plain(f[4]), Plain(f[3]), Plain(f[dash + 2])));
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { r._all.Clear(); } // nothing known: no drive is there
        return r;
    }

    [GeneratedRegex(@"\\([0-7]{3})")] private static partial Regex Octal();
    private static string Plain(string s) => s.Contains('\\') ? Octal().Replace(s, m => ((char)Convert.ToInt32(m.Groups[1].Value, 8)).ToString()) : s;

    private static bool In(string path, string at) => path == at || at == "/" || path.StartsWith(at + "/", StringComparison.Ordinal);

    // the mount a real path is on; null = the system's own ("/")
    public Mount? Of(string real)
    {
        int best = -1;
        for (int i = 0; i < _all.Count; i++)
            if (In(real, _all[i].At) && (best < 0 || _all[i].At.Length >= _all[best].At.Length)) best = i;
        return best < 0 || _all[best].At == "/" ? null
            : new(_all[best].At, IdOf(_all[best], out bool known), real[_all[best].At.Length..].TrimStart('/'), known);
    }

    // the mount of a path that is there → false when it can't be told: the path is gone, or a mount came or went meanwhile
    public static bool TryOf(string path, out Mount? on)
    {
        var before = Now();
        on = null;
        if (ApiSecurity.RealPath(path) is not { } real) return false;
        var after = Now();
        on = after.Of(real);
        return after._all.Count > 0 && before.Of(real) == on;
    }

    // That file system is mounted there and holds something (an empty one may be a share or a pool whose own drive is away)
    public bool Has(string at, string? id)
    {
        int i = _all.FindLastIndex(m => m.At == at);
        if (i < 0 || IdOf(_all[i], out _) != id) return false;
        try { return Directory.EnumerateFileSystemEntries(at).Any(); } catch { return false; }
    }

    // A missing file is gone for good as far as the mounts tell. `at` / `id`: the mount it was on (null: the system's own, or
    // not known). Not when that one isn't there, nor when another was mounted over its folder: on that drive, wherever a link
    // leads, or inside `root`, the watched folder.
    public bool Deleted(string path, string? at, string? id, string root)
    {
        if (at != null && !Has(at, id)) return false;
        var dir = Path.GetDirectoryName(path);
        while (dir != null && !Directory.Exists(dir)) dir = Path.GetDirectoryName(dir);
        if (dir == null || ApiSecurity.RealPath(dir) is not { } real || ApiSecurity.RealPath(root) is not { } realRoot) return false;
        return Of(real) is not { } over || over.At == at || (at == null ? !In(over.At, realRoot) || over.At == realRoot : !In(over.At, at));
    }

    private string IdOf((string At, string Root, string Source) m, out bool known)
    {
        var source = ApiSecurity.RealPath(m.Source) ?? m.Source; // /dev/mapper/x is a link
        if (_uuids == null)
        {
            _uuids = new(StringComparer.Ordinal);
            try
            {
                foreach (var l in Directory.EnumerateFileSystemEntries("/dev/disk/by-uuid"))
                    if (ApiSecurity.RealPath(l) is { } dev) _uuids.TryAdd(dev, Path.GetFileName(l));
            }
            catch { } // no udev: the device's name has to do
        }
        known = _uuids.TryGetValue(source, out var uuid);
        return $"{uuid ?? m.Source} {m.Root}";
    }
}
