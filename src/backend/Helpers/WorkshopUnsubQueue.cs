using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Text.Json;

namespace Liascape.Helpers;

/// Durable state for "Delete from Source" unsubscribes, persisted at
/// ~/.config/liascape/workshop_unsub.json.
///
/// Two lists:
/// - `pending` — ids enqueued by delete-from-source, awaiting the unsubscribe POST. Undo pulls them
///   back out (no network happened). The throttled drain processes them.
/// - `blocked` — ids already unsubscribed. We do NOT delete the workshop folder ourselves — Steam
///   removes it (folder + its appworkshop acf entry) on its next sync, which avoids leaving a stale
///   acf/folder mismatch. While the folder still lingers, `blocked` stops AutoImport from
///   re-importing it, and `since` says from when: one downloaded after that is a new subscription, made on
///   Steam itself (SubscribedAgain).
///
/// AutoImport (SyncWallpaperEngine) skips ids in `pending ∪ blocked`. Re-subscribe (Browse) or
/// re-add via "Wallpaper Engine (Local)" unblocks the id.
public static class WorkshopUnsubQueue
{
    private static readonly object _gate = new();

    private static string FilePath => Path.Combine(AppDirs.Config, "workshop_unsub.json");

    private sealed class State
    {
        public List<string> Pending { get; set; } = [];
        public List<string> Blocked { get; set; } = [];
        // when each blocked id was last blocked (UTC). The folder Steam still has of it is older; one whose files are newer too is a new download
        public Dictionary<string, DateTime> Since { get; set; } = [];
    }

    private static State Load() => Known(DamagedFile.Read<State>(FilePath).Value);

    // Every change: the read it is made from and its Save under the file's own lock too, for `_gate` stops at this process and the
    // CLI or a second backend changes the queue as well. Taken inside `_gate`, and nothing under it takes another lock, so a caller
    // may hold any of the others (the undo's, an index's). `Fault`: the queue there can't be read (DamagedFile); Save sets it aside.
    // Guard: scripts/test-cross-process.sh "two backends queue 40 unsubscribes each at once"
    private static IDisposable LoadToWrite(out State s, out string? fault)
    {
        var held = FileLock.Hold(FilePath);
        (var saved, fault) = DamagedFile.ReadToWrite<State>(FilePath);
        s = Known(saved);
        return held;
    }

    private static State Known(State? saved)
    {
        var s = saved ?? new State();
        s.Pending ??= []; s.Blocked ??= []; s.Since ??= []; // a hand edit's null
        // withdrawn here though the file couldn't say so yet (Withdraw): out of both lists for every reader, and out of the
        // file with the next save that works
        if (_withdrawn.Count > 0) { s.Pending.RemoveAll(_withdrawn.Contains); s.Blocked.RemoveAll(_withdrawn.Contains); }
        return s;
    }

    // The ids a Withdraw took out while their save failed (a full disk). In memory, so a drain of this run never sends what
    // the caller was told stays subscribed; cleared by the next save that works, which writes them out (its state came
    // from Load). Guard: steam-selftest "a Withdraw whose save fails"
    private static readonly HashSet<string> _withdrawn = new(StringComparer.Ordinal);

    // What feature health says of a queue that can't be read, or was set aside; null: none
    public static string? DamageReason()
    {
        var why = new List<string>();
        if (DamagedFile.Read<State>(FilePath).Fault is { } now) why.Add($"workshop_unsub.json can't be read ({now}), so the unsubscribes in it aren't known: the next one sets the file aside");
        var aside = DamagedFile.Aside(AppDirs.Config, f => f == "workshop_unsub.json");
        if (aside.Count > 0) why.Add($"a workshop_unsub.json that couldn't be read was set aside as {string.Join(", ", aside)}, and the unsubscribes it held may not have reached Steam: "
            + "fix it and put it back as workshop_unsub.json (with Liascape closed), or delete it");
        return why.Count == 0 ? null : string.Join(". ", why);
    }

