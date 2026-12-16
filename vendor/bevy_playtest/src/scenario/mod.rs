//! Scenario schema: DTOs, defaults, and load-time validation.
//!
//! Deferred subsystems (golden trajectories, determinism checks,
//! planner goals, choice-replay, ambiguity gates, expert-rule
//! invariants, synthetic-pointer) are absent from the schema entirely
//! rather than accepted-and-ignored. Scenarios carrying those
//! fields are rejected by `deny_unknown_fields` with a clear message.

use serde::{Deserialize, Serialize};
use std::collections::HashSet;

use crate::enums::{BotType, CheckOp, InvariantRule};

fn default_tps() -> u32 {
    60
}
fn default_true() -> bool {
    true
}
fn default_duration() -> f32 {
    15.0
}
fn default_seed() -> u64 {
    42
}
fn default_rate() -> u32 {
    10
}
fn default_hold_frames() -> u64 {
    1
}
fn default_liveness_timeout() -> f32 {
    2.0
}

/// Typed, arm-level bot overrides — the `bot_overrides` clause
/// (roadmap item #13). Applied AFTER scenario deserialization, so
/// it adjusts an otherwise-complete `BotConfig` without the
/// scenario's cooperation: external callers (the battery parent,
/// a sweep, `BEVY_PLAYTEST_PARAMS`) flip the bot passive, change
/// its seed or input rate, or enable exploration for one member
/// of a fleet. Every field is optional; `None` means "leave the
/// scenario's value" — an absent arm is never a change, and an
/// empty override is a no-op that still rejects unknown fields.
///
/// Precedence (highest first): [`crate::plugin::ENV_SEED`] (the
/// takeover-level repro knob, applied after loading), an
/// EXTERNAL `bot_overrides` ([`crate::params::ENV_PARAMS`] /
/// [`crate::battery::BatteryConfig`]), then the scenario's own
/// `bot.bot` fields. All three stamp the report when they act.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct BotOverrides {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input_rate_hz: Option<u32>,
    /// Flip the bot passive: an input-free, purely observational
    /// run regardless of what the scenario scripted. The passive
    /// class of bugs (stalls invisible under active input) needs
    /// exactly this lever from outside the scenario file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub passive: Option<bool>,
    /// Enable/disable exploration (chaos bot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explore: Option<bool>,
}

impl BotOverrides {
    /// Apply onto a `BotConfig`, arm by arm. `None` arms leave the
    /// config untouched. Serialization-safe (all default), so an
    /// applied override round-trips in the report verbatim.
    pub fn apply(&self, bot: &mut BotConfig) {
        if let Some(seed) = self.seed {
            bot.seed = seed;
        }
        if let Some(rate) = self.input_rate_hz {
            bot.input_rate_hz = rate;
        }
        if let Some(passive) = self.passive {
            bot.passive = passive;
        }
        if let Some(explore) = self.explore {
            bot.explore = explore;
        }
    }
}

/// A playtest scenario.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Scenario {
    /// Stable scenario name. Optional for plain playtests; required when
    /// a report needs to be attributable to a named case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The scenario's single bot. SINGULAR, DEPRECATED in the schema
    /// prose (retained for byte-compatibility with every existing
    /// scenario): prefer `bots`. Mutually exclusive with a non-empty
    /// `bots` (validated at load — declaring both rejects). Absent
    /// plus empty/absent `bots` rejects ("declare a bot or a bots");
    /// absent with a non-empty `bots` is the multi-bot run.
    ///
    /// `Option` (not a defaulted `BotConfig`) is the only honest
    /// presence carrier: `BotConfig`'s own serde defaults would
    /// make an authored bot indistinguishable from a minted
    /// default, breaking the mutual-exclusion contract in the
    /// silent-rule direction the house forbids.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<BotConfig>,
    /// The scenario's bots — the co-op form: each entry is one
    /// scripted player, with its OWN keyboard timeline
    /// (independent frame indices, no cross-bot arbitration).
    /// v1 restricts entries to `synthetic_keyboard` bots with
    /// keyboard-only input (no `mouse_clicks`/`mouse_motion`),
    /// validated at load naming the entry index. Non-empty AND a
    /// singular `bot` rejects; the singular form stays valid
    /// alone (byte-identical behavior, pinned by twins).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bots: Vec<BotConfig>,
    /// Simulation ticks per second. Each `app.update()` advances simulated
    /// time by exactly 1/tps when `simulated_time` is true.
    #[serde(default = "default_tps")]
    pub tps: u32,
    /// Drive `Time` with a fixed delta of 1/tps (deterministic, the
    /// default) instead of the wall clock. Turn off only for soak tests
    /// that want real-time behaviour.
    #[serde(default = "default_true")]
    pub simulated_time: bool,
    /// Run every schedule on Bevy's SingleThreadedExecutor (deterministic
    /// system order for a given schedule graph). Default true: playtests
    /// value reproducibility over throughput.
    #[serde(default = "default_true")]
    pub single_threaded: bool,
    /// Escalate warning-class violations (log_warn) to gating
    /// severity. Default false: headless runs routinely trip
    /// render/audio warnings that are benign without a GPU.
    #[serde(default)]
    pub strict_warnings: bool,
    #[serde(default = "default_duration")]
    pub duration_s: f32,
    #[serde(default)]
    pub invariants: Vec<Invariant>,
    /// Scenario-authored screenshot captures (the walkthrough duty):
    /// zero by default; every entry declares one capture via exactly
    /// one trigger form (`frame`, `on_event`, `on_transition`), a
    /// scenario-unique tag (also the PNG filename stem), an optional
    /// `settle_frames` delay, an optional `caption`, and an optional
    /// `expect_clear` tripwire opt-out. Validated by
    /// [`validate_scenario`]: missing/duplicate/colliding tags and
    /// past-run-end trigger frames reject at load. Capture DIGESTS
    /// never join the pass/fail verdict (verdict-isolation
    /// doctrine). Additive: absence means today's behavior,
    /// byte-compatible reports.
    #[serde(default)]
    pub captures: Vec<CaptureSpec>,
    /// The walkthrough outdir ROOT (OQ5 ruling: a scenario field,
    /// never an env var — the battery strips every
    /// `BEVY_PLAYTEST_*` variable from the child, so an env
    /// surface would die in battery runs). Absolute or relative
    /// path, applied verbatim as the parent of
    /// `<scenario>/<n>/` run directories; absent means the
    /// harness-managed default root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captures_root: Option<String>,
    /// Capture resolution `[width, height]` (D3c): the offscreen
    /// capture target's size — the capture camera retargets the
    /// game camera to an image of these dimensions. Default
    /// 1280x720 when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captures_resolution: Option<(u32, u32)>,
    /// Typed-oracle selection. None = run ALL registered typed oracles;
    /// Some(names) restricts to the listed ones. Unknown names reject at
    /// load time.
    #[serde(default)]
    pub oracles: Option<Vec<String>>,
    /// Liveness configuration (default 2s timeout, real-time mode).
    #[serde(default)]
    pub liveness: LivenessConfig,
    /// Replay-divergence verification: run the scenario twice against
    /// freshly built Apps and compare per-frame fingerprints. Default
    /// false.
    #[serde(default)]
    pub verify_replay: bool,
    /// Broadened state digest recording: when true, record a u64
    /// per-frame digest covering entity/archetype counts, Transform/
    /// UiTransform translations, and reflected game resources, and
    /// attach the series to the report as `state_digest`. Default
    /// false (zero-cost opt-in). When combined with `verify_replay`,
    /// the digest series of both passes are additionally compared and
    /// a divergence fails the run.
    #[serde(default)]
    pub record_digest: bool,
}

