using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Net;
using System.Net.Http;
using System.Net.Sockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Threading.Tasks;
using Liascape.Helpers;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.FileProviders;

namespace Liascape.Web;

#pragma warning disable CA1416 // Unix file modes: this backend is Linux-only

// The loopback API is the app's own. Loopback is NOT private:
// every web page open in the user's browser can send requests to 127.0.0.1 (and read the answers when CORS lets it, or
// via DNS rebinding), and every other local user can connect. So (.claude/rules/backend/api.md § Security):
//  • a secret token in ~/.config/liascape/serve.token (0600, beside serve.port) on every request — header
//    X-Liascape-Token, or ?token= on a GET (an <img>/<video> src, the WebSocket) — the static UI files and /health excepted;
//  • the Host header must be 127.0.0.1:<port> / localhost:<port> (DNS rebinding: a foreign name pointing at us);
//  • a cross-origin request only from the dev UI's origin (Vite :5173 — only while this backend serves no UI itself) or
//    LIASCAPE_DEV_ORIGINS; any other Origin is refused outright;
//  • the media listener (the API's port + 1) answers only GET/HEAD of the media routes, every response sandboxed: it is
//    its own origin so the browser gives it its own 6 connections, never a way into the API;
//  • local files only from where the app keeps / finds wallpapers (MediaAllowed), remote fetches only to public addresses
//    (PublicOnlyHttp — the image proxy never reaches the LAN or this machine).
public static class ApiSecurity
{
    public const string Header = "X-Liascape-Token";
    public const string Query = "token";
    // On every answer, refusals too: the CLI's keybind forward (ActionForward, scripts/liascape) reads from it that a liascape
    // backend answered (it may have acted: never run the action again), not something else that took the port since one crashed
    public const string BackendHeader = "X-Liascape-Backend";

    private static string ConfigDir => AppDirs.Config;
    public static string TokenPath => Path.Combine(ConfigDir, "serve.token");

    private static byte[] _token = [];
    private static readonly Regex TokenShape = new("^[A-Za-z0-9_-]{43}$", RegexOptions.Compiled);

    // serve's startup, before Kestrel listens. The token in the file is reused while it's well-formed and private (0600): a
    // backend restarted under an open page (dotnet watch, the matrix's restart cells) keeps answering it; the Electron shell
    // deletes the file before it starts its own backend, so every app launch gets a fresh one.
    public static void InitToken()
    {
        string? tok = null;
        try
        {
            if (File.Exists(TokenPath)
                && (File.GetUnixFileMode(TokenPath) & (UnixFileMode.GroupRead | UnixFileMode.GroupWrite | UnixFileMode.OtherRead | UnixFileMode.OtherWrite)) == 0)
            {
                var t = File.ReadAllText(TokenPath).Trim();
                if (TokenShape.IsMatch(t)) tok = t;
            }
        }
        catch { }
        tok ??= Base64Url(RandomNumberGenerator.GetBytes(32));
        _token = Encoding.ASCII.GetBytes(tok);
        EnsurePrivateDir(ConfigDir);
        WritePrivate(TokenPath, tok + "\n");
    }

    // CLI side (ActionForward): what a running backend expects; null when there's no file.
    public static string? ReadToken()
    {
        try { var t = File.ReadAllText(TokenPath).Trim(); return t.Length > 0 ? t : null; } catch { return null; }
    }

