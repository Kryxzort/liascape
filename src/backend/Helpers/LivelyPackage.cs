using System;
using System.Collections.Concurrent;
using System.Collections.Generic;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Text;
using System.Text.Json;
using Liascape.Web;

namespace Liascape.Helpers;

// Lively Wallpaper's shared packages: a folder, or a .zip of one, with LivelyInfo.json at its root. Our own reader, written
// from Lively's documentation alone (Lively is GPL-3.0: never read or port its code here): the LivelyInfo.json example and
// "making sure LivelyInfo.json is in root folder" (https://github.com/rocksdanister/lively/wiki/Application-Wallpaper), the
// .zip as the sharing file (https://github.com/rocksdanister/lively/wiki/Lively-Wallpaper-File).
// Its `Type` is a number the docs explain only for an application (0), so the wallpaper file's own name says what the rest
// is: a video, gif or picture plays as the library's own item (ImportService.ImportLivelyAsync); a web page waits for the web
// player, an address for stream playback (nothing is ever fetched), and those and everything else are skipped with a reason.
// A package is untrusted: nothing in it is run or opened, its media is taken only when its first bytes are a video's or a
// picture's. A zip is checked whole before anything is unpacked (Check): every entry a relative path inside it, none twice, no
// link, at most MaxEntries entries and MaxBytes unpacked. Only the wallpaper's own entries are unpacked, under names of ours
// in a fresh folder, and the bytes written are counted against the same cap: a zip's stated sizes are only its word. A folder
// package's files count only when their real path is inside it. Guard: scripts/test-folder-import.sh § lively
public static class LivelyPackage
{
    public const string InfoName = "LivelyInfo.json";
    public const int MaxEntries = 10_000;
    private const long DefaultMaxBytes = 4_000_000_000;
    private const int MaxInfoBytes = 1 << 20;
    private const long MaxPictureBytes = 64L << 20;
    // what listing a zip may read: MaxEntries entries take ~2 MB, a list of millions would fill the memory before the count
    private const long MaxListingBytes = 16L << 20;

    // the unpacked size a zip may have; LIASCAPE_LIVELY_MAX_BYTES only lowers it (a test's small cap)
    public static long MaxBytes =>
        long.TryParse(Environment.GetEnvironmentVariable("LIASCAPE_LIVELY_MAX_BYTES"), out var v) && v > 0 ? Math.Min(v, DefaultMaxBytes) : DefaultMaxBytes;

    public static class Reasons
    {
        public const string BadInfo = "Its LivelyInfo.json can't be read";
        public const string Web = "A web wallpaper: Liascape can't play web wallpapers yet";
        public const string Address = "A web address or stream: Liascape can't play those yet";
        public const string App = "An application wallpaper (a program to run): not supported";
        public const string FileKind = "Its wallpaper file is a kind Liascape can't play";
        public const string Missing = "Its wallpaper file isn't in the package";
        public const string Outside = "Its wallpaper file is outside the package";
        public const string ZipPath = "Its zip holds a path outside the package";
        public const string ZipTwice = "Its zip holds the same file twice";
        public const string ZipLink = "Its zip holds a link";
        public const string BadZip = "The zip can't be read";
        public const string NotLively = "Not a Lively Wallpaper package: no LivelyInfo.json at its root";
        public static string TooMany => FormattableString.Invariant($"Too many files to import (over {MaxEntries:N0})");
        public static string TooBig => $"Too big to import (over {Size(MaxBytes)} unpacked)";
        // one of these, not an exception's own words
        public static bool Is(string s) => s is BadInfo or Web or Address or App or FileKind or Missing or Outside or ZipPath or ZipTwice
            or ZipLink or BadZip or NotLively || s == TooMany || s == TooBig;
        private static string Size(long b) => b >= 1_000_000_000 ? FormattableString.Invariant($"{b / 1e9:0.#} GB") : FormattableString.Invariant($"{b / 1e6:0.#} MB");
    }

    // A playable package. Kind: video | gif | image. File, Thumbnail, Preview: a folder package's absolute paths inside it, a
    // zip's paths in it. Page: Contact when it is a web address.
    public sealed record Package(string Kind, string Title, string File, string? Thumbnail, string? Preview,
        string? Author, string? Description, string? Page);