/// One authored screenshot capture (the walkthrough grammar).
///
/// Exactly ONE trigger form per entry: `frame` (absolute tick,
/// the frame-scripted storyboard form), `on_transition` (fires
/// when a reflected resource transitions `from` -> `to`), or
/// `on_event` (fires when the named message type — final path
/// segment, resolved against registered `Messages<T>` channels
/// at run start — is written; poll-detected, no Reflect needed
/// on the event type).
/// `settle_frames` delays the actual capture N frames after the
/// trigger — VFX-peak timing (particles at full throw) and
/// render-latency (a state change takes frames to appear on
/// screen) are BOTH honored by the same modifier.
///
/// `tag` is the PNG filename stem: it must be scenario-unique and
/// path-safe (validated). `expect_clear: true` opts this capture
/// out of the black-capture tripwire (legitimate fade-to-black
/// moments). `caption` rides the manifest verbatim (app-side
/// prose, harness-owned ordering).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CaptureSpec {
    /// Absolute frame index (0-based, driver ticks) at which the
    /// capture triggers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<u64>,
    /// Fire whenever the named message type is written. The
    /// value is the message type's SHORT NAME (final path
    /// segment, e.g. `ObjectiveWon` for
    /// `my_game::events::ObjectiveWon`); it is resolved at run
    /// start against registered `Messages<T>` channels — a typo
    /// or a masked-names build rejects loudly before the first
    /// tick, and detection is a per-frame change-tick poll on
    /// the wrapper resource (NO Reflect on the event type).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_event: Option<String>,
    /// Fire when the reflected resource's state field transitions.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_transition: Option<CaptureTransition>,
    /// Frames to wait AFTER the trigger before capturing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle_frames: Option<u64>,
    /// Scenario-unique, path-safe tag (the PNG filename stem).
    pub tag: String,
    /// Optional manifest caption (prose, app-authored).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Opt OUT of the black-capture tripwire for this capture
    /// (a legitimate fade-to-black moment; probe-source
    /// tripwire is otherwise GATING).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expect_clear: Option<bool>,
}

/// The `on_transition` trigger payload: fires when the
/// resource named `resource` (short-name resolution) shows a
/// state/field transition `from` -> `to` (reflect-compared
/// values; both sides optional — an absent side matches any
/// change).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct CaptureTransition {
    pub resource: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

/// Bot configuration.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct BotConfig {
    #[serde(rename = "type")]
    pub bot_type: BotType,
    #[serde(default = "default_seed")]
    pub seed: u64,
    #[serde(default = "default_rate")]
    pub input_rate_hz: u32,
    /// synthetic_keyboard: frame-indexed raw key presses.
    #[serde(default)]
    pub key_presses: Vec<KeyPressInput>,
    /// synthetic_mouse (any bot): frame-indexed mouse clicks. Unlike
    /// keys, clicks work for both bot types — they are injected at the
    /// same layer the chaos bot samples.
    #[serde(default)]
    pub mouse_clicks: Vec<MouseClickInput>,
    /// Frame-indexed scripted mouse motion (any bot), orthogonal to
    /// clicks and keys: apply `(dx, dy)` per frame for
    /// `repeat_frames` frames.
    #[serde(default)]
    pub mouse_motion: Vec<MotionInput>,
    /// Frame-indexed scripted scroll-wheel input (any bot),
    /// orthogonal to clicks/motion: emit wheel deltas `(dx, dy)` in
    /// `MouseScrollUnit` units at `frame`. Wrote BOTH the raw
    /// `bevy_input::mouse::MouseWheel` form (feeds
    /// `AccumulatedMouseScroll`, the canonical zoom-reader API) and the
    /// wrapped `bevy_window::WindowEvent::MouseWheel` (the only form
    /// bevy_picking's mouse backend reads). Scroll never moves the
    /// cursor: motion stays a separate channel, winit parity.
    #[serde(default)]
    pub mouse_scrolls: Vec<ScrollInput>,
    /// Frame-indexed scripted gamepad connects (the backend-role
    /// bot): spawn a pad entity + engine `GamepadConnectionEvent`.
    /// Any bot type, orthogonal to every other list. See
    /// [`GamepadConnectInput`].
    #[serde(default)]
    pub gamepad_connects: Vec<GamepadConnectInput>,
    /// Frame-indexed scripted gamepad button presses (any bot,
    /// orthogonal): drive the first declared pad. See
    /// [`GamepadButtonInput`].
    #[serde(default)]
    pub gamepad_buttons: Vec<GamepadButtonInput>,
    /// Frame-indexed scripted gamepad axis writes (any bot,
    /// orthogonal): drive the first declared pad. See
    /// [`GamepadAxisInput`].
    #[serde(default)]
    pub gamepad_axes: Vec<GamepadAxisInput>,
    /// Input surface for the chaos bot: which keys it may press.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_surface: Option<RawSurface>,
    /// Chaos bot only: explore instead of picking uniformly at random.
    /// Remembers what it tried on each screen (the set of enabled
    /// widgets) and prefers the least-tried key / widget there, presses
    /// Escape to back out after a few seconds without anything new, and
    /// adds an `exploration` section (screens seen, widgets never
    /// activated, saturation verdict) to the report. Still seeded and
    /// replay-faithful: ties are broken by the recorded random draws.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explore: bool,
    /// Opt in to an input-free run: the bot emits NO inputs, making
    /// the scenario purely observational. Without this flag an empty
    /// synthetic_keyboard input list is rejected at load (a bot that
    /// never acts is usually an authoring slip — a typo'd list, a
    /// dropped key), so observe-only scenarios were unexpressible.
    /// Explicit opt-in keeps the guard for the accidental case while
    /// making intentional observation expressible (the same
    /// unjudgeable-vs-rejected trade as the window_s fix). Chaos bots
    /// may also declare it, though an idle chaos bot is equivalent
    /// to an empty synthetic_keyboard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub passive: bool,
}

/// A scripted mouse click: position + button + hold, frame-indexed.
///
/// Position is optional since the cursor-teleport slice (roundtable
/// v0.25, B2): with `x`/`y` ABSENT the click fires **in place**, at
/// whatever position the harness cursor currently holds — no
/// `CursorMoved`, no `MouseMotion`, exactly the message set a real
/// OS click without a preceding move produces. With `x`/`y` PRESENT
/// the legacy teleport behavior is preserved (cursor jumps to
/// `(x, y)` first), but any synthesized frame delta is disclosed as
/// an informational `cursor_teleport` finding in the report — the
/// compensating-motion hazard (a motion-reader game reacting to the
/// jump as if the player dragged) is loud, never silent. Mixing
/// (one of `x`/`y` present, the other absent) is rejected at load.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MouseClickInput {
    pub frame: u64,
    /// Window-space cursor position in logical pixels. Optional
    /// since the cursor-teleport slice: absent = click in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f32>,
    /// See [`Self::x`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f32>,
    /// Button name: "left", "right", "middle", "back", "forward".
    #[serde(default = "default_click_button")]
    pub button: String,
    /// Hold the button for N frames (default 1, mirroring key_presses;
    /// chaos holds 2 to avoid same-frame press+release cancellation).
    #[serde(default = "default_hold_frames")]
    pub hold_frames: u64,
}