    // false = not written (a full disk, a read-only config folder, a damaged queue that can't be set aside)
    private static bool Save(State s, string? fault)
    {
        try
        {
            // tests only: `LIASCAPE_TEST_UNSUB_SAVE_FAIL=1` fails every write, as a full disk would (root in a test's user
            // namespace writes through any file mode). Guard: steam-selftest "a Withdraw whose save fails"
            if (Environment.GetEnvironmentVariable("LIASCAPE_TEST_UNSUB_SAVE_FAIL") == "1") throw new IOException("test: no space");
            foreach (var id in s.Since.Keys.Except(s.Blocked).ToList()) s.Since.Remove(id);
            AtomicFile.WriteAllText(FilePath, JsonSerializer.Serialize(s), fault == null ? null : () => DamagedFile.SetAside(FilePath, fault, FilePath));
            _withdrawn.Clear();
            return true;
        }
        catch { return false; }
    }

    // Enqueue for unsubscribe AND block from AutoImport immediately — the block is durable from the
    // moment of deletion, independent of whether/when the unsubscribe POST runs. (pending = still
    // needs the POST; blocked = don't re-import. A deleted item is both at once.)
    //
    // `quiet`: the unsubscribe is part of something else the user asked for (a "Download without subscribing" letting go of the
    // subscription that fetched it), not an unsubscribe of their own: the drain does it without any `unsub-progress` the UI shows
    // (SteamOps.StartDrain, WorkshopDownloader.DrainUnsubQueueAsync). An id queued again as the user's own is no longer quiet.
    //
    // `hold`: its Undo window, set in the same step: a drain running meanwhile (another item's) never finds it pending and due.
    // `active`: queued by an operation still running (a Delete from source's trash), set in the same step: no drain finds it
    // due or claims it, an explicit one (ReleaseHolds) included, until EndActive.
    public static void AddPending(IEnumerable<string> ids, bool quiet = false, TimeSpan? hold = null, bool active = false)
    {
        lock (_gate)
        {
            foreach (var id in ids) _withdrawn.Remove(id);
            using var held = LoadToWrite(out var s, out var fault);
            bool changed = false;
            var until = DateTime.UtcNow + (hold ?? TimeSpan.Zero);
            foreach (var id in ids)
            {
                if (string.IsNullOrWhiteSpace(id)) continue;
                if (quiet) _quiet.Add(id); else _quiet.Remove(id);
                if (hold != null) _holdUntil[id] = until;
                if (active) _active.Add(id);
                if (!s.Pending.Contains(id)) { s.Pending.Add(id); changed = true; }
                if (!s.Blocked.Contains(id)) { s.Blocked.Add(id); changed = true; }
            }
            if (changed) Save(s, fault);
        }
    }

    // The Undo window: an id queued here reaches Steam only once its hold has passed (Web/SteamOps.DrainAfterUndoWindow); an
    // Undo inside it pulls the id out of pending, so Steam is never told. In memory only: after a backend restart the next
    // drain takes whatever it finds pending.
    private static readonly Dictionary<string, DateTime> _holdUntil = new(StringComparer.Ordinal);

    public static void Hold(IEnumerable<string> ids, TimeSpan d)
    {
        lock (_gate) { var until = DateTime.UtcNow + d; foreach (var id in ids) _holdUntil[id] = until; }
    }

    // the pending ids that are not the user's own unsubscribes (AddPending's `quiet`); in memory only, like the holds: after a
    // backend restart a leftover shows as an ordinary unsubscribe
    private static readonly HashSet<string> _quiet = new(StringComparer.Ordinal);

    public static HashSet<string> SnapshotQuiet()
    {
        lock (_gate) return new HashSet<string>(_quiet, StringComparer.Ordinal);
    }

    // an explicit drain (SteamOps.DrainNow) doesn't wait out the window; an operation still running (`_active`) holds on
    public static void ReleaseHolds() { lock (_gate) _holdUntil.Clear(); }

    // The ids an operation still running queued (AddPending `active`): never due, never claimed, whatever the Undo windows.
    // In memory only, like the holds. Guard: test-steam-signin.sh § 2 "…its subscription is kept, even when another drain ran"
    private static readonly HashSet<string> _active = new(StringComparer.Ordinal);

    // the operation ended: its ids are ordinary pending ones again (the caller sets their Undo window first)
    public static void EndActive(IEnumerable<string> ids)
    {
        lock (_gate) foreach (var id in ids) _active.Remove(id);
    }

    // the pending ids a drain may send now: past their Undo window
    public static List<string> SnapshotDue()
    {
        lock (_gate)
        {
            var now = DateTime.UtcNow;
            return Load().Pending.Where(id => !_active.Contains(id) && (!_holdUntil.TryGetValue(id, out var t) || t <= now)).ToList();
        }
    }

