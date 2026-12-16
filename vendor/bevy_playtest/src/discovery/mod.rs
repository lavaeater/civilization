//! What the harness can learn about a game's input surface and world.
//!
//! - [`source_scan`]: milliseconds-cost text scan of the game's sources
//!   for `KeyCode::` variants; aims the battery's default chaos surface.
//! - [`census`]: load-time capability census, default-on.
//! - [`state_trace`]: which state schedules ran and which game
//!   resources changed, per run (generic; no reflection needed).
//! - `lw` (`input-readers`): Leafwing declared tier — reader, intent-tap,
//!   and reconcile, stamped on every report as `lw_reconciled`.
//! - `ui_surface` (`takeover`): declared UI/interactable enumeration.
//! - `render_liveness` / `screen_liveness`: camera-health and
//!   pixel-observed liveness probes.
//! - [`surface`], [`provenance`]: shared report/IR types.

#[cfg(feature = "takeover")]
pub mod a11y_tree;
#[cfg(feature = "input-readers")]
pub mod bei;
#[cfg(feature = "screen")]
pub(crate) mod captures;
pub mod census;
#[cfg(feature = "takeover")]
pub mod entities_on_screen;
#[cfg(feature = "input-readers")]
pub mod lw;
pub mod provenance;
#[cfg(feature = "render")]
pub mod render_liveness;
#[cfg(feature = "screen")]
pub mod screen_liveness;
pub mod source_scan;
pub mod state_trace;
pub mod surface;
#[cfg(feature = "takeover")]
pub mod ui_surface;
pub mod unconsumed_messages;