fn default_click_button() -> String {
    "left".into()
}

/// A scripted mouse-motion delta: apply `(dx, dy)` every frame for
/// `repeat_frames` frames starting at `frame`. Orthogonal to the bot
/// type like `mouse_clicks`; the driver advances the cursor position
/// by the delta each frame and writes BOTH the raw `MouseMotion`
/// and the wrapped `WindowEvent::CursorMoved` (winit parity — real
/// winit sources them from different event streams; the takeover
/// synthesizes both from one position stream).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct MotionInput {
    // Frame index the motion starts at.
    pub frame: u64,
    // Raw form: logical-pixel delta applied to the cursor each
    // frame. Mutually exclusive with `turn_to`/`aim_at_point`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dx: Option<f32>,
    // See [`Self::dx`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dy: Option<f32>,
    // Steering form A: sweep to an absolute yaw over
    // `repeat_frames` frames (compiled to a linear ramp of raw
    // deltas using the declared `radians_per_pixel`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_to: Option<TurnToProgram>,
    // Steering form B: compute the yaw that faces `to` from
    // `from` (given the declared conventions), then sweep to it
    // exactly like [`Self::turn_to`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aim_at_point: Option<AimAtPointProgram>,
    // Apply the delta for N frames (default 1; 0 is rejected — a
    // zero-repeat motion writes nothing and would silently no-op).
    #[serde(default = "default_repeat_frames")]
    pub repeat_frames: u64,
}

/// `turn_to`: sweep the accumulated yaw to `yaw_radians` (absolute,
/// relative to the yaw-zero state — see [`AimAtPointProgram::
/// yaw_zero_radians`]) over `repeat_frames` frames, ending exactly
/// at the target. The sweep accounts for all PRIOR motion entries'
/// accumulated dx (each scaled by ITS OWN `radians_per_pixel`), so
/// an authored chain of turns composes; authored prior turns must
/// appear earlier in the same `mouse_motion` list.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct TurnToProgram {
    // Absolute target yaw, radians, relative to yaw-zero.
    pub yaw_radians: f32,
    // The game's look sensitivity: accumulated cursor dx (px)
    // times this yields yaw (radians). REQUIRED and nonzero — a
    // guessed default sensitivity would silently aim wrong (the
    // repeat_frames:0 doctrine: reject what would silently no-op
    // or silently mislead).
    pub radians_per_pixel: f32,
}

/// `aim_at_point`: face a world point. Pure authored geometry —
/// the compiler computes `target_yaw = atan2(to.x - from.x,
/// to.z - from.z) + yaw_zero_radians` and hands it to the same
/// sweep path as [`TurnToProgram`]. The harness never reads game
/// state at compile time (position/heading conventions are the
/// author's to declare; nothing is guessed).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct AimAtPointProgram {
    // Actor position at the entry's start frame `[x, z]`.
    pub from: [f32; 2],
    // Point to face `[x, z]`. Must differ from `from` (a
    // coincident aim has no defined heading — rejected).
    pub to: [f32; 2],
    // World-space heading the actor faces at yaw-zero, radians,
    // in the SAME atan2(x, z) convention as the computed target
    // (heading is measured atan2(x, z); an actor spawning facing
    // -Z with yaw-zero declares yaw_zero_radians = pi, one facing
    // +Z declares 0, +X declares pi/2, -X declares -pi/2).
    pub yaw_zero_radians: f32,
    // See [`TurnToProgram::radians_per_pixel`].
    pub radians_per_pixel: f32,
}

fn default_repeat_frames() -> u64 {
    1
}

/// A scripted scroll-wheel delta: emit `(dx, dy)` at `frame`, in
/// `MouseScrollUnit` units. Units: "line" (the OS wheel-notch unit —
/// one notch ≈ one line; the default, matching a real mouse wheel
/// under winit on desktop platforms) or "pixel" (trackpad/smooth-
/// scroll events deliver pixel-unit deltas). A third unit would be
/// rejected by bevy_input itself, so validation mirrors the two-unit
/// enum exactly.
///
/// Scroll, unlike `mouse_motion`, moves no cursor and holds nothing —
/// it is a pure per-frame message pair, so there is no
/// `repeat_frames` (one entry = one emission; repeat by authoring more
/// entries) and no held state to refcount. Zero deltas are rejected
/// at load (a zero-delta scroll writes a message nothing reacts to —
/// the same silent-no-op doctrine as `repeat_frames: 0`).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ScrollInput {
    /// Frame index the scroll fires at.
    pub frame: u64,
    /// Horizontal scroll amount (positive = right).
    pub dx: f32,
    /// Vertical scroll amount (positive = up, winit's convention).
    pub dy: f32,
    /// Scroll unit: "line" (default, mouse-wheel notches) or
    /// "pixel" (trackpad/smooth scroll).
    #[serde(default = "default_scroll_unit")]
    pub unit: String,
}

fn default_scroll_unit() -> String {
    "line".into()
}

/// Frame-indexed scripted gamepad CONNECT (the backend-role bot).
/// At `frame` the bot does exactly what `bevy_gilrs` does in a live
/// run (`gilrs_system.rs`): spawn the pad entity and write the
/// `GamepadConnectionEvent` the engine's `gamepad_connection_system`
/// consumes (`gamepad.rs:1511` — it inserts `Name` + `Gamepad` on the
/// referenced entity; `GamepadSettings` arrives via `Gamepad`'s
/// `require`). The pad becomes observable to game systems the NEXT
/// frame (the bot writes during `Update`, the engine consumes in
/// `PreUpdate` F+1 — the same one-frame lag every bot input carries;
/// see the schema page's gamepad section).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct GamepadConnectInput {
    /// Frame index the connect fires at.
    pub frame: u64,
    /// Pad name, inserted as the entity's `Name` exactly as an OS
    /// backend would report it. Default "bevy-playtest pad".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// USB vendor id (bevy's `Gamepad::vendor_id`). Informational —
    /// nothing in the engine branches on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor_id: Option<u16>,
    /// USB product id (bevy's `Gamepad::product_id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<u16>,
}

pub fn default_pad_name() -> String {
    "bevy-playtest pad".into()
}

/// Frame-indexed scripted gamepad BUTTON press. Mirrors
/// `mouse_clicks`/`key_presses`: a press writes the raw analog
/// value 1.0 at `frame` and a release 0.0 at `frame + hold_frames`
/// through BOTH raw channels a backend fills (`RawGamepadEvent` +
/// `RawGamepadButtonChangedEvent`, bevy_gilrs parity); the engine's
/// `gamepad_event_processing_system` folds them into the `Gamepad`
/// component's digital state (pressed when raw >= 0.75, released
/// when raw <= 0.65 — `ButtonSettings` defaults, `gamepad.rs:889-898`;
/// the boundaries are INCLUSIVE: 0.75 exactly IS a press, 0.65
/// exactly IS a release) and emits the
/// derived `GamepadButtonStateChangedEvent`/`GamepadButtonChangedEvent`
/// streams. Digital state persists across the hold window (no
/// per-frame repeats). v1: buttons drive the FIRST declared pad
/// (see `GamepadConnectInput`; a scenario may connect more than
/// one pad — extra pads exist for the game to see, but the script
/// drives pad 0 only).
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct GamepadButtonInput {
    /// Frame index the press fires at. Must be at least one frame
    /// AFTER the first `gamepad_connects` frame (the engine's
    /// processing pass for an `Update`-written event runs in
    /// `PreUpdate` frame+1; an event on the connect frame itself
    /// would race the component insert — validation rejects at
    /// load, loud over silent).
    pub frame: u64,
    /// Button name: "south", "east", "north", "west", "c", "z",
    /// "left_trigger", "left_trigger2", "right_trigger",
    /// "right_trigger2", "select", "start", "mode", "left_thumb",
    /// "right_thumb", "dpad_up", "dpad_down", "dpad_left",
    /// "dpad_right" (bevy's `GamepadButton` variants, snake_case).
    pub button: String,
    /// Hold the button for N frames (default 1, mirroring
    /// key_presses/mouse_clicks).
    #[serde(default = "default_hold_frames")]
    pub hold_frames: u64,
}

