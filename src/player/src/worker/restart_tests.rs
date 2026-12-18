//! A crash restart's start on the [`super::spawner`] thread, driven through faults and gates the
//! host's tests can't reach from outside the crate (`hooks`): a start that stalls, a queue that
//! refuses the job, an epoll set that refuses the new process. Each hook is keyed by the worker's
//! id, so tests never meet each other's. The stub is `liascape-scene-worker --stub`, built beside
//! this test binary.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use super::proto::{AudioRoute, FromWorker, ToWorker};
use super::*;

/// What the tests put in the start's way, and what it saw.
pub(super) mod hooks {
    use std::sync::Mutex;

    pub(in super::super) struct Hooks {
        /// This id's next start blocks on the thread running it until `release` (an `execve`
        /// that stalls: a binary on a disk that doesn't answer).
        pub stall: Option<String>,
        /// The stalled start is blocked now.
        pub stalled: bool,
        pub release: bool,
        /// `spawner::submit` refuses this id's job (no thread to run it).
        pub fail_submit: Option<String>,
        /// `WorkerHost::watch` fails for this id after its first `epoll_ctl`.
        pub fail_watch: Option<String>,
        /// Every start: the worker id and the name of the thread that ran it.
        pub spawns: Vec<(String, String)>,
        /// The jobs the spawner thread dropped unstarted (their host gave them up).
        pub skipped: Vec<String>,
    }

    static HOOKS: Mutex<Hooks> = Mutex::new(Hooks {
        stall: None,
        stalled: false,
        release: false,
        fail_submit: None,
        fail_watch: None,
        spawns: Vec::new(),
        skipped: Vec::new(),
    });

    pub(in super::super) fn with<R>(f: impl FnOnce(&mut Hooks) -> R) -> R {
        f(&mut HOOKS.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// At the top of a start: recorded, and held while this id is the one to stall.
    pub(in super::super) fn on_spawn(id: &str) {
        let name = std::thread::current().name().unwrap_or("?").to_string();
        let stall = with(|h| {
            h.spawns.push((id.to_string(), name));
            let stall = h.stall.as_deref() == Some(id);
            if stall {
                h.stall = None;
                h.stalled = true;
            }
            stall
        });
        while stall && !with(|h| h.release) {
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        if stall {
            with(|h| h.stalled = false);
        }
    }
}

fn stub_bin() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    // target/<profile>/deps/<this test binary> → target/<profile>/liascape-scene-worker
    let bin = exe
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("liascape-scene-worker");
    assert!(
        bin.exists(),
        "the stub worker is built beside the tests: {}",
        bin.display()
    );
    bin
}

fn start(id: &str) -> ToWorker {
    ToWorker::Start {
        path: "/nonexistent/workshop/1234567".into(),
        assets_dir: None,
        steam_dir: None,
        position: 0.0,
        paused: false,
        audio: AudioRoute::Null,
        max_size: [640, 360],
        synthetic: false,
        properties: Default::default(),
        id: id.into(),
        gain_db: -96.0,
        no_audio: false,
        speed: 1.0,
        loudness: true,
    }
}

/// A stub worker's spec, its processes marked `LIASCAPE_TEST_MARK=<mark>` in their environment.
fn stub_spec(id: &str, knobs: &str, mark: &str) -> WorkerSpec {
    let mut s = WorkerSpec::new(id, stub_bin(), start(id));
    s.args = vec!["--stub".into()];
    s.env = vec![
        ("LIASCAPE_SCENE_WORKER_TEST".into(), knobs.into()),
        ("LIASCAPE_TEST_MARK".into(), mark.into()),
    ];
    s.crash_dir = std::env::temp_dir().join(format!("restart-tests-{id}"));
    s
}

fn wait_readable(fd: RawFd, ms: i32) -> bool {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut p, 1, ms) == 1 }
}

/// Poll `host` (waiting on its wake fd ≤ 5 ms at a time) until `stop` says so or `limit` passes.
fn pump(
    host: &mut WorkerHost,
    limit: Duration,
    mut stop: impl FnMut(&WorkerEvent) -> bool,
) -> Vec<WorkerEvent> {
    let mut out = Vec::new();
    let end = Instant::now() + limit;
    while Instant::now() < end {
        wait_readable(host.wake_fd(), 5);
        for ev in host.poll(Instant::now()) {
            let done = stop(&ev);
            out.push(ev);
            if done {
                return out;
            }
        }
    }
    out
}