    // The ids a drain is sending, from its claim until Steam answered (MarkBlocked) or the send ended without it (Release). The
    // claim and Undo's Withdraw take the same lock, so each id goes one way only: claimed first = it is sent and an Undo is
    // too late (it says so and changes nothing); withdrawn first = no claim finds it and Steam is never asked. A drain claims
    // an id right before it reaches Steam (after waiting its turn at the Steam client), never at its snapshot. In memory
    // only: a backend restart ends every send. Guard: test-steam-signin.sh § 3 i. "an Undo while the drain waits…",
    // "an Undo while the Steam client is unsubscribing it"
    private static readonly HashSet<string> _sending = new(StringComparer.Ordinal);

    // Claims the ids that are still pending (and, `dueOnly`, past their Undo window) and not already being sent; the caller
    // sends exactly these.
    public static List<string> Claim(IEnumerable<string> ids, bool dueOnly = true)
    {
        lock (_gate)
        {
            var pending = Load().Pending.ToHashSet(StringComparer.Ordinal);
            var now = DateTime.UtcNow;
            var got = new List<string>();
            foreach (var id in ids.Distinct(StringComparer.Ordinal))
            {
                if (!pending.Contains(id) || _sending.Contains(id) || _active.Contains(id)) continue;
                if (dueOnly && _holdUntil.TryGetValue(id, out var t) && t > now) continue;
                _sending.Add(id); got.Add(id);
            }
            return got;
        }
    }

    // a claimed id whose send ended without Steam's answer: back to plain pending (a later drain tries it again)
    public static void Release(IEnumerable<string> ids)
    {
        lock (_gate) foreach (var id in ids) _sending.Remove(id);
    }

    public sealed record Withdrawal(List<string> Sending, List<string> Unsubscribed);

    // Undo of a Delete from source, all of its ids at once: when a drain is sending any of them (Sending non-empty) it's too
    // late and nothing changes; else each leaves pending and blocked (wanted again), and Unsubscribed names the ones Steam had
    // already unsubscribed (blocked, no longer pending): the caller subscribes them again.
    public static Withdrawal Withdraw(IEnumerable<string> ids)
    {
        lock (_gate)
        {
            var list = ids.Distinct(StringComparer.Ordinal).ToList();
            var sending = list.Where(_sending.Contains).ToList();
            if (sending.Count > 0) return new(sending, []);
            using var held = LoadToWrite(out var s, out var fault);
            var done = new List<string>();
            bool changed = false;
            foreach (var id in list)
            {
                if (s.Blocked.Contains(id) && !s.Pending.Contains(id)) done.Add(id);
                _holdUntil.Remove(id);
                _quiet.Remove(id);
                _active.Remove(id);
                changed |= s.Pending.Remove(id) | s.Blocked.Remove(id);
            }
            // not written: kept out of every reader until a save works (Load), so this run never sends it
            if (changed && !Save(s, fault)) foreach (var id in list) _withdrawn.Add(id);
            return new([], done);
        }
    }

    // Drain step succeeded: unsubscribed → block (Steam will delete the folder on its next sync); the claim ends. False = it
    // wasn't pending any more: wanted again while it was being sent (a Subscribe: Unblock): nothing is blocked, the caller
    // re-subscribes it.
    public static bool MarkBlocked(string id)
    {
        lock (_gate)
        {
            _sending.Remove(id);
            using var held = LoadToWrite(out var s, out var fault);
            if (!s.Pending.Remove(id)) return false;
            _quiet.Remove(id);
            if (!s.Blocked.Contains(id)) s.Blocked.Add(id);
            s.Since[id] = DateTime.UtcNow;
            Save(s, fault);
            return true;
        }
    }

    // Keeps a Steam folder that isn't a subscription out of auto-import (a one-off download's: WorkshopDownloader.AcquireOneOffAsync)
    // without queueing an unsubscribe. True = it wasn't blocked before.
    public static bool Block(string id)
    {
        lock (_gate)
        {
            _withdrawn.Remove(id);
            using var held = LoadToWrite(out var s, out var fault);
            if (s.Blocked.Contains(id)) return false;
            s.Blocked.Add(id);
            s.Since[id] = DateTime.UtcNow;
            Save(s, fault);
            return true;
        }
    }