/// Frame-indexed scripted gamepad AXIS write: set `axis` to the
/// authored `value` on `frame`, once (analog buttons — triggers —
/// are written as digital presses; see `GamepadButtonInput`).
/// Delivered through BOTH raw channels (`RawGamepadEvent` +
/// `RawGamepadAxisChangedEvent`, bevy_gilrs parity); the engine
/// filters through the pad's `AxisSettings` (defaults: deadzone
/// +/-0.05 folds to 0, livezone +/-1.0 saturates, changes smaller
/// than the 0.01 threshold vs the stored value are SWALLOWED) and
/// stores the RAW authored value verbatim in the `Gamepad`
/// component (`filtered_value.raw`, `gamepad.rs:1627`) while the
/// derived `GamepadAxisChangedEvent` carries the SCALED
/// deadzone-remapped value. Authored values outside [-1.0, 1.0]
/// are clamped by the engine itself — NOT at write time
/// (`Axis::set` stores the value verbatim, `axis.rs:48-50`), but at
/// READ time (`Axis::get` clamps to `[Axis::MIN, Axis::MAX]`,
/// `axis.rs:52-59`) — so authored numbers in range arrive verbatim
/// while out-of-range ones read back clamped; author in range.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct GamepadAxisInput {
    /// Frame index the write fires at. Same connect-relative rule
    /// as `GamepadButtonInput::frame`.
    pub frame: u64,
    /// Axis name: "left_stick_x", "left_stick_y", "left_z",
    /// "right_stick_x", "right_stick_y", "right_z" (bevy's
    /// `GamepadAxis` variants, snake_case).
    pub axis: String,
    /// Analog value in [-1.0, 1.0]. Finite (NaN/inf reject at load);
    /// out-of-range values are engine-clamped, not rejected.
    pub value: f32,
}

/// Liveness configuration.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct LivenessConfig {
    #[serde(default)]
    pub mode: LivenessMode,
    #[serde(default = "default_liveness_timeout")]
    pub timeout_s: f32,
    /// Progress-liveness oracle configuration (default: auto mode,
    /// 8.0s window, 0.25s samples). See [`ProgressConfig`].
    #[serde(default, skip_serializing_if = "progress_is_default")]
    pub progress: ProgressConfig,
}

fn progress_is_default(p: &ProgressConfig) -> bool {
    *p == ProgressConfig::default()
}

fn default_liveness_timeout_impl() -> f32 {
    default_liveness_timeout()
}

impl Default for LivenessConfig {
    fn default() -> Self {
        Self {
            mode: LivenessMode::default(),
            timeout_s: default_liveness_timeout_impl(),
            progress: ProgressConfig::default(),
        }
    }
}

/// Liveness mode.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LivenessMode {
    /// Real-time: violation if no liveness signal for timeout_s.
    #[default]
    RealTime,
    /// Disable the liveness oracle (loud: recorded in report warnings).
    Off,
}

// ---------------------------------------------------------------------------
// Progress-liveness configuration
// ---------------------------------------------------------------------------

fn default_progress_window() -> f32 {
    8.0
}

fn default_progress_sample() -> f32 {
    0.25
}

/// What the progress oracle treats as the observable game-state surface.
///
/// - `auto`: counts-only breadth (entity count, archetype count,
///   reflected component-type counts) ∪ marker values ∪
///   `include_paths`-scoped resource values. The counts-only core
///   covers structural progress (spawns, archetype changes,
///   component add/remove) without reflection requirements; the
///   value-bearing parts are additive.
/// - `markers`: only the named markers (see [`ProgressConfig`]).
///   Narrowest and cheapest; requires the game to name its signals.
/// - `off`: the progress oracle does not run at all.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProgressMode {
    #[default]
    Auto,
    Markers,
    Off,
}

/// Progress-liveness configuration: distinguishes a churning-but-dead
/// world (frames keep ticking, no game state evolves) from one that is
/// actually progressing.
///
/// Sampling: the recorder samples the progress surface every
/// `sample_s` seconds of simulated time and evaluates one window every
/// `window_s` seconds (per-window recompute; no cross-window state).
/// Both periods are quantized to whole frames and the window to a
/// whole number of sample intervals (see `ProgressRecorder::new`);
/// authored configs off that grid are rejected by validation.
///
/// Suppression of heartbeat/ticker values: any marker (or, in `auto`,
/// include_paths resource) whose value changes in ≥90% of a window's
/// samples is treated as a ticker for that window and does not count
/// as progress evidence.
///
/// Violation: a stall is a window where the run was churning
/// (frozen-world saw zero changes) at every sampled frame AND no
/// non-ticker surface change occurred. It gates as `stalled_progress`
/// only when the config declares what progress means (`markers`,
/// `include_paths`, mode `markers`, or `require_surface`); otherwise it
/// is the informational `stalled_progress_advisory`, because the
/// counts-only auto core cannot tell a dead game from a quiet stretch.
///
/// An empty surface (nothing verifiable at all) yields the
/// informational `progress_surface_empty` instead.
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ProgressConfig {
    /// Surface selection mode (default `auto`).
    #[serde(default)]
    pub mode: ProgressMode,
    /// Named reflected RESOURCES whose values are hashed into the
    /// surface (full type path or short name, resolved like invariant
    /// targets). These are the game's declared progress markers —
    /// score, lap counters, phase enums, objective states.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub markers: Vec<String>,
    /// Extra resource type paths whose VALUES are hashed into the
    /// surface in `auto` mode. Entries ending in `::` act as path
    /// PREFIXES matching every reflected resource under that module
    /// path (e.g. `"mygame::"` watches `mygame::sim::Score` and
    /// `mygame::clock::Clock` alike); other entries resolve as exact
    /// full type paths or unambiguous short names, failing loudly on
    /// typos or ambiguity. Without this, `auto` covers counts only
    /// for resources — resource values require explicit scoping to
    /// avoid hashing volatile engine-adjacent state.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include_paths: Vec<String>,
    /// Resource type paths (full-path prefix match) to exclude from
    /// the surface — e.g. known tickers or third-party cache types
    /// that would fake progress. Subtracts everywhere, in every mode.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Window length in seconds: one progress verdict per window.
    #[serde(default = "default_progress_window")]
    pub window_s: f32,
    /// Sampling period in seconds within a window.
    #[serde(default = "default_progress_sample")]
    pub sample_s: f32,
    /// Escalate `progress_surface_empty` from informational to gating,
    /// and declare progress so a stall on the counts-only surface gates
    /// as `stalled_progress`. Set when the scenario's purpose REQUIRES
    /// verifiable progress (regression gateways); leave off for
    /// exploratory playtests.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub require_surface: bool,
}