fn hello(host: &mut WorkerHost) {
    let evs = pump(host, Duration::from_secs(5), |e| {
        matches!(e, WorkerEvent::Msg(FromWorker::Hello { .. }, _))
    });
    assert!(
        matches!(
            evs.last(),
            Some(WorkerEvent::Msg(FromWorker::Hello { .. }, _))
        ),
        "{evs:?}"
    );
}

fn exited(host: &mut WorkerHost) {
    let evs = pump(host, Duration::from_secs(5), |e| {
        matches!(e, WorkerEvent::Exited { .. })
    });
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Exited { .. })),
        "{evs:?}"
    );
}

/// `Restarted` or `Broken`, whichever comes first, with everything before it.
fn restart_outcome(host: &mut WorkerHost, limit: Duration) -> Vec<WorkerEvent> {
    pump(host, limit, |e| {
        matches!(
            e,
            WorkerEvent::Restarted { .. } | WorkerEvent::Broken { .. }
        )
    })
}

fn until(limit: Duration, mut f: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    f()
}

/// Live (not zombie: a zombie's environment reads empty) processes carrying `mark`.
fn marked(mark: &str) -> Vec<u32> {
    let needle = format!("LIASCAPE_TEST_MARK={mark}");
    let mut found = Vec::new();
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(env) = std::fs::read(format!("/proc/{pid}/environ")) else {
            continue;
        };
        if env.split(|b| *b == 0).any(|kv| kv == needle.as_bytes()) {
            found.push(pid);
        }
    }
    found
}

/// This process's children, zombies included, with their state letter.
fn children() -> Vec<(u32, String)> {
    let me = std::process::id().to_string();
    let mut found = Vec::new();
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            continue;
        };
        let rest: Vec<&str> = stat
            .rsplit(')')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if rest.get(1) == Some(&me.as_str()) {
            found.push((pid, rest[0].to_string()));
        }
    }
    found
}

fn spawns_of(id: &str) -> Vec<String> {
    hooks::with(|h| {
        h.spawns
            .iter()
            .filter(|(i, _)| i == id)
            .map(|(_, t)| t.clone())
            .collect()
    })
}

fn this_thread() -> String {
    std::thread::current().name().unwrap_or("?").to_string()
}

/// A crash restart's process is started by `lia-worker-spawn`, never by the thread that polls the
/// host (the compositor's loop: `posix_spawn` holds its caller until the child's `execve`).
#[test]
fn a_restart_starts_on_the_spawner_thread() {
    let id = "rt-thread";
    let mut host = WorkerHost::spawn(stub_spec(id, "", id)).unwrap();
    hello(&mut host);
    host.kill_for_restart("test kill");
    let evs = restart_outcome(&mut host, Duration::from_secs(5));
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Restarted { .. })),
        "{evs:?}"
    );
    hello(&mut host);
    assert_eq!(
        spawns_of(id),
        vec![this_thread(), "lia-worker-spawn".to_string()],
        "the first start on the caller's thread, the restart's on the spawner's"
    );
    host.stop();
}

/// A restart whose start can't be handed to the spawner thread fails (`Broken`, with a record)
/// instead of starting the process on the polling thread.
#[test]
fn a_restart_that_cannot_be_queued_is_broken_without_a_spawn_here() {
    let id = "rt-nosubmit";
    let mut host = WorkerHost::spawn(stub_spec(id, "", id)).unwrap();
    hello(&mut host);
    hooks::with(|h| h.fail_submit = Some(id.into()));
    host.kill_for_restart("test kill");
    let evs = restart_outcome(&mut host, Duration::from_secs(5));
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Broken { .. })),
        "{evs:?}"
    );
    assert_eq!(
        spawns_of(id),
        vec![this_thread()],
        "only the first start ran"
    );
    assert!(host.pid().is_none());
}

