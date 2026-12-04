using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using Liascape.Models;

namespace Liascape.Helpers;

// "Show a tray icon" (AppSettings.ShowTrayIcon): liascape-tray (src/tray/), a small native helper that speaks
// StatusNotifierItem + dbusmenu on the session bus and drives this API (the token, /events, /action), and the CLI while
// no backend runs. It costs next to nothing with the window closed, so it outlives the backend on purpose, like the
// player: started detached (setsid, its own systemd scope when the user manager is known to take one), stdio to
// liascape-tray.log. One per user: it holds an flock on tray.lock (the config dir, beside serve.port) with its pid in it,
// and a second one exits. serve's start and every /settings change of the setting call Sync: on → started unless one
// runs, off → the running one SIGTERMed. A tray that finds the backend gone keeps its icon and its menu, runs its
// entries through the CLI, and reconnects when serve.port is written again.
// Never started without an explicit DBUS_SESSION_BUS_ADDRESS: the bus's fallback ($XDG_RUNTIME_DIR/bus) is the desktop's
// own, which a hermetic test keeps, so a test backend would put its icon in the user's bar.
// Guard: scripts/test-tray.sh
public static class TrayHelper
{
    [DllImport("libc", SetLastError = true)] private static extern int kill(int pid, int sig);
    [DllImport("libc", SetLastError = true)] private static extern int open([MarshalAs(UnmanagedType.LPUTF8Str)] string path, int flags);
    [DllImport("libc", SetLastError = true)] private static extern int flock(int fd, int op);
    [DllImport("libc", SetLastError = true)] private static extern nint read(int fd, byte[] buf, nint count);
    [DllImport("libc")] private static extern int close(int fd);
    private static readonly object Gate = new();
    public static string LockPath => Path.Combine(AppDirs.Config, "tray.lock");
    private static string LogPath => Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.UserProfile), ".cache", "liascape", "liascape-tray.log");

    // Brings the helper in line with the setting; what it did, for the log
    public static string Sync(AppSettings s)
    {
        string said;
        lock (Gate)
        {
            var pid = RunningPid();
            if (!s.ShowTrayIcon)
            {
                if (pid is not int p) return "off";
                kill(p, 15);
                said = $"stopped (pid {p})";
            }
            else if (pid is int p) said = $"running (pid {p})";
            else said = Start();
        }
        Console.WriteLine($"tray: {said}");
        return said;
    }

    // The pid holding tray.lock, null when no tray runs. The lock is tried, never waited for: a tray that starts at that
    // moment retries its own (src/tray/src/main.rs `single_instance`). Through libc, not a FileStream: .NET takes an flock
    // of its own on every open (LOCK_SH for a read), which a tray's LOCK_EX refuses, so a FileStream can't read the pid of
    // the very tray it found.
    public static int? RunningPid()
    {
        const int O_RDONLY = 0, O_CLOEXEC = 0x80000, LOCK_SH = 1, LOCK_NB = 4;
        int fd = open(LockPath, O_RDONLY | O_CLOEXEC);
        if (fd < 0) return null;
        try
        {
            if (flock(fd, LOCK_SH | LOCK_NB) == 0) return null; // nobody holds it (closing lets go of ours)
            var buf = new byte[32];
            var n = read(fd, buf, buf.Length);
            if (n <= 0) return null;
            return int.TryParse(System.Text.Encoding.ASCII.GetString(buf, 0, (int)n).Trim(), out var pid) && IsTray(pid) ? pid : null;
        }
        finally { close(fd); }
    }

    // a pid is the tray's while its executable is (a stale pid reused by another process is never signalled)
    private static bool IsTray(int pid)
    {
        try { return new FileInfo($"/proc/{pid}/exe").LinkTarget is string t && Path.GetFileName(t).Contains("liascape-tray", StringComparison.Ordinal); }
        catch { return false; }
    }

    private static string Start()
    {
        if (string.IsNullOrEmpty(Environment.GetEnvironmentVariable("DBUS_SESSION_BUS_ADDRESS")))
            return "not started: no DBUS_SESSION_BUS_ADDRESS";
        if (ResolveBinary() is not string bin) return $"not started: {MissingReason}";
        try
        {
            var psi = new ProcessStartInfo("setsid") { UseShellExecute = false };
            foreach (var a in UserScope.KnownPrefix("liascape-tray")) psi.ArgumentList.Add(a);
            psi.ArgumentList.Add("sh");
            psi.ArgumentList.Add("-c");
            psi.ArgumentList.Add("exec \"$0\" \"$@\" </dev/null >>\"$LIASCAPE_TRAY_LOG\" 2>&1");
            psi.ArgumentList.Add(bin);
            // left-click and "Open Liascape": the command "Start with your desktop" runs too (the AppImage itself, a Nix
            // profile's link), so it outlives this run's mount or store path
            var (launcher, _) = Autostart.ResolveCommand(Environment.GetEnvironmentVariable,
                (Environment.GetEnvironmentVariable("PATH") ?? "").Split(':'), File.Exists);
            if (launcher != null)
            {
                psi.ArgumentList.Add("--launcher");
                psi.ArgumentList.Add(launcher);
            }
            // the entries while no backend answers: this backend's own CLI (under the `dotnet` host the dll goes first);
            // an AppImage's own path, whose mount this executable is gone with
            if (launcher != null && launcher == Environment.GetEnvironmentVariable("APPIMAGE"))
            {
                psi.ArgumentList.Add("--cli");
                psi.ArgumentList.Add(launcher);
            }
            else if (Environment.ProcessPath is { Length: > 0 } exe)
            {
                psi.ArgumentList.Add("--cli");
                psi.ArgumentList.Add(exe);
                if (System.Reflection.Assembly.GetEntryAssembly()?.Location is { Length: > 0 } dll
                    && !string.Equals(Path.GetFileNameWithoutExtension(dll), Path.GetFileNameWithoutExtension(exe), StringComparison.OrdinalIgnoreCase))
                {
                    psi.ArgumentList.Add("--cli-arg");
                    psi.ArgumentList.Add(dll);
                }
            }
            Directory.CreateDirectory(Path.GetDirectoryName(LogPath)!);
            psi.Environment["LIASCAPE_TRAY_LOG"] = LogPath;
            psi.Environment.Remove("LD_LIBRARY_PATH");
            using var p = Process.Start(psi);
            return $"started (pid {p?.Id}, log {LogPath})";
        }
        catch (Exception e) { return $"not started: {e.Message}"; }
    }

    // why no tray can start when ResolveBinary finds none: the log's line and /health/features' `tray` (FeatureHealth)
    public const string MissingReason = "liascape-tray not found (LIASCAPE_TRAY_BIN, next to the backend, libexec/liascape, or the repo's src/tray build), so no tray icon shows. Build it with `cargo build --release --manifest-path src/tray/Cargo.toml`, or reinstall Liascape";

    // LIASCAPE_TRAY_BIN → next to this executable / the installed layout's libexec/liascape/ / lib/liascape/ → the repo's
    // release, then debug build → PATH (as PlayerStatus.ResolveBinary finds the player)
    public static string? ResolveBinary()
    {
        static bool Exe(string? p) => !string.IsNullOrEmpty(p) && File.Exists(p);
        var env = Environment.GetEnvironmentVariable("LIASCAPE_TRAY_BIN");
        if (!string.IsNullOrEmpty(env)) return Exe(env) ? Path.GetFullPath(env) : null;
        var here = Path.GetDirectoryName(Environment.ProcessPath);
        foreach (var dir in new[] { here, AppContext.BaseDirectory,
                     here == null ? null : Path.Combine(here, "..", "..", "..", "libexec", "liascape"),
                     here == null ? null : Path.Combine(here, "..") })
        {
            if (string.IsNullOrEmpty(dir)) continue;
            var cand = Path.Combine(dir, "liascape-tray");
            if (Exe(cand)) return Path.GetFullPath(cand);
        }
        var d = AppContext.BaseDirectory;
        for (int i = 0; i < 8 && !string.IsNullOrEmpty(d); i++)
        {
            foreach (var profile in new[] { "release", "debug" })
            {
                var cand = Path.Combine(d, "src", "tray", "target", profile, "liascape-tray");
                if (Exe(cand)) return Path.GetFullPath(cand);
            }
            d = Path.GetDirectoryName(d.TrimEnd('/'));
        }
        foreach (var p in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(':'))
            if (p.Length > 0 && Exe(Path.Combine(p, "liascape-tray"))) return Path.Combine(p, "liascape-tray");
        return null;
    }
}