    public static void EnsurePrivateDir(string dir)
    {
        if (!Directory.Exists(dir)) Directory.CreateDirectory(dir, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
    }

    // temp file created 0600 (never readable by others, not even for a moment) and renamed over `path`
    public static void WritePrivate(string path, string text)
    {
        var dir = Path.GetDirectoryName(Path.GetFullPath(path))!;
        Directory.CreateDirectory(dir);
        var tmp = Path.Combine(dir, $".{Path.GetFileName(path)}.{Environment.ProcessId}.{Guid.NewGuid():N}.tmp");
        try
        {
            using (var fs = new FileStream(tmp, new FileStreamOptions
            {
                Mode = FileMode.CreateNew, Access = FileAccess.Write,
                UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite,
            }))
            using (var w = new StreamWriter(fs, new UTF8Encoding(false))) w.Write(text);
            File.Move(tmp, path, overwrite: true);
        }
        finally { try { if (File.Exists(tmp)) File.Delete(tmp); } catch { } }
    }

    private static string Base64Url(byte[] b) => Convert.ToBase64String(b).TrimEnd('=').Replace('+', '-').Replace('/', '_');

    private static bool TokenOk(string? presented) =>
        presented is { Length: > 0 } && _token.Length > 0
        && CryptographicOperations.FixedTimeEquals(Encoding.ASCII.GetBytes(presented), _token);

    // ---- origins -----------------------------------------------------------------------------------------------------
    // The dev UI (Vite) lives on another origin; it's allowed only while this backend serves no UI of its own (no
    // LIASCAPE_UI_DIR: `dotnet watch -- serve`, `dotnet run -- serve`) — production loads the UI same-origin and allows
    // none. LIASCAPE_DEV_ORIGINS (comma list) adds more ("null" = a file:// page — the UI matrix's restart:initDown).
    private static HashSet<string> _devOrigins = new(StringComparer.OrdinalIgnoreCase);

    public static void InitOrigins(bool servesUi)
    {
        var set = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        if (!servesUi) { set.Add("http://localhost:5173"); set.Add("http://127.0.0.1:5173"); }
        foreach (var o in (Environment.GetEnvironmentVariable("LIASCAPE_DEV_ORIGINS") ?? "").Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries))
            set.Add(o.TrimEnd('/'));
        _devOrigins = set;
    }

    // ---- the two listeners ------------------------------------------------------------------------------------------
    // Chromium opens at most 6 HTTP/1.1 connections per host:port, and slow media loads (the /img proxy behind a slow
    // site, a full-size <video>) can hold all six: every API call — a search, a reload, a click — then queues behind them.
    // So media gets a listener of its own at the API's port + 1: another origin, its own pool. The page derives it from the
    // API's port (api/client.ts MEDIA), so no restart, reload or extra request is needed to find it. Not a second hostname
    // on one port: `localhost` resolves to ::1 first in Chromium, where another local user could listen and collect the
    // token from media URLs, and `localhost:<port>` already counts as the API's own origin. Guard: matrix browse:mediaPool.
    public static int ApiPort { get; private set; }
    public static int MediaPort { get; private set; }
    public static readonly string[] MediaRoutes = ["/media", "/clip", "/img", "/anim", "/still"];

    // LIASCAPE_PORT pinned → that port and the next (both must be free: Kestrel fails loudly, the shell retries on random
    // ones); else a random free port whose next one is free too. The probe sockets close before Kestrel binds (a tiny
    // window: a local listener grabbing exactly one of them makes the start fail, never a silent mix-up).
    public static (int Api, int Media) PickPorts(int fixedApi)
    {
        if (fixedApi > 0)
        {
            if (fixedApi >= 65535) throw new ArgumentOutOfRangeException(nameof(fixedApi), "LIASCAPE_PORT must leave room for the media port (port + 1)");
            return Use(fixedApi);
        }
        for (int i = 0; i < 64; i++)
        {
            int p;
            using (var a = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp))
            {
                a.Bind(new IPEndPoint(IPAddress.Loopback, 0));
                p = ((IPEndPoint)a.LocalEndPoint!).Port;
                if (p >= 65535 || !CanBind(p + 1)) continue;
            }
            return Use(p);
        }
        throw new IOException("no two adjacent free loopback ports for the API and its media listener");