    // What a package is: Ok, or the Reason it is skipped. Title: LivelyInfo.json's, else the package's own name. Lively: false
    // for a zip nothing says is one (it can't be opened, or has no LivelyInfo.json at its root).
    public sealed record Read(Package? Ok, string Title, string? Reason, bool Lively = true);

    public static bool IsZipName(string path) => Path.GetExtension(path).Equals(".zip", StringComparison.OrdinalIgnoreCase);

    public static bool IsInfo(FileSystemInfo x) => x is FileInfo && x.Name.Equals(InfoName, StringComparison.OrdinalIgnoreCase) && x.LinkTarget == null;

    // the folder's LivelyInfo.json (never a link), else null
    public static string? InfoIn(string dir)
    {
        try { return new DirectoryInfo(dir).EnumerateFiles().FirstOrDefault(IsInfo)?.FullName; }
        catch { return null; }
    }

    public static Read ReadFolder(string dir)
    {
        string name = Path.GetFileName(Path.TrimEndingDirectorySeparator(dir));
        // ReadHead: a regular file only (a FIFO by that name would never answer)
        if (InfoIn(dir) is not { } infoPath || ApiSecurity.ReadHead(infoPath, MaxInfoBytes + 1) is not { Length: <= MaxInfoBytes } bytes
            || Parse(bytes) is not { } info) return new Read(null, name, Reasons.BadInfo);
        string title = TitleOf(info, name);
        var (kind, why) = KindOf(info);
        if (why != null) return new Read(null, title, why);
        string root = ApiSecurity.RealPath(dir) ?? dir;
        string? Inside(string? rel) => Rel(rel) is { } r && Find(dir, r) is { } at && ApiSecurity.RealPath(at) is { } real
            && real.StartsWith(root + "/", StringComparison.Ordinal) && File.Exists(real) ? at : null;
        if (Inside(info.File) is not { } file)
            return new Read(null, title, !info.Absolute && Rel(info.File) is { } r && !File.Exists(Find(dir, r)) ? Reasons.Missing : Reasons.Outside);
        if (!ApiSecurity.HeadIsMedia(file, kind != "video")) return new Read(null, title, Reasons.FileKind);
        string? Picture(string? rel) => Inside(rel) is { } p && new FileInfo(p).Length <= MaxPictureBytes && ApiSecurity.HeadIsMedia(p, picture: true) ? p : null;
        return new Read(new Package(kind!, title, file, Picture(info.Thumbnail), Picture(info.Preview), info.Author, info.Desc, PageOf(info.Contact)),
            title, null);
    }