/// One stalled start (its `execve` never returns) holds up no other scene's restart: a start not
/// done within the hello timeout is given up and started again on a fresh spawner thread, and a
/// job given up while still queued is never started. The stalled one, once it ends, is killed.
#[test]
fn a_stalled_start_holds_up_no_other_restart() {
    let (a_id, b_id) = ("rt-stall-a", "rt-stall-b");
    let mark = format!("rt-stall-{}", std::process::id());
    let spec = |id: &str| {
        let mut s = stub_spec(id, "", &mark);
        s.hello_timeout = Duration::from_millis(800);
        s
    };
    let mut a = WorkerHost::spawn(spec(a_id)).unwrap();
    let mut b = WorkerHost::spawn(spec(b_id)).unwrap();
    hello(&mut a);
    hello(&mut b);
    hooks::with(|h| h.stall = Some(a_id.into()));
    a.kill_for_restart("test kill");
    exited(&mut a);
    assert!(
        until(Duration::from_secs(3), || hooks::with(|h| h.stalled)),
        "A's start stalls"
    );
    b.kill_for_restart("test kill");
    exited(&mut b);
    let t = Instant::now();
    let evs = restart_outcome(&mut b, Duration::from_secs(4));
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Restarted { .. })),
        "B restarts while A's start is stuck: {evs:?}"
    );
    assert!(
        t.elapsed() < Duration::from_secs(3),
        "B restarted after {:?}",
        t.elapsed()
    );
    hello(&mut b);
    let evs = restart_outcome(&mut a, Duration::from_secs(4));
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Restarted { .. })),
        "A's own start is tried again: {evs:?}"
    );
    hello(&mut a);
    hooks::with(|h| h.release = true);
    assert!(
        until(Duration::from_secs(3), || hooks::with(|h| h
            .skipped
            .iter()
            .any(|i| i == b_id))),
        "B's first job, given up while queued, is dropped unstarted"
    );
    assert_eq!(
        spawns_of(b_id).len(),
        2,
        "B's first start and its retry: {:?}",
        spawns_of(b_id)
    );
    a.stop();
    b.stop();
    assert!(
        until(STOP_GRACE + Duration::from_secs(3), || marked(&mark)
            .is_empty()),
        "workers left behind: {:?}",
        marked(&mark)
    );
}

/// Stopping a host while its restart's start is still running, or after it finished but before
/// the host took it, leaves no process behind.
#[test]
fn stopping_mid_start_leaves_no_process() {
    let id = "rt-stop-stalled";
    let mut host = WorkerHost::spawn(stub_spec(id, "ignore_quit", id)).unwrap();
    hello(&mut host);
    hooks::with(|h| h.stall = Some(id.into()));
    host.kill_for_restart("test kill");
    exited(&mut host);
    assert!(until(Duration::from_secs(3), || hooks::with(|h| h.stalled)));
    host.stop();
    hooks::with(|h| h.release = true);
    assert!(until(
        Duration::from_secs(3),
        || !hooks::with(|h| h.stalled)
    ));
    assert!(
        until(Duration::from_secs(3), || marked(id).is_empty()),
        "the start that ended after the stop is killed: {:?}",
        marked(id)
    );

    let id = "rt-stop-done";
    let mut host = WorkerHost::spawn(stub_spec(id, "ignore_quit", id)).unwrap();
    hello(&mut host);
    host.kill_for_restart("test kill");
    exited(&mut host);
    // The start finishes (its eventfd wakes the host's epoll set); the host never takes it.
    assert!(wait_readable(host.wake_fd(), 3000), "the start finished");
    assert_eq!(spawns_of(id).len(), 2);
    assert!(
        until(Duration::from_secs(2), || marked(id).len() == 1),
        "{:?}",
        marked(id)
    );
    host.stop();
    assert!(
        until(Duration::from_secs(3), || marked(id).is_empty()),
        "the finished start the host never took is killed: {:?}",
        marked(id)
    );
}

/// A new process the host can't put in its epoll set is killed and reaped (never left running,
/// never a zombie), at a first start and at a restart.
#[test]
fn a_process_the_host_cannot_watch_is_killed_and_reaped() {
    let id = "rt-nowatch-first";
    hooks::with(|h| h.fail_watch = Some(id.into()));
    assert!(WorkerHost::spawn(stub_spec(id, "ignore_quit", id)).is_err());
    assert_eq!(spawns_of(id).len(), 1);
    assert!(
        until(Duration::from_secs(3), || children().is_empty()),
        "the first start's process: {:?}",
        children()
    );

    let id = "rt-nowatch-restart";
    let mut host = WorkerHost::spawn(stub_spec(id, "ignore_quit", id)).unwrap();
    hello(&mut host);
    hooks::with(|h| h.fail_watch = Some(id.into()));
    host.kill_for_restart("test kill");
    let evs = restart_outcome(&mut host, Duration::from_secs(5));
    assert!(
        matches!(evs.last(), Some(WorkerEvent::Broken { .. })),
        "{evs:?}"
    );
    assert_eq!(spawns_of(id).len(), 2);
    assert!(
        until(Duration::from_secs(3), || children().is_empty()),
        "the restart's process: {:?}",
        children()
    );
}