impl Default for ProgressConfig {
    fn default() -> Self {
        Self {
            mode: ProgressMode::default(),
            markers: Vec::new(),
            include_paths: Vec::new(),
            exclude: Vec::new(),
            window_s: default_progress_window(),
            sample_s: default_progress_sample(),
            require_surface: false,
        }
    }
}

/// Raw input surface declaration. Defines what raw inputs are available
/// for the chaos bot to sample from.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawSurface {
    /// Keys for chaos sampling. Default: the standard WASD+arrows
    /// surface — an explicitly empty list opts out of chaos keys
    /// (mouse-only chaos).
    #[serde(default = "default_surface_keys")]
    pub keys: Vec<String>,
    /// Mouse buttons for chaos sampling. Default: all three primary
    /// buttons; an explicitly empty list opts out of chaos clicks.
    #[serde(default = "default_mouse_buttons")]
    pub mouse_buttons: Vec<String>,
}

fn default_mouse_buttons() -> Vec<String> {
    vec!["Left".into(), "Right".into(), "Middle".into()]
}

/// The default chaos keyboard backbone: WASD + arrows. Movement keys
/// reward repetition (position integration compounds), so this is
/// the FALLBACK surface — what the bot samples when no better
/// information exists: no source scan, a failed/empty scan, or a
/// scan yielding no usable keys. Single source of truth for the
/// runtime default surface, the driver's inline default, and
/// [`crate::discovery::source_scan::layered_chaos_keys`] (whose
/// scan-hit arm builds the surface INSTEAD of this one).
pub const BACKBONE_KEYS: &[&str] = &[
    "KeyW",
    "KeyA",
    "KeyS",
    "KeyD",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
];

/// Default chaos keyboard surface: WASD + arrows (kept in lockstep with
/// the runtime default).
fn default_surface_keys() -> Vec<String> {
    BACKBONE_KEYS.iter().map(|s| s.to_string()).collect()
}

impl Default for RawSurface {
    fn default() -> Self {
        Self {
            keys: default_surface_keys(),
            mouse_buttons: default_mouse_buttons(),
        }
    }
}

/// synthetic_keyboard: press+release a key at a given frame, through the
/// real keyboard input chain.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct KeyPressInput {
    pub frame: u64,
    /// Key name: "space", "enter", "escape", "tab", "backspace",
    /// "up"/"down"/"left"/"right", single letters a-z, digits 0-9.
    pub key: String,
    /// Hold the key for N frames (default 1).
    #[serde(default = "default_hold_frames")]
    pub hold_frames: u64,
}

