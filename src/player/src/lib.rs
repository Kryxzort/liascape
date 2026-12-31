//! liascape-player library crate: modules shared between the `liascape-player` binary and its tests.
//!
//! Modules so far: the event log (`log`), audio units (`units`), the audio bus + meter
//! (`audio`), clocks (`clock`), the Animator (`anim`), the node graph (`graph`), the GPU core
//! (`gfx`), the libmpv wrapper (`mpv`), the frame sources (`sources`), the recipes built from
//! them (`recipes`), the running player (`runtime`) with its outputs (`headless`, `wl`) and
//! their redraw policy (`redraw`), command API (`api`), probes (`probe`), Signals (`signal`), socket/state paths
//! (`paths`), shell client (`ctl`), the supervisor (`supervise`), the state snapshot
//! (`snapshot`), what an unplugged output keeps (`screen_memory`), the backend's outbox (`outbox`) and the scene
//! worker's compositor side (`worker`). Later tasks
//! append modules here — see
//! `.claude/rules/player/core.md` for the map.

// `json!` recurses once per token of an object: `Runtime::bounds`' map is at the default 128.
#![recursion_limit = "256"]

pub mod anim;
pub mod api;
pub mod audio;
pub mod clock;
pub mod ctl;
pub mod gfx;
pub mod graph;
pub mod headless;
pub mod health;
pub mod heard;
pub mod log;
pub mod mem;
pub mod mpv;
pub mod onset;
pub mod outbox;
pub mod paths;
pub mod probe;
pub mod recipes;
pub mod redraw;
pub mod runtime;
pub mod scene;
pub mod screen_latency;
pub mod screen_memory;
pub mod signal;
pub mod snapshot;
pub mod sources;
pub mod supervise;
pub mod units;
pub mod vsync;
pub mod vram;
pub mod wl;
pub mod worker;

/// The lib's unit tests' own temp root (the integration suites include the same file from `tests/common`).
#[cfg(test)]
mod test_tmp;