    // Where `rel` (Rel's) is in a folder package, each part as it is written, else in any case: a package made on Windows may
    // name video.mp4 as Video.MP4. Of names that differ only in case the first in ordinal order. null: a part isn't there. It
    // may lead out through a link: the caller checks the real path. (A zip's names match in any case too, Check; one holding
    // two such names is refused.)
    private static string? Find(string dir, string rel)
    {
        foreach (var part in rel.Split('/'))
        {
            string at = Path.Combine(dir, part);
            if (!Path.Exists(at) && !LibraryService.IsSymlink(at))
            {
                try
                {
                    if (Directory.EnumerateFileSystemEntries(dir).Select(e => Path.GetFileName(e))
                        .Where(n => n.Equals(part, StringComparison.OrdinalIgnoreCase)).Min(StringComparer.Ordinal) is not { } name) return null;
                    at = Path.Combine(dir, name);
                }
                catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return null; }
            }
            dir = at;
        }
        return dir;
    }

    // A zip whose unpacking was refused (its content isn't what it states) and the file it was then: it says so from then on,
    // and a watched folder doesn't unpack it again at every pass
    private static readonly ConcurrentDictionary<string, (string Sig, string Reason)> Refused = new(StringComparer.Ordinal);
    private static string SigOf(string path) { var f = new FileInfo(path); return $"{f.Length}:{f.LastWriteTimeUtc.Ticks}"; }
    public static void Refuse(string zipPath, string reason) { try { Refused[zipPath] = (SigOf(zipPath), reason); } catch (IOException) { } }

    // What a .zip is. One that isn't known to be Lively's (Read.Lively) may be anything: a folder's scan leaves it out, a zip
    // named on its own says why (FolderScanner). A Lively one that is damaged or was refused is listed like any skipped one.
    public static Read ReadZip(string zipPath)
    {
        string name = Path.GetFileNameWithoutExtension(zipPath);
        try
        {
            using var zip = Open(zipPath);
            var read = Check(zip.Archive, name, out _);
            return read.Ok != null && Refused.TryGetValue(zipPath, out var no) && no.Sig == SigOf(zipPath) ? read with { Ok = null, Reason = no.Reason } : read;
        }
        catch (Exception e) when (Unreadable(e)) { return new Read(null, name, Reasons.BadZip, false); }
    }

    private static bool Unreadable(Exception e) => e is InvalidDataException or IOException or UnauthorizedAccessException or NotSupportedException;

    public sealed record Unpacked(Package Package, string Media, string? Thumbnail, string? Preview);

    // Unpacks a zip package's wallpaper (and its pictures) into `stage`, a folder this makes, under names of ours. The zip is
    // checked again as it is now; a refused one throws InvalidDataException with its reason.
    public static Unpacked Unpack(string zipPath, string stage)
    {
        using var zip = Open(zipPath);
        var read = Check(zip.Archive, Path.GetFileNameWithoutExtension(zipPath), out var files);
        if (read.Ok is not { } p) throw new InvalidDataException(read.Reason);
        Directory.CreateDirectory(stage);
        long left = MaxBytes;
        string? Take(string? entry, string name)
        {
            if (entry == null) return null;
            string dest = Path.Combine(stage, name + Path.GetExtension(entry).ToLowerInvariant());
            using var to = new FileStream(dest, FileMode.CreateNew, FileAccess.Write);
            Copy(files[entry], to, ref left);
            return dest;
        }
        // a picture that isn't what it states costs only itself: the card's picture is then a frame of the wallpaper
        string? TakePicture(string? entry, string name)
        {
            try { return Take(entry, name); }
            catch (InvalidDataException) { return null; }
        }
        string media = Take(p.File, "wallpaper")!;
        return new Unpacked(p, media, TakePicture(p.Thumbnail, "thumbnail"), TakePicture(p.Preview, "preview"));
    }

    // A playable package's wallpaper file (Package.File) read out of its zip, with the length the zip states: nothing is written
    public static bool? ReadMedia(string zipPath, string file, Func<Stream, long, bool?> read)
    {
        using var zip = Open(zipPath);
        if (Check(zip.Archive, "", out var files).Ok == null || !files.TryGetValue(file, out var e)) return null;
        using var from = e.Open();
        return read(from, e.Length);
    }

    // An entry's bytes into `to`: at most `left` of them, counted down as they are written, and exactly what the zip states of
    // it (size and CRC; .NET cuts an entry at its stated size without a word). Else InvalidDataException.
    private static void Copy(ZipArchiveEntry e, Stream to, ref long left)
    {
        using var from = e.Open();
        var buf = new byte[81920];
        long wrote = 0;
        uint crc = 0xFFFFFFFF;
        for (int n; (n = from.Read(buf, 0, buf.Length)) > 0;)
        {
            wrote += n;
            if ((left -= n) < 0) throw new InvalidDataException(Reasons.TooBig);
            if (wrote > e.Length) throw new InvalidDataException(Reasons.BadZip);
            for (int i = 0; i < n; i++) crc = CrcTable[(byte)(crc ^ buf[i])] ^ (crc >> 8);
            to.Write(buf, 0, n);
        }
        if (wrote != e.Length || ~crc != e.Crc32) throw new InvalidDataException(Reasons.BadZip);
    }

    private static readonly uint[] CrcTable = [.. Enumerable.Range(0, 256).Select(i =>
    {
        uint c = (uint)i;
        for (int k = 0; k < 8; k++) c = (c & 1) != 0 ? 0xEDB88320 ^ (c >> 1) : c >> 1;
        return c;
    })];

    // A zip with its entries listed, or InvalidDataException. ReadHead first: a FIFO by that name would never answer.
    private static OpenZip Open(string path)
    {
        if (ApiSecurity.ReadHead(path, 2) is not [(byte)'P', (byte)'K']) throw new InvalidDataException(Reasons.BadZip);
        var file = new ListingLimit(new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete));
        try
        {
            var z = new ZipArchive(file, ZipArchiveMode.Read);
            _ = z.Entries;
            file.Left = long.MaxValue;
            return new OpenZip(z);
        }
        catch { file.Dispose(); throw; }
    }
    private sealed record OpenZip(ZipArchive Archive) : IDisposable { public void Dispose() => Archive.Dispose(); }

    // the zip's file, giving at most Left bytes (MaxListingBytes until its entries are listed)
    private sealed class ListingLimit(FileStream file) : Stream
    {
        public long Left = MaxListingBytes;
        public override int Read(Span<byte> b)
        {
            int n = file.Read(b);
            if ((Left -= n) < 0) throw new InvalidDataException(Reasons.TooMany);
            return n;
        }
        public override int Read(byte[] b, int offset, int count) => Read(b.AsSpan(offset, count));
        public override long Seek(long offset, SeekOrigin origin) => file.Seek(offset, origin);
        public override long Position { get => file.Position; set => file.Position = value; }
        public override long Length => file.Length;
        public override bool CanRead => true;
        public override bool CanSeek => true;
        public override bool CanWrite => false;
        public override void Flush() { }
        public override void SetLength(long value) => throw new NotSupportedException();
        public override void Write(byte[] b, int offset, int count) => throw new NotSupportedException();
        protected override void Dispose(bool disposing) { if (disposing) file.Dispose(); base.Dispose(disposing); }
    }

    // The whole zip checked (paths, links, count, stated size), then its LivelyInfo.json read. `files`: its files by their path
    // in it, '/'-separated, in any case (a package made on Windows may name one with backslashes or another case).
    private static Read Check(ZipArchive z, string name, out Dictionary<string, ZipArchiveEntry> files)
    {
        files = new(StringComparer.OrdinalIgnoreCase);
        string? bad = z.Entries.Count > MaxEntries ? Reasons.TooMany : null;
        long total = 0;
        foreach (var e in z.Entries)
        {
            if (Rel(e.FullName) is not { } rel) { bad ??= Reasons.ZipPath; continue; }
            if (((e.ExternalAttributes >> 16) & 0xF000) == 0xA000) { bad ??= Reasons.ZipLink; continue; }
            if (e.Length < 0 || (total += e.Length) > MaxBytes) bad ??= Reasons.TooBig;
            if (e.FullName[^1] is '/' or '\\') continue;
            if (!files.TryAdd(rel, e)) bad ??= Reasons.ZipTwice;
        }
        if (!files.TryGetValue(InfoName, out var infoEntry)) return new Read(null, name, Reasons.NotLively, false);
        Info? info = null;
        try
        {
            using var ms = new MemoryStream();
            long left = MaxInfoBytes;
            Copy(infoEntry, ms, ref left);
            info = Parse(ms.ToArray());
        }
        catch (InvalidDataException) { }
        string title = info != null ? TitleOf(info, name) : name;
        if (bad != null) return new Read(null, title, bad);
        if (info == null) return new Read(null, title, Reasons.BadInfo);
        var (kind, why) = KindOf(info);
        if (why != null) return new Read(null, title, why);
        if (info.Absolute || Rel(info.File) is not { } file) return new Read(null, title, Reasons.Outside);
        if (!files.TryGetValue(file, out var media)) return new Read(null, title, Reasons.Missing);
        if (HeadOf(media) is not { } head) return new Read(null, title, Reasons.BadZip);
        if (!ApiSecurity.HeadIsMedia(head, kind != "video")) return new Read(null, title, Reasons.FileKind);
        var all = files;
        string? Picture(string? rel) => Rel(rel) is { } r && all.TryGetValue(r, out var e) && e.Length <= MaxPictureBytes
            && HeadOf(e) is { } start && ApiSecurity.HeadIsMedia(start, picture: true) ? r : null;
        return new Read(new Package(kind!, title, file, Picture(info.Thumbnail), Picture(info.Preview), info.Author, info.Desc, PageOf(info.Contact)),
            title, null);
    }

    // an entry's first bytes; null when its data is damaged or packed in a way .NET can't unpack
    private static byte[]? HeadOf(ZipArchiveEntry e)
    {
        try
        {
            using var s = e.Open();
            var b = new byte[4096];
            return b[..s.ReadAtLeast(b, b.Length, throwOnEndOfStream: false)];
        }
        catch (Exception x) when (x is InvalidDataException or NotSupportedException) { return null; }
    }

    // a path relative to the package with no way out of it, '/'-separated ("" = the package itself); else null
    private static string? Rel(string? p)
    {
        if (string.IsNullOrWhiteSpace(p) || p.Contains('\0')) return null;
        var n = p.Trim().Replace('\\', '/');
        if (n.StartsWith('/') || (n.Length >= 2 && n[1] == ':')) return null;
        var parts = n.Split('/', StringSplitOptions.RemoveEmptyEntries);
        return parts.Contains("..") ? null : string.Join('/', parts.Where(x => x != "."));
    }

    // the library's kind of the package's wallpaper file, or the reason it is skipped
    private static (string? Kind, string? Reason) KindOf(Info i)
    {
        string ext = Path.GetExtension(i.File).ToLowerInvariant();
        return i.Application || ext == ".exe" ? (null, Reasons.App)
            : i.File.Contains("://") ? (null, Reasons.Address)
            : ext is ".html" or ".htm" ? (null, Reasons.Web)
            : FolderScanner.KindOf(i.File) is { } kind ? (kind, null)
            : (null, Reasons.FileKind);
    }

    private sealed record Info(string File, bool Application, bool Absolute, string? Title, string? Thumbnail, string? Preview, string? Author,
        string? Desc, string? Contact);

    // LivelyInfo.json's fields (keys in any case); null when it isn't a JSON object that names a wallpaper file
    private static Info? Parse(byte[] bytes)
    {
        try
        {
            // Windows editors write a byte-order mark, which the parser refuses
            var json = bytes.AsMemory(bytes is [0xEF, 0xBB, 0xBF, ..] ? 3 : 0);
            using var doc = JsonDocument.Parse(json, new JsonDocumentOptions { AllowTrailingCommas = true, CommentHandling = JsonCommentHandling.Skip });
            if (doc.RootElement.ValueKind != JsonValueKind.Object) return null;
            var o = new Dictionary<string, JsonElement>(StringComparer.OrdinalIgnoreCase);
            foreach (var p in doc.RootElement.EnumerateObject()) o.TryAdd(p.Name, p.Value);
            string? S(string k, int max) => o.TryGetValue(k, out var v) && v.ValueKind == JsonValueKind.String ? Clean(v.GetString()!, max) : null;
            if (S("FileName", 1024) is not { } file) return null;
            bool app = o.TryGetValue("Type", out var t) && t.ValueKind == JsonValueKind.Number && t.TryGetInt32(out var n) && n == 0;
            return new Info(file, app, o.TryGetValue("IsAbsolutePath", out var a) && a.ValueKind == JsonValueKind.True,
                S("Title", 120), S("Thumbnail", 1024), S("Preview", 1024), S("Author", 200), S("Desc", 4000), S("Contact", 1024));
        }
        catch (Exception e) when (e is JsonException or InvalidOperationException) { return null; } // a string of broken UTF-16 throws the second
    }

    // a package's text as plain text: no control characters, at most `max` characters, null when empty
    private static string? Clean(string s, int max)
    {
        var b = new StringBuilder(Math.Min(s.Length, max));
        foreach (var c in s.Take(max)) b.Append(char.IsControl(c) ? ' ' : c);
        return b.ToString().Trim() is { Length: > 0 } r ? r : null;
    }

    private static string TitleOf(Info i, string fallback) =>
        LibraryService.SanitizeName(i.Title ?? "") is { Length: > 0 } t ? t : fallback;

    private static string? PageOf(string? contact) =>
        Uri.TryCreate(contact, UriKind.Absolute, out var u) && (u.Scheme == Uri.UriSchemeHttps || u.Scheme == Uri.UriSchemeHttp) && u.UserInfo.Length == 0
            ? u.AbsoluteUri : null;
}