/// A scenario invariant.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct Invariant {
    pub name: String,
    pub rule: InvariantRule,
    // nodes_in_bounds
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_x: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_y: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_z: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_z: Option<f32>,
    /// Target selector. `all` (zero-annotation) applies
    /// `nodes_in_bounds` to every entity with a Transform;
    /// `with_component` names a registered component type for
    /// `component_check` (see `TargetSelector`).
    #[serde(default)]
    pub target_selector: Option<crate::enums::TargetSelector>,
    /// Threshold compared against by `component_check` (numeric).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<serde_json::Value>,
    /// Reflect path to the numeric leaf `component_check` compares
    /// (e.g. `translation.z`, `hp`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Comparison operator for `component_check`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub check: Option<CheckOp>,
    /// Registered resource type name (`resource_check` /
    /// `stagnant_resource`): the full registered type path, or an
    /// unambiguous short path (same resolution rules as
    /// `target_selector.with_component`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<String>,
    /// Rate-form (`stagnant_resource` only): reflect path to the
    /// numeric DRIVER leaf that must strictly advance while the
    /// watched leaf stays constant (e.g. a match clock). Defaults to
    /// the same resource as `resource`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_resource: Option<String>,
    /// Rate-form (`stagnant_resource` only): reflect path to the
    /// numeric driver leaf (on `driver_resource`, default
    /// `resource`) that must strictly advance for the window to
    /// accumulate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_path: Option<String>,
    /// Rate-form (`stagnant_resource` only): the watched leaf must
    /// stay constant for at most this many **driver-leaf units** of
    /// advance before the invariant fires — NOT seconds unless the
    /// driver literally counts seconds (a tick counter advancing
    /// +1 per FixedUpdate tick consumes the window in ticks; a
    /// 300-unit window at 20 ticks/s elapses in 15 wall seconds).
    /// The budget is consumed in the driver's own unit; the author's
    /// mental unit is the driver's unit. On `forbidden_region`
    /// (and the other soak-family rules) it is the fly-by soak:
    /// episodes shorter than the window are discarded as
    /// transients. OMITTING it on `forbidden_region` selects the
    /// instant-fire form — every closed incursion episode is a
    /// finding, no minimum dwell (the driver fields then reject:
    /// they measure a soak that does not exist).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_s: Option<f32>,
    /// Rate-form (`stagnant_resource` only): optional declaration of
    /// the driver leaf's advance rate, in driver units per wall
    /// second. Enables load-time fit validation: with the rate
    /// declared, `window_s / rate` must fit inside `duration_s`, so
    /// an unelidable window is caught at load with a numerically
    /// true message instead of a rejected-by-assumption one. When
    /// omitted, no duration-coupled rejection applies and the
    /// post-run elision audit (`window_unelapsed`) is the only
    /// judge. Doubles as documentation of the driver's unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver_units_per_second: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_s: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_s: Option<f32>,
    /// Eventually mode (`component_check` and `resource_check`): the
    /// predicate must hold for all selected entities (component) /
    /// for the resource leaf (resource) at least once within this
    /// deadline (seconds). Without it, the predicate must hold on
    /// every frame where the selector matched anything / the
    /// resource was present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eventually_s: Option<f32>,
    /// Minimum allowed distance between any two selected entities
    /// (`pairwise_separation` only): ε semantics — this is
    /// "coincident bodies", NOT "personal space". The threshold
    /// must sit BELOW gameplay-speed closing distances or
    /// legitimate fly-bys false-positive; the rule's soak
    /// (`window_s`) discards the rest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_distance: Option<f32>,
    /// Which transform the enumeration reads per selected entity
    /// (`pairwise_separation` only): `local` (default — the
    /// historical behavior, additive-safe for every existing
    /// root-scoped pin) reads `Transform.translation()`;
    /// `global` reads the composed `GlobalTransform.translation()`
    /// — the parented-bodies tier. World-space coincidence among
    /// parented bodies is invisible to the local read (their
    /// locals differ), and coincident locals under differently-
    /// posed parents are not world overlap at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial_frame: Option<crate::enums::SpatialFrame>,
    /// CROSS-POPULATION-ONLY pairs (`pairwise_separation` only,
    /// kickflip's form): judge ONLY pairs whose two entities carry
    /// DIFFERENT union member markers (a mobile rider vs many
    /// static props — prop-prop pairs are pure noise, firing by
    /// construction). Valid ONLY alongside a `with_component_any`
    /// target_selector (rejected otherwise at validation — there
    /// are no populations to cross in the single-name or `all`
    /// forms). Dual-marker (intersection) entities are in every
    /// set they match and therefore pair with EVERYONE, including
    /// same-other-population members — intersection entities are
    /// never excluded from pairing. Default false: all pairs in
    /// the union (the four-seat majority form — guest-guest and
    /// staff-staff interpenetration are real bugs too).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_population_only: Option<bool>,
    /// Numerical tolerance for the compositional identity
    /// (`derived_transform_consistency` only): the absolute
    /// per-element slack between the observed GlobalTransform and
    /// the parent-composed expectation. Composition of healthy
    /// f32 chains sits at ~1e-6..1e-5; real misses diverge by
    /// whole units, so the recorder's default (when this is
    /// omitted) separates noise from signal by orders of
    /// magnitude. Loosen for deep hierarchies
    /// (per-depth growth is a deliberate author decision here,
    /// not a hidden formula) or tighten for near-identity scenes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tolerance: Option<f32>,
    /// Frames to skip at run start before judging consistency
    /// (`derived_transform_consistency` only): relationship
    /// application and first propagation settle asynchronously
    /// during the startup sequence, so the earliest frames can
    /// legitimately disagree. Whole-run skip; judged frames run
    /// [grace_frames, end).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace_frames: Option<u32>,
    /// Entity/component exclusion prefixes for the consistency
    /// check (`derived_transform_consistency` only): camera
    /// smoothing ghosts and interpolation layers legitimately
    /// write GlobalTransform after propagation, so they look
    /// incoherent EVERY frame. Entries are component type-path
    /// PREFIXES (the progress-surface exclude grammar): an entity
    /// carrying any component whose registered name starts with
    /// a prefix is skipped. Prefer the in-game marker
    /// (`SkipDerivedConsistency`) for per-instance opt-outs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude_components: Vec<String>,
    /// Author-declared no-go zone (`forbidden_region` only): an
    /// axis-aligned BOX in world space. A selected entity whose
    /// Transform translation lies inside it (boundaries INCLUDED)
    /// is incursive; incursion frames fold into per-invariant
    /// episodes judged against the `window_s` soak in driver
    /// units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<crate::scenario::RegionBox>,
    /// Anchor selector (`entity_containment` only): a
    /// `with_component` selector naming the entity (or entities)
    /// whose live Transform translation CENTERS the containment
    /// box each frame. Multiple matching anchors mean each
    /// selected entity is judged against EACH anchor box (any
    /// violating anchor counts); the typical authoring has one
    /// anchor (the player, the camera target).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_selector: Option<crate::enums::TargetSelector>,
    /// Per-axis half-extents `[hx, hy, hz]` of the containment box
    /// (`entity_containment` only): the box is CENTERED on the
    /// anchor entity's live translation each frame, so no center
    /// is authored (unlike [`Self::region`]). Every element must
    /// be finite and > 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_half_extents: Option<[f32; 3]>,
    /// Required containment polarity (`entity_containment` only):
    /// `inside` = the follower relation (selected entities must
    /// stay within the anchored box — camera follow, riders,
    /// escort zones); `outside` = the exclusion relation (they
    /// must stay beyond it — personal space, the folded
    /// solid_overlap scope). REQUIRED: the two anchor use-cases
    /// are opposite obligations and a default would silently
    /// pick one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub must_stay: Option<crate::enums::ContainmentSide>,
    /// Legitimate-presence exemption (`forbidden_region` only):
    /// an entity carrying this registered component does not
    /// count as incursive (per entity, per frame). THE FLIP-TEST
    /// DISCIPLINE IS MANDATORY (proposal §1): the exemption must
    /// name the component that marks LEGITIMATE presence (e.g. a
    /// "mounted on the outer lane" tag), never the state the buggy
    /// run is in — an exemption that turns the pre-fix litmus
    /// green has exempted the bug, not the feature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_if: Option<String>,
    /// Anchor selector (`spawn_safety` only): the same
    /// `target_selector` grammar (with_component / all), naming
    /// the anchor set every entering entity must keep
    /// `min_distance` away from, snapshotted at the END of the
    /// judging frame (post-update — same-frame anchors count: an
    /// anchor spawned alongside the entry is a participant, not
    /// an excuse).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_distance_from: Option<crate::enums::TargetSelector>,
    /// Spawn-only semantics (`spawn_safety` only): filter judged
    /// entries to brand-new (id, generation) pairs — pre-existing
    /// entities first acquiring the target component are NOT
    /// judged. Default false: component-addition is the judged
    /// event (a converted enemy appearing inside the anchor zone
    /// is the same bug as a respawned one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawn_only: Option<bool>,
    /// Variant-set restriction (`structure_clearance` only): only
    /// entities whose live enum variant — on the path the selector
    /// component holds — is named in this list are enumerated.
    /// `leaf_where`'s variant-equality generalized to set membership:
    /// the motivating authoring restricts a `Kind`-selected world to
    /// the five STRUCTURE variants so units and fauna are never
    /// pair-checked. The path is the selector component ROOT by
    /// construction (the component IS the enum); every entry must
    /// name a variant that exists on that enum (probe-verified —
    /// a typo is a lint finding, never a silent "never matches").
    /// Optional: absent = no restriction (every selected entity
    /// counts, variant or not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant_any: Option<Vec<String>>,
    /// Margin component (`structure_clearance` only): REQUIRED —
    /// the registered component name (e.g. `HullRadius`) carrying
    /// each entity's per-entity clearance margin. The one-source-
    /// of-truth doctrine: the game stores its hull size where the
    /// game owns retunes, and a scenario can never silently go
    /// stale the way an authored margin map (duplicate constants)
    /// would. Must resolve with component reflection data at
    /// probe time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_component: Option<String>,
    /// Margin leaf path (`structure_clearance` only): REQUIRED —
    /// the numeric reflect path on `margin_component` holding the
    /// entity's margin (e.g. `0` for a newtype `HullRadius(f32)`).
    /// The pair rule: distance(a, b) >= margin_a + margin_b, or
    /// the pair violates by the DEPTH of the shortfall (the
    /// episode observation, larger-is-worse). An entity carrying
    /// the selector marker but NOT `margin_component` is NOT
    /// CHECKABLE (skipped) — the bounds-recorder doctrine, an
    /// authoring gap disclosed by vacuity, never a per-frame
    /// error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin_path: Option<String>,
    /// Scoped watch path (`entity_stagnation` only): the reflect
    /// path on the selected component whose leaf digests are
    /// compared across samples — e.g. `state.Queued.waited` (a
    /// variant-qualified path) or `hunger` (a plain field). The
    /// watch is SCOPED: a change anywhere OUTSIDE this path does
    /// not clear stagnation, so watching `state` does not care
    /// that `hunger` mutated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watch_path: Option<String>,
    /// Arming threshold (`response` only): the watched leaf RISES
    /// above this value to arm the service obligation — armed
    /// demand must fall by at least `drop` within `window_s` of
    /// driver advance. Required, finite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm_above: Option<f64>,
    /// Service magnitude (`response` only): once armed (the watched
    /// leaf rises above `arm_above`), the leaf must fall by at
    /// least this amount within `window_s` of driver advance — in
    /// LEAF units, measured from the armed value. Required,
    /// finite > 0.
    #[serde(default, rename = "drop", skip_serializing_if = "Option::is_none")]
    pub drop_amount: Option<f64>,
    /// Reset signal leaf (`declared_reset` only): a numeric leaf on
    /// the SAME resource that the game raises when IT declares a
    /// reset — typically a monotonic restart counter. Each signal
    /// increment opens a restore obligation: the watched leaf
    /// (`path`) must reach `restore_to` within `tolerance` inside
    /// `window_s` of driver advance. Required, non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal_path: Option<String>,
    /// Declared initial value (`declared_reset` only): the value
    /// the watched leaf must return to within `tolerance` after a
    /// signal increment. Required, finite.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore_to: Option<f64>,
    /// Leader selector (`tracks` only): a `with_component`
    /// selector naming the REFERENCE entities whose leaf the
    /// followers must agree with. REQUIRED; `all` is not
    /// offered (an unbounded leader set is a cost hole and a
    /// vacuity trap). Multiple leaders mean closest-leader
    /// pooling: a follower disagrees only when it disagrees
    /// with EVERY leader (agreeing with any leader is
    /// agreeing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader_selector: Option<crate::enums::TargetSelector>,
    /// Follower selector (`tracks` only): the selector for the
    /// JUDGED entities. REQUIRED; `all` is allowed — "every
    /// Transform-carrying entity must track the leader" is a
    /// legitimate wide demand (the pile discriminator
    /// authored broad). The follower and leader sets may
    /// OVERLAP or coincide: the self-pair form (the same
    /// entity judged through two different leaves) is
    /// first-class.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follower_selector: Option<crate::enums::TargetSelector>,
    /// Numeric reflect path to the LEADER leaf (`tracks` only):
    /// resolved per leader entity via the generic entity path
    /// (selector-component first, Transform fallback) — e.g.
    /// `translation.x` on the leader's Transform.
    /// REQUIRED, non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader_path: Option<String>,
    /// Numeric reflect path to the FOLLOWER leaf (`tracks`
    /// only): resolved per follower entity the same way.
    /// REQUIRED, non-empty. On the self-pair pile form the
    /// follower path addresses the composed axis (e.g.
    /// `0.translation.x` on GlobalTransform) while the leader
    /// path addresses the local axis (`translation.x`).
    /// REQUIRED, non-empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub follower_path: Option<String>,
    /// Precondition (`entity_stagnation` only): a narrow grammar
    /// `path == VariantName` — only entities whose reflected
    /// `path` currently holds `VariantName` are watched (e.g.
    /// `state == Queued`). Absent means no precondition. The
    /// path must resolve and the variant must exist (validated
    /// at probe time — a typo there is an oracle_error, never a
    /// silent "never true"). Redundant with a variant-qualified
    /// `watch_path` (`watch_path: "state.Queued.waited"` implies
    /// `leaf_where: "state == Queued"`) — both present is legal
    /// and idempotent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leaf_where: Option<String>,
    /// Driver discriminator (`entity_stagnation` only): the flat
    /// string naming WHAT leaf advances while the watch stays
    /// digest-constant. `"global_time"` (the default) is the
    /// run's frame clock — seconds, advancerate 1 unit/s by
    /// definition. `"resource"` unlocks the driver triple
    /// (`driver_resource` + `driver_path`, plus the optional
    /// `driver_units_per_second`) VERBATIM — the
    /// stagnant_resource grammar. For a `resource` driver,
    /// `driver_units_per_second` is REQUIRED: the sampling
    /// cadence is scheduled in frames, which needs the driver's
    /// rate to convert `sampling_s` out of driver-leaf units.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub driver: Option<String>,
    /// Sampling cadence (`entity_stagnation` only): the watched
    /// leaf is read every `sampling_s` of driver-leaf advance
    /// (default 1.0) — sampled evaluation is the rule's cost
    /// story (digest reads at a cadence, not every frame). A
    /// stagnation interval spans two consecutive equal-digest
    /// samples, credited `driver(k) - driver(k-1)` and
    /// telescoped across the episode, so firing granularity is
    /// the cadence: `window_s >= 2 * sampling_s` is validated at
    /// load. Coarsen the cadence to hide sub-interval flutters
    /// (with `sampling_s = 10`, an 8s freeze never spans two
    /// samples and is never stuck at all).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sampling_s: Option<f32>,
    /// Crowd radius (`occupancy_cap` only): the neighborhood
    /// size a crowd judgment counts within. Counting is
    /// entity-witnessed (settlement §1): more than `cap`
    /// selected entities within `radius` of a SELECTED ENTITY'S
    /// POSITION (the entity itself included — the count is
    /// self-inclusive, so it is always ≥ 1) sustains a violation;
    /// this is a deliberate approximation of the spec's exact
    /// "any point" — near-collinear circumcenters make exact
    /// counting a float-flake factory, so the ring of entities
    /// spaced just past radius around an empty center is a
    /// documented NON-FIRING case. Must be finite and > 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    /// Crowd cap (`occupancy_cap` only): the maximum number of
    /// selected entities allowed within `radius` of a selected
    /// entity's position (self-inclusive). An INTEGER ≥ 1 —
    /// `cap: 0` is rejected (self-inclusive counting means the
    /// count is always ≥ 1, so a zero cap degenerates to "fire
    /// whenever any entity is selected", a nonsense oracle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cap: Option<u32>,
    /// Order-target selector (`eventually_enters` only): an
    /// optional with_component selector that converts the
    /// no-order form ("≥1 selected entity enters suffices")
    /// into PER-ENTITY obligations — every entity matching
    /// `order_selector` at ANY point inside the declared window
    /// must ITSELF enter the region within that window. A miss
    /// lists the never-entering obligated entities (capped
    /// roster). A declared order_selector that matches ZERO
    /// entities over the whole run is VACUOUS (gating
    /// `vacuous_invariant`, load-adjacent anti-false-confidence
    /// doctrine) — an order clause nobody satisfies proves
    /// nothing. Only the with_component form is accepted; `all`
    /// is rejected (an `all` order selector obligates every
    /// Transform-bearing entity in the world, static scenery
    /// included — a guaranteed miss dressed as an obligation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order_selector: Option<crate::enums::TargetSelector>,
    /// Per-invariant downgrade (`eventually_enters` only):
    /// `true` delivers this invariant's findings under the
    /// INFORMATIONAL companion name
    /// (`eventually_enters_advisory`) — the same evidence, never
    /// gating. An explicit recorded author choice for cautious
    /// or dense scenarios; the default (false) is GATING, per
    /// the anti-fly-over doctrine (a run missing the traversal
    /// it was declared to prove must not read green).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warn_only: Option<bool>,
    /// Injected input identification (`action_effect` only): the
    /// kind, code, and injection FRAME of the scripted press
    /// that opens the obligation window. The frame is the
    /// authored `key_presses`/`mouse_clicks` frame (the driver
    /// fires on frame equality), so the triple must name EXACTLY
    /// ONE authored entry: unmatched (an injection this scenario
    /// never performs) and ambiguous (two authored entries
    /// sharing kind+code+frame) both reject at load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<ActionRef>,
    /// Obligation scope (`action_effect` only): REQUIRED,
    /// `with_component` only (`all` is rejected — an unscoped
    /// obligation includes static scenery and is a guaranteed
    /// miss dressed as a check). Obligation binds to entities
    /// matching this selector AT THE ACTION FRAME; entities
    /// matching later (late joiners) are never obligated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scoped_to: Option<crate::enums::TargetSelector>,
    /// What the action must move, and in which direction
    /// (`action_effect` only): one of three forms — a numeric
    /// reflect-path leaf (`kind: "leaf"`), a world-displacement
    /// vector (`kind: "vector"`), or a region approach
    /// (`kind: "region"`, the eventually_enters compatibility
    /// shim). See `ActionObservable`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observable: Option<ActionObservable>,
    /// Ambient correction mode (`action_effect` only):
    /// `"subtract"` makes each obligated entity's observable
    /// delta NET OF AMBIENT DRIFT — reduced by the mean
    /// observable delta of the `ambient_reference` population
    /// (excluding obligated entities) between the same frame
    /// pair. Absent means raw deltas. The subtraction tier IS
    /// the slice: overmind's harvest-recall incident was an
    /// effect visible only after the floor was divided out.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient: Option<AmbientMode>,
    /// Reference population for ambient subtraction
    /// (`action_effect` only): REQUIRED iff
    /// `ambient: "subtract"`, foreign otherwise. Non-acted
    /// entities whose mean delta estimates the ambient drift.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ambient_reference: Option<crate::enums::TargetSelector>,
}

