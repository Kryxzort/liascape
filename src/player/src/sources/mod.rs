//! Sources (spec §4.2 "Source"): the things that produce the textures the compositor
//! (`gfx::compose`) draws and the audio streams whose dB gains recipes ramp.
//!
//! - [`MpvSource`] (`mpv.rs`) — video and image files through libmpv's render API; a video
//!   plays as a list of its own passes (`passes.rs`), so its loop wrap has no gap.
//! - [`ColorSource`] (`color.rs`) — a solid colour.
//! - [`SnapshotSource`] (`snapshot.rs`) — a held still copy of another source's frame
//!   (what reveal/frozen show for an outgoing side that keeps playing elsewhere).
//! - [`scene::SceneSource`] (`scene.rs`) — a WE scene rendered by an
//!   `liascape-scene-worker` process, its frames imported over dmabuf.
//! - [`SourceHost`] (`host.rs`) — owns one live source per graph `Source` node: opens/
//!   drops them as nodes come and go, forwards property changes, mirrors observed values
//!   back into the graph, and collects events.
//!
//! Every source implements [`Source`]. [`SourceHost`] owns them: it forwards graph
//! property changes (`graph::Graph::drain_changes`) to [`Source::apply`], calls
//! [`Source::update`] each tick (never blocks), and collects [`Source::poll_events`] for
//! the recipes and the command API's `ready`/`ended`/`position`/`error` events. See
//! `docs/player/modules/sources.md`.

pub mod ahead;
pub mod color;
pub mod frame_skip;
pub mod host;
pub mod mpv;
pub mod passes;
pub mod reaper;
pub mod render_worker;
pub mod scene;
pub mod snapshot;

pub use color::ColorSource;
pub use host::SourceHost;
pub use mpv::{MpvSource, PreparedCore, StepStatus};
pub use render_worker::RenderWorker;
pub use snapshot::SnapshotSource;

use crate::gfx::{Gfx, Tex};
use crate::graph::{ApiError, PropValue};

/// What a source reports (spec §4.2: `ready` (first frame), `ended`, `error`, `position`).
#[derive(Debug, Clone, PartialEq)]
pub enum SourceEvent {
    /// The first frame of the current file is in [`Source::texture`] (once per load).
    Ready,
    /// Playback reached the end (once per play-through; never with `loop = true`, never
    /// for an image). The last frame stays in the texture.
    Ended,
    /// Playback position in seconds (rate-limited to ~10 Hz).
    Position(f64),
    /// Loading or decoding failed (or the source can't run at all); `reason` names the
    /// path. The source is broken until something changes.
    Error { reason: String },
    /// A property write was refused (synchronously by `apply`, or later by mpv's async
    /// reply) and reverted; the source itself is fine and keeps playing. `prop` is
    /// the graph property (`gain` for the summed gain push).
    Rejected { prop: String, reason: String },
    /// Real audio output is flowing after this source's most recent un-pause: measured,
    /// mpv/PipeWire's own audio-out restart lags the `pause -> no` request by ~19 ms — an
    /// onset gain ramp that starts at the instant of un-pause runs mostly on no audio at all, then jumps to an
    /// already-part-way gain with no ramp the listener can hear. Recipes/the runtime hold
    /// an onset ramp until this fires (bounded: see `recipes::transition::ONSET_TIMEOUT`).
    /// Fires once per un-pause; a source with no audio track, or in stepped mode (mpv
    /// stays paused for good there — audio is always silent), fires it immediately since
    /// there is nothing to wait for.
    AudioFlowing,
}

/// One frame producer. Property names and value types are the graph's `Source` schema
/// (`graph::props`); `apply` validates through the same gate the graph uses.
pub trait Source {
    /// `"video"`, `"image"`, `"color"`, `"snapshot"` or `"scene"`.
    fn kind(&self) -> &'static str;
    /// Render a new frame into the texture if one is available. **Never blocks**; returns
    /// whether the texture changed.
    fn update(&mut self, gfx: &Gfx) -> bool;
    /// The last good frame — kept forever once one exists (a stalled source never goes
    /// black; the composer itself keeps no frame memory). `None` until the first frame.
    fn texture(&self) -> Option<&Tex>;
    /// The texture's size, `(0, 0)` before the first frame.
    fn size(&self) -> (u32, u32);
    /// Apply one property change live.
    fn apply(&mut self, prop: &str, v: &PropValue) -> Result<(), ApiError>;
    /// Read one property; `None` = unset/unknown (e.g. an image's `duration`).
    fn read(&self, prop: &str) -> Option<PropValue>;
    /// Drain the events produced since the last call.
    fn poll_events(&mut self) -> Vec<SourceEvent>;
    /// Start tearing this source down without blocking — called when its node is
    /// gone. `true` = it can be dropped right away; `false` = keep it (silent) and poll
    /// [`Source::teardown_ready`] until it can.
    fn begin_teardown(&mut self) -> bool {
        true
    }
    /// After `begin_teardown` returned `false`: can it be dropped now without blocking?
    fn teardown_ready(&mut self) -> bool {
        true
    }
    /// The libmpv source behind this, if it is one (probes, stepped mode).
    fn as_mpv(&self) -> Option<&MpvSource> {
        None
    }
    fn as_mpv_mut(&mut self) -> Option<&mut MpvSource> {
        None
    }
    /// The scene source behind this, if it is one (demand, stepped mode, probes).
    fn as_scene(&self) -> Option<&scene::SceneSource> {
        None
    }
    fn as_scene_mut(&mut self) -> Option<&mut scene::SceneSource> {
        None
    }
}

pub(crate) fn unsupported(msg: impl Into<String>) -> ApiError {
    ApiError {
        code: "unsupported",
        message: msg.into(),
        hint: "see docs/player/modules/sources.md".to_string(),
    }
}

pub(crate) fn bad_type(msg: impl Into<String>) -> ApiError {
    ApiError {
        code: "bad_type",
        message: msg.into(),
        hint: "see docs/player/modules/sources.md".to_string(),
    }
}

pub(crate) fn out_of_range(msg: impl Into<String>) -> ApiError {
    ApiError {
        code: "out_of_range",
        message: msg.into(),
        hint: "see docs/player/modules/sources.md".to_string(),
    }
}

pub(crate) fn io_error(msg: impl Into<String>) -> ApiError {
    ApiError {
        code: "io",
        message: msg.into(),
        hint: "see docs/player/modules/sources.md".to_string(),
    }
}

/// A numeric [`PropValue`] as `f64` (the schema already rejected non-numbers).
pub(crate) fn num(v: &PropValue) -> f64 {
    match v {
        PropValue::F64(f) => *f,
        PropValue::I64(i) => *i as f64,
        _ => 0.0,
    }
}
