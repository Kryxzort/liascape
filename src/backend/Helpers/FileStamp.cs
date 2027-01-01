using System;
using System.IO;
using System.Runtime.InteropServices;

namespace Liascape.Helpers;

// The write time the preview caches, a card's picture URLs (`fv`) and the frame size key a file on. A file's is its own. A
// link's is when the file it leads to became what it is now: an import by a link stays at its path while the user's file
// under it is replaced, and the link's own time never says so.
//   - a file not touched since its link was made answers the link's own time, so what was made before stays valid.
//   - one replaced or changed since answers its change time (ctime: its write time can be older than the file it replaced, a
//     copy or a download often keeps the original's), and the library's own link is given that time. So the link alone
//     still says it while the drive under it is away, and nothing is made again once it is back.
// Never a read of the file: two stats, for a link only.
// Guard: scripts/test-clip-sweep.sh case 17, scripts/test-preview-backfill.sh case 10
public static class FileStamp
{
    // an import's link was given a new time: its file was replaced (serve plans its previews again)
    public static event Action? Replaced;

    public static DateTime WriteTime(string path) => WriteTime(new FileInfo(path));
    public static DateTime WriteTime(FileInfo fi)
    {
        var own = fi.LastWriteTimeUtc;
        if (!IsLink(fi) || Changed(fi.FullName, follow: true) is not { } file || Changed(fi.FullName, follow: false) is not { } link || file <= link || file == own) return own;
        if (IsImportsOwn(fi.FullName))
            try
            {
                File.SetLastWriteTimeUtc(fi.FullName, file); // the link's own time, never its target's
                Replaced?.Invoke();
                // replaced again since it was looked at: the link is younger than that one now, so only this look finds it
                if (Changed(fi.FullName, follow: true) is { } again && again != file) { File.SetLastWriteTimeUtc(fi.FullName, again); return again; }
            }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException) { } // a library that can't be written
        return file;
    }

    // What a file is now, without reading it: kept beside something read from it, another one says the file was replaced or
    // rewritten since. null: it isn't there (its drive is away), which says nothing about it.
    public static string? Of(string path)
    {
        try
        {
            var fi = new FileInfo(path);
            if (!fi.Exists || Away(path)) return null;
            var ticks = WriteTime(fi).Ticks;
            return IsLink(fi) ? $"{ticks}" : $"{fi.Length}:{ticks}"; // a link's own size is its target path's
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return null; }
    }

    // When the file at the path became what it is (a rename over it, a write, its rights): its change time. null: it isn't there.
    public static DateTime? ChangedAt(string path) => Changed(path, follow: true);

    // Written within `span`: maybe still being written. By its change time, which a copy that keeps the original's date moves too.
    public static bool ChangedWithin(string path, TimeSpan span) =>
        ChangedAt(path) is { } at && DateTime.UtcNow - at is var age && age >= TimeSpan.Zero && age < span;

    // a link whose file isn't there now (File.Exists says true of the link itself): its drive may be back later
    public static bool Away(string path) { try { var fi = new FileInfo(path); return IsLink(fi) && Changed(path, follow: true) == null; } catch { return false; } }

    public static bool IsLink(string path) => IsLink(new FileInfo(path));
    private static bool IsLink(FileInfo fi) => fi.Exists && (fi.Attributes & FileAttributes.ReparsePoint) != 0;

    // a link Liascape made in an item folder of its own: in a linked folder it is the user's
    private static bool IsImportsOwn(string path) =>
        LibraryStore.Locate(path) is { Source: LibraryStore.Imported } at && LibraryStore.ItemDir(at) is var dir
        && Path.GetDirectoryName(path) == dir && !LibraryService.IsSymlink(dir);

    // ctime through statx (its struct is the same on every architecture): s64 seconds @96, u32 nanoseconds @104. null: gone,
    // or not known here
    [DllImport("libc", SetLastError = true)]
    private static extern int statx(int dirfd, string path, int flags, uint mask, byte[] buf);
    private static DateTime? Changed(string path, bool follow)
    {
        const int AtFdCwd = -100, AtSymlinkNoFollow = 0x100;
        const uint StatxCtime = 0x80;
        var b = new byte[256];
        try { if (statx(AtFdCwd, path, follow ? 0 : AtSymlinkNoFollow, StatxCtime, b) != 0) return null; }
        catch (EntryPointNotFoundException) { return null; }
        return DateTime.UnixEpoch.AddTicks(BitConverter.ToInt64(b, 96) * TimeSpan.TicksPerSecond + BitConverter.ToUInt32(b, 104) / 100);
    }
}