/// Injected-input identification for `action_effect` invariants:
/// which scripted press opens the obligation window.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(deny_unknown_fields)]
pub struct ActionRef {
    /// Which authored input list the action names: `"key"`
    /// (bot `key_presses`) or `"mouse_button"` (bot
    /// `mouse_clicks`).
    pub kind: ActionKind,
    /// The input code, spelled the same way authoring accepts
    /// spellings — the key name ("space", "w", …) or the mouse
    /// button ("left"): the action↔injection match is
    /// normalized on both sides, so "space" matches an
    /// authored "Space". There is no default; every action
    /// names its code explicitly.
    pub code: String,
    /// The AUTHORED injection frame. The obligation window
    /// opens at this frame; the scoped obligation set is read
    /// at this frame.
    pub frame: u64,
}

/// Which authored input list an `action_effect` action names.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Key,
    MouseButton,
}

impl std::fmt::Display for ActionKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Key => "key",
            Self::MouseButton => "mouse_button",
        })
    }
}

/// Ambient correction mode for `action_effect` invariants.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AmbientMode {
    Subtract,
}

/// The measurable an `action_effect` obligation demands move:
/// one of three authoring forms sharing the `kind` tag.
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ActionObservable {
    /// A numeric reflect-path leaf, resolved per obligated
    /// entity via the tracks three-tier chain (scoped
    /// component → Transform → GlobalTransform). The net
    /// delta over the window must have the declared sign.
    Leaf {
        /// Reflect path to the numeric leaf.
        leaf: String,
        /// Required sign of the net delta: `"increasing"` /
        /// `"decreasing"`.
        direction: LeafDirection,
    },
    /// A world-space displacement direction (onze's transpose
    /// anchor): the entity's GlobalTransform translation
    /// displacement from the action frame, dotted with the
    /// declared unit-free vector, must reach
    /// `min_advancement` (strictly > 0 when defaulted).
    Vector {
        /// Displacement direction to advance along. Finite and
        /// non-zero (a zero vector judges nothing).
        vector: [f32; 3],
        /// Minimum advancement (projection of the displacement
        /// onto `vector`) for satisfaction. Optional; default
        /// demands any strict positive movement; an explicit 0
        /// is allowed as "any positive movement".
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_advancement: Option<f32>,
    },
    /// Distance-to-region-center trajectory (overmind's
    /// recall anchor, the eventually_enters compatibility
    /// shim): the entity's world position must approach the
    /// declared region ("toward") or recede from it ("away").
    Region {
        /// The region box; only its center participates in the
        /// distance trajectory.
        region: RegionBox,
        /// Required distance direction.
        approach: ApproachDirection,
    },
}

