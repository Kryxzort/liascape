using System;
using System.Collections.Generic;
using System.Threading;
using System.Threading.Tasks;

namespace Liascape.Helpers;

// A Workshop download whose step needs steamcommunity.com (the sign-in's subscribe) while Steam's cooldown is on
// (SteamGate) waits here instead of failing: it stays queued, its card says why with the cooldown's countdown, and it goes
// again by itself when the cooldown ends. Several wait in the order they came and go one at a time, each step's request sent
// before the next one's (a burst at the end would only trip Steam again). A cancel (the page's Cancel aborts the request)
// leaves the queue at once. Only the step that reaches the community site waits: a step that doesn't (the Steam client's
// subscribe under "Use the Steam app") never queues here. It lives in the backend, beside the cooldown's end: the end is the
// backend's alone (SteamGate.Changed), the queue is app-wide (every page, the presets' base fetches), and the download holds
// at the step Steam refused, so the steps before it (the Steam client's try) don't run twice.
// Guard: scripts/test-steam-signin.sh § 2 "cooldown hold", § 3 "a Steam app download during a cooldown"
public static class SteamCooldownHold
{
    private static readonly object _lock = new();
    private static readonly LinkedList<object> _queue = new();
    private static TaskCompletionSource _pulse = NewPulse();

    static SteamCooldownHold() { SteamGate.Changed += Pulse; }

    private static TaskCompletionSource NewPulse() => new(TaskCreationOptions.RunContinuationsAsynchronously);

    // something a waiter waits on changed: the cooldown started, grew or ended, or the queue's head moved
    private static void Pulse()
    {
        TaskCompletionSource p;
        lock (_lock) { p = _pulse; _pulse = NewPulse(); }
        p.TrySetResult();
    }

    public static int Waiting { get { lock (_lock) return _queue.Count; } }

    // Runs `attempt` (one step that sends to steamcommunity.com through SteamGate); refused for the cooldown
    // (WorkshopDownloader.SteamRateLimitException), it waits for the end and its turn, then runs it again. `held(true)` = it is
    // waiting for the cooldown, `held(false)` = the cooldown is over and the downloads before it go first.
    public static async Task RunAsync(Func<Task> attempt, Action<bool> held, CancellationToken ct)
    {
        object? ticket = null;
        try
        {
            while (true)
            {
                // a cooldown on, or downloads already waiting for one: this one queues behind them, sending nothing
                lock (_lock) if (ticket == null && (SteamGate.CooldownRemaining > TimeSpan.Zero || _queue.Count > 0)) ticket = _queue.AddLast(new object()).Value;
                if (ticket != null) await WaitTurnAsync(ticket, held, ct);
                try { await attempt(); return; }
                catch (WorkshopDownloader.SteamRateLimitException) when (!ct.IsCancellationRequested)
                {
                    lock (_lock) ticket ??= _queue.AddFirst(new object()).Value; // tripped it: first in line at the end
                    // Steam said "too many" yet no cooldown is on (it can't, SteamGate.Trip always starts one): never spin
                    if (SteamGate.CooldownRemaining <= TimeSpan.Zero) await Task.Delay(1000, ct);
                }
            }
        }
        finally
        {
            if (ticket != null)
            {
                lock (_lock) _queue.Remove(ticket);
                Pulse();
            }
        }
    }

    private static async Task WaitTurnAsync(object ticket, Action<bool> held, CancellationToken ct)
    {
        bool? said = null;
        while (true)
        {
            Task pulse;
            bool first;
            TimeSpan left;
            lock (_lock) { pulse = _pulse.Task; first = _queue.First?.Value == ticket; left = SteamGate.CooldownRemaining; }
            if (left <= TimeSpan.Zero && first) return;
            bool cooling = left > TimeSpan.Zero;
            if (said != cooling) { said = cooling; held(cooling); }
            // the end's own event wakes it; the delay is a backstop for an end whose event is late, cancelled once the pulse
            // wins (a long queue would otherwise leave one pending delay per waiter per turn until each request ends)
            using (var wait = CancellationTokenSource.CreateLinkedTokenSource(ct))
            {
                var delay = Task.Delay(cooling ? left + TimeSpan.FromMilliseconds(50) : Timeout.InfiniteTimeSpan, wait.Token);
                await Task.WhenAny(pulse, delay).ConfigureAwait(false);
                wait.Cancel();
            }
            ct.ThrowIfCancellationRequested();
        }
    }
}
