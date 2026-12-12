//! The command API (spec §4.2 "Command API", §9): JSON Lines over a unix socket.
//!
//! - [`proto`] — request/reply/event shapes, line limits, error constructors.
//! - [`server`] — socket binding (single instance, `0700`/`0600`), per-client
//!   non-blocking I/O with bounded queues, the event tap behind `subscribe`.
//! - [`handlers`] — the verbs.
//! - [`capture`] — `capture`'s GPU readback, encode and write, off the loop.
//! - [`schema`] — the shapes as Rust types; the JSON Schema `docs/player/api.schema.json`
//!   derived from them.
//!
//! The loop that drives all of it is `crate::runtime`; the shell client is `crate::ctl`.
//! Reference: `docs/player/modules/command-api.md`.

pub mod capture;
pub mod handlers;
pub mod proto;
pub mod schema;
pub mod server;