/// Required sign of a net leaf delta (`action_effect` leaf
/// form).
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum LeafDirection {
    Increasing,
    Decreasing,
}

/// Required distance trajectory for the `action_effect` region
/// form.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApproachDirection {
    Toward,
    Away,
}

/// An author-declared axis-aligned box region
/// (`forbidden_region` only): world-space center plus per-axis
/// half-extents. Containment is INCLUSIVE on every face — a
/// translation exactly on the boundary counts as inside (pinned by
/// the on-edge battery test; changing this is a doctrine change,
/// not a fix). NaN anywhere in center or half_extents rejects at
/// load (an unjudgeable region must never reach the recorder).
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct RegionBox {
    /// World-space center `[x, y, z]`. Every element must be
    /// finite.
    pub center: [f32; 3],
    /// Per-axis half-extents `[hx, hy, hz]`. Every element must be
    /// finite and > 0 (a zero-thickness wall is a plane, not a
    /// volume; use positive extents).
    pub half_extents: [f32; 3],
}

impl Scenario {
    /// The scenario's EFFECTIVE bot set — the ONE accessor every
    /// consumer funnels through (the `component_names()` lesson:
    /// no consumer re-derives the effective set). Yields `bots`
    /// when non-empty, else the singular `bot` as a one-item
    /// (possibly empty) iterator. A scenario reaching the driver
    /// is guaranteed non-empty by validation (rule 4: neither
    /// present rejects), so consumers may treat empty as
    /// unreachable defense.
    pub fn effective_bots(&self) -> impl Iterator<Item = &BotConfig> {
        if !self.bots.is_empty() {
            Either::Left(self.bots.iter())
        } else {
            Either::Right(self.bot.as_ref().into_iter())
        }
    }

    /// Whether the run is multi-bot (a non-empty `bots` list). The
    /// singular `bot` is exactly today's behavior, so this is the
    /// flag for surfaces that need the v1 multi-bot restrictions
    /// (e.g. minimize's loud REJECT).
    pub fn is_multi_bot(&self) -> bool {
        !self.bots.is_empty()
    }

    /// The SINGULAR bot, for the single-owner systems (chaos,
    /// scripted mouse, scripted motion). Validation guarantees a
    /// scenario reaching the driver has at least one effective bot
    /// (lint rule 4), and every chaos/mouse-armed bot is singular
    /// in v1 (lint rules 6/7 reject multi-bot chaos and multi-bot
    /// mouse inputs), so a validated scenario never hits the
    /// `expect` here. Loud panic over silent no-op (the
    /// component-names lesson: silent holes are the enemy).
    /// Multi-bot consumers must NOT use this — they iterate
    /// [`Scenario::effective_bots`].
    pub fn single_bot(&self) -> &BotConfig {
        self.bot
            .as_ref()
            .expect("validated scenarios carry a singular bot for single-owner systems")
    }
}

/// The two-iterator `Either` the accessor needs (avoids boxing);
/// private to the scenario module.
enum Either<L, R> {
    Left(L),
    Right(R),
}

impl<L, R> Iterator for Either<L, R>
where
    L: Iterator,
    R: Iterator<Item = L::Item>,
{
    type Item = L::Item;
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Either::Left(l) => l.next(),
            Either::Right(r) => r.next(),
        }
    }
}

impl RegionBox {
    /// INCLUSIVE box containment for a world-space translation:
    /// inside when `|t - center| <= half_extent` on EVERY axis.
    /// NaN translations are never inside (NaN comparisons are
    /// false) — the finite_transforms oracle owns NaN findings.
    pub fn contains(&self, t: [f32; 3]) -> bool {
        (t[0] - self.center[0]).abs() <= self.half_extents[0]
            && (t[1] - self.center[1]).abs() <= self.half_extents[1]
            && (t[2] - self.center[2]).abs() <= self.half_extents[2]
    }
}

// ---------------------------------------------------------------------------
// Submodules, re-exported so every pre-split `scenario::X` path
// (and downstream `bevy_playtest::scenario::X`) resolves unchanged.
// ---------------------------------------------------------------------------

mod fields;
mod keys;
mod validate;

pub use keys::*;
pub use validate::*;