        static (int, int) Use(int p) { ApiPort = p; MediaPort = p + 1; return (p, p + 1); }
        static bool CanBind(int port)
        {
            try { using var s = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp); s.Bind(new IPEndPoint(IPAddress.Loopback, port)); return true; }
            catch (SocketException) { return false; }
        }
    }

    public static bool IsMediaRoute(string path) => Array.IndexOf(MediaRoutes, path) >= 0;

    private static bool HostOk(string host, int port) =>
        string.Equals(host, $"127.0.0.1:{port}", StringComparison.OrdinalIgnoreCase)
        || string.Equals(host, $"localhost:{port}", StringComparison.OrdinalIgnoreCase);

    // ---- the middleware ------------------------------------------------------------------------------------------------
    // First in the pipeline. `ui` = the static UI's file provider (its files need no token: they're the public bundle, and
    // the page they make gets the token from its URL — app/shell/main.js).
    public static async Task Guard(HttpContext ctx, Func<Task> next, IFileProvider? ui)
    {
        var req = ctx.Request; var res = ctx.Response;
        res.Headers[BackendHeader] = "1";
        int port = ctx.Connection.LocalPort;
        bool mediaListener = port == MediaPort && MediaPort > 0;
        // DNS rebinding: evil.example resolving to 127.0.0.1 arrives with Host: evil.example:<port>
        if (!HostOk(req.Host.Value ?? "", port)) { await Refuse(ctx, 403, "unexpected Host header"); return; }

        res.Headers["X-Content-Type-Options"] = "nosniff";
        res.Headers["X-Frame-Options"] = "DENY";
        var path = req.Path.Value ?? "/";
        bool get = HttpMethods.IsGet(req.Method) || HttpMethods.IsHead(req.Method);
        // served bytes from disk / the internet: never a document with this origin's rights, should one be opened
        if (mediaListener || IsMediaRoute(path)) res.Headers["Content-Security-Policy"] = "sandbox; default-src 'none'";
        // the media origin is media only: no API route, no UI file, no WebSocket, no write, no preflight
        if (mediaListener && !(get && IsMediaRoute(path))) { await Refuse(ctx, 404, "the media origin serves only GET /media /clip /img /anim /still"); return; }

        var origin = req.Headers.Origin.ToString();
        if (origin.Length > 0)
        {
            // the app's own page is the API's origin; on the media listener it is a cross-origin caller like the dev UI
            bool appOrigin = HostOk(OriginHost(origin) ?? "", ApiPort > 0 ? ApiPort : port);
            if (!appOrigin && !_devOrigins.Contains(origin.TrimEnd('/'))) { await Refuse(ctx, 403, "origin not allowed"); return; }
            if (!appOrigin || mediaListener)
            {
                // the dev UI's calls, and on the media listener the app's own <video crossorigin> (the transition preview
                // draws it into WebGL); a plain <img>/<video> sends no Origin at all
                res.Headers["Access-Control-Allow-Origin"] = origin;
                res.Headers.Append("Vary", "Origin");
            }
            if (!appOrigin && HttpMethods.IsOptions(req.Method) && req.Headers.ContainsKey("Access-Control-Request-Method"))
            {
                // a preflight never carries the token (no custom header values) — answered here, before the token check
                res.Headers["Access-Control-Allow-Methods"] = "GET, POST, OPTIONS";
                res.Headers["Access-Control-Allow-Headers"] = $"Content-Type, X-Liascape-Client, {Header}";
                res.Headers["Access-Control-Max-Age"] = "7200";
                res.StatusCode = 204;
                return;
            }
        }

        bool open = !mediaListener && get && (path == "/health" || IsUiFile(ui, path));
        if (!open)
        {
            string? presented = req.Headers[Header].FirstOrDefault();
            // a query token only on a GET: an <img>/<video> src and the WebSocket can't send headers; a write must use the
            // header (a page on another origin can't set one without a preflight it doesn't pass)
            if (string.IsNullOrEmpty(presented) && get) presented = req.Query[Query].FirstOrDefault();
            if (!TokenOk(presented)) { await Refuse(ctx, 401, $"missing or wrong API token ({Header}; see ~/.config/liascape/serve.token)"); return; }
        }
        await next();
    }

    private static string? OriginHost(string origin) =>
        Uri.TryCreate(origin, UriKind.Absolute, out var u) && u.Scheme == "http" ? $"{u.Host}:{u.Port}" : null;

    private static bool IsUiFile(IFileProvider? ui, string path)
    {
        if (ui == null) return false;
        if (path == "/") return true;
        if (path.Contains("..", StringComparison.Ordinal)) return false;
        try { var f = ui.GetFileInfo(path); return f.Exists && !f.IsDirectory; } catch { return false; }
    }

    private static async Task Refuse(HttpContext ctx, int status, string error)
    {
        ctx.Response.StatusCode = status;
        await ctx.Response.WriteAsJsonAsync(new { error });
    }

    // ---- local files ---------------------------------------------------------------------------------------------------
    // /media, /clip, /anim and /still (local), /library/duration and /open's reveal: only paths where the app keeps or finds
    // wallpapers — its data dir (the library, incl. its links into Steam's folders), its caches, the Wallpaper Engine
    // Workshop folder from the settings. Never a `..` segment (a lexical check can't see where `..` lands after a symlink —
    // the library's workshop items ARE symlinks); symlinks inside the roots are followed (the app made them).
    public static bool MediaAllowed(string? path)
    {
        if (string.IsNullOrEmpty(path) || path[0] != '/' || path.Contains('\0')) return false;
        if (path.Split('/').Any(s => s == "..")) return false;
        string full;
        try { full = Path.GetFullPath(path); } catch { return false; }
        bool Under(bool fresh) => MediaRoots(fresh).Any(r => full == r || full.StartsWith(r + "/", StringComparison.Ordinal));
        // a miss re-reads the Workshop folder first: just changed in Settings, the cached one would leave its thumbnails blank
        return Under(fresh: false) || Under(fresh: true);
    }

    private static (DateTime At, string? Folder) _weFolder;
    private static IEnumerable<string> MediaRoots(bool fresh)
    {
        var home = Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        var xdgCache = Environment.GetEnvironmentVariable("XDG_CACHE_HOME");
        var roots = new List<string>
        {
            AppDirs.Data,
            Path.Combine(home, ".cache", "liascape"),
        };
        if (!string.IsNullOrEmpty(xdgCache)) roots.Add(Path.Combine(xdgCache, "liascape"));
        // the settings are read per request elsewhere; a grid asks /media per card, so the folder is cached 2 s
        var we = _weFolder;
        if (fresh || DateTime.UtcNow - we.At > TimeSpan.FromSeconds(2))
        {
            we = (DateTime.UtcNow, SettingsService.Load().WorkshopFolder);
            _weFolder = we;
        }
        if (!string.IsNullOrWhiteSpace(we.Folder) && we.Folder.StartsWith('/')) roots.Add(we.Folder);
        foreach (var r in roots)
        {
            string full;
            try { full = Path.GetFullPath(r).TrimEnd('/'); } catch { continue; }
            if (full.Length > 1) yield return full; // never "/" (a WorkshopFolder of "/" would open everything)
        }
    }

    // ---- a library file opened in the user's own app (POST /open/media) ----------------------------------------------
    // xdg-open dispatches by MIME type, and a file it takes for a .desktop entry, a script or an executable can run code —
    // so only a video or a picture (a GIF included), decided by name AND by content, under the media roots once every
    // symlink is resolved:
    //  • MediaAllowed (the lexical check), then realpath() of the whole path re-checked against the roots' own realpaths,
    //    the watched folders' and Steam's own Workshop folders' (a local/<id> link follows its item to another Steam library:
    //    LibraryService.FollowMovedLinks; a link inside the library may point anywhere; a root that is itself a link —
    //    ~/.steam/steam, a Workshop folder the user linked to another drive — still matches);
    //  • a regular file (opened O_NONBLOCK: a FIFO can't hang the request), its extension — and its resolved name's — in one
    //    family below;
    //  • its first bytes that family's: a video container's for a video name, a PNG / JPEG / WebP / GIF header for a picture
    //    name (a preview saved under another picture's extension is common, and opens in the same viewer), and no
    //    desktop-entry group in its head (shared-mime-info finds "[Desktop Entry]" in the first 32 bytes, whatever the name).
    // Returns the resolved path to hand to xdg-open (an argument list, never a shell), else null.
    // Guard: scripts/test-item-actions.sh § open.
    private static readonly HashSet<string> OpenVideoExts = new(StringComparer.Ordinal) { ".mp4", ".webm", ".mkv", ".mov", ".m4v", ".avi" };
    private static readonly HashSet<string> OpenImageExts = new(StringComparer.Ordinal) { ".png", ".jpg", ".jpeg", ".webp", ".gif" };
    public static string? OpenableMedia(string? path)
    {
        if (!MediaAllowed(path)) return null;
        string ext = Path.GetExtension(path!).ToLowerInvariant();
        bool image = OpenImageExts.Contains(ext);
        if (!image && !OpenVideoExts.Contains(ext)) return null;
        if (RealPath(path!) is not { } real) return null;
        // the real file's own name must pass too: a link named .mp4 to a .desktop is still a .desktop to xdg-open's MIME lookup
        if (!(image ? OpenImageExts : OpenVideoExts).Contains(Path.GetExtension(real).ToLowerInvariant())) return null;
        bool under = MediaRoots(fresh: true).Concat(WatchedRoots()).Concat(WorkshopDownloader.SteamWorkshopRoots("")).Select(RealPath)
            .Any(r => r != null && r.Length > 1 && real.StartsWith(r + "/", StringComparison.Ordinal));
        if (!under) return null;
        var head = ReadHead(real, 4096);
        if (head == null) return null;
        if (image ? !IsImage(head) : !IsVideoContainer(head)) return null;
        if (Contains(head, "[Desktop") || Contains(head, "[KDE Desktop")) return null;
        return real;
    }

    // An item a watched folder brought in is a link into that folder (Web/FolderWatch.cs), so the folders the user keeps in
    // the library count as roots for where a library path may resolve, like the library's own. Read per call: a folder taken
    // off the list stops counting at once. Only the resolved target widens: the path asked for is still a library path
    // (MediaAllowed), and a one-off import's link to anywhere else still resolves outside every root.
    // Guard: scripts/test-folder-import.sh § open
    private static IEnumerable<string> WatchedRoots() =>
        SettingsService.Load().WatchedFolders.Select(w => w.Path).Where(p => p.StartsWith('/'));

    // A downloaded file's first bytes are its family's, as /open/media reads them (an import from a link: the server's
    // Content-Type is only its word, and a page served as video/mp4 would land as a wallpaper that never plays).
    // Guard: scripts/test-item-actions.sh § link "a page served as video/mp4"
    public static bool HeadIsMedia(string path, bool picture) => ReadHead(path, 4096) is { } head && HeadIsMedia(head, picture);

    // the same of bytes already read (a zip's entry: Helpers/LivelyPackage.cs)
    public static bool HeadIsMedia(byte[] head, bool picture)
    {
        return (picture ? IsImage(head) : IsVideoContainer(head)) && !Contains(head, "[Desktop") && !Contains(head, "[KDE Desktop");
    }

    private static bool IsImage(byte[] b)
    {
        if (b.Length < 12) return false;
        if (b[0] == 'G' && b[1] == 'I' && b[2] == 'F' && b[3] == '8' && (b[4] == '7' || b[4] == '9') && b[5] == 'a') return true;
        if (b.AsSpan(0, 8).SequenceEqual(new byte[] { 0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A })) return true; // PNG
        if (b[0] == 0xFF && b[1] == 0xD8 && b[2] == 0xFF) return true; // JPEG (SOI + a marker)
        return Encoding.ASCII.GetString(b, 0, 4) == "RIFF" && Encoding.ASCII.GetString(b, 8, 4) == "WEBP";
    }
    private static readonly string[] IsoBoxes = ["ftyp", "moov", "mdat", "wide", "free", "skip"];
    private static bool IsVideoContainer(byte[] b)
    {
        if (b.Length < 12) return false;
        // Matroska / WebM: the EBML magic
        if (b[0] == 0x1A && b[1] == 0x45 && b[2] == 0xDF && b[3] == 0xA3) return true;
        // AVI: RIFF....AVI
        if (Encoding.ASCII.GetString(b, 0, 4) == "RIFF" && Encoding.ASCII.GetString(b, 8, 4) == "AVI ") return true;
        // MP4 / MOV / M4V (ISO base media): a first box with a real size and a known type
        uint size = (uint)(b[0] << 24 | b[1] << 16 | b[2] << 8 | b[3]);
        return (size >= 8 || size == 1) && IsoBoxes.Contains(Encoding.ASCII.GetString(b, 4, 4));
    }
    private static bool Contains(byte[] hay, string needle)
    {
        var n = Encoding.ASCII.GetBytes(needle);
        return hay.AsSpan().IndexOf(n) >= 0;
    }

    [System.Runtime.InteropServices.DllImport("libc", SetLastError = true)] private static extern IntPtr realpath(string path, IntPtr resolved);
    [System.Runtime.InteropServices.DllImport("libc")] private static extern void free(IntPtr p);
    [System.Runtime.InteropServices.DllImport("libc", SetLastError = true)] private static extern int open(string path, int flags);
    private const int O_RDONLY = 0, O_NONBLOCK = 0x800, O_CLOEXEC = 0x80000; // the same on x86-64 and arm64

    internal static string? RealPath(string path)
    {
        if (string.IsNullOrEmpty(path) || path.Contains('\0')) return null;
        IntPtr p = realpath(path, IntPtr.Zero);
        if (p == IntPtr.Zero) return null;
        try { return System.Runtime.InteropServices.Marshal.PtrToStringUTF8(p); } finally { free(p); }
    }

    // The first `max` bytes of a regular file, else null (a directory, a FIFO, a socket or a device reads as an error or empty).
    internal static byte[]? ReadHead(string path, int max)
    {
        int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
        if (fd < 0) return null;
        using var h = new Microsoft.Win32.SafeHandles.SafeFileHandle((IntPtr)fd, ownsHandle: true);
        try
        {
            if (!File.Exists(path)) return null; // false for a directory
            var buf = new byte[max];
            int n = RandomAccess.Read(h, buf, 0);
            return n <= 0 ? null : buf[..n];
        }
        catch { return null; }
    }

    // ---- remote fetches --------------------------------------------------------------------------------------------------
    // The image proxy (/img) and the remote /anim + /still fetch what the page names: http(s) only, and only to public
    // addresses — never this machine or the LAN (a page could otherwise make the backend fetch the router's admin page, a
    // local service, cloud metadata). Checked twice: up front (a clear 403) and at every connect (DNS rebinding between the
    // two, a redirect to a private address). No proxy: a local proxy would be refused by the same rule.
    // `redirects: false` hands a redirect back to the caller (an import from a link follows them itself, checking each one);
    // `loopbackToo`: this machine as well (Helpers/LinkImport.cs AddressAllowed, hermetic tests only)
    public static HttpClient PublicOnlyHttp(TimeSpan timeout, bool redirects = true, bool loopbackToo = false) => new(new SocketsHttpHandler
    {
        UseProxy = false,
        AllowAutoRedirect = redirects,
        ConnectCallback = (ctx, ct) => ConnectPublic(ctx, ct, loopbackToo, $"fetch {ctx.InitialRequestMessage.RequestUri}"),
    }) { Timeout = timeout };

    // A handler's connect that reaches public addresses only (loopback too when `loopbackToo`): every address the host
    // resolves to must pass, and the socket is opened to one of those same addresses, so a redirect or a rebinding answer
    // to this machine or the LAN is refused here, whatever the caller checked before. `what` names the call in a test's
    // refusal line (TestNetwork.Check).
    public static async ValueTask<Stream> ConnectPublic(SocketsHttpConnectionContext ctx, CancellationToken ct, bool loopbackToo, string what)
    {
        Liascape.Helpers.TestNetwork.Check(what, ctx.DnsEndPoint.Host);
        var addrs = await ResolvePublic(ctx.DnsEndPoint.Host, ct, loopbackToo)
            ?? throw new HttpRequestException($"refused: {ctx.DnsEndPoint.Host} is not a public address");
        Exception? last = null;
        foreach (var a in addrs)
        {
            var s = new Socket(a.AddressFamily, SocketType.Stream, ProtocolType.Tcp) { NoDelay = true };
            try { await s.ConnectAsync(new IPEndPoint(a, ctx.DnsEndPoint.Port), ct); return new NetworkStream(s, ownsSocket: true); }
            catch (Exception e) { s.Dispose(); last = e; }
        }
        throw last ?? new HttpRequestException("no address");
    }

    // hermetic tests only (LIASCAPE_TEST_MEDIA_LOOPBACK=1): /img and the remote /anim and /still may reach this machine's
    // loopback too, where a test's fake image server listens (scripts/test-card-pictures.sh); never the LAN
    public static bool MediaLoopbackForTests => Environment.GetEnvironmentVariable("LIASCAPE_TEST_MEDIA_LOOPBACK") == "1";

    // null = refuse (not http(s), unresolvable, or ANY of its addresses is not public)
    public static async Task<string?> CheckPublicUrl(string? url, CancellationToken ct = default, bool loopbackToo = false)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var u) || (u.Scheme != "http" && u.Scheme != "https")) return "only http(s) URLs";
        return await ResolvePublic(u.IdnHost, ct, loopbackToo) == null ? $"{u.Host} is not a public address" : null;
    }

    private static async Task<IPAddress[]?> ResolvePublic(string host, CancellationToken ct, bool loopbackToo = false)
    {
        IPAddress[] addrs;
        try { addrs = IPAddress.TryParse(host.Trim('[', ']'), out var ip) ? [ip] : await Lookup(host, ct); }
        catch { return null; }
        return addrs.Length > 0 && addrs.All((a) => Liascape.Helpers.LinkImport.AddressAllowed(a, loopbackToo)) ? addrs : null;
    }

    // PERF: a host's addresses, looked up at most once a minute and shared by every request asking meanwhile. Every card
    // picture names the same CDN host, and a lookup per request (the up-front check, then each connect) put each picture
    // behind the system resolver, whose lost answer costs its 5 s timeout: the media origin's 6 browser connections then sat
    // those seconds out together while the page's other pictures waited in line (slow /still and /anim answers at 5, 10, 15 s
    // exactly). The addresses checked are the ones connected to (the connect reads the same entry), so keeping them never
    // lets a rebinding answer in between. A failed lookup isn't kept. Guard: scripts/test-card-pictures.sh "lookups".
    private const long DnsKeepMs = 60_000;
    private static readonly Dictionary<string, (Task<IPAddress[]> Lookup, long At)> _dns = new(StringComparer.OrdinalIgnoreCase);
    private static Task<IPAddress[]> Lookup(string host, CancellationToken ct)
    {
        Task<IPAddress[]> t;
        lock (_dns)
        {
            var now = Environment.TickCount64;
            if (!_dns.TryGetValue(host, out var e) || e.Lookup.IsFaulted || e.Lookup.IsCanceled || now - e.At > DnsKeepMs)
                _dns[host] = e = (Dns.GetHostAddressesAsync(host), now); // shared: one asker leaving never cancels it for the rest
            t = e.Lookup;
        }
        return t.WaitAsync(ct);
    }

    public static bool IsPublic(IPAddress a)
    {
        if (a.IsIPv4MappedToIPv6) a = a.MapToIPv4();
        if (a.AddressFamily == AddressFamily.InterNetwork)
        {
            var b = a.GetAddressBytes();
            return !(b[0] == 0 || b[0] == 10 || b[0] == 127 || b[0] >= 224
                || (b[0] == 100 && b[1] >= 64 && b[1] < 128)     // CGNAT
                || (b[0] == 169 && b[1] == 254)                  // link-local (cloud metadata)
                || (b[0] == 172 && b[1] >= 16 && b[1] < 32)
                || (b[0] == 192 && b[1] == 168)
                || (b[0] == 192 && b[1] == 0 && b[2] == 0)
                // the documentation ranges, TEST-NET-1/2/3 (each exactly a /24: its neighbours are public). Guard:
                // scraper-selftest "link: the addresses a link may reach"
                || (b[0] == 192 && b[1] == 0 && b[2] == 2) || (b[0] == 198 && b[1] == 51 && b[2] == 100) || (b[0] == 203 && b[1] == 0 && b[2] == 113)
                || (b[0] == 198 && (b[1] == 18 || b[1] == 19)));
        }
        if (a.AddressFamily == AddressFamily.InterNetworkV6)
        {
            if (a.Equals(IPAddress.IPv6Loopback) || a.Equals(IPAddress.IPv6None) || a.IsIPv6LinkLocal || a.IsIPv6SiteLocal || a.IsIPv6Multicast) return false;
            var b = a.GetAddressBytes();
            if ((b[0] & 0xfe) == 0xfc) return false;             // unique local fc00::/7
            // NAT64 (wraps an IPv4): 64:ff9b::/32 holds both its well-known /96 and its local-use 64:ff9b:1::/48
            if (b[0] == 0 && b[1] == 0x64 && b[2] == 0xff && b[3] == 0x9b) return false;
            if (b[0] == 0x20 && b[1] == 0x01 && b[2] == 0x0d && b[3] == 0xb8) return false; // documentation 2001:db8::/32
            return true;
        }
        return false;
    }
}