    // The ids a one-off download is fetching: Steam makes their folder after their Block, and it is no subscription of the
    // user's. In memory only. Guard: test-steam-signin.sh § 2b "a one-off's folder is never taken for a subscription"
    private static readonly Dictionary<string, int> _fetching = new(StringComparer.Ordinal);

    public static void BeginFetch(string id) { lock (_gate) _fetching[id] = _fetching.GetValueOrDefault(id) + 1; }

    // the fetch ended: the folder it made, if any, is older than the block from here on
    public static void EndFetch(string id)
    {
        lock (_gate)
        {
            if (_fetching.GetValueOrDefault(id) > 1) { _fetching[id]--; return; }
            _fetching.Remove(id);
            using var held = LoadToWrite(out var s, out var fault);
            if (!s.Blocked.Contains(id)) return;
            s.Since[id] = DateTime.UtcNow;
            Save(s, fault);
        }
    }

    // Undoes a Block whose fetch failed: off `blocked` only (a queued unsubscribe of it stays queued).
    public static void DropBlock(string id)
    {
        lock (_gate)
        {
            using var held = LoadToWrite(out var s, out var fault);
            if (!s.Pending.Contains(id) && s.Blocked.Remove(id)) Save(s, fault);
        }
    }

    // Re-subscribe / re-add via WE Local → the item is wanted again, stop blocking it.
    public static void Unblock(string id)
    {
        lock (_gate)
        {
            using var held = LoadToWrite(out var s, out var fault);
            _quiet.Remove(id);
            bool changed = s.Pending.Remove(id) | s.Blocked.Remove(id);
            if (changed) Save(s, fault);
        }
    }

    public static List<string> SnapshotPending()
    {
        lock (_gate) { return [.. Load().Pending]; }
    }

    public static bool HasPending()
    {
        lock (_gate) { return Load().Pending.Count > 0; }
    }

    // One read for a whole pass (AutoImport scan): pending ∪ blocked. Callers test against the set
    // instead of calling IsBlocked per item (which would re-read the file each time).
    public static HashSet<string> SnapshotBlockedSet()
    {
        lock (_gate)
        {
            var s = Load();
            var set = new HashSet<string>(s.Pending, StringComparer.Ordinal);
            set.UnionWith(s.Blocked);
            return set;
        }
    }

    // One read of both lists (the Browse sidebar's subscription state — Web/WorkshopSubOps.State).
    // `timing`: GET /library's (its wait for the lock apart from the read).
    public static (HashSet<string> Pending, HashSet<string> Blocked) Snapshot(LibraryTiming? timing = null)
    {
        lock (_gate)
        {
            timing?.Mark(LibraryTiming.Step.QueueLock);
            var s = Load();
            return (new HashSet<string>(s.Pending, StringComparer.Ordinal), new HashSet<string>(s.Blocked, StringComparer.Ordinal));
        }
    }

    // The blocked ids subscribed again on Steam itself leave `blocked`: Steam downloaded it after it was blocked.
    // Without this one unsubscribe here would keep an item out of the library for good. `downloadedSince` = is Steam's folder of an
    // id a download made after that time, not an older one moved (WorkshopDownloader.DownloadedSince). An id whose folder is gone stays
    // blocked: an Undo has to know Steam unsubscribed it (Withdraw).
    // Subscribed again before Steam removed the old folder can't be told from here, that folder being the old one.
    // Guard: test-steam-signin.sh § 2b "subscribed again on Steam"
    public static List<string> SubscribedAgain(Func<string, DateTime, bool> downloadedSince)
    {
        lock (_gate)
        {
            if (Load().Blocked.Count == 0) return []; // asked with every state the sidebar shows: no write lock for nothing
            using var held = LoadToWrite(out var s, out var fault);
            var back = new List<string>();
            bool changed = false;
            foreach (var id in s.Blocked.Except(s.Pending).Where(id => !_fetching.ContainsKey(id)).ToList())
            {
                if (!s.Since.TryGetValue(id, out var since)) { s.Since[id] = DateTime.UtcNow; changed = true; continue; }
                if (!downloadedSince(id, since)) continue;
                s.Blocked.Remove(id);
                back.Add(id);
                changed = true;
            }
            if (changed) Save(s, fault);
            return back;
        }
    }
}
