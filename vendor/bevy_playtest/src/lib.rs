//! bevy_playtest: playtesting harness for Bevy games.

// A public item whose type lives in a private module cannot be named
// by users; make CI fail on it.
#![warn(unnameable_types)]

#[cfg(feature = "takeover")]
pub mod battery;
pub mod choice;
pub mod digest;
pub mod discovery;
pub mod driver;
pub mod enums;
pub mod episode;
#[cfg(feature = "takeover")]
pub mod evaluation;
pub mod explorer;
pub mod held;
pub mod injected;
mod input;
pub mod invariant_eval;
pub mod issues;
pub mod junit;
pub mod minimize;
pub mod motion_compile;
mod oracle;
pub(crate) mod oracles;
pub mod params;
#[cfg(feature = "takeover")]
pub mod plugin;
pub(crate) mod progress;
pub mod replay;
pub mod rules;
pub mod scenario;
pub mod sinks;
pub mod state;
#[cfg(feature = "takeover")]
pub mod sweep;
pub(crate) mod verdict;

/// Convenience re-export: run a scenario, get a report.
pub use driver::run_scenario;

#[cfg(feature = "takeover")]
pub use battery::BatteryConfig;
#[cfg(feature = "takeover")]
pub use plugin::PlaytestDefaultPlugins;
#[cfg(feature = "takeover")]
pub use plugin::{exit_code, PlaytestPlugin};
