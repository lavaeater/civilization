//! In-process driver: runs a scenario against an already-built Bevy App.
//!
//! Panic/log hooks, single-threaded executor, chaos + synthetic
//! keyboard/mouse bots, frame-timing oracle, frozen-world (soft-lock)
//! oracle with an optional UI-liveness watcher (`takeover`). The
//! bounds/NaN transform oracles live in `oracles`; the full
//! rule-name registry in [`crate::rules`].

use bevy_app::{App, PluginsState, Update};
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{Schedules, SingleThreadedExecutor};
use bevy_ecs::system::SystemParam;
use bevy_input::keyboard::{KeyCode, KeyboardInput};
use bevy_input::{prelude::ButtonInput, ButtonState};
use bevy_math::Vec2;
use bevy_time::{Time, TimeUpdateStrategy};
use bevy_transform::prelude::Transform;
use std::collections::HashMap;
use std::sync::Arc;

use crate::enums::{BotType, PlaytestStatus};
use crate::rules::Rule;
use crate::scenario::{validate_scenario, Scenario, ScenarioError};
use crate::state::PlaytestReport;
use crate::{rules, sinks};

// ---------------------------------------------------------------------------
// Scenario resource
// ---------------------------------------------------------------------------

#[derive(Resource)]
struct ScenarioResource(Arc<Scenario>);

impl ScenarioResource {
    /// The SINGULAR bot, for the single-owner systems (chaos,
    /// scripted mouse, scripted motion). Validation guarantees a
    /// scenario reaching the driver has at least one effective bot
    /// (lint rule 4), and every chaos/mouse-armed bot is singular
    /// in v1 (lint rules 6/7 reject multi-bot chaos and multi-bot
    /// mouse inputs) — so the `expect` is unreachable-unless-buggy,
    /// and a loud panic is the honest failure mode over silently
    /// doing nothing. The multi-bot keyboard system does NOT use
    /// this: it iterates [`Scenario::effective_bots`].
    fn single_bot(&self) -> &crate::scenario::BotConfig {
        self.0.single_bot()
    }
}

/// Wrapper giving core's Bevy-free Violations Resource status in this crate.
#[derive(Resource, Default)]
pub struct RunViolations(pub crate::state::Violations);

/// Wrapper giving core's Bevy-free ChoiceStream Resource status.
#[derive(Resource)]
pub struct RunChoices(pub(crate) crate::choice::ChoiceStream);

// ---------------------------------------------------------------------------
// Panic hook (global, one-time install via core's sinks)
// ---------------------------------------------------------------------------

/// Install the crash-capturing panic hook (idempotent). Shared by
/// the driven run (`run_scenario`) and lint mode's warm-up frame so a
/// boot panic produces a report in both modes, never a bare exit-101
/// crash.
pub(crate) fn install_panic_hook() {
    sinks::install_panic_hook();
}

// ---------------------------------------------------------------------------
// Single-threaded executor enforcement
// ---------------------------------------------------------------------------

fn force_single_threaded(app: &mut App) -> Result<(), ScenarioError> {
    let Some(mut schedules) = app.world_mut().remove_resource::<Schedules>() else {
        return Err(ScenarioError::Rejected(
            "force_single_threaded: Schedules not found".into(),
        ));
    };
    for (_, sched) in schedules.iter_mut() {
        sched.set_executor(SingleThreadedExecutor::new());
    }
    app.world_mut().insert_resource(schedules);
    Ok(())
}

/// Placeholder logical key for synthetic events (physical keycode drives
/// behavior; the game's input handling reads key_code/`text`).
const KEY_UNIDENTIFIED: bevy_input::keyboard::Key =
    bevy_input::keyboard::Key::Unidentified(bevy_input::keyboard::NativeKey::Unidentified);

// ---------------------------------------------------------------------------
// Bot systems (chaos + synthetic_keyboard)
// ---------------------------------------------------------------------------

/// Canonical key name -> KeyCode. Shared by the keyboard bot and the
/// chaos bot's raw fallback.
fn keycode_from_canonical(canonical: &str) -> Option<KeyCode> {
    Some(match canonical {
        "Space" => KeyCode::Space,
        "Enter" => KeyCode::Enter,
        "Escape" => KeyCode::Escape,
        "Tab" => KeyCode::Tab,
        "Backspace" => KeyCode::Backspace,
        "ArrowUp" => KeyCode::ArrowUp,
        "ArrowDown" => KeyCode::ArrowDown,
        "ArrowLeft" => KeyCode::ArrowLeft,
        "ArrowRight" => KeyCode::ArrowRight,
        "ShiftLeft" => KeyCode::ShiftLeft,
        "ControlLeft" => KeyCode::ControlLeft,
        "AltLeft" => KeyCode::AltLeft,
        // "KeyW" -> KeyCode::KeyW ... "Digit5" -> KeyCode::Digit5
        other => {
            const KEYS: [&str; 26] = [
                "KeyA", "KeyB", "KeyC", "KeyD", "KeyE", "KeyF", "KeyG", "KeyH", "KeyI", "KeyJ",
                "KeyK", "KeyL", "KeyM", "KeyN", "KeyO", "KeyP", "KeyQ", "KeyR", "KeyS", "KeyT",
                "KeyU", "KeyV", "KeyW", "KeyX", "KeyY", "KeyZ",
            ];
            const DIGITS: [&str; 10] = [
                "Digit0", "Digit1", "Digit2", "Digit3", "Digit4", "Digit5", "Digit6", "Digit7",
                "Digit8", "Digit9",
            ];
            if let Some(i) = KEYS.iter().position(|k| *k == other) {
                return KEY_CODE_LETTERS.get(i).copied();
            }
            if let Some(i) = DIGITS.iter().position(|k| *k == other) {
                return KEY_CODE_DIGITS.get(i).copied();
            }
            return None;
        }
    })
}

const KEY_CODE_LETTERS: [KeyCode; 26] = [
    KeyCode::KeyA,
    KeyCode::KeyB,
    KeyCode::KeyC,
    KeyCode::KeyD,
    KeyCode::KeyE,
    KeyCode::KeyF,
    KeyCode::KeyG,
    KeyCode::KeyH,
    KeyCode::KeyI,
    KeyCode::KeyJ,
    KeyCode::KeyK,
    KeyCode::KeyL,
    KeyCode::KeyM,
    KeyCode::KeyN,
    KeyCode::KeyO,
    KeyCode::KeyP,
    KeyCode::KeyQ,
    KeyCode::KeyR,
    KeyCode::KeyS,
    KeyCode::KeyT,
    KeyCode::KeyU,
    KeyCode::KeyV,
    KeyCode::KeyW,
    KeyCode::KeyX,
    KeyCode::KeyY,
    KeyCode::KeyZ,
];

const KEY_CODE_DIGITS: [KeyCode; 10] = [
    KeyCode::Digit0,
    KeyCode::Digit1,
    KeyCode::Digit2,
    KeyCode::Digit3,
    KeyCode::Digit4,
    KeyCode::Digit5,
    KeyCode::Digit6,
    KeyCode::Digit7,
    KeyCode::Digit8,
    KeyCode::Digit9,
];

/// Derives `logical_key` for a key code the way winit would on a US
/// QWERTY layout — the same assumption the `KeyCode` names themselves
/// make. Non-printable keys get their named `Key` variant. When
/// `shift_held` is true, letter keys map to their uppercase `Character`
/// variant, matching winit's modifier-aware logical key.
///
/// This matters for consumers like bevy_text's editable-text path,
/// which derives `TextEdit::Insert` from `KeyboardInput::logical_key`:
/// without a `Key::Character` logical key, text inputs are deaf to bot
/// typing even though `ButtonInput<KeyCode>` sees the press.
fn logical_key_for_code(code: KeyCode, shift_held: bool) -> bevy_input::keyboard::Key {
    use bevy_input::keyboard::{Key, KeyCode as KC};

    // Letter keys: case follows Shift (winit resolves the level before
    // reporting the logical key).
    if let Some(i) = KEY_CODE_LETTERS.iter().position(|&k| k == code) {
        let base = if shift_held {
            (b'a' + i as u8).to_ascii_uppercase()
        } else {
            b'a' + i as u8
        };
        return Key::Character((base as char).to_string().into());
    }

    match code {
        KC::Space => Key::Space,
        KC::Enter => Key::Enter,
        KC::Tab => Key::Tab,
        KC::Backspace => Key::Backspace,
        KC::ArrowUp => Key::ArrowUp,
        KC::ArrowDown => Key::ArrowDown,
        KC::ArrowLeft => Key::ArrowLeft,
        KC::ArrowRight => Key::ArrowRight,
        KC::Escape => Key::Escape,
        KC::ShiftLeft | KC::ShiftRight => Key::Shift,
        KC::ControlLeft | KC::ControlRight => Key::Control,
        KC::AltLeft | KC::AltRight => Key::Alt,
        KC::SuperLeft | KC::SuperRight => Key::Super,
        KC::Digit0 => Key::Character("0".into()),
        KC::Digit1 => Key::Character("1".into()),
        KC::Digit2 => Key::Character("2".into()),
        KC::Digit3 => Key::Character("3".into()),
        KC::Digit4 => Key::Character("4".into()),
        KC::Digit5 => Key::Character("5".into()),
        KC::Digit6 => Key::Character("6".into()),
        KC::Digit7 => Key::Character("7".into()),
        KC::Digit8 => Key::Character("8".into()),
        KC::Digit9 => Key::Character("9".into()),
        _ => KEY_UNIDENTIFIED.clone(),
    }
}

/// Chaos bot: emits random raw key presses. Uses the scenario's
/// raw_surface (or the default WASD+arrows surface) — it does not yet
/// consult an IntentSurface. Up to [`CHAOS_HOLD_SLOTS`] keys are held
/// concurrently, each for a per-press drawn duration, so the bot can
/// form chords (accelerate + steer) and exercise charge/grind-style
/// hold mechanics instead of typing one key at a time.
///
/// The draw selects among surface keys not currently held — a physical
/// user cannot press a key they are already holding — so every key
/// draw delivers a real press. Expiry is nonetheless last-holder-
/// releases (see [`ChaosHoldState::release`]): with two slots the
/// `Released` message for a key fires only when no slot still holds it.
/// (Chaos and the scripted keyboard bot are mutually exclusive per
/// scenario, so slot-vs-slot is the only collision case.) All holds
/// deliver at least 2 frames so `ButtonInput` sees `Pressed` for at
/// least one full frame.
#[derive(Resource, Default)]
struct ChaosHoldState {
    /// Active holds: `(key_code, release_frame)`, one entry per occupied
    /// slot. Kept sorted by `release_frame` so expiry is a pop-front.
    held: Vec<(bevy_input::keyboard::KeyCode, u64)>,
}

/// Concurrent chaos key-hold slots.
const CHAOS_HOLD_SLOTS: usize = 2;

/// Draw bounds for chaos hold durations, INCLUSIVE frame counts:
/// delivered holds span `MIN..=MAX` frames (2..=30).
const CHAOS_HOLD_MIN_FRAMES: u64 = 2;
const CHAOS_HOLD_MAX_FRAMES: u64 = 30;

impl ChaosHoldState {
    /// Whether any slot currently holds `code`.
    fn is_held(&self, code: bevy_input::keyboard::KeyCode) -> bool {
        self.held.iter().any(|&(c, _)| c == code)
    }

    /// Register that one holder of `code` let go (the entry was already
    /// removed from `held`). Returns `true` when no other slot still
    /// holds the key — only then may the caller write the `Released`
    /// message (an early release would clear another slot's hold on
    /// the same key). The draw never selects a held key, so this
    /// guards a collision that cannot happen today — kept because it
    /// is the invariant `MouseHoldState` upholds on the mouse side,
    /// and cheap defense-in-depth if a future policy (or a larger K)
    /// lets two slots share a key.
    fn release(&mut self, code: bevy_input::keyboard::KeyCode) -> bool {
        !self.held.iter().any(|&(c, _)| c == code)
    }

    /// Register a new hold in a free slot, keeping `held` sorted by
    /// `release_frame` so expiry is a front-pop. Same-key re-presses
    /// land in a separate slot entry — `release` handles the
    /// last-holder-releases rule.
    fn press(&mut self, code: bevy_input::keyboard::KeyCode, release_at: u64) {
        let pos = self
            .held
            .iter()
            .position(|&(_, at)| release_at < at)
            .unwrap_or(self.held.len());
        self.held.insert(pos, (code, release_at));
    }
}

#[allow(clippy::too_many_arguments)] // a Bevy system: one parameter per resource
fn chaos_bot_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut choices: ResMut<RunChoices>,
    mut hold_state: ResMut<ChaosHoldState>,
    mut explorer: ResMut<crate::explorer::Explorer>,
    ui_targets: Res<UiClickTargets>,
    #[cfg(feature = "input-readers")] bei_keys: Option<Res<BeiKeySurface>>,
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut keyboard: BotKeyboardWriters,
) {
    let rate = scenario.single_bot().input_rate_hz.max(1);
    let interval = (state.tps / rate as u64).max(1);

    // Release expired holds, oldest first. `release` reports whether
    // any OTHER slot still holds the key — only the LAST holder's
    // expiry writes the key's `Released` message.
    //
    // Ordering note: expiry runs BEFORE the candidate computation, so
    // a key expiring on a rate tick immediately re-ents the candidate
    // pool and can be re-drawn the SAME frame — the batch then carries
    // Released(W) followed by Pressed(W). That is a physically
    // realizable ultra-fast retap, and the chaos draw order (release
    // then press) keeps the pair from cancelling (net `pressed` stays
    // true), but a game branching on `just_released` observes a key-up
    // the same frame the key is (again) down. Intentional; pinned by
    // `chaos_same_frame_retap_observes_both_edges` in driver_smoke.
    while hold_state
        .held
        .first()
        .is_some_and(|&(_, release_at)| state.frame >= release_at)
    {
        let (code, _) = hold_state.held.remove(0);
        if hold_state.release(code) {
            keyboard.key_event(code, ButtonState::Released, primary_window.single().ok());
            if explorer.enabled {
                explorer.note_key_release(state.frame);
            }
        }
    }

    // `input_rate_hz` still governs press opportunities: one chance per
    // rate tick, taken only when a slot is free.
    if !state.frame.is_multiple_of(interval) {
        return;
    }
    // Passive opt-in: the bot promised no inputs — emit none (the
    // empty-surface arms below cover declared-surface passivity;
    // this covers the default-surface case).
    if scenario.single_bot().passive {
        return;
    }
    // Explore mode: the keyboard presses on its own tick only (see
    // `explorer::HIT_CREDIT_FRAMES`), or borrows the mouse's tick while a
    // drag holds the mouse (declared keys only then: a probe could never
    // be credited). Without a mouse, every tick is the keyboard's.
    let mouse_off = scenario
        .single_bot()
        .raw_surface
        .as_ref()
        .is_some_and(|s| s.mouse_buttons.is_empty());
    let mut borrowed = false;
    if explorer.enabled {
        explorer.set_cadence(interval);
        if !mouse_off && !crate::explorer::Explorer::keyboard_turn(state.frame, interval) {
            borrowed = crate::explorer::Explorer::mouse_turn(state.frame, interval)
                && explorer.mouse_busy(state.frame);
            if !borrowed {
                return;
            }
        }
    }
    if hold_state.held.len() >= CHAOS_HOLD_SLOTS {
        return;
    }
    // The absent-surface default is BACKBONE_KEYS — the fallback
    // the source-scan layering contract REPLACES when the scan has
    // hits (the parent rewrites the scenario; the driver itself
    // never decides between the arms). A declared surface is
    // authoritative: an explicitly empty `keys` list opts out of
    // chaos keys (mouse-only chaos).
    let keys: Vec<&str> = match &scenario.single_bot().raw_surface {
        Some(surface) => surface.keys.iter().map(String::as_str).collect(),
        None => {
            // BEI explorer seeding (memo §3.4, T-BEI-5): with no
            // authored surface, the game's DECLARED key surface
            // (reader-published, key-eligible bindings only)
            // replaces the blind backbone fallback — the chaos
            // pool starts from real intent. An authored
            // `raw_surface` stays authoritative (precedence note,
            // §3.4). Feature-off builds degrade to the backbone
            // (there is no reader to publish a surface).
            #[cfg(feature = "input-readers")]
            if let Some(res) = bei_keys.as_deref() {
                crate::discovery::bei::chaos_key_candidates(None, Some(res.keys.as_slice()))
            } else {
                crate::scenario::BACKBONE_KEYS.to_vec()
            }
            #[cfg(not(feature = "input-readers"))]
            crate::scenario::BACKBONE_KEYS.to_vec()
        }
    };
    if keys.is_empty() {
        return; // chaos keyboard opted out
    }
    // Candidates exclude surface keys a slot currently holds: a
    // physical user cannot press a key they are already holding down.
    // Drawing only among unheld keys guarantees every key draw
    // DELIVERS a press — the action log derives its entries from key
    // draws, so a drawn-but-skipped press would fabricate an audit
    // entry — and prevents the physically-impossible
    // press-press-release ordering (double `just_pressed` fire). The
    // draw bound shrinks as slots occupy surface keys and is recorded
    // per draw, so replay stays faithful.
    //
    // Explore mode draws from the explorer's pool instead: the declared
    // surface plus prior keys untried on this screen plus keys that were
    // followed by novelty (see `Explorer::key_pool`).
    let explore_pool: Vec<String> = if explorer.enabled {
        explorer.key_pool(&keys)
    } else {
        Vec::new()
    };
    let source: Vec<&str> = if explorer.enabled {
        explore_pool.iter().map(String::as_str).collect()
    } else {
        keys.clone()
    };
    let candidates: Vec<&str> = source
        .iter()
        .filter_map(|&k| {
            let canonical = crate::scenario::normalize_key_name(k)?;
            let code = keycode_from_canonical(canonical)?;
            (!hold_state.is_held(code)).then_some(canonical)
        })
        .collect();
    if candidates.is_empty() {
        return; // every surface key is held (slots >= surface size)
    }
    // Explore mode, stuck: nothing new for a few seconds, so back out
    // with Escape (a deliberate press, unlike the blind chaos surface
    // which never contains Escape). Recorded as a one-way Key draw so
    // the action log names it.
    if explorer.enabled && explorer.stuck(state.frame, state.tps) {
        if let Some(escape) = keycode_from_canonical("Escape") {
            if !hold_state.is_held(escape) {
                choices
                    .0
                    .below_kind(state.frame, 1, crate::choice::ChoiceKind::Key);
                choices.0.label_last("Escape".to_string());
                keyboard.key_event(escape, ButtonState::Pressed, primary_window.single().ok());
                state.metrics.input_count += 1;
                hold_state.press(escape, state.frame + CHAOS_HOLD_MIN_FRAMES);
                explorer.backed_out(state.frame);
                return;
            }
        }
    }
    // Explore mode, a screen with click targets: probes (prior keys,
    // combos) only every other keyboard turn, so the mouse keeps enough
    // turns there (a resting turn with nothing declared to press goes
    // to the mouse). Declared and productive keys are not affected.
    // Every other keyboard turn rests (when there is a mouse to take the
    // turn): keys tried a few times on this screen without effect stand
    // down, so a keyboard surface the game ignores (mines gets WASD +
    // arrows by default) does not halve the mouse's clicks for the whole
    // run. On screens with click targets, probes stand down too.
    let resting = explorer.enabled
        && !mouse_off
        && crate::explorer::Explorer::probe_rest(state.frame, interval);
    let ui_screen = !ui_targets.centers.is_empty();
    let probe_rest = resting || borrowed;
    // A combo due on a turn without probes waits for the next one
    // (pressing a single key instead would move the combo pacing on).
    if probe_rest && explorer.combo_due() {
        return;
    }
    let candidates: Vec<&str> = if borrowed {
        candidates
            .into_iter()
            .filter(|k| !explorer.is_probe_key(k))
            .collect()
    } else if resting {
        candidates
            .into_iter()
            .filter(|k| explorer.is_fresh_key(k) && !(ui_screen && explorer.is_probe_key(k)))
            .collect()
    } else {
        candidates
    };
    if candidates.is_empty() {
        return;
    }
    // Explore mode, combo turn: hold a modifier under a declared or
    // productive key (Ctrl+A, Shift+L). A combo needs both hold slots,
    // so the turn waits for them to be free; the decision depends only
    // on presses delivered, so replays wait the same way.
    if explorer.enabled && !probe_rest && explorer.combo_due() {
        let mut combos: Vec<String> = Vec::new();
        for base in explorer.combo_bases() {
            let Some(base) = crate::scenario::normalize_key_name(&base) else {
                continue;
            };
            if keycode_from_canonical(base).is_none() || crate::explorer::is_modifier(base) {
                continue;
            }
            for modifier in crate::explorer::COMBO_MODIFIERS {
                combos.push(format!("{modifier}+{base}"));
            }
        }
        combos.sort();
        combos.dedup();
        if !combos.is_empty() {
            if !hold_state.held.is_empty() {
                return;
            }
            let names: Vec<&str> = combos.iter().map(String::as_str).collect();
            let pool = explorer.least_tried("combo", &names);
            let name = names[pool[choices.0.below_kind(
                state.frame,
                pool.len() as u64,
                crate::choice::ChoiceKind::KeyCombo,
            ) as usize]];
            choices.0.label_last(name.to_string());
            explorer.record("combo", name);
            explorer.note_key_press(name, state.frame);
            let codes = name
                .split_once('+')
                .and_then(|(m, k)| Some((keycode_from_canonical(m)?, keycode_from_canonical(k)?)));
            let Some((modifier, key)) = codes else {
                return;
            };
            // Drawn as for any press (replay keeps its shape), but a
            // combo is a probe: tapped, so its release stays inside the
            // keyboard's turn.
            let _ = choices.0.below_kind(
                state.frame,
                CHAOS_HOLD_MAX_FRAMES - CHAOS_HOLD_MIN_FRAMES + 1,
                crate::choice::ChoiceKind::KeyHoldFrames,
            );
            let hold_frames = CHAOS_HOLD_MIN_FRAMES;
            // Modifier first, key second, same frame: by the game's
            // Update both are down and the key is `just_pressed`. The
            // key lets go one frame before the modifier, as hands do.
            let window = primary_window.single().ok();
            keyboard.key_event(modifier, ButtonState::Pressed, window);
            keyboard.key_event(key, ButtonState::Pressed, window);
            state.metrics.input_count += 2;
            // Both released on the same frame (key first, then the
            // modifier: same-frame entries keep insertion order), right
            // after the press, inside the keyboard's turn.
            let release_at =
                crate::explorer::Explorer::release_frame(state.frame + hold_frames, interval);
            hold_state.press(key, release_at);
            hold_state.press(modifier, release_at);
            return;
        }
    }
    // Explore mode: draw among the least-tried keys on this screen
    // (uniform draw over the tied set, recorded like any key draw).
    let pool: Vec<usize> = if explorer.enabled {
        explorer.offer_keys(&candidates);
        explorer.least_tried("key", &candidates)
    } else {
        (0..candidates.len()).collect()
    };
    let idx = pool[choices.0.below_kind(
        state.frame,
        pool.len() as u64,
        crate::choice::ChoiceKind::Key,
    ) as usize];
    if explorer.enabled {
        explorer.record("key", candidates[idx]);
        explorer.note_key_press(candidates[idx], state.frame);
    }
    // Resolve the index NOW and label the draw this frame: `value`
    // indexes the unheld-candidate list at draw time, which the report
    // does not contain — the label is what lets the action log name a
    // real key.
    choices.0.label_last(candidates[idx].to_string());
    let Some(code) = keycode_from_canonical(candidates[idx]) else {
        return;
    };
    // Per-press hold duration, drawn AFTER the key index so both draws
    // land at the same frame (mouse bot precedent: position + button at
    // one frame). Value is reduced in [0, 28]; delivered hold is 2..=30
    // frames. Tagged KeyHoldFrames, NOT Key — the action log filters
    // on `ChoiceKind::Key`, and a duration draw is not a key press.
    let hold_draw = choices.0.below_kind(
        state.frame,
        CHAOS_HOLD_MAX_FRAMES - CHAOS_HOLD_MIN_FRAMES + 1,
        crate::choice::ChoiceKind::KeyHoldFrames,
    );
    // Explore mode: a probe key (prior, not yet productive) is tapped, so
    // its release stays inside the keyboard's turn.
    let hold_frames = if explorer.enabled && explorer.is_probe_key(candidates[idx]) {
        CHAOS_HOLD_MIN_FRAMES
    } else {
        CHAOS_HOLD_MIN_FRAMES + hold_draw
    };
    // Dual-form emission mirrors winit's pipeline: raw `KeyboardInput`
    // plus wrapped `WindowEvent::KeyboardInput`, with `logical_key`
    // derived for the key code (US QWERTY assumption, same as the
    // `KeyCode` names) and `text` set on printable presses.
    keyboard.key_event(code, ButtonState::Pressed, primary_window.single().ok());
    state.metrics.input_count += 1;
    // Explore mode: a release is key activity too, so it is moved to
    // just after a keyboard tick, never near the mouse's turn.
    let release_at = if explorer.enabled {
        crate::explorer::Explorer::release_frame(state.frame + hold_frames, interval)
    } else {
        state.frame + hold_frames
    };
    hold_state.press(code, release_at);
}

/// Synthetic keyboard bot: replays scheduled key presses through the real
/// keyboard input chain. Presses are held for `hold_frames` frames before
/// release to avoid the same-frame press+release cancellation bug.
/// Synthetic keyboard bot: replays scheduled key presses through the real
/// keyboard input chain. Presses are held for `hold_frames` frames before
/// release to avoid the same-frame press+release cancellation bug.
/// ONE bot's scheduled-keyboard hold queue. A bots fleet gets one
/// queue PER BOT (memo §3.2, D-1): each queue independently tracks
/// its own press/hold/release cycle, and the driver merges the
/// per-bot emissions onto the one game-visible `KeyboardInput`
/// stream (there is no cross-bot arbitration — two players can
/// hold the same key at once, and both holds produce their own
/// Pressed/Released pairs, exactly like two people sharing one
/// keyboard).
#[derive(Resource, Default)]
struct ScheduledHoldState {
    /// Hold queues, one per effective bot, in `effective_bots()`
    /// order (entry index). Singleton scenarios use slot 0.
    held: Vec<Vec<(bevy_input::keyboard::KeyCode, u64)>>,
}

fn synthetic_keyboard_bot_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut hold_state: ResMut<ScheduledHoldState>,
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut keyboard: BotKeyboardWriters,
) {
    let effective_bots: Vec<&crate::scenario::BotConfig> = scenario.0.effective_bots().collect();
    // Defense-in-depth (per-bot, matching the hoisted lint): a
    // passive bot promised no inputs. Validation already rejected a
    // passive bot declaring scripted inputs, so the list below is
    // empty for passive bots — but a future validation gap must not
    // turn into a silent input leak.
    // Resize the per-bot queue fleet to match the effective set.
    // Extra slots only appear when the scenario was mutated mid-run
    // (not a supported operation); shrink likewise.
    if hold_state.held.len() != effective_bots.len() {
        hold_state.held.resize(effective_bots.len(), Vec::new());
    }
    // Release pass first (all bots), so press and release of the
    // same key in the same frame by different bots merge as
    // bot-0-release-then-bot-1-press on the stream (author order,
    // stable).
    for queue in hold_state.held.iter_mut() {
        queue.retain(|(code, release_at)| {
            if state.frame >= *release_at {
                keyboard.key_event(*code, ButtonState::Released, primary_window.single().ok());
                false
            } else {
                true
            }
        });
    }
    // Press pass: iterate bots in AUTHOR order (the declared entry
    // order — stable, deterministic), firing each bot's frame-scheduled
    // presses. Same-key, same-frame presses from different bots are
    // both emitted (D-1: per-bot messages — a shared keyboard sees
    // both key-downs, exactly like two people).
    for (slot, bot) in effective_bots.iter().enumerate() {
        if bot.passive {
            continue;
        }
        for kp in &bot.key_presses {
            if kp.frame != state.frame {
                continue;
            }
            let Some(canonical) = crate::scenario::normalize_key_name(&kp.key) else {
                continue;
            };
            let Some(code) = keycode_from_canonical(canonical) else {
                continue;
            };
            // Per-press hold duration (default 1 frame after the press).
            let hold_frames = kp.hold_frames.max(1);
            // Dual-form emission mirrors winit's pipeline: raw `KeyboardInput`
            // plus wrapped `WindowEvent::KeyboardInput`, with `logical_key`
            // derived for the key code and `text` set on printable presses.
            keyboard.key_event(code, ButtonState::Pressed, primary_window.single().ok());
            state.metrics.input_count += 1;
            hold_state.held[slot].push((code, state.frame + hold_frames));
        }
    }
}

// ---------------------------------------------------------------------------
// Mouse bots (chaos + scripted)
// ---------------------------------------------------------------------------

/// Canonical mouse-button name -> MouseButton. Mirrors the keyboard
/// name-normalization layer (lowercase shortcuts + canonical spellings).
fn mouse_button_from_canonical(canonical: &str) -> Option<bevy_input::mouse::MouseButton> {
    use bevy_input::mouse::MouseButton;
    Some(match canonical.to_ascii_lowercase().as_str() {
        "left" => MouseButton::Left,
        "right" => MouseButton::Right,
        "middle" => MouseButton::Middle,
        "back" => MouseButton::Back,
        "forward" => MouseButton::Forward,
        _ => return None,
    })
}

/// Authored gamepad-button name -> bevy's `GamepadButton`. Input is
/// the already-normalized canonical spelling (validation resolves
/// and rejects unknowns); the lowercase compare is defensive.
fn gamepad_button_from_canonical(canonical: &str) -> Option<bevy_input::gamepad::GamepadButton> {
    use bevy_input::gamepad::GamepadButton;
    Some(match canonical.to_ascii_lowercase().as_str() {
        "south" => GamepadButton::South,
        "east" => GamepadButton::East,
        "north" => GamepadButton::North,
        "west" => GamepadButton::West,
        "c" => GamepadButton::C,
        "z" => GamepadButton::Z,
        "left_trigger" => GamepadButton::LeftTrigger,
        "left_trigger2" => GamepadButton::LeftTrigger2,
        "right_trigger" => GamepadButton::RightTrigger,
        "right_trigger2" => GamepadButton::RightTrigger2,
        "select" => GamepadButton::Select,
        "start" => GamepadButton::Start,
        "mode" => GamepadButton::Mode,
        "left_thumb" => GamepadButton::LeftThumb,
        "right_thumb" => GamepadButton::RightThumb,
        "dpad_up" => GamepadButton::DPadUp,
        "dpad_down" => GamepadButton::DPadDown,
        "dpad_left" => GamepadButton::DPadLeft,
        "dpad_right" => GamepadButton::DPadRight,
        _ => return None,
    })
}

/// Authored gamepad-axis name -> bevy's `GamepadAxis` (canonical
/// input, defensive lowercase — see
/// [`gamepad_button_from_canonical`]).
fn gamepad_axis_from_canonical(canonical: &str) -> Option<bevy_input::gamepad::GamepadAxis> {
    use bevy_input::gamepad::GamepadAxis;
    Some(match canonical.to_ascii_lowercase().as_str() {
        "left_stick_x" => GamepadAxis::LeftStickX,
        "left_stick_y" => GamepadAxis::LeftStickY,
        "left_z" => GamepadAxis::LeftZ,
        "right_stick_x" => GamepadAxis::RightStickX,
        "right_stick_y" => GamepadAxis::RightStickY,
        "right_z" => GamepadAxis::RightZ,
        _ => return None,
    })
}

/// Per-injected-press pending ledger (B1 cheap tier): writers append
/// on every Pressed write; the driver loop drains it frame-after.
/// The entry's frame is stamped at DRAIN time (once per tick, before
/// resolve), so the writers never need `RunState` — systems holding
/// `ResMut<RunState>` (every bot) would conflict with a `Res`
/// in the writer param.
#[derive(Resource, Default)]
pub(crate) struct InputDeliveryLedger {
    pub(crate) pending: Vec<PendingDelivery>,
}

/// Bundled message writers for the keyboard bots: the raw
/// `KeyboardInput` form (feeds `ButtonInput<KeyCode>` / `ButtonInput<Key>`)
/// and the wrapped `bevy_window::WindowEvent` form. Mirrors the mouse-bot
/// dual-form pattern from #50 so consumers of either stream see bot keys.
#[derive(SystemParam)]
struct BotKeyboardWriters<'w> {
    raw: MessageWriter<'w, KeyboardInput>,
    window: MessageWriter<'w, bevy_window::WindowEvent>,
    modifiers: ResMut<'w, KeyboardModifierState>,
    /// Delivery ledger: every Pressed write registers a pending
    /// check (B1 cheap tier). Owned by the writers so every
    /// injection path — chaos draws, scheduled holds, scripted key
    /// presses, explorer escapes, combo modifiers — traces through
    /// ONE chokepoint. The frame is stamped at drain time (see
    /// [`InputDeliveryLedger`]).
    ledger: ResMut<'w, InputDeliveryLedger>,
}

/// Held-modifier tracking for the bot keyboard pipeline, mirroring the
/// OS-side state winit consults when resolving `logical_key`/`text`.
/// Tracked per physical Shift key so overlapping holds (ShiftLeft still
/// down when ShiftRight releases) don't clear the modifier early.
///
/// This state is owned by the harness rather than read from
/// `ButtonInput<KeyCode>` because the bot writes messages during
/// `Update`; the message→`ButtonInput` translation runs in the next
/// frame's `PreUpdate`, so the resource lags the bot by one frame.
#[derive(Resource, Default)]
struct KeyboardModifierState {
    shift_left_held: bool,
    shift_right_held: bool,
    /// Control, Alt and Super keys currently held (left and right
    /// tracked separately): while any is down, a press types no text.
    command_held: std::collections::BTreeSet<KeyCode>,
}

impl KeyboardModifierState {
    fn shift_held(&self) -> bool {
        self.shift_left_held || self.shift_right_held
    }
}

/// Control, Alt and Super: with one held, winit delivers no `text`.
fn is_command_modifier(code: KeyCode) -> bool {
    matches!(
        code,
        KeyCode::ControlLeft
            | KeyCode::ControlRight
            | KeyCode::AltLeft
            | KeyCode::AltRight
            | KeyCode::SuperLeft
            | KeyCode::SuperRight
    )
}

impl BotKeyboardWriters<'_> {
    /// Writes a bot key event through BOTH message forms, mirroring
    /// winit's pipeline: the raw `KeyboardInput` (feeds
    /// `ButtonInput<KeyCode>` via `keyboard_input_system`) and the
    /// wrapped `bevy_window::WindowEvent::KeyboardInput` (what
    /// wrapped-stream consumers read). `logical_key` and `text` are
    /// derived via `logical_key_for_code` (US QWERTY assumption, same
    /// as the `KeyCode` names), with letter case following the tracked
    /// Shift state; text is set only for presses of printable keys
    /// (Character and Space — space is printable in winit's
    /// text-input pipeline), matching winit's shape.
    fn key_event(
        &mut self,
        key_code: KeyCode,
        btn_state: ButtonState,
        primary_window: Option<Entity>,
    ) {
        // Resolve the modifier state the OS would have had at this
        // event, then fold the event itself into the tracked state.
        let shift_held = self.modifiers.shift_held();
        let command_held = !self.modifiers.command_held.is_empty();
        match key_code {
            KeyCode::ShiftLeft => self.modifiers.shift_left_held = btn_state.is_pressed(),
            KeyCode::ShiftRight => self.modifiers.shift_right_held = btn_state.is_pressed(),
            code if is_command_modifier(code) => {
                if btn_state.is_pressed() {
                    self.modifiers.command_held.insert(code);
                } else {
                    self.modifiers.command_held.remove(&code);
                }
            }
            _ => {}
        }
        let logical_key = logical_key_for_code(key_code, shift_held);
        let raw = KeyboardInput {
            key_code,
            logical_key: logical_key.clone(),
            state: btn_state,
            // Ctrl+S is a shortcut, not typing: no text while a
            // Control/Alt/Super key is held (winit's behavior).
            text: match (&logical_key, btn_state) {
                _ if command_held => None,
                (bevy_input::keyboard::Key::Character(s), ButtonState::Pressed) => Some(s.clone()),
                (bevy_input::keyboard::Key::Space, ButtonState::Pressed) => Some(" ".into()),
                _ => None,
            },
            repeat: false,
            window: primary_window.unwrap_or(Entity::PLACEHOLDER),
        };
        self.raw.write(raw.clone());
        if primary_window.is_some() {
            self.window
                .write(bevy_window::WindowEvent::KeyboardInput(raw));
        }
        // Delivery trace (B1 cheap tier): presses register a pending
        // check against ButtonInput (`just_pressed` at the check
        // frame — the fresh-press signal; `pressed` alone survives a
        // mid-frame clear(), probed empirically), resolved by the
        // driver loop the frame after. Releases carry no state to
        // trace. The frame is stamped at drain time.
        if btn_state.is_pressed() {
            self.ledger.pending.push(PendingDelivery {
                frame: None,
                kind: "key",
                code: format!("{key_code:?}"),
                key: Some(key_code),
                button: None,
            });
        }
    }
}

/// Theoretical viewport size used for headless chaos cursor placement.
/// Windows don't exist under the takeover (winit is dropped); chaos
/// positions are normalized to [0,1]² and scaled into this box so clicks
/// land somewhere plausible inside a default-sized viewport.
const HEADLESS_CLICK_EXTENT: f32 = 1280.0;

/// Bundled message writers for the mouse bots: the raw
/// `MouseButtonInput` form (feeds `ButtonInput<MouseButton>`), the raw
/// `MouseMotion` form (feeds `AccumulatedMouseMotion`), and the wrapped
/// `bevy_window::WindowEvent` form (what bevy_picking reads).
#[derive(SystemParam)]
struct BotMouseWriters<'w, 's> {
    raw: MessageWriter<'w, bevy_input::mouse::MouseButtonInput>,
    motion: MessageWriter<'w, bevy_input::mouse::MouseMotion>,
    wheel: MessageWriter<'w, bevy_input::mouse::MouseWheel>,
    window: MessageWriter<'w, bevy_window::WindowEvent>,
    /// The primary window itself: its cursor position is what bevy_ui's
    /// `ui_focus_system` reads to compute `Interaction` (winit sets it
    /// in a real run; the takeover has no winit).
    primary: Query<'w, 's, &'static mut bevy_window::Window, With<bevy_window::PrimaryWindow>>,
    /// Delivery ledger (B1 cheap tier): see
    /// [`BotKeyboardWriters::ledger`].
    ledger: ResMut<'w, InputDeliveryLedger>,
}

impl BotMouseWriters<'_, '_> {
    /// Writes a bot click through BOTH message forms, mirroring
    /// winit's pipeline: the raw `MouseButtonInput` (feeds
    /// `ButtonInput<MouseButton>`) and the wrapped
    /// `bevy_window::WindowEvent` (what bevy_picking's mouse backend
    /// reads; without it, pointer-driven games never see the click).
    fn click(
        &mut self,
        primary_window: Option<Entity>,
        button: bevy_input::mouse::MouseButton,
        btn_state: ButtonState,
    ) {
        let raw = bevy_input::mouse::MouseButtonInput {
            button,
            state: btn_state,
            window: primary_window.unwrap_or(Entity::PLACEHOLDER),
        };
        self.raw.write(raw);
        if primary_window.is_some() {
            self.window
                .write(bevy_window::WindowEvent::MouseButtonInput(raw));
        }
        // Delivery trace (B1 cheap tier): see `BotKeyboardWriters`.
        // The frame is stamped at drain time.
        if btn_state.is_pressed() {
            self.ledger.pending.push(PendingDelivery {
                frame: None,
                kind: "mouse_button",
                code: format!("{button:?}").to_ascii_lowercase(),
                key: None,
                button: Some(button),
            });
        }
    }

    /// Writes the cursor move through BOTH message forms, mirroring
    /// winit's split: the raw `MouseMotion` (what
    /// `accumulate_mouse_motion_system` sums into
    /// `AccumulatedMouseMotion` — Bevy's canonical frame-delta motion
    /// API) and the wrapped `WindowEvent::CursorMoved` (the only form
    /// bevy_picking consumes). Without the raw form, motion-reader
    /// games (camera pan, look-based controls) see NOTHING from the
    /// bot: winit derives `MouseMotion` from device events, and a
    /// headless takeover has no device-event source.
    ///
    /// The raw form is written even WINDOWLESS: `MouseMotion` has no
    /// window field (it is a device event in real winit), so unlike
    /// the wrapped form it needs no primary window — a MinimalPlugins
    /// app still gets motion, matching the seeding block's rationale.
    ///
    /// Parity is approximate, not literal: real winit sources
    /// `MouseMotion` from unconditional device events and
    /// `CursorMoved.delta` from window events, so the two can
    /// disagree; the harness synthesizes both from one logical-px
    /// position stream, so `MouseMotion.delta` and
    /// `CursorMoved.delta` always match. Sound as a takeover model
    /// (same deltas a real OS-level mouse move would produce), but
    /// not what winit literally emits in multi-window or
    /// device-event-only setups.
    ///
    /// Like winit's `CursorMoved.delta`, the motion is `None` when no
    /// prior cursor position existed (first appearance is a
    /// teleport, not a movement).
    fn cursor_moved(&mut self, primary_window: Option<Entity>, pos: Vec2, last_pos: Option<Vec2>) {
        if let Some(delta) = last_pos.map(|last| pos - last) {
            self.motion.write(bevy_input::mouse::MouseMotion { delta });
        }
        if let Some(entity) = primary_window {
            self.window.write(bevy_window::WindowEvent::CursorMoved(
                bevy_window::CursorMoved {
                    window: entity,
                    position: pos,
                    delta: last_pos.map(|last| pos - last),
                },
            ));
        }
        // Third form: the window's own cursor position, which winit
        // updates on every move. bevy_ui's `ui_focus_system` reads ONLY
        // this (`Window::physical_cursor_position`) to compute
        // `Interaction`, so without it no `Interaction`-driven button
        // (bevy_ui `Button`, common despite the 0.20 deprecation) could
        // ever be hovered or pressed under the takeover. This marks the
        // Window `Changed` on every move, exactly as winit does (it sets
        // the position through `&mut Window` on each real cursor move).
        if let Ok(mut window) = self.primary.single_mut() {
            window.set_cursor_position(Some(pos));
        }
    }

    /// Writes a scroll-wheel event through BOTH message forms, mirroring
    /// winit's pipeline: the raw `bevy_input::mouse::MouseWheel` (what
    /// `accumulate_mouse_scroll_system` sums into `AccumulatedMouseScroll`
    /// — Bevy's canonical zoom-reader API) and the wrapped
    /// `bevy_window::WindowEvent::MouseWheel` (the only form
    /// bevy_picking's mouse backend reads; without it, scrollable-UI
    /// games never see the wheel). Scroll moves no cursor and holds no
    /// button — it is a pure per-frame message pair, so unlike clicks
    /// and motion there is no ledger entry (no `ButtonInput` channel
    /// underlies it) and no hold bookkeeping.
    ///
    /// The raw form is written even WINDOWLESS, mirroring `MouseMotion`:
    /// the raw message's window field carries a placeholder entity and
    /// only the wrapped form targets the primary window — a
    /// MinimalPlugins app still gets scroll.
    fn scroll(
        &mut self,
        primary_window: Option<Entity>,
        unit: bevy_input::mouse::MouseScrollUnit,
        dx: f32,
        dy: f32,
    ) {
        let raw = bevy_input::mouse::MouseWheel {
            unit,
            x: dx,
            y: dy,
            window: primary_window.unwrap_or(Entity::PLACEHOLDER),
            // Real mouse wheels always report TouchPhase::Moved (the
            // field exists for trackpad momentum carries).
            phase: bevy_input::touch::TouchPhase::Moved,
        };
        self.wheel.write(raw);
        if primary_window.is_some() {
            self.window.write(bevy_window::WindowEvent::MouseWheel(raw));
        }
    }
}

/// Shared mouse hold state for BOTH the chaos and scripted mouse bots,
/// keyed by button with a hold count. Overlapping holds on the same
/// physical button (e.g. chaos pressing `Left` while a scripted click
/// still holds it) must NOT emit `Released` while another holder is
/// active — `ButtonInput::pressed` would clear prematurely. The
/// `Released` message is emitted only when the LAST holder lets go.
#[derive(Resource, Default)]
struct MouseHoldState {
    /// Outstanding holds per button across all sources (chaos +
    /// scripted). A button leaves this map when its count reaches 0.
    counts: HashMap<bevy_input::mouse::MouseButton, u32>,
    /// Pending chaos hold: one button at a time. `(button, release_frame)`.
    chaos_pending: Option<(bevy_input::mouse::MouseButton, u64)>,
    /// Pending scripted holds: one entry per outstanding scripted click
    /// `(button, release_frame)`. A Vec, not a single slot — the schema
    /// accepts multiple clicks per frame and clicks scheduled while a
    /// hold is active; every declared click gets a matching release.
    scripted_pending: Vec<(bevy_input::mouse::MouseButton, u64)>,
    /// Explore-mode drag in progress: the cursor moves from `from` to
    /// `to` while the chaos hold lasts, arriving on frame `end` (the
    /// release frame).
    chaos_drag: Option<ChaosDrag>,
}

#[derive(Clone, Copy)]
struct ChaosDrag {
    from: Vec2,
    to: Vec2,
    start: u64,
    end: u64,
}

/// Frames an explore-mode drag takes from press to release: one short
/// of two default ticks, so the release (a frame with no new press)
/// does not land on the mouse's next tick.
const DRAG_FRAMES: u64 = 11;

impl MouseHoldState {
    /// Register a press from one source. Emits `true` when the
    /// 0 -> 1 transition happened (the caller writes the `Pressed`
    /// message — which it does unconditionally anyway).
    fn press(&mut self, button: bevy_input::mouse::MouseButton) {
        *self.counts.entry(button).or_insert(0) += 1;
    }

    /// Register a release from one source. Returns `true` when the
    /// last holder let go — only then must the caller write the
    /// `Released` message (an early release would clear another
    /// source's hold on the same button).
    fn release(&mut self, button: bevy_input::mouse::MouseButton) -> bool {
        match self.counts.get_mut(&button) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            Some(_) => {
                self.counts.remove(&button);
                true
            }
            None => false, // unbalanced release; nothing to clear
        }
    }
}

/// Cursor position resource: the harness owns the cursor under the
/// takeover (winit, which normally writes it, is dropped). Headless by
/// construction — a plain f32 pair, never an OS event.
#[derive(Resource, Default)]
pub struct CursorInputResource {
    /// Window-space position in logical pixels. None until the first
    /// mouse bot event.
    position: Option<Vec2>,
}

impl CursorInputResource {
    fn set(&mut self, pos: Vec2) {
        self.position = Some(pos);
    }

    /// Current window-space cursor position, if the bot moved it.
    pub fn position(&self) -> Option<Vec2> {
        self.position
    }
}

/// Enumerated UI click targets for the chaos mouse bot
/// (`takeover` feature): window-space PHYSICAL-pixel centers of
/// declared interactables, captured after the first frame and
/// RE-MIRRORED on every periodic recapture by the driver loop
/// (never a scheduled system — same census / static-scan neutrality
/// doctrine as the lw capture; see `driver.rs`'s recorder
/// comments). Between recaptures (up to one interval, ~0.5s) the
/// centers lag the world: the bot can briefly aim at a moved or
/// despawned widget's old position and cannot yet aim at a newly
/// opened one. The resource itself is
/// unconditional so the bot's targeting math compiles identically
/// in every build; feature-off builds simply leave `centers`
/// empty, which keeps the legacy targeting path byte-for-byte.
/// Harness bookkeeping is doubly invisible: the digest excludes
/// `bevy_playtest::`-prefixed resources, and insertion happens
/// after the capability-census and static-scan capture points.
#[derive(Resource, Default)]
pub(crate) struct UiClickTargets {
    /// Interactable centers in physical window pixels,
    /// deterministically ordered (entity index — `enumerate_ui`'s
    /// order).
    pub(crate) centers: Vec<Vec2>,
    /// Name and disabled flag of each center, same order (explorer).
    pub(crate) ids: Vec<(String, bool)>,
    /// Whether each center can be dragged, same order.
    pub(crate) draggable: Vec<bool>,
    /// Whether each center accepts drops, same order.
    pub(crate) drop_target: Vec<bool>,
}

/// The BEI-declared KEY surface (`input-readers`), captured post-
/// update by the driver loop from `discovery::bei::read_declared`
/// and consumed next tick by the chaos keyboard turn. Same
/// resource-bridge doctrine as [`UiClickTargets`]: the bot's
/// in-schedule code cannot reach driver-loop locals, and seeding
/// the explorer pool from the game's real intent surface (memo
/// §3.4) is exactly this kind of one-way, one-writer channel.
/// Holds KEY-ELIGIBLE canonical names only (bare Keyboard /
/// MouseButton with empty mod_keys — memo N4; motion/wheel/gamepad/
/// AnyKey/Custom/None never seed a key-press pool).
#[cfg(feature = "input-readers")]
#[derive(Resource, Default)]
pub(crate) struct BeiKeySurface {
    /// Canonical key names, deterministically ordered (reader row
    /// order — context entity, action entity, binding entity).
    pub(crate) keys: Vec<String>,
}

/// The node a click on `hovered` should credit, if any. A game handling
/// clicks with one global observer recognizes its targets by one of its
/// own components (`TileCell`, `ButtonAction`), so the credit goes to
/// the hovered node or its nearest ancestor (up to three levels) that
/// carries a game-defined component: a cell's number label credits the
/// cell, and plain labels or layout containers are never learned. When
/// component names are unreadable (bevy `debug` off) the hovered node
/// itself is credited. A node covering half the window or more is
/// layout, never a target.
#[cfg(feature = "takeover")]
fn credited_node(world: &World, hovered: Entity, window_area: f32) -> Option<Entity> {
    let mut entity = hovered;
    for _ in 0..=3 {
        let computed = world.get::<bevy_ui::ComputedNode>(entity)?;
        let size = computed.size;
        if window_area > 0.0 && size.x * size.y >= 0.5 * window_area {
            return None;
        }
        match has_game_component(world, entity) {
            Some(true) => return Some(entity),
            None => return Some(hovered),
            Some(false) => {}
        }
        entity = world.get::<ChildOf>(entity)?.parent();
    }
    None
}

/// Whether `entity` carries a component defined outside the engine and
/// the standard library; None when component names are masked.
#[cfg(feature = "takeover")]
fn has_game_component(world: &World, entity: Entity) -> Option<bool> {
    let entity_ref = world.get_entity(entity).ok()?;
    let mut game = false;
    for &id in entity_ref.archetype().components() {
        let name = world.components().get_info(id)?.name().to_string();
        if name.starts_with('<') {
            return None;
        }
        if !crate::explorer::is_engine_type_path(&name) {
            game = true;
        }
    }
    Some(game)
}

/// Archetypes of the laid-out UI nodes the mouse pointer hovers.
#[cfg(feature = "takeover")]
fn hovered_archetypes(world: &World) -> Vec<Vec<usize>> {
    let Some(hover) = world.get_resource::<bevy_picking::hover::HoverMap>() else {
        return Vec::new();
    };
    let Some(hits) = hover.get(&bevy_picking::pointer::PointerId::Mouse) else {
        return Vec::new();
    };
    let window_area = world
        .iter_entities()
        .find_map(|e| {
            e.get::<bevy_window::PrimaryWindow>()?;
            let w = e.get::<bevy_window::Window>()?;
            Some(w.physical_width() as f32 * w.physical_height() as f32)
        })
        .unwrap_or(0.0);
    let mut entities: Vec<Entity> = hits
        .keys()
        .filter_map(|&e| credited_node(world, e, window_area))
        .collect();
    entities.sort_unstable_by_key(|e| e.index());
    entities.dedup();
    let mut keys: Vec<Vec<usize>> = entities
        .into_iter()
        .filter_map(|e| crate::discovery::ui_surface::archetype_key(world, e))
        .collect();
    keys.sort();
    keys.dedup();
    keys
}

/// Chaos mouse bot: on input-rate ticks, picks a random surface button,
/// moves the cursor to a random position, presses, and releases after
/// the hold window — mirroring the chaos keyboard bot's scheduling so
/// `mode_parity` semantics stay aligned between modes.
///
/// Draw order per click event: position first (one draw), then button.
/// Position is quantized into a u32 (16 bits per axis) — identical
/// seeds replay identically with no float-formatting drift.
///
/// Delivery goes through BOTH message forms, mirroring winit's real
/// pipeline: the raw `MouseButtonInput` (feeds ButtonInput<MouseButton>)
/// and the wrapped `WindowEvent` (what bevy_picking's mouse backend
/// reads; without it, pointer-driven games never see the click). The
/// cursor move is likewise written as a wrapped `WindowEvent::CursorMoved`
/// targeted at the primary window entity — picking normalizes the
/// event's window against `PrimaryWindow` and silently drops
/// non-primary targets.
// Eight SystemParams: the standard bot state quintet (state,
// scenario, choices, hold, cursor) + the enumerated UI targets +
// window lookup + message writers. Grouping further would need a
// bespoke SystemParam bundle per system — not worth it for one
// system.
#[allow(clippy::too_many_arguments)]
fn chaos_mouse_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut choices: ResMut<RunChoices>,
    mut hold_state: ResMut<MouseHoldState>,
    mut cursor: ResMut<CursorInputResource>,
    ui_targets: Res<UiClickTargets>,
    mut explorer: ResMut<crate::explorer::Explorer>,
    // Entity only: the Window itself is read through `writers.primary`
    // (a second `&Window` query would conflict with its `&mut Window`).
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut writers: BotMouseWriters,
) {
    let rate = scenario.single_bot().input_rate_hz.max(1);
    let interval = (state.tps / rate as u64).max(1);
    let hold_frames = 2u64;

    // One (window, size, scale) snapshot per frame; None = no window
    // (pure headless apps) — fall back to the theoretical extent and
    // skip the wrapped WindowEvent forms (nothing consumes them
    // without a window anyway).
    let window = primary_window
        .single()
        .ok()
        .zip(writers.primary.single().ok())
        .map(|(entity, w)| {
            (
                entity,
                // Logical extent: scale bot positions INTO the real window
                // so clicks land on-screen (picking ignores off-window hits).
                Vec2::new(w.width(), w.height()),
                // Physical→logical conversion for enumerated widget
                // centers (physical px, see ui_surface.rs).
                w.scale_factor(),
            )
        });

    // Drag in progress: one cursor step per frame (picking needs
    // motion WHILE pressed for DragStart/Drag), reaching `to` on the
    // release frame, before the release below.
    if let Some(drag) = hold_state.chaos_drag {
        if state.frame > drag.start {
            let t = ((state.frame - drag.start) as f32 / (drag.end - drag.start) as f32).min(1.0);
            let pos = drag.from.lerp(drag.to, t);
            let last_pos = cursor.position();
            cursor.set(pos);
            writers.cursor_moved(window.map(|(e, _, _)| e), pos, last_pos);
        }
        if state.frame >= drag.end {
            hold_state.chaos_drag = None;
        }
    }

    // Release held button if its hold duration expired. Only the last
    // outstanding hold on a button emits `Released` — a scripted click
    // holding the same button keeps it pressed.
    let mut released_now = false;
    if let Some((button, release_at)) = hold_state.chaos_pending {
        if state.frame >= release_at {
            if hold_state.release(button) {
                writers.click(window.map(|(e, _, _)| e), button, ButtonState::Released);
            }
            hold_state.chaos_pending = None;
            released_now = true;
            // Cursor stays where it was — hover state persists.
        }
    }
    // Explore mode: no new press on a release frame (a drop's reaction
    // would be credited to the new click).
    if explorer.enabled && released_now {
        return;
    }

    if hold_state.chaos_pending.is_some() || !state.frame.is_multiple_of(interval) {
        return;
    }
    // Passive opt-in: the bot promised no inputs — emit none (the
    // empty-surface arm below covers declared-surface passivity;
    // this covers the default-surface case).
    if scenario.single_bot().passive {
        return;
    }
    // Explore mode: the mouse presses on its own tick, or takes the
    // keyboard's when the keyboard (which runs first) left it unused.
    let mut own_tick = true;
    if explorer.enabled {
        own_tick = crate::explorer::Explorer::mouse_turn(state.frame, interval);
        let spare = crate::explorer::Explorer::keyboard_turn(state.frame, interval)
            && !explorer.keyboard_acted(state.frame);
        if !own_tick && !spare {
            return;
        }
    }

    // Surface: declared mouse_buttons. `Some(surface)` is authoritative:
    // an explicitly empty list opts OUT of chaos mouse (keyboard-only
    // chaos). Absent surface = default three buttons (default-on).
    let buttons: Vec<String> = match &scenario.single_bot().raw_surface {
        Some(surface) => surface.mouse_buttons.clone(),
        None => vec!["Left".into(), "Right".into(), "Middle".into()],
    };
    if buttons.is_empty() {
        return; // chaos mouse opted out
    }

    // Draw order: position first (single u32 draw), then button.
    let pos_draw = choices.0.below_kind(
        state.frame,
        1u64 << 32,
        crate::choice::ChoiceKind::MousePosition,
    );
    let button_idx = choices.0.below_kind(
        state.frame,
        buttons.len() as u64,
        crate::choice::ChoiceKind::MouseButton,
    ) as usize;
    // Divide by 65536, not 65535: the max quantized axis value is
    // 0xFFFF, and dividing by 65535 would yield exactly 1.0 — placing
    // the cursor AT the width/height edge, outside the viewport's
    // half-open bounds ([0, width) x [0, height)). Picking (and any
    // hit test) would drop those clicks even on a fullscreen target.
    let x_norm = (pos_draw >> 16) as f32 / 65536.0;
    let y_norm = (pos_draw & 0xFFFF) as f32 / 65536.0;

    let Some(button_name) = buttons.get(button_idx) else {
        return;
    };
    let Some(button) = mouse_button_from_canonical(button_name) else {
        return;
    };

    // Scale the normalized position into the target viewport: the real
    // window's logical size when it exists (so clicks land ON-SCREEN —
    // picking ignores off-window positions), else the theoretical
    // extent.
    //
    // UI-target interleave (`takeover`): the SAME single draw's
    // lowest bit routes — odd targets an enumerated widget center
    // (selected by the remaining 31 bits over the captured list),
    // even keeps the legacy quantized-random position. Deterministic
    // and replay-safe: `below_kind` stores the REDUCED draw, so the
    // routing bit is part of the recorded value and replays
    // identically. Empty target list (feature off, capture pending,
    // or no declared UI) degenerates to the even path everywhere.
    // ~50% of clicks still explore undeclared regions — counts are
    // annotations, never licenses to prune probe surfaces.
    let extent = window
        .map(|(_, size, _)| size)
        .unwrap_or(Vec2::splat(HEADLESS_CLICK_EXTENT));
    // Explore mode: 3 of 4 clicks go to the least-tried ENABLED widget
    // on this screen (tie broken by the draw's upper bits), 1 of 4 keep
    // the random position so undeclared regions are still probed.
    // Explore mode: every few mouse actions is a drag (often when a
    // node on screen declares drag handling, rarely otherwise, see
    // `Explorer::drag_due`). A drag starts from a draggable node when
    // there is one, else picks its start like a click.
    let enabled: Vec<usize> = (0..ui_targets.centers.len())
        .filter(|&i| ui_targets.ids.get(i).is_some_and(|(_, disabled)| !disabled))
        .collect();
    let draggable: Vec<usize> = enabled
        .iter()
        .copied()
        .filter(|&i| ui_targets.draggable.get(i).copied().unwrap_or(false))
        .collect();
    let drop_targets: Vec<usize> = enabled
        .iter()
        .copied()
        .filter(|&i| ui_targets.drop_target.get(i).copied().unwrap_or(false))
        .collect();
    let is_drag =
        explorer.enabled && explorer.drag_due(!draggable.is_empty() || !drop_targets.is_empty());
    let action = if is_drag { "drag" } else { "click" };
    let starts = if is_drag && !draggable.is_empty() {
        &draggable
    } else {
        &enabled
    };
    let explore_target = if explorer.enabled && !pos_draw.is_multiple_of(4) {
        let names: Vec<&str> = starts
            .iter()
            .map(|&i| ui_targets.ids[i].0.as_str())
            .collect();
        if names.is_empty() {
            None
        } else {
            let tied = explorer.least_tried(action, &names);
            let pick = tied[((pos_draw >> 2) as usize) % tied.len()];
            explorer.record(action, names[pick]);
            // Index into `enabled`, so the drag destination can skip it.
            let start = enabled
                .iter()
                .position(|&i| i == starts[pick])
                .unwrap_or(pick);
            Some((start, ui_targets.centers[starts[pick]]))
        }
    } else {
        None
    };
    let start_widget = explore_target.map(|(pick, _)| pick);
    let pos = if let Some((_, center_physical)) = explore_target {
        let scale = window.map(|(_, _, scale)| scale).unwrap_or(1.0);
        center_physical / scale
    } else if !explorer.enabled && pos_draw % 2 == 1 && !ui_targets.centers.is_empty() {
        // Select the widget by the remaining bits, deterministically:
        // the list is entity-index-ordered (see UiClickTargets).
        let index = ((pos_draw >> 1) as usize) % ui_targets.centers.len();
        let center_physical = ui_targets.centers[index];
        // Centers are physical window px; the cursor is logical px.
        // No window (headless fallback) means no scale factor: the
        // centers were captured against HEADLESS_CLICK_EXTENT-less
        // synthetic viewport geometry and need no conversion.
        let scale = window.map(|(_, _, scale)| scale).unwrap_or(1.0);
        center_physical / scale
    } else {
        Vec2::new(x_norm * extent.x, y_norm * extent.y)
    };
    let last_pos = cursor.position();
    cursor.set(pos);
    // Both forms: raw MouseMotion needs no window (device event in
    // real winit); the wrapped CursorMoved targets a window.
    writers.cursor_moved(window.map(|(e, _, _)| e), pos, last_pos);
    writers.click(window.map(|(e, _, _)| e), button, ButtonState::Pressed);
    state.metrics.input_count += 1;
    hold_state.press(button);
    let mut release_at = state.frame + hold_frames;
    if explorer.enabled {
        explorer.note_mouse_action(is_drag);
    }
    if is_drag {
        // Destination: a second recorded position draw, same frame.
        // 3 of 4: a drop target other than the start when there is one,
        // else another enabled widget (so DragDrop can fire on it);
        // otherwise a random point, as for clicks.
        let to_draw = choices.0.below_kind(
            state.frame,
            1u64 << 32,
            crate::choice::ChoiceKind::MousePosition,
        );
        let scale = window.map(|(_, _, scale)| scale).unwrap_or(1.0);
        let drops: Vec<usize> = (0..enabled.len())
            .filter(|&i| Some(i) != start_widget && drop_targets.contains(&enabled[i]))
            .collect();
        let others: Vec<usize> = if drops.is_empty() {
            (0..enabled.len())
                .filter(|&i| Some(i) != start_widget)
                .collect()
        } else {
            drops
        };
        let to = if !to_draw.is_multiple_of(4) && !others.is_empty() {
            let other = others[((to_draw >> 2) as usize) % others.len()];
            ui_targets.centers[enabled[other]] / scale
        } else {
            Vec2::new(
                (to_draw >> 16) as f32 / 65536.0 * extent.x,
                (to_draw & 0xFFFF) as f32 / 65536.0 * extent.y,
            )
        };
        release_at = state.frame + DRAG_FRAMES;
        hold_state.chaos_drag = Some(ChaosDrag {
            from: pos,
            to,
            start: state.frame,
            end: release_at,
        });
    }
    hold_state.chaos_pending = Some((button, release_at));
    if explorer.enabled {
        // Only a click arms the learning probe: a drag sweeps the cursor
        // over other nodes, whose reactions are not the start node's.
        // Only a click on the mouse's own tick arms the learning probe:
        // a drag sweeps the cursor over other nodes, and a borrowed
        // keyboard tick has key releases landing right after it.
        explorer.note_press(
            state.frame,
            start_widget.is_none() && !is_drag && own_tick,
            release_at,
            is_drag,
        );
    }
}

/// Scripted mouse motion (`mouse_motion`): frame-indexed logical-px
/// deltas, applied for `repeat_frames` frames starting at `frame`.
/// Orthogonal to the bot type like `mouse_clicks`, and to clicks in
/// the same scenario (clicks apply first within a frame — system
/// order in the Update tuple; a same-frame click then moves FROM the
/// click's position, the sequence a real user produces).
///
/// Semantics vs the first appearance: a motion script applies its
/// first delta from the cursor's CURRENT position — the window-space
/// origin (0, 0) when the cursor was previously unset (e.g. a
/// motion-only scenario). Unlike a scripted click (a teleport-in
/// carrying no motion), the delta IS the input here, so the raw
/// `MouseMotion` is delivered on EVERY frame of the window, including
/// the first, and the wrapped `CursorMoved` carries the full delta
/// from the starting position. This mirrors real winit, whose
/// device-event `MouseMotion` is unconditional. Consequence for probe
/// design: probes carry no clicks, so a balanced +d/−d oscillation
/// starts at the origin and returns there — net displacement zero.
/// Overlapping windows are legal: each window containing the current
/// frame applies its delta in entry order, emitting one
/// `MouseMotion` and `CursorMoved` pair per entry — real winit
/// batches multiple device deltas per frame the same way.
///
/// Timing nuance vs real winit: the bot writes `MouseMotion` during
/// `Update`, and `accumulate_mouse_motion_system` (engine or
/// fallback) drains it in `PreUpdate`, so a game reading
/// `AccumulatedMouseMotion` sees a bot delta one frame LATER than
/// under real winit (whose device events arrive before the frame's
/// `PreUpdate`). Probe and control share the timing, so the
/// differential is unaffected.
fn scripted_motion_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut cursor: ResMut<CursorInputResource>,
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut writers: BotMouseWriters,
) {
    let window = primary_window.single().ok();
    // Passive defense-in-depth: validation (hoisted in the scenario
    // loader) already rejects any scripted motion declared alongside
    // "passive", so this loop is empty here. Guard anyway: the
    // promise is "emit no inputs", and a future validation gap must
    // not turn into a silent input leak. (Nothing held can leak
    // either: with no scripted entry ever applied, no hold started.)
    // Fleets carry no singular bot (v1 rule 7: bots entries are
    // keyboard-only) — nothing for this system to do.
    let Some(single_bot) = scenario.0.bot.as_ref() else {
        return;
    };
    if single_bot.passive {
        return;
    }
    for motion in &single_bot.mouse_motion {
        // Window [frame, frame + repeat_frames): strict bounds so a
        // zero-repeat entry (rejected by validation, but defensive)
        // applies nothing. Saturating add: frame windows are
        // author-controlled u64s and validation only rejects entries
        // starting at/past the run end, not huge spans.
        if state.frame < motion.frame
            || state.frame >= motion.frame.saturating_add(motion.repeat_frames)
        {
            continue;
        }
        // Raw form only reaches the driver: steering forms were
        // compiled to raw deltas at load (run_scenario) before this
        // system ever saw the resource; a residual steering entry
        // would be a compile-pipeline bug, so fail loud rather than
        // write a wrong stream.
        let (Some(dx), Some(dy)) = (motion.dx, motion.dy) else {
            if motion.turn_to.is_some() || motion.aim_at_point.is_some() {
                panic!(
                    "scripted_motion_system: uncompiled steering \
                     entry at frame {} — compile_into_deltas was \
                     skipped (pipeline bug)",
                    motion.frame
                );
            }
            continue;
        };
        let delta = Vec2::new(dx, dy);
        // Park-at-origin on first application (see system docs).
        let last_pos = cursor.position().unwrap_or(Vec2::ZERO);
        let pos = last_pos + delta;
        cursor.set(pos);
        writers.cursor_moved(window, pos, Some(last_pos));
        state.metrics.input_count += 1;
    }
}

/// Scripted scroll wheel (`mouse_scrolls`): frame-indexed
/// `(dx, dy)` deltas in `MouseScrollUnit` units, delivered through
/// BOTH message forms (see `BotMouseWriters::scroll`). Orthogonal
/// to the bot type and to clicks/motion in the same scenario.
///
/// Scroll moves no cursor and holds nothing, so — unlike clicks —
/// there is no per-frame state machine: one authored entry is one
/// emission on its exact frame. Multiple entries may share a frame
/// (real winit can batch multiple wheel notches into one frame the
/// same way); each writes its own message pair in author order.
///
/// Timing nuance shared with motion: the bot writes `MouseWheel`
/// during `Update`, and `accumulate_mouse_scroll_system` (engine or
/// fallback) drains it in `PreUpdate`, so a game reading
/// `AccumulatedMouseScroll` sees a bot delta one frame LATER than
/// under real winit. Probe and control share the timing, so the
/// differential is unaffected.
fn scripted_scroll_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut writers: BotMouseWriters,
) {
    let window = primary_window.single().ok();
    // Fleets carry no singular bot (v1 rule 7: bots entries are
    // keyboard-only, mouse inputs rejected) — nothing for this
    // system to do.
    let Some(single_bot) = scenario.0.bot.as_ref() else {
        return;
    };
    // Passive defense-in-depth: validation (hoisted in the scenario
    // loader) already rejects any scripted scroll declared alongside
    // "passive". Guard anyway: the promise is "emit no inputs", and a
    // future validation gap must not turn into a silent input leak.
    if single_bot.passive {
        return;
    }
    for scroll in &single_bot.mouse_scrolls {
        if scroll.frame != state.frame {
            continue;
        }
        // Validation rejects unknown units; a residual one here would
        // be a loader bug — fail loud rather than silently guess lines.
        let Some(unit) = crate::scenario::scroll_unit_from_authored(&scroll.unit) else {
            panic!(
                "scripted_scroll_system: unknown unit '{}' at frame {} — \
                 validation was skipped (pipeline bug)",
                scroll.unit, scroll.frame
            );
        };
        writers.scroll(window, unit, scroll.dx, scroll.dy);
        state.metrics.input_count += 1;
    }
}

/// Scripted mouse clicks (`mouse_clicks`): frame-indexed position +
/// button + hold, through the same MouseButtonInput chain. Orthogonal
/// to the bot type — a chaos-keyboard scenario may still script clicks.
/// Shares `MouseHoldState` with the chaos bot so overlapping holds on
/// the same button refcount: `Released` is emitted only when the last
/// holder lets go.
///
/// Cursor-teleport slice (B2, roundtable v0.25): a click with NO
/// authored position fires in place (no cursor events, real-OS
/// parity); a click WITH position teleports as before but every
/// synthesized frame delta is disclosed as an informational
/// `cursor_teleport` finding.
/// Bundled message writers for the gamepad bot: the RAW backend
/// form (`RawGamepadEvent` — the channel bevy's own tests inject
/// through and the one `gamepad_event_processing_system` consumes)
/// and the dedicated per-kind raw channels
/// (`RawGamepadButtonChangedEvent`/`RawGamepadAxisChangedEvent`),
/// mirroring exactly what bevy_gilrs writes for each device change
/// (gilrs_system.rs writes BOTH the umbrella and the per-kind
/// channel for every button/axis event). The engine derives the
/// processed streams (`Gamepad*ChangedEvent`, `GamepadEvent`) and
/// the `Gamepad` component state from these — the derived forms are
/// the game-facing half of the gamepad dual delivery, produced by
/// the engine rather than duplicated by the bot (documented in the
/// schema page: unlike keys/mouse there is no wrapped WindowEvent
/// form and no `ButtonInput` resource — digital state lives on the
/// `Gamepad` component, so the B1 input-trace ledger has NO
/// gamepad entry to resolve; delivery assurance rides the twin
/// tests instead).
#[derive(SystemParam)]
struct BotGamepadWriters<'w> {
    raw: MessageWriter<'w, bevy_input::gamepad::RawGamepadEvent>,
    button: MessageWriter<'w, bevy_input::gamepad::RawGamepadButtonChangedEvent>,
    axis: MessageWriter<'w, bevy_input::gamepad::RawGamepadAxisChangedEvent>,
    connection: MessageWriter<'w, bevy_input::gamepad::GamepadConnectionEvent>,
}

impl BotGamepadWriters<'_> {
    /// Writes one button change through both raw channels, gilrs
    /// parity. `value` is the raw analog level (1.0 press / 0.0
    /// release for a digital script; the engine's ButtonSettings
    /// thresholds turn it into digital state).
    fn button_event(
        &mut self,
        pad: bevy_ecs::entity::Entity,
        button: bevy_input::gamepad::GamepadButton,
        value: f32,
    ) {
        let ev = bevy_input::gamepad::RawGamepadButtonChangedEvent::new(pad, button, value);
        self.raw.write(ev.into());
        self.button.write(ev);
    }

    /// Writes one axis change through both raw channels, gilrs
    /// parity. `value` is the raw authored analog value; the engine
    /// clamps on READ (`Axis::get`, axis.rs:52-59; `set` stores
    /// verbatim, axis.rs:48-50) and applies the pad's AxisSettings filter.
    fn axis_event(
        &mut self,
        pad: bevy_ecs::entity::Entity,
        axis: bevy_input::gamepad::GamepadAxis,
        value: f32,
    ) {
        let ev = bevy_input::gamepad::RawGamepadAxisChangedEvent::new(pad, axis, value);
        self.raw.write(ev.into());
        self.axis.write(ev);
    }
}

/// Scripted gamepad (`gamepad_connects` + `gamepad_buttons` +
/// `gamepad_axes`): frame-indexed backend-role emulation, exactly
/// as keys/clicks/scrolls are scripted. The bot PLAYS the backend:
/// a `gamepad_connects` entry spawns the pad entity and writes the
/// engine `GamepadConnectionEvent` (what bevy_gilrs does in a live
/// run — the entity is spawned by the backend and the connection
/// event carries it); button/axis entries write raw
/// backend-parity events against the FIRST declared pad.
///
/// Frame discipline (validated at load, documented in the schema):
/// the bot writes during `Update`, the engine's
/// `gamepad_connection_system` inserts `Name`+`Gamepad` in
/// `PreUpdate` of frame connect+1, and `gamepad_event_processing_
/// system` (ordered `.after` it) folds button/axis events — so input
/// frames must be STRICTLY AFTER the connect frame; an input at
/// connect+1 is safe (the pad exists by that frame's PreUpdate).
/// Holds mirror `mouse_clicks`/`key_presses`: a press writes the
/// raw value at `frame`, the release at `frame + hold_frames` —
/// the digital state PERSISTS between the two (ButtonInput
/// semantics on the Gamepad component; no per-frame repeats),
/// unlike a real backend's ButtonRepeated stream, which games
/// cannot observe anyway (repeat frames carry no transition).
/// Multiple entries may share a frame; each writes its own event
/// in author order.
#[derive(Resource, Default)]
struct GamepadHoldState {
    /// Pending scripted button holds: (button, release_frame), one
    /// entry per outstanding press; every press gets its matching
    /// release event. Overlapping holds on the same button are
    /// legal (a second press writes 1.0 again — a no-op analog
    /// write — and the two releases both write 0.0; the engine's
    /// digital state idempotence absorbs it, same as gilrs
    /// delivering overlapping press/release pairs).
    pending: Vec<(bevy_input::gamepad::GamepadButton, u64)>,
    /// The pad entity driven by button/axis entries (first
    /// declared connect). Spawned in `run_scenario`'s
    /// driver-loop-prologue seam below so connection events stay
    /// frame-authored; `None` until the connect frame fires.
    driven_pad: Option<bevy_ecs::entity::Entity>,
}

fn scripted_gamepad_system(
    mut commands: Commands,
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut holds: ResMut<GamepadHoldState>,
    mut writers: BotGamepadWriters,
) {
    // Fleets carry no singular bot (v1 rule 7: bots entries are
    // keyboard-only, gamepad inputs rejected) — nothing for this
    // system to do.
    let Some(single_bot) = scenario.0.bot.as_ref() else {
        return;
    };
    // Passive defense-in-depth: validation (hoisted in the scenario
    // loader) already rejects any scripted gamepad list declared
    // alongside "passive". Guard anyway: the promise is "emit no
    // inputs", and a future validation gap must not turn into a
    // silent input leak — including release tails.
    if single_bot.passive {
        return;
    }
    // Release scripted holds whose duration expired: one raw 0.0
    // write per entry, at its exact release frame.
    let mut i = 0;
    while i < holds.pending.len() {
        let (button, release_at) = holds.pending[i];
        if state.frame >= release_at {
            if let Some(pad) = holds.driven_pad {
                writers.button_event(pad, button, 0.0);
                state.metrics.input_count += 1;
            }
            holds.pending.remove(i);
        } else {
            i += 1;
        }
    }
    for connect in &single_bot.gamepad_connects {
        if connect.frame != state.frame {
            continue;
        }
        // Backend role, gilrs parity: the backend spawns the entity
        // and the connection event carries it. The engine's
        // `gamepad_connection_system` consumes the event in the NEXT
        // frame's PreUpdate and inserts Name + Gamepad (Gamepad's
        // `require` pulls in GamepadSettings).
        let entity = commands.spawn_empty().id();
        if holds.driven_pad.is_none() {
            holds.driven_pad = Some(entity);
        }
        let name = connect
            .name
            .clone()
            .unwrap_or_else(crate::scenario::default_pad_name);
        let ev = bevy_input::gamepad::GamepadConnectionEvent::new(
            entity,
            bevy_input::gamepad::GamepadConnection::Connected {
                name,
                vendor_id: connect.vendor_id,
                product_id: connect.product_id,
            },
        );
        // The connection rides BOTH the dedicated channel (what the
        // engine's connection system consumes) and the umbrella raw
        // channel (what a GamepadEvent reader would see in a gilrs
        // run — `From` conversion, gilrs parity).
        writers.raw.write(ev.clone().into());
        writers.connection.write(ev);
        state.metrics.input_count += 1;
    }
    let Some(pad) = holds.driven_pad else {
        return;
    };
    for button in &single_bot.gamepad_buttons {
        if button.frame != state.frame {
            continue;
        }
        // Validation rejects unknown names; a residual one here
        // would be a loader bug — fail loud rather than silently
        // dropping the scripted press.
        let Some(btn) = gamepad_button_from_canonical(&button.button) else {
            panic!(
                "scripted_gamepad_system: unknown button '{}' at \
                 frame {} — validation was skipped (pipeline bug)",
                button.button, button.frame
            );
        };
        let hold_frames = button.hold_frames.max(1);
        writers.button_event(pad, btn, 1.0);
        state.metrics.input_count += 1;
        holds
            .pending
            .push((btn, button.frame.saturating_add(hold_frames)));
    }
    for axis in &single_bot.gamepad_axes {
        if axis.frame != state.frame {
            continue;
        }
        let Some(ax) = gamepad_axis_from_canonical(&axis.axis) else {
            panic!(
                "scripted_gamepad_system: unknown axis '{}' at \
                 frame {} — validation was skipped (pipeline bug)",
                axis.axis, axis.frame
            );
        };
        writers.axis_event(pad, ax, axis.value);
        state.metrics.input_count += 1;
    }
}

fn scripted_mouse_system(
    mut state: ResMut<RunState>,
    scenario: Res<ScenarioResource>,
    mut hold_state: ResMut<MouseHoldState>,
    mut cursor: ResMut<CursorInputResource>,
    mut violations: ResMut<RunViolations>,
    primary_window: Query<Entity, With<bevy_window::PrimaryWindow>>,
    mut writers: BotMouseWriters,
) {
    let window = primary_window.single().ok();
    // Fleets carry no singular bot (v1 rule 7: bots entries are
    // keyboard-only) — nothing for this system to do.
    let Some(single_bot) = scenario.0.bot.as_ref() else {
        return;
    };
    // Passive defense-in-depth: validation (hoisted in the scenario
    // loader) already rejects any scripted click declared alongside
    // "passive", so no scripted hold was ever pressed and this
    // release loop finds nothing. Guard before both halves anyway:
    // the promise is "emit no inputs" — including Released tails —
    // and a future validation gap must not turn into a silent
    // input leak.
    if single_bot.passive {
        return;
    }
    // Release scripted holds whose duration expired. Only the last
    // outstanding hold on a button emits `Released`.
    let mut i = 0;
    while i < hold_state.scripted_pending.len() {
        let (button, release_at) = hold_state.scripted_pending[i];
        if state.frame >= release_at {
            if hold_state.release(button) {
                writers.click(window, button, ButtonState::Released);
            }
            hold_state.scripted_pending.remove(i);
        } else {
            i += 1;
        }
    }

    for click in &single_bot.mouse_clicks {
        if click.frame != state.frame {
            continue;
        }
        let Some(button) = mouse_button_from_canonical(&click.button) else {
            continue;
        };
        let hold_frames = click.hold_frames.max(1);
        // Cursor-teleport slice (B2, roundtable v0.25): a click with
        // NO authored position fires IN PLACE — a real OS click
        // without a preceding move produces no CursorMoved and no
        // MouseMotion, so neither is written here. Games that read
        // the cursor position still see the click land wherever the
        // cursor already is (parked at the first-appearance origin,
        // Vec2::ZERO, when nothing ever moved it).
        let last_pos = cursor.position();
        match (click.x, click.y) {
            (None, None) => {}
            // Legacy teleport form: jump the cursor first, disclosing
            // every synthesized frame delta (below) — the
            // compensating-motion hazard (motion-reader games
            // consuming the jump as a player drag) is loud, never
            // silent.
            (Some(x), Some(y)) => {
                let pos = Vec2::new(x, y);
                cursor.set(pos);
                // First appearance is a teleport, not a movement —
                // cursor_moved's `None` last_pos writes no raw
                // MouseMotion and a window CursorMoved whose delta
                // is None, exactly as a first real OS move does. A
                // POSITIONED first click therefore discloses
                // nothing (there is no delta to disclose); only
                // actual jumps synthesize motion.
                writers.cursor_moved(window, pos, last_pos);
                if let Some(last) = last_pos {
                    let delta = pos - last;
                    cursor_teleport_disclosure(&mut violations, state.frame, x, y, delta);
                }
            }
            // Mixed presence is rejected at load; unreachable here.
            (Some(_), None) | (None, Some(_)) => {}
        }
        writers.click(window, button, ButtonState::Pressed);
        state.metrics.input_count += 1;
        hold_state.press(button);
        hold_state
            .scripted_pending
            .push((button, state.frame + hold_frames));
    }
}

/// Disclose a cursor teleport: one informational `cursor_teleport`
/// finding per synthesized jump, so the report reader sees exactly
/// which clicks moved the cursor and by how much.
fn cursor_teleport_disclosure(
    violations: &mut ResMut<RunViolations>,
    frame: u64,
    x: f32,
    y: f32,
    delta: Vec2,
) {
    violations.0.report(
        crate::rules::Rule::CursorTeleport,
        "cursor",
        format!(
            "teleport to ({:.1},{:.1}) synthesized a ({:+.1},{:+.1}) \
             frame delta consumed by motion readers as a drag",
            x, y, delta.x, delta.y
        ),
        frame,
    );
}

// ---------------------------------------------------------------------------
// Oracles (frame timing, frozen_world)
// ---------------------------------------------------------------------------

/// Frame timing oracle: Welford running mean + anomaly detection.
fn frame_timing_oracle_system(mut state: ResMut<RunState>, time: Res<Time>) {
    let delta_ms = time.delta_secs_f64() * 1000.0;
    state.frame_timing.observe(delta_ms);
    if state.frame_timing.is_anomalous(delta_ms) {
        state.frame_timing.anomalies += 1;
    }
}

/// Sorted-bits transform value hash (canonical: equal transform SETS
/// hash equal regardless of entity/spawn order — mirrors the state
/// digest's translation fold). Hashes the FULL Transform — translation
/// AND rotation AND scale bits — so a world rewriting the same
/// translation with rotating/animating orientation or scale cannot
/// counterfeit value-identity. Used by the phantom-write detector to
/// notice that a world which rewrites identical transform values every
/// frame is not changing at all.
fn transform_value_hash<'a>(transforms: impl Iterator<Item = &'a Transform>) -> u64 {
    let mut parts: Vec<[u64; 10]> = transforms
        .map(|t| {
            [
                t.translation.x.to_bits() as u64,
                t.translation.y.to_bits() as u64,
                t.translation.z.to_bits() as u64,
                t.rotation.x.to_bits() as u64,
                t.rotation.y.to_bits() as u64,
                t.rotation.z.to_bits() as u64,
                t.rotation.w.to_bits() as u64,
                t.scale.x.to_bits() as u64,
                t.scale.y.to_bits() as u64,
                t.scale.z.to_bits() as u64,
            ]
        })
        .collect();
    parts.sort_unstable();
    let mut hasher = crate::digest::fnv_hasher();
    hasher = crate::digest::hash_usize(hasher, parts.len());
    for bits in parts {
        for b in bits {
            hasher = crate::digest::hash_u64(hasher, b);
        }
    }
    hasher
}

/// Frozen-world oracle: detects when the world stops changing. Counts
/// consecutive frames with no `Changed<Transform>` anywhere (plus, under
/// the `takeover` feature, no `Changed<UiTransform>`) and reports
/// a `frozen_world` violation once the streak exceeds the grace window.
/// Needs no marker: "anything changed" is the liveness evidence.
///
/// Phantom-write hardening: `Changed<Transform>` firing every frame
/// does NOT prove change — a system can rewrite identical values (the
/// classic churning-but-dead signature). Every
/// [`RunState::PHANTOM_INTERVAL_FRAMES`] frames the oracle hashes the
/// sorted transform VALUES; a bit-identical interval where every frame
/// still flagged `Changed<Transform>` is a PHANTOM INTERVAL, and
/// `phantom_grace_intervals` consecutive phantom intervals report
/// `frozen_world` with a "phantom writes" detail. A softer secondary
/// signal reports "mostly phantom writes" when ≥90% of frames flagged
/// (not necessarily all) and the values stayed bit-identical; its
/// counter resets only on a genuine value change. No streak gating:
/// the phantom regime lives exactly where the frozen streak never
/// builds, so this check is independent of `frozen_frames`.
///
/// Runs after the liveness watchers so same-frame activity is counted.
///
/// Detail refinement: a visually-silent streak is not necessarily a
/// soft-lock. When the broadened state digest ([`crate::digest`]) was
/// recorded AND kept changing through the streak (some reflected game
/// resource mutated, or entities spawned/despawned), the sim was
/// demonstrably stepping and the detail says so — a "soft-lock?" there
/// sends the developer hunting a deadlock that does not exist
/// (field-report case: a match clock ticking in a resource while the
/// presenter never writes Transform/UI). Without digest evidence the
/// honest answer is the legacy "soft-lock?" — the oracle cannot know.
fn frozen_world_oracle_system(
    mut state: ResMut<RunState>,
    mut violations: ResMut<RunViolations>,
    digest: Option<Res<crate::digest::StateDigestRecorder>>,
    // Probe hygiene: all three queries exclude harness-injected
    // entities (the screen-liveness rig's camera). Otherwise the
    // probe's spawn-tick `Added<Transform>` would reset the frozen
    // streak, its mere existence would satisfy
    // `saw_transform_entity`, and its constant pose would join the
    // phantom value-hash — the rig would blind every frozen-world
    // signal. `Without` filters compile in feature-off builds too
    // (the marker type is always defined; no entity carries it).
    q: Query<
        (),
        (
            Changed<Transform>,
            Without<crate::injected::HarnessInjected>,
        ),
    >,
    q_all: Query<(), (With<Transform>, Without<crate::injected::HarnessInjected>)>,
    q_values: Query<&Transform, bevy_ecs::query::Without<crate::injected::HarnessInjected>>,
) {
    if !q_all.is_empty() {
        state.saw_transform_entity = true;
    }
    let transform_activity = !q.is_empty();
    let ui_activity = state.ui_activity_this_frame;
    state.ui_activity_this_frame = false;
    if transform_activity || ui_activity {
        state.frozen_frames = 0;
    } else {
        state.frozen_frames += 1;
    }
    // Report once per crossing (guard so we don't spam every frame).
    if state.frozen_frames == state.frozen_grace_frames + 1 {
        let watched = if cfg!(feature = "takeover") {
            "no Transform or UI change"
        } else {
            "no Transform change"
        };
        // Stepping evidence (tri-state): did the broadened state
        // digest keep changing across the JUST-ENDED streak? Frame
        // alignment: the digest recorder (a driver-loop recorder,
        // invoked after `app.update()` each tick) has, at report tick
        // `frame`, recorded digests for frames 0..=frame-1. Each pair
        // `(d[k-1], d[k])` differs iff digest-visible state changed
        // during tick k. Which ticks are "silent" is decided by THIS
        // oracle's `Changed<Transform>` view: if the game's mutating
        // system runs BEFORE the oracle in Update, the final active
        // tick's change is visible that same tick and the window
        // (`start = len - frozen_frames`, the streak being
        // `frozen_frames` ticks long) starts at the digest whose
        // pair attributes to the FIRST silent tick — genuine stepping
        // evidence. If the game's system runs AFTER the oracle, the
        // final mutation is only visible NEXT tick, the streak starts
        // one tick later, and the change itself sits in the boundary
        // pair that the window EXCLUDES — under-claimed (safe: refusal
        // over silence), never fabricated. In both alignments the
        // window contains no pair that attributes to a tick the
        // oracle counted active; starting one digest FURTHER back is
        // what would fabricate "stepping" from pre-streak activity.
        // Refusals (fail-open honesty): a `stop_after` cutoff that
        // stopped recording before this tick, a too-short window
        // (< 2 comparable digests), and a frame counter that cannot
        // be represented on this target (32-bit `usize`) all yield
        // NO evidence rather than a guess.
        let stepping = digest.as_deref().and_then(|rec| {
            let frame = usize::try_from(state.frame).ok()?;
            let frozen = usize::try_from(state.frozen_frames).ok()?;
            let start = rec.digests.len().saturating_sub(frozen);
            (rec.digests.len() >= frame && rec.digests.len() - start >= 2).then(|| {
                rec.digests[start..]
                    .windows(2)
                    .any(|pair| pair[0].hash != pair[1].hash)
            })
        });
        // Tri-state detail: PROVEN stepping (the digest kept changing
        // through the visually-silent streak) gets the refined wording —
        // a field-reported match-clock tick proved the sim ran while
        // "soft-lock?" sent its developer hunting a deadlock that did
        // not exist. A FLAT digest is weaker evidence than it looks:
        // the digest covers Transforms, spawns, and REFLECTED
        // RESOURCES (plus UiTransforms under the `takeover`
        // feature), but not e.g. sprite-color or material
        // mutations — so it corroborates nothing and the detail keeps
        // the legacy "soft-lock?" wording, with `stepping: false` in
        // `_meta` for machines. No recorded digest ⇒ unknown ⇒ legacy
        // wording, no meta (the battery's discovery annotation can
        // still attach, it only fills `meta == None`).
        let detail = match stepping {
            Some(true) => format!(
                "{watched} for {} frames — stepping but visually silent: \
                 the state digest kept changing while nothing moved, so the \
                 sim is running; presenter layers must write Transform/UI \
                 every frame to be observable",
                state.frozen_frames
            ),
            _ => format!("{watched} for {} frames — soft-lock?", state.frozen_frames),
        };
        violations
            .0
            .report(Rule::FrozenWorld, "world", detail, state.frame);
        // Attach `_meta.stepping` alongside the verbatim detail when
        // (and only when) digest evidence exists; anchored at the
        // FIRST crossing so the entry stays its own reproduction
        // anchor (later crossings only bump count/last_frame).
        if stepping.is_some() {
            if let Some(entry) = violations
                .0
                .entries
                .get_mut(&(Rule::FrozenWorld.name().to_string(), "world".to_string()))
            {
                if entry.meta.is_none() {
                    entry.meta = Some(crate::discovery::surface::ViolationMeta {
                        stepping,
                        pairwise_episode: None,
                        structure_episode: None,
                        consistency_episode: None,
                        forbidden_episode: None,
                        containment_episode: None,
                        tracks_episode: None,
                        stagnation_episode: None,
                        occupancy_episode: None,
                        eventually_enters_miss: None,
                        action_effect_miss: None,
                        unpromoted_rule: None,
                    });
                }
            }
        }
    }

    // ----- Phantom-write detection -----
    // Sample every K frames; within a sample interval count frames
    // where the change-detection flags fired. A PHANTOM interval is
    // one whose value hash equals the previous sample's AND every
    // frame in it flagged Changed<Transform>.
    state.phantom_frames_since_sample += 1;
    if transform_activity {
        state.phantom_changed_frames += 1;
    }
    if state.phantom_frames_since_sample >= RunState::PHANTOM_INTERVAL_FRAMES {
        let hash = transform_value_hash(q_values.iter());
        let frames_in_interval = state.phantom_frames_since_sample;
        let flagged = state.phantom_changed_frames;
        let all_flagged = flagged == frames_in_interval;
        let dominant_flagged = flagged * 10 >= 9 * frames_in_interval;
        let hash_same = state.phantom_last_hash == Some(hash);
        let interval_was_phantom = all_flagged && hash_same;
        // Dominant-phantom interval: ≥90% flagged AND hash unchanged.
        // The hash is the authoritative change signal; flag density is
        // corroborating churn evidence. RESET only on a hash CHANGE
        // (something genuinely moved); a density dip below 90% with an
        // identical hash is still a dead interval.
        let interval_was_dominant_phantom = dominant_flagged && hash_same;
        if interval_was_phantom {
            state.phantom_consecutive_intervals += 1;
        } else {
            state.phantom_consecutive_intervals = 0;
        }
        if interval_was_dominant_phantom {
            state.phantom_dominant_consecutive_intervals += 1;
        } else if !hash_same {
            state.phantom_dominant_consecutive_intervals = 0;
        }
        // Report once per crossing: exactly at the threshold.
        if state.phantom_consecutive_intervals == state.phantom_grace_intervals + 1 {
            violations.0.report(
                Rule::FrozenWorld,
                "world",
                format!(
                    "phantom writes: Changed<Transform> fired on every frame \
                     for {} frames while transform values stayed bit-identical \
                     across every sampled interval — the world is rewriting \
                     itself, not changing",
                    state.phantom_consecutive_intervals * RunState::PHANTOM_INTERVAL_FRAMES
                ),
                state.frame,
            );
        }
        // Secondary crossing: dominant (not every-frame) phantom churn.
        // Only meaningful while the strict counter has NOT fired (the
        // strict report above is the stronger finding for the same
        // underlying regime).
        if state.phantom_dominant_consecutive_intervals == state.phantom_grace_intervals + 1
            && state.phantom_consecutive_intervals <= state.phantom_grace_intervals
        {
            violations.0.report(
                Rule::FrozenWorld,
                "world",
                format!(
                    "mostly phantom writes: Changed<Transform> fired on ≥90% \
                     of frames for {} frames while transform values stayed \
                     bit-identical across every sampled interval — the world \
                     is almost entirely rewriting itself, not changing",
                    state.phantom_dominant_consecutive_intervals
                        * RunState::PHANTOM_INTERVAL_FRAMES
                ),
                state.frame,
            );
        }
        state.phantom_last_hash = Some(hash);
        state.phantom_frames_since_sample = 0;
        state.phantom_changed_frames = 0;
    }
}

/// UI liveness watcher (`takeover` feature): Bevy 0.20 UI nodes carry
/// `UiTransform`, not `Transform`, so a pure-UI game that responds to
/// input looks frozen to the transform-only oracle. This watcher feeds
/// UI changes into the same liveness evidence; it must run BEFORE
/// `frozen_world_oracle_system` (chained at registration).
#[cfg(feature = "takeover")]
fn ui_liveness_system(
    mut state: ResMut<RunState>,
    q: Query<(), Changed<bevy_ui::prelude::UiTransform>>,
    q_all: Query<(), With<bevy_ui::prelude::UiTransform>>,
) {
    if !q_all.is_empty() {
        state.saw_ui_entity = true;
    }
    if !q.is_empty() {
        state.ui_activity_this_frame = true;
    }
}

// ---------------------------------------------------------------------------
// Run state
// ---------------------------------------------------------------------------

/// Per-injected-press delivery ledger (B1, roundtable v0.25, cheap
/// tier). PRESS sites append a pending entry (frame, kind, code);
/// the driver loop resolves it the frame AFTER injection by reading
/// `ButtonInput` straight from the world — no schedule placement can
/// guarantee ordering vs game systems, and the checked quantity
/// (`just_pressed || pressed`) is stable across the whole post-update
/// window, so observing outside all schedules is exact. Double
/// registration or a foreign `clear()` would erase the state before
/// our check, which is precisely the anomaly class the trace exists
/// to surface.
pub(crate) struct PendingDelivery {
    /// Frame the press was injected on; `None` until the driver
    /// loop's drain stamps it (writers run inside systems that
    /// already hold `ResMut<RunState>` — the ledger cannot read
    /// the frame itself without a system-param conflict).
    frame: Option<u64>,
    /// `key` or `mouse_button`.
    kind: &'static str,
    /// Canonical code name as authored/bot-labeled.
    code: String,
    /// Resolved `KeyCode` / `MouseButton` for the channel check.
    key: Option<bevy_input::keyboard::KeyCode>,
    button: Option<bevy_input::mouse::MouseButton>,
}

/// Resolves the pending-press ledger each frame, appending the
/// settled trace entries. Called by the driver loop AFTER
/// `app.update()`; the injection frame's own check happens on the
/// NEXT loop iteration (message → `ButtonInput` translation runs in
/// the next frame's `PreUpdate` under the harness fallback, and
/// within the same frame under InputPlugin — checking next frame
/// observes the state either way).
fn resolve_input_deliveries(
    world: &mut bevy_ecs::world::World,
    pending: &mut Vec<PendingDelivery>,
    trace: &mut Vec<crate::state::InputTraceEntry>,
    current_frame: u64,
) {
    let mut still_pending = Vec::with_capacity(pending.len());
    for p in pending.drain(..) {
        // Unstamped = injected THIS tick (not yet one frame old):
        // keep it pending for the next tick's check.
        let Some(frame) = p.frame else {
            still_pending.push(p);
            continue;
        };
        // The check frame is frame + 1; not reached yet.
        if current_frame <= frame {
            still_pending.push(p);
            continue;
        }
        let (just_pressed, pressed) = match (p.key, p.button) {
            (Some(code), _) => world
                .get_resource::<ButtonInput<bevy_input::keyboard::KeyCode>>()
                .map(|b| (b.just_pressed(code), b.pressed(code)))
                .unwrap_or((false, false)),
            (_, Some(button)) => world
                .get_resource::<ButtonInput<bevy_input::mouse::MouseButton>>()
                .map(|b| (b.just_pressed(button), b.pressed(button)))
                .unwrap_or((false, false)),
            (None, None) => (true, true), // Unknown code: nothing to check.
        };
        // `just_pressed` is the delivery signal: the translator sets
        // it at the check frame's PreUpdate, so a healthy graph reads
        // true EXACTLY here. `pressed` alone is NOT delivery — a
        // mid-frame `clear()` wipes just_pressed but leaves `pressed`
        // alive (probed empirically: the classic double-InputPlugin /
        // consumer-clear shape reads pressed=true at the check), so
        // counting it as delivered would false-clear the very
        // incident family this trace exists to surface. The
        // pressed-survivor shape is named in the detail instead.
        let status = if just_pressed {
            crate::state::InputDeliveryStatus::Delivered
        } else {
            crate::state::InputDeliveryStatus::Undelivered
        };
        trace.push(crate::state::InputTraceEntry {
            frame,
            kind: p.kind.to_string(),
            code: p.code.clone(),
            status,
            detail: (!just_pressed).then(|| {
                if pressed {
                    "pressed is still set but just_pressed was cleared \
                     before the check frame — the channel is being wiped \
                     between translation and the check (doubled \
                     InputPlugin, or a consumer calling clear()/\
                     just_pressed clear each frame)"
                        .to_string()
                } else {
                    "no just_pressed/pressed state on ButtonInput the \
                     frame after injection — the press went blind \
                     between the harness and ButtonInput-reading game \
                     code (missing or doubled InputPlugin, or a \
                     consumer clearing the channel)"
                        .to_string()
                }
            }),
        });
    }
    *pending = still_pending;
}

/// Flush the never-resolved tail after the loop: presses injected on
/// the LAST frames never saw their check frame, and honest
/// `unresolved` beats a false `undelivered`.
fn finalize_input_deliveries(
    pending: Vec<PendingDelivery>,
    trace: &mut Vec<crate::state::InputTraceEntry>,
) {
    for p in pending {
        trace.push(crate::state::InputTraceEntry {
            frame: p.frame.unwrap_or_default(),
            kind: p.kind.to_string(),
            code: p.code,
            status: crate::state::InputDeliveryStatus::Unresolved,
            detail: Some(
                "run ended before the check frame elapsed — delivery \
                 unknown, honestly"
                    .to_string(),
            ),
        });
    }
}

/// State resource tracking the current run.
#[derive(Resource)]
pub struct RunState {
    pub frame: u64,
    pub(crate) tps: u64,
    metrics: crate::state::Metrics,
    frame_timing: FrameTimingStats,
    /// Consecutive frames with no liveness evidence; read by the
    /// progress recorder (churn = frozen_frames == 0) — the progress
    /// oracle fires exactly where this streak never builds.
    pub(crate) frozen_frames: u64,
    // ----- Phantom-write detection (M3) -----
    /// Last sampled transform value hash (sorted bitwise
    /// translations). None until the first sample.
    phantom_last_hash: Option<u64>,
    /// Frames since the last interval sample (K = PHANTOM_INTERVAL_FRAMES).
    phantom_frames_since_sample: u64,
    /// Of the frames since the last sample: frames where
    /// `Changed<Transform>` fired (churn evidence).
    phantom_changed_frames: u64,
    /// Consecutive bit-identical intervals with churn on every frame
    /// (the phantom signature). Reset by any genuine change, any
    /// sample mismatch, or a report (one per crossing).
    phantom_consecutive_intervals: u64,
    /// Consecutive DOMINANT-phantom intervals: ≥90% of frames
    /// flagged `Changed<Transform>` AND the value hash unchanged.
    /// Softer than the strict counter above (which demands ALL frames
    /// flagged); it counts worlds where most churn is phantom and a
    /// minority of frames see real writes that land back on the same
    /// values. Reset only by an interval whose hash CHANGED (a
    /// genuine change actually happened); mere flag-density dips do
    /// not reset it. Reaching `phantom_grace_intervals + 1` while the
    /// strict counter has not fired is a SECONDARY detection: same
    /// rule, "mostly phantom writes" detail.
    phantom_dominant_consecutive_intervals: u64,
    /// Threshold in intervals: ceil(frozen_grace_frames / K), set
    /// alongside frozen_grace_frames in run_scenario.
    phantom_grace_intervals: u64,
    /// Grace period (frames) before frozen_world is reported.
    frozen_grace_frames: u64,
    /// True once ANY Transform-bearing entity existed during the run.
    /// The vacuity guard uses this instead of a post-hoc world query:
    /// a game whose entities all despawn before the end is NOT vacuous
    /// (the oracles observed them while they lived).
    saw_transform_entity: bool,
    /// True once any UI-node entity existed (UiTransform-bearing). Same
    /// purpose as `saw_transform_entity`: a pure-UI world is observable
    /// world state, not a vacuous run.
    saw_ui_entity: bool,
    /// Set by `ui_liveness_system` when any UiTransform changed this
    /// frame; consumed (and cleared) by `frozen_world_oracle_system`,
    /// which runs after it in the frame.
    ui_activity_this_frame: bool,
    /// Effective per-axis half-extents for the runaway bounds oracle
    /// ([`crate::oracles::bounds_oracle_system`]): the per-axis union
    /// of the ±[`crate::oracles::DEFAULT_BOUNDS_EXTENT`] default box
    /// and every DECLARED `nodes_in_bounds` box, computed ONCE at run
    /// start (see [`Self::runaway_bounds_extents`]) so the oracle's
    /// hot path never rescans invariants. Undeclared axes (and a run
    /// with no bounds invariants at all) keep the default, making the
    /// widening strictly authoring-gated.
    runaway_extent_x: f32,
    runaway_extent_y: f32,
    runaway_extent_z: f32,
}

impl RunState {
    /// Phantom-detection interval sampling period: a transform VALUE
    /// hash is taken every K frames. Changing it trades detection
    /// latency for per-sample cost, nothing else.
    pub(crate) const PHANTOM_INTERVAL_FRAMES: u64 = 30;

    /// Per-axis effective half-extents for the runaway bounds oracle:
    /// the UNION of the ±`oracles::DEFAULT_BOUNDS_EXTENT`
    /// default box with every scenario-declared `nodes_in_bounds`
    /// box, per axis: `extent_i = max(1000, |declared min_i|,
    /// |declared max_i|)` over ALL declared bounds invariants.
    /// Axes no invariant declares (and a run declaring none) stay at
    /// the default — the widening is strictly authoring-gated, never
    /// free. Computed once here so `oracles::bounds_oracle_system`
    /// stays O(entities) per frame, never O(invariants).
    pub fn runaway_bounds_extents(scenario: &crate::scenario::Scenario) -> [f32; 3] {
        let mut extents = [crate::oracles::DEFAULT_BOUNDS_EXTENT; 3];
        for inv in &scenario.invariants {
            if inv.rule != crate::enums::InvariantRule::NodesInBounds {
                continue;
            }
            let declared = [
                [inv.min_x, inv.max_x],
                [inv.min_y, inv.max_y],
                [inv.min_z, inv.max_z],
            ];
            for (extent, axis) in extents.iter_mut().zip(declared) {
                for bound in axis.into_iter().flatten() {
                    *extent = extent.max(bound.abs());
                }
            }
        }
        extents
    }

    /// The run's effective runaway-box half-extents (x, y, z), set
    /// once at run start from [`Self::runaway_bounds_extents`];
    /// `oracles::bounds_oracle_system` reads this, never the invariants.
    pub fn runaway_extents(&self) -> [f32; 3] {
        [
            self.runaway_extent_x,
            self.runaway_extent_y,
            self.runaway_extent_z,
        ]
    }
}

impl Default for RunState {
    fn default() -> Self {
        Self {
            frame: 0,
            tps: 60,
            metrics: Default::default(),
            frame_timing: Default::default(),
            frozen_frames: 0,
            // Grace from scenario liveness.timeout_s: short pauses OK,
            // true freezes caught. Injected in run_scenario before the
            // loop runs.
            frozen_grace_frames: 180,
            phantom_last_hash: None,
            phantom_frames_since_sample: 0,
            phantom_changed_frames: 0,
            phantom_consecutive_intervals: 0,
            phantom_dominant_consecutive_intervals: 0,
            phantom_grace_intervals: 0,
            saw_transform_entity: false,
            saw_ui_entity: false,
            ui_activity_this_frame: false,
            runaway_extent_x: crate::oracles::DEFAULT_BOUNDS_EXTENT,
            runaway_extent_y: crate::oracles::DEFAULT_BOUNDS_EXTENT,
            runaway_extent_z: crate::oracles::DEFAULT_BOUNDS_EXTENT,
        }
    }
}

/// Welford statistics for frame timing.
#[derive(Default)]
pub struct FrameTimingStats {
    pub mean: f64,
    pub m2: f64,
    pub count: u64,
    pub worst_ms: f64,
    pub anomalies: u64,
}

impl FrameTimingStats {
    pub fn observe(&mut self, value: f64) {
        self.count += 1;
        let delta = value - self.mean;
        self.mean += delta / self.count as f64;
        let delta2 = value - self.mean;
        self.m2 += delta * delta2;
        self.worst_ms = self.worst_ms.max(value);
    }

    pub fn variance(&self) -> f64 {
        if self.count < 2 {
            return 0.0;
        }
        self.m2 / (self.count - 1) as f64
    }

    pub fn stddev(&self) -> f64 {
        self.variance().sqrt()
    }

    pub fn is_anomalous(&self, value: f64) -> bool {
        if self.count < 10 {
            return false;
        }
        let z = (value - self.mean) / self.stddev().max(1e-9);
        z > 3.0
    }
}

// ---------------------------------------------------------------------------
// Main run loop
// ---------------------------------------------------------------------------

/// Run one scenario against an already-built `App`.
///
/// Returns a structured report with violations, metrics, and action log.
pub fn run_scenario(app: &mut App, scenario: &Scenario) -> Result<PlaytestReport, ScenarioError> {
    validate_scenario(scenario)?;

    // Issue-DB resolution (memo §2.1/2.5): the env-override +
    // UNNAMED-scenario combination is refused LOUDLY, before any
    // run cost is paid — identical digests from unnamed siblings
    // are indistinguishable after the fact, so prevention is the
    // only tool. A refusal is Rejected (config-error-shaped),
    // pointing at naming the scenario. The file itself loads
    // after the run (the gate needs the FINAL violation snapshot);
    // this pre-pass only refuses impossible combinations early.
    {
        let explicit = std::env::var_os(crate::issues::ENV_ISSUES_FILE);
        if explicit.is_some() && scenario.name.is_none() {
            return Err(ScenarioError::Rejected(format!(
                "scenario must have a name before {} can be used: an \
                 unnamed scenario sharing one issues file collides at the \
                 fingerprint level. Add \"name\": \"...\" to the scenario",
                crate::issues::ENV_ISSUES_FILE
            )));
        }
    }

    // Own a drivable copy and compile the steering forms
    // (turn_to/aim_at_point) to raw deltas here, once: every
    // downstream consumer (the motion system, the cursor stream,
    // reports) sees the exact hand-authored-equivalent stream.
    let mut scenario = scenario.clone();
    // Steering compile touches the SINGULAR bot only (v1 rule 7:
    // multi-bot entries carry no mouse inputs — nothing to
    // compile for them).
    if let Some(bot) = scenario.bot.as_mut() {
        crate::motion_compile::compile_into_deltas(&mut bot.mouse_motion)?;
    }

    // Install global tracing subscriber (captures ERROR/WARN logs into the
    // run's violation buffer). The panic hook is installed separately below.
    sinks::ensure_global_subscriber();
    // While the bridge owns the `log` logger slot, the max level is
    // harness-owned state for the run: re-assert it to undo any
    // foreign log::set_max_level(Off) applied before the run (game
    // code, test frameworks). max_level is checked at emission sites,
    // so re-assert BEFORE setup (plugin finishing, census) and the
    // first frame; the loop re-asserts per tick for mid-run cases.
    sinks::assert_log_bridge_level();
    install_panic_hook();

    // Acquire the exclusive run buffer FIRST: everything after this
    // point (setup included — plugin finishing, hook invocation, system
    // registration) is attributable to this run. Concurrent or nested
    // run_scenario calls are rejected here, not blocked: a blocked
    // second caller would emit setup-phase events into OUR buffer
    // (misattribution), and a nested call from a worker thread of this
    // very app would deadlock the loop waiting for that worker. The
    // guard must outlive the catch_unwind so the unwinding loop's own
    // panic is captured before the run ends.
    let _run_guard = sinks::try_acquire_run().map_err(ScenarioError::Rejected)?;

    // Finish plugin building exactly like App::run would.
    while matches!(app.plugins_state(), PluginsState::Adding) {
        bevy_tasks::tick_global_task_pools_on_main_thread();
    }
    if matches!(app.plugins_state(), PluginsState::Ready) {
        app.finish();
        app.cleanup();
    }

    if scenario.single_threaded {
        force_single_threaded(app)?;
    }

    let tps = scenario.tps as u64;
    // Frozen-world grace derives from the scenario's liveness timeout:
    // one source of truth, honoring liveness.timeout_s.
    let frozen_grace_frames = (scenario.liveness.timeout_s * scenario.tps as f32).max(1.0) as u64;
    // Phantom-write grace: same one source of truth (liveness.timeout_s),
    // expressed in interval units — a phantom regime must persist as
    // long as a true freeze would before it is called out.
    let phantom_grace_intervals = frozen_grace_frames.div_ceil(RunState::PHANTOM_INTERVAL_FRAMES);
    // Runaway bounds gate: fold the DECLARED nodes_in_bounds boxes
    // into the oracle's effective extents once, up front (the oracle
    // reads RunState, never the invariants).
    let [runaway_x, runaway_y, runaway_z] = RunState::runaway_bounds_extents(&scenario);
    app.insert_resource(ScenarioResource(Arc::new(scenario.clone())));
    app.insert_resource(RunState {
        tps,
        frozen_grace_frames,
        phantom_grace_intervals,
        runaway_extent_x: runaway_x,
        runaway_extent_y: runaway_y,
        runaway_extent_z: runaway_z,
        ..Default::default()
    });
    app.insert_resource(RunViolations::default());
    // Delivery-trace ledger (B1 cheap tier): seeded like
    // RunViolations, drained by the driver loop.
    app.insert_resource(InputDeliveryLedger::default());
    // ChoiceStream seed: effective-bot 0's seed (fleet law: one
    // choice stream per RUN — every bot shares the stream, seeded
    // from entry 0; v1 fleets are keyboard-scripted and never draw
    // from it, so this only pins determinism of shared infra).
    app.insert_resource(RunChoices(crate::choice::ChoiceStream::from_seed(
        scenario
            .effective_bots()
            .next()
            .map(|b| b.seed)
            .unwrap_or_default(),
    )));

    if scenario.simulated_time {
        app.insert_resource(TimeUpdateStrategy::ManualDuration(
            std::time::Duration::from_secs_f64(1.0 / tps as f64),
        ));
    }

    // Input channels the bots write, registered even on apps that
    // never set up input (see `crate::input`).
    crate::input::prepare_channels(app);
    // Oracles read wall-clock delta; Time may be absent on minimal apps.
    if app.world().get_resource::<Time>().is_none() {
        app.insert_resource(Time::<()>::default());
    }

    // Load-time capability census (default-on, milliseconds-cheap,
    // in-process). It runs before bot/oracle registration below, and
    // the input-signal seeding above cannot inflate counts: every
    // seeded type (`KeyboardInput`, `ButtonInput<..>`, `Time`, ...)
    // lives under an engine `bevy_*` path the census's ownership filter
    // already excludes. Structurally neutral (pinned in
    // tests/it/census.rs); the one-line summary goes to stderr, full
    // rows ride in the report artifact.
    let capability_census = {
        let census = crate::discovery::census::run_capability_census(app);
        eprintln!("{}", census.summary_line());
        census
    };

    // Register bot + oracle systems once. The keyboard modifier state
    // is RESET each run so a previous run's held Shift cannot leak
    // into a fresh scenario's logical-key case mapping.
    app.init_resource::<ChaosHoldState>();
    app.init_resource::<ScheduledHoldState>();
    app.init_resource::<MouseHoldState>();
    app.init_resource::<GamepadHoldState>();
    app.insert_resource(KeyboardModifierState::default());
    app.insert_resource(CursorInputResource::default());
    // Enumerated widget targets for the chaos mouse bot (`takeover`
    // — see the census-neutrality comment above). Populated by the
    // driver loop after the first update; empty until then, which
    // routes every click through the legacy targeting path.
    app.insert_resource(UiClickTargets::default());
    // BEI-declared key surface bridge (see [`BeiKeySurface`]).
    #[cfg(feature = "input-readers")]
    app.insert_resource(BeiKeySurface::default());
    // Explorer arming: chaos explore is single-owner in v1 (lint
    // rule 6), so the singular read is THE read. A bots fleet is
    // keyboard-scripted only — `explore` on an entry is inert.
    app.insert_resource(crate::explorer::Explorer::new(
        scenario
            .bot
            .as_ref()
            .is_some_and(|b| b.explore && b.bot_type == BotType::Chaos),
    ));

    app.insert_resource(crate::invariant_eval::ScenarioInvariants(
        scenario.invariants.clone(),
    ));
    // The oracles judged around each frame, in the order their hooks
    // run (see `crate::oracle`); each sets up its own bookkeeping.
    let mut oracles = crate::oracle::oracles(&scenario);
    for oracle in &mut oracles {
        oracle.install(app, &scenario);
    }
    if scenario.verify_replay {
        app.insert_resource(crate::replay::ReplaySeries::default());
    }
    if scenario.record_digest {
        // Opt-in per-frame state digest recording. Cheap when present
        // (a few queries + a reflection walk per frame), zero cost when
        // the resource is absent.
        app.insert_resource(crate::digest::StateDigestRecorder::default());
    }

    app.add_systems(
        Update,
        (
            // Keyboard first: in explore mode the mouse checks whether
            // the keyboard used its turn this frame.
            chaos_bot_system
                .run_if(is_chaos_bot)
                .before(chaos_mouse_system),
            chaos_mouse_system.run_if(is_chaos_bot),
            synthetic_keyboard_bot_system.run_if(is_synthetic_keyboard_bot),
            scripted_mouse_system,
            scripted_motion_system,
            scripted_scroll_system,
            scripted_gamepad_system,
            frame_timing_oracle_system,
            frozen_world_oracle_system,
            crate::invariant_eval::evaluate_invariants_system,
            crate::oracles::nan_oracle_system,
            crate::oracles::bounds_oracle_system,
        ),
    );

    // Per-frame RECORDERS (replay fingerprint + state digest) are NOT
    // scheduled systems: they are invoked by the driver loop directly
    // after `app.update()` returns. No schedule placement — not even
    // `Last` — can guarantee ordering relative to the game's OWN
    // systems (a game may register mutating systems in `Last` too),
    // so the only guaranteed end-of-frame observation point is outside
    // all schedules. Recording here means the series capture the fully
    // settled post-update world every frame, including the final frame.
    let record_fingerprint = scenario.verify_replay;
    let record_digest = scenario.record_digest;
    // Delivery trace (B1 cheap tier): the settled trace series.
    let mut input_trace: Vec<crate::state::InputTraceEntry> = Vec::new();

    // UI liveness watcher must observe this frame's changes BEFORE the
    // oracle consumes them. Registered separately so the whole system
    // (and its bevy_ui dependency) compiles away when the feature is off.
    #[cfg(feature = "takeover")]
    app.add_systems(
        Update,
        ui_liveness_system.before(frozen_world_oracle_system),
    );

    let total_ticks = (scenario.duration_s * tps as f32).ceil() as u64;
    let start = std::time::Instant::now();

    // State trace: recorder systems go into every OnEnter/OnExit/
    // OnTransition schedule BEFORE the first update (so the initial
    // OnEnter is captured); resource change ticks are sampled between
    // frames. RefCell-wrapped like the trackers below so a panicking
    // run still reports the partial trace.
    let state_trace = std::cell::RefCell::new(
        crate::discovery::state_trace::StateTraceRecorder::install(app),
    );

    // Leafwing declared-tier capture + intent-tap (`input-readers`). Runs
    // as a driver-loop recorder (like the digest), never a scheduled
    // system — it must not appear in the game's schedule or the
    // capability census. Declarations are read ONCE, at
    // the first frame where Leafwing state exists (Startup-spawned),
    // and held for the whole run; the tap observes every frame.
    #[cfg(feature = "input-readers")]
    let mut lw_declared: Vec<crate::discovery::lw::LwDeclaration> = Vec::new();
    #[cfg(feature = "input-readers")]
    let mut lw_declared_captured = false;
    #[cfg(feature = "input-readers")]
    let mut lw_tap_stats: Vec<crate::discovery::lw::LwTapStats> = Vec::new();
    // BEI declared tier (`input-readers`): same recorder doctrine as
    // the lw reader above — declarations captured ONCE at the
    // first frame where BEI state exists, taps observed post-
    // update every frame, run evidence absorbed per frame.
    #[cfg(feature = "input-readers")]
    let mut bei_declared: Vec<crate::discovery::bei::BeiDeclaration> = Vec::new();
    #[cfg(feature = "input-readers")]
    let mut bei_declared_captured = false;
    #[cfg(feature = "input-readers")]
    let mut bei_run_stats: Vec<crate::discovery::bei::BeiRunStat> = Vec::new();

    // Declared UI surface capture (`takeover`). Same recorder
    // doctrine as the lw capture above: invoked from the driver loop,
    // never a scheduled system — it must not appear in the game's
    // schedule or the capability census. FIRST capture on
    // the first settled frame (layout-dependent surfaces need one
    // `app.update()` so ComputedNode/UiStack exist), then RE-CAPTURED
    // periodically (`UiSurfaceTracker::recapture_interval`, ~twice a
    // second) so surfaces spawned mid-run (menus, dialogs, tooltips)
    // join the surface and the chaos mouse's `UiClickTargets` — the
    // snapshot-in-time blind spot this replaces. Each recapture's
    // entity-set deltas are recorded as notes (refusal over silence,
    // bounded — see UiSurfaceTracker).
    #[cfg(feature = "takeover")]
    let mut ui_surface_tracker = crate::discovery::ui_surface::UiSurfaceTracker::default();
    #[cfg(feature = "takeover")]
    let ui_recapture_interval =
        crate::discovery::ui_surface::UiSurfaceTracker::recapture_interval(tps);
    #[cfg(feature = "takeover")]
    let mut recapture_next = false;
    // Measured a11y-tree dump (`takeover`): rides the SAME
    // recapture cadence as `ui_surface_tracker` above — captured
    // on every boundary the enumeration observes, so mid-run
    // nodes join the latest snapshot (informational only; see
    // src/discovery/a11y_tree.rs).
    #[cfg(feature = "takeover")]
    let mut a11y_tree_latest: Option<crate::discovery::a11y_tree::A11yTreeDump> = None;
    // Measured entity-to-pixel projection (`takeover`): rides
    // the SAME recapture cadence as `ui_surface_tracker` above —
    // captured on every boundary the enumeration observes, so
    // mid-run spawns join the latest snapshot (informational
    // only; see src/discovery/entities_on_screen.rs).
    #[cfg(feature = "takeover")]
    let mut entities_on_screen_latest: Option<
        crate::discovery::entities_on_screen::EntitiesOnScreenDump,
    > = None;

    // Render-liveness sampler (`render`): identical
    // construction to the two trackers above — borrowed into the
    // `catch_unwind` loop so a panicking run can still report the
    // partial evidence (a camera that existed before the crash is
    // evidence worth keeping; refusal over silence). The RESULT is
    // computed only when the render-sub-app gate passed: the
    // "not evaluated" tier attaches NOTHING.
    #[cfg(feature = "render")]
    let render_liveness_attached = crate::discovery::render_liveness::render_sub_app_present(app);
    #[cfg(feature = "render")]
    let render_liveness_tracker = std::cell::RefCell::new(
        crate::discovery::render_liveness::RenderLivenessTracker::default(),
    );
    #[cfg(feature = "render")]
    let render_liveness_interval = crate::discovery::render_liveness::sample_interval(tps);

    // Screen-liveness capture rig (`screen`): identical
    // construction doctrine to the render-liveness tracker —
    // RefCell-wrapped so a panicking run still reports partial
    // captures, gated by render sub-app presence AND the rig's own
    // world-side prerequisites (the `Assets<Image>` store). The rig
    // SPAWNS entities mid-run (probe camera, capture requests,
    // observer) — all marker-tagged, census-invisible — so its
    // tick hook must stay OUTSIDE the App::update call itself:
    // between-tick driver-loop placement only, after all schedules.
    #[cfg(feature = "screen")]
    let screen_liveness_attached = crate::discovery::render_liveness::render_sub_app_present(app)
        && crate::discovery::screen_liveness::ScreenLivenessRig::attachable(app.world());
    #[cfg(feature = "screen")]
    let screen_liveness_rig =
        std::cell::RefCell::new(crate::discovery::screen_liveness::ScreenLivenessRig::new());
    #[cfg(feature = "screen")]
    let screen_liveness_interval = crate::discovery::screen_liveness::sample_interval(tps);

    // Walkthrough capture engine (`screen`): one engine
    // per run, ALWAYS constructed when the scenario authors
    // captures — even renderless (the engine-absence boundary is a
    // `capture_unfulfilled` finding, never silence and never a
    // crash: D6a). The engine shares the liveness rig's observer
    // and channel (D2-i: one wire, purpose discrimination at
    // pairing); its own target image is private, so the cadence
    // never blocks it and vice versa (NG-4 precedence by
    // construction). Sticky retry (D2-ii): a due authored request
    // re-attempts every tick until served; adjacency queues, never
    // drops.
    #[cfg(feature = "screen")]
    let mut capture_engine = (!scenario.captures.is_empty())
        .then(|| -> Result<crate::discovery::captures::CaptureEngine, crate::scenario::ScenarioError> {
        // on_event load resolution (memo-locked, M1-GENERIC): the
        // short names resolve against registered `Messages<T>`
        // channels BEFORE the engine exists and BEFORE the first
        // tick. Unresolvable (typo/absent/ambiguous) and masked-
        // names failures return a STRUCTURED run-start rejection
        // (load-time honesty: the author learns at run start,
        // never from a silently missing PNG); armed watches print
        // the twinned census arming line (resolved path +
        // detection plan) so feedback is earliest and the census
        // cannot drift from the mechanism.
        // Index-aligned with the specs (None = not an on_event
        // capture; watch_events indexes by spec position).
        let mut event_watches: Vec<
            Option<crate::discovery::captures::EventWatch>,
        > = scenario.captures.iter().map(|_| None).collect();
        // Belt-and-braces (round-3 review): walk the resource
        // table ONLY when an on_event capture needs it — in a
        // masked build, frame/on_transition-only scenarios must
        // not trip the masked-names diagnostic (unreachable from
        // the harness graph itself, which unifies bevy_ecs/debug
        // on, but the boundary belongs at the requirement).
        if scenario.captures.iter().any(|cap| cap.on_event.is_some()) {
        let channels = crate::discovery::captures::registered_message_channels(app.world())
            .map_err(|why| crate::scenario::ScenarioError::Rejected(why.to_string()))?;
        for (index, cap) in scenario.captures.iter().enumerate() {
            let Some(short_name) = cap.on_event.as_deref() else {
                continue;
            };
            let watch = crate::discovery::captures::resolve_event_short_name(
                &channels,
                short_name,
            )
            .and_then(|channel| {
                crate::discovery::captures::arm_event_watch(app.world(), channel)
            });
            match watch {
                Ok(watch) => {
                    eprintln!(
                        "bevy_playtest: on_event '{}': wrapped resource tick-watch on {}",
                        short_name, watch.full_path
                    );
                    event_watches[index] = Some(watch);
                }
                Err(why) => {
                    // Structured run-start rejection, naming the
                    // tag: the author may have several on_event
                    // captures and must know WHICH one.
                    return Err(
                        crate::scenario::ScenarioError::Rejected(format!(
                            "capture '{}' — on_event resolution failed: {why}",
                            cap.tag
                        )),
                    );
                }
            }
        }
        }
        Ok(crate::discovery::captures::CaptureEngine::new(
            &scenario,
            scenario.name.as_deref(),
            event_watches,
        ))
    })
    .transpose()?;
    // (Run-start resolution errors propagate above: an on_event
    // capture with an unresolvable short name rejects the run
    // BEFORE the first tick — load-time honesty.)
    // B1 (round-1 review): the authored-capture wire needs the
    // global ScreenshotCaptured observer REGARDLESS of the 2D
    // cadence gate — Camera3D-only apps never open that gate, and
    // without an observer their authored readbacks fire into a
    // world with no listener and vanish. Demand the observer
    // up-front (idempotent) whenever captures are authored and
    // the rig is attachable; the 2D probe camera stays lazy and
    // cadence-gated.
    #[cfg(feature = "screen")]
    if capture_engine.is_some() && screen_liveness_attached {
        screen_liveness_rig
            .borrow_mut()
            .ensure_observer(app.world_mut());
    }

    let loop_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        for i in 0..total_ticks {
            // Defense against a foreign log::set_max_level(Off): the
            // bridge's logger is ours, so re-claim the level each
            // tick. Cost is one atomic store. A ONE-TIME Off blinds
            // at most the remainder of this tick; a persistent
            // per-tick Off is flagged after app.update() below.
            sinks::assert_log_bridge_level();
            sinks::set_current_frame(i);
            app.update();
            // Delivery trace (B1 cheap tier): resolve presses whose
            // check frame (injection frame + 1) has elapsed. Runs
            // after update so both translation placements (same-frame
            // under InputPlugin, next-frame under the harness
            // fallback) are observed.
            {
                let mut ledger = std::mem::take(
                    &mut app
                        .world_mut()
                        .get_resource_mut::<InputDeliveryLedger>()
                        .expect("delivery ledger seeded before loop")
                        .pending,
                );
                // Stamp unstamped entries with the injection tick:
                // the writers run inside app.update() for tick i.
                // Leftovers from earlier ticks keep their stamps —
                // re-stamping would postpone their check forever.
                for p in &mut ledger {
                    if p.frame.is_none() {
                        p.frame = Some(i);
                    }
                }
                resolve_input_deliveries(app.world_mut(), &mut ledger, &mut input_trace, i);
                app.world_mut()
                    .get_resource_mut::<InputDeliveryLedger>()
                    .expect("delivery ledger seeded before loop")
                    .pending = ledger;
            }
            let ran_states = state_trace.borrow_mut().after_frame(app.world(), i);
            // Detection half of the defense: a level still lowered
            // after app.update() means a game system re-blinds every
            // tick — repaired next tick, but each tick's tail was
            // silently lost. Refusal over silence: report it; the
            // count converges to the number of tampered ticks.
            if sinks::log_level_tampered() == Some(true) {
                if let Some(mut v) = app.world_mut().get_resource_mut::<RunViolations>() {
                    v.0.report(
                        Rule::LogLevelTampered,
                        "world",
                        "the `log` max level was lowered mid-run while the harness \
                         bridge owned the logger (foreign set_max_level): \
                         log_error/log_warn findings are under-reported for the \
                         affected tick tails"
                            .to_string(),
                        i,
                    );
                }
            }
            #[cfg(feature = "takeover")]
            {
                let click_targets = app
                    .world_mut()
                    .get_resource_mut::<UiClickTargets>()
                    .map(|mut res| std::mem::take(&mut res.centers))
                    .unwrap_or_default();
                // Borrow juggling: `enumerate_ui` takes `&World`, so
                // the click-targets vec is taken out of the resource,
                // filled, and put back.
                // A state transition means a new screen: refresh the
                // targets now and once more next frame (nodes spawned by
                // deferred commands lay out one frame later).
                let key_window_ends = app
                    .world()
                    .get_resource::<crate::explorer::Explorer>()
                    .is_some_and(|e| e.enabled && e.recapture_due(i));
                if !ran_states.is_empty() || recapture_next || key_window_ends {
                    ui_surface_tracker.request_recapture();
                }
                recapture_next = !ran_states.is_empty();
                // Ride the shared boundary predicate the tracker
                // itself uses (recapture_pending): capture the a11y
                // dump exactly when the enumeration observes (first
                // snapshot, interval boundaries, forced recaptures
                // after state transitions). Riding the same boundaries
                // keeps the two report fields' snapshots in lockstep —
                // same tick, same world.
                let a11y_capture_now = ui_surface_tracker
                    .recapture_pending(i, ui_recapture_interval)
                    || a11y_tree_latest.is_none();
                let eos_capture_now = ui_surface_tracker
                    .recapture_pending(i, ui_recapture_interval)
                    || entities_on_screen_latest.is_none();
                let filled = {
                    let world = app.world();
                    let no_learned = Default::default();
                    let learned = world
                        .get_resource::<crate::explorer::Explorer>()
                        .map_or(&no_learned, |e| &e.learned);
                    let mut targets_taken = click_targets;
                    ui_surface_tracker.observe(
                        world,
                        i,
                        ui_recapture_interval,
                        &mut targets_taken,
                        learned,
                    );
                    if a11y_capture_now {
                        a11y_tree_latest = Some(crate::discovery::a11y_tree::dump_a11y_tree(world));
                    }
                    if eos_capture_now {
                        entities_on_screen_latest = Some(
                            crate::discovery::entities_on_screen::dump_entities_on_screen(world),
                        );
                    }
                    targets_taken
                };
                let ids = ui_surface_tracker.target_ids();
                let draggable = ui_surface_tracker.target_draggable();
                let drop_target = ui_surface_tracker.target_drop();
                if let Some(mut res) = app.world_mut().get_resource_mut::<UiClickTargets>() {
                    res.centers = filled;
                    res.ids = ids;
                    res.draggable = draggable;
                    res.drop_target = drop_target;
                }
            }
            // Explorer novelty for this frame: state schedules that ran,
            // and the current screen (enabled click targets).
            {
                let world = app.world_mut();
                let targets = world
                    .get_resource::<UiClickTargets>()
                    .map(|t| t.ids.clone())
                    .unwrap_or_default();
                // Learning click targets: the nodes under a random press
                // (read the frame after it, once picking saw the cursor)
                // are credited when the game reacts shortly after.
                #[cfg(feature = "takeover")]
                let hovered: Vec<Vec<usize>> = if world
                    .get_resource::<crate::explorer::Explorer>()
                    .is_some_and(|e| e.enabled && e.hover_due(i))
                {
                    hovered_archetypes(world)
                } else {
                    Vec::new()
                };
                #[cfg(not(feature = "takeover"))]
                let hovered: Vec<Vec<usize>> = Vec::new();
                if let Some(mut explorer) = world.get_resource_mut::<crate::explorer::Explorer>() {
                    if explorer.enabled {
                        explorer.observe(i, &ran_states, &targets);
                        if explorer.hover_due(i) {
                            explorer.set_hit(hovered);
                        }
                        let window = explorer.window();
                        let reacted = explorer
                            .pending_press()
                            .is_some_and(|press| state_trace.borrow().reacted_after(press, window));
                        explorer.after_reaction(i, reacted, !ran_states.is_empty());
                    }
                }
            }
            // Guaranteed end-of-frame recording (see comment above): after
            // ALL schedules (incl. the game's own `Last` systems) ran.
            if record_fingerprint {
                crate::replay::fingerprint_system(app.world_mut());
            }
            if record_digest {
                crate::digest::record_digest_system(app.world_mut());
            }
            // Render-liveness sample (`render`): placed AFTER
            // digest recording so the current frame's digest is
            // visible, and reads the CURRENT frame's frozen-world
            // streak (still unreset: `RunState.frame` increments at
            // the end of this block, and `frozen_frames` was last
            // written by this frame's oracle run). Same recorder
            // doctrine as everything above: driver-invoked, never a
            // scheduled system. `sim_active` for this tick: the world
            // produced visible activity this frame
            // (`frozen_frames == 0`), OR the opt-in broadened state
            // digest just changed (visually silent but stepping —
            // the same broadened evidence the frozen_world detail
            // refinement uses). That digest-step signal is computed
            // ONCE per tick below (see `changed_since_last_sample`'s
            // single-call contract: a second call in the same tick
            // would compare current-vs-current and answer `false`,
            // starving the second caller's evidence) — the
            // render-liveness sampler and the screen-liveness rig
            // both consume the shared boolean.
            #[cfg(feature = "render")]
            let digest_stepped_this_tick = app
                .world_mut()
                .get_resource_mut::<crate::digest::StateDigestRecorder>()
                .is_some_and(|mut r| r.changed_since_last_sample());
            // Sim-active evidence, shared by both liveness rigs
            // (frozen_frames cannot move between here and the frame
            // increment below, so a single read serves both).
            #[cfg(feature = "render")]
            let sim_active_this_tick = app
                .world()
                .get_resource::<RunState>()
                .is_some_and(|s| s.frozen_frames == 0)
                || digest_stepped_this_tick;
            #[cfg(feature = "render")]
            if render_liveness_attached {
                render_liveness_tracker.borrow_mut().observe(
                    app.world(),
                    i,
                    render_liveness_interval,
                    sim_active_this_tick,
                );
            }
            // Screen-liveness tick (`screen`): same
            // driver-loop recorder doctrine, same `sim_active`
            // evidence signal as render-liveness. Placement: AFTER
            // the render-liveness observe (the two evidence
            // timelines align tick-for-tick) and BEFORE the frame
            // counter increments. Spawns (probe camera at the first
            // eligible tick, request entities at cadence ticks) land
            // here, between `app.update()` calls — the extraction of
            // the NEXT frame picks them up; captures land 1–2 ticks
            // later via the game's own ScreenshotPlugin schedule
            // and the rig's global observer.
            #[cfg(feature = "screen")]
            let unowned: Vec<(bevy_ecs::prelude::Entity, bevy_image::Image)> =
                if screen_liveness_attached {
                    screen_liveness_rig.borrow_mut().tick(
                        app.world_mut(),
                        i,
                        screen_liveness_interval,
                        sim_active_this_tick,
                    )
                } else {
                    Vec::new()
                };
            // Walkthrough captures: route the rig's UNOWNED sink
            // entries (purpose discrimination — D2-i) to the engine,
            // then tick the engine's own dispatch logic. Placed
            // right after the rig tick so authored landings register
            // BEFORE the engine considers its wire state this tick.
            #[cfg(feature = "screen")]
            if let Some(engine) = capture_engine.as_mut() {
                for (entity, image) in unowned {
                    engine.route_landed(entity, image);
                }
                engine.tick(app.world_mut(), i);
            }
            // Oracle recorders: observe the settled frame after
            // `app.update()`, from the driver loop rather than as
            // scheduled systems (reflection needs `&World`, and only
            // post-update observation sees the whole frame). See
            // `crate::oracle` and the invariant_eval module docs.
            {
                let ctx = crate::oracle::FrameCtx {
                    frame: i,
                    tps,
                    duration_s: scenario.duration_s,
                };
                for oracle in &mut oracles {
                    oracle.record(app, &ctx);
                }
            }
            #[cfg(feature = "input-readers")]
            {
                if !lw_declared_captured {
                    let declared = crate::discovery::lw::read_declared(app.world());
                    if !declared.is_empty() {
                        lw_declared = declared;
                        lw_declared_captured = true;
                    }
                }
                let pressed = crate::discovery::lw::pressed_keys_this_frame(app.world());
                crate::discovery::lw::tap_manager_pipeline(
                    app.world(),
                    &pressed,
                    &lw_declared,
                    &mut lw_tap_stats,
                );
            }
            #[cfg(feature = "input-readers")]
            {
                if !bei_declared_captured {
                    let declared = crate::discovery::bei::read_declared(app.world());
                    if !declared.is_empty() {
                        bei_declared = declared;
                        bei_declared_captured = true;
                        // Explorer seeding (memo §3.4): publish the
                        // key-ELIGIBLE declared names to the bot's
                        // key surface resource — the same one-way
                        // bridge doctrine as UiClickTargets.
                        if let Some(mut res) = app.world_mut().get_resource_mut::<BeiKeySurface>() {
                            res.keys = crate::discovery::bei::declared_key_pool(&bei_declared);
                        }
                    }
                }
                for row in crate::discovery::bei::tap_manager_pipeline(
                    app.world(),
                    crate::discovery::bei::pressed_keys_this_frame(app.world()),
                ) {
                    row.absorb_into(&mut bei_run_stats);
                }
            }
            if let Some(mut state) = app.world_mut().get_resource_mut::<RunState>() {
                state.frame += 1;
            }
        }
    }));
    let crash_detected = loop_result.is_err();

    // Delivery trace tail flush (B1 cheap tier): presses injected on
    // the run's last frames never saw their check frame. Also swaps
    // the ledger out of the world so nothing below borrows against it.
    let input_trace_pending = app
        .world_mut()
        .remove_resource::<InputDeliveryLedger>()
        .map(|l| l.pending)
        .unwrap_or_default();
    finalize_input_deliveries(input_trace_pending, &mut input_trace);
    let input_trace = input_trace;

    let wall_time_s = start.elapsed().as_secs_f64();

    // Render-liveness verdict: derive the tier from the samples the
    // loop took (partial evidence if the run panicked — kept on
    // purpose). The ATTACHMENT decision stays the render-sub-app
    // gate: no renderer ⇒ `None` ⇒ "not evaluated", the field is
    // simply absent (older-schema consumers never see a surprise).
    #[cfg(feature = "render")]
    let render_liveness_tracker_result = render_liveness_attached
        .then(|| std::cell::RefCell::into_inner(render_liveness_tracker).into_result());

    // Screen-liveness verdict: same partial-evidence doctrine
    // (captures that landed before a crash are kept). The finish
    // hook runs the GPU wait-poll + direct channel drain (escape
    // hatch for slow readbacks) and derives the tier. The ATTACHMENT
    // gate stays the sub-app + asset-store gate from construction:
    // never attached ⇒ `None` ⇒ "not evaluated".
    #[cfg(feature = "screen")]
    let (screen_liveness_result, liveness_unowned) = if screen_liveness_attached {
        let (result, unowned) =
            std::cell::RefCell::into_inner(screen_liveness_rig).finish(app.world_mut());
        (Some(result), unowned)
    } else {
        (None, Vec::new())
    };

    // Walkthrough capture engine FINISH (outside the panic
    // boundary — pre-crash landings persist, T10): GPU wait-poll
    // once (the rig already polled — idempotent), sweep the direct
    // channel for OUR entities (the rig's sweep left them —
    // pairing is by entity, both sweeps coexist), persist PNGs
    // atomically, write the manifest, and emit capture findings
    // into the run's violation list. Runs even when the rig was
    // NOT attached (renderless apps: the engine never ticked, so
    // every authored capture lands in the unfulfilled audit — the
    // D6a engine-absence boundary).
    #[cfg(feature = "screen")]
    let (capture_rows, capture_engine_handle) = match capture_engine {
        Some(engine) => {
            let mut engine = engine;
            for (entity, image) in liveness_unowned {
                engine.route_landed(entity, image);
            }
            let mut violations = crate::state::Violations::default();
            // finish consumes the engine: persists PNGs + manifest,
            // then audits every non-landed slot into the violations
            // list (D6a).
            let rows = engine.finish(app.world_mut(), &mut violations);
            (rows, Some(violations))
        }
        None => (Vec::new(), None),
    };
    #[cfg(not(feature = "screen"))]
    let capture_rows = Vec::new();

    let state = app
        .world_mut()
        .remove_resource::<RunState>()
        .unwrap_or_default();
    let choices = app
        .world_mut()
        .remove_resource::<RunChoices>()
        .map(|c| c.0.recorded)
        .unwrap_or_default();
    // Run-end drains, oracle by oracle: episodes still open at the
    // last frame are judged on the span they accrued, and run-end
    // misses fire. They report into RunViolations, so they run before
    // it is removed below.
    {
        let run_end = crate::oracle::RunEnd {
            invariants: &scenario.invariants,
            last_frame: state.frame,
            tps,
            duration_s: scenario.duration_s,
        };
        for oracle in &mut oracles {
            oracle.close(app, &run_end);
        }
    }
    // Mutated only by the scenario-captures merge below.
    #[cfg_attr(not(feature = "screen"), allow(unused_mut))]
    let mut violations = app
        .world_mut()
        .remove_resource::<RunViolations>()
        .map(|v| v.0)
        .unwrap_or_default();
    // Walkthrough capture findings (scenario-captures): the
    // engine's own violation list (capture_unfulfilled D6a,
    // capture_clear_trap D5 — both GATING via the rules
    // registry) joins the run's violation list. Both lists use
    // the same (rule, target) keying, so merge is collision-safe;
    // findings ride the SAME status computation below (gating
    // count, finding summary) — no separate wiring.
    #[cfg(feature = "screen")]
    if let Some(mut capture_violations) = capture_engine_handle {
        violations.merge(&mut capture_violations);
    }

    // Extract the per-frame state digest series if the scenario opted in.
    let state_digest = app
        .world_mut()
        .remove_resource::<crate::digest::StateDigestRecorder>()
        .map(|r| r.digests)
        .unwrap_or_default();

    let drained = sinks::drain();
    let mut snap = violations.snapshot();
    // Drain panics/logs captured during the run (including the one
    // that unwound the loop itself) and merge into the snapshot.
    snap.extend(sinks::to_violation_entries(
        drained,
        scenario.strict_warnings,
    ));

    snap.extend(undelivered_input_findings(&input_trace));
    snap.sort_by(|a, b| {
        (a.first_frame, &a.rule, &a.target).cmp(&(
            b.first_frame,
            &b.rule.clone(),
            &b.target.clone(),
        ))
    });

    // The status is decided once, from the final findings, when the
    // report is built (crate::verdict). Until then, findings only add up.
    let escalation = crate::verdict::Escalation::of(&scenario);

    let mut metrics = state.metrics;
    metrics.frame_count = state.frame;
    metrics.crash_detected = crash_detected;
    metrics.worst_frame_ms = state.frame_timing.worst_ms;

    let entities_observable = state.saw_transform_entity || state.saw_ui_entity;
    vacuity_findings(
        &mut snap,
        entities_observable,
        crash_detected,
        &scenario,
        state.frame,
    );

    // Run-end audits, oracle by oracle: judgments that need the whole
    // run (vacuity, deadlines known only at the end). Like the guards
    // above they may demote a Pass. An audit finding is dropped when a
    // guard above already named the same (rule, target).
    {
        let run_end = crate::oracle::RunEnd {
            invariants: &scenario.invariants,
            last_frame: state.frame,
            tps,
            duration_s: scenario.duration_s,
        };
        for oracle in &mut oracles {
            for entry in oracle.audit(app, &run_end) {
                if !oracle.dedupe()
                    || !snap
                        .iter()
                        .any(|v| v.rule == entry.rule && v.target == entry.target)
                {
                    snap.push(entry);
                }
            }
        }
    }
    // The audits are done: take each family's bookkeeping out of the
    // world for the annotation and the held-invariant evidence below.
    let books = crate::held::HeldBooks::take(app.world_mut());

    // oracle_error recurrence annotation: config-class errors are
    // reported once per distinct error class (invariant_eval), but
    // their entry's first/last frame still spans every frame the
    // mistake was observed. Fold that span into the detail so the
    // once-count is self-explaining: `count: 1` with
    // "recurred across frames 0–299; counted once" — recurrence
    // documented, not inflated. Scope: entries that went through
    // the once-guard (tracked in `oracle_error_seen`) — NOT the
    // NaN-family oracle_errors, which may onset mid-run and already
    // carry their own "later samples" clause. Entries with count > 1
    // carry TWO distinct error classes on one invariant (each
    // counted once); leave their details as-is.
    let was_deduped = |target: &str| {
        books
            .watched_inv
            .oracle_error_seen
            .iter()
            .chain(books.watched.oracle_error_seen.iter())
            .any(|k| k.starts_with(target) && k.as_bytes().get(target.len()) == Some(&1))
    };
    for v in snap.iter_mut() {
        if v.rule == crate::rules::Rule::OracleError.name()
            && v.count == 1
            && was_deduped(&v.target)
        {
            v.detail.push_str(&format!(
                " (recurred across frames {}\u{2013}{}; counted once)",
                v.first_frame, v.last_frame
            ));
            v.last_detail.push_str(" (counted once)");
        }
    }

    // Action log: one entry per emitted input press, so a report's claim
    // of bot activity is auditable. Only key draws appear here — mouse
    // draws are not key presses. `details` carries the draw's label
    // (canonical key name): the recorded `value` indexes the draw-time
    // unheld-candidate list, which the report does not contain.
    let action_log = choices
        .iter()
        .filter_map(|c| {
            let action = match c.kind {
                crate::choice::ChoiceKind::Key => format!("key_press:{}", c.value),
                crate::choice::ChoiceKind::KeyCombo => format!("key_combo:{}", c.value),
                _ => return None,
            };
            Some(crate::state::ActionEntry {
                frame: c.frame,
                source: "bot".to_string(),
                action,
                details: c.label.clone(),
            })
        })
        .collect();

    // Log-capture honesty: if the harness's capture subscriber lost the
    // write-once global default (typically DefaultPlugins' LogPlugin
    // installed first), log_error/log_warn findings are under-reported
    // for this process. Surface it as an informational violation +
    // report field rather than letting a green report imply "no errors
    // were logged". Non-gating by design (see Rule::is_informational):
    // the condition is environmental, not a game bug. The report FIELD
    // always records the truth (machine-readable); the VIOLATION entry
    // is additionally silenced by the acknowledgment env var (human-
    // facing noise).
    let log_capture_available = sinks::subscriber_won();
    if !log_capture_available && std::env::var_os(sinks::ENV_ALLOW_MISSING_LOG_CAPTURE).is_none() {
        snap.push(crate::state::ViolationEntry {
            rule: Rule::LogCaptureLost.into(),
            target: "world".to_string(),
            first_frame: 0,
            last_frame: 0,
            count: 1,
            detail: "log capture was OFF for this process (another tracing \
                     subscriber won the global default): log_error/log_warn \
                     findings are under-reported"
                .to_string(),
            last_detail: "log capture OFF".to_string(),
            meta: None,
            issue: None,
        });
    }

    // Log-bridge honesty: even when the capture subscriber won the
    // tracing global default, the log→tracing bridge can have lost
    // the `log` crate's write-once logger slot (another LogTracer or
    // custom log backend installed first). Without the bridge, all
    // `log`-crate events — bevy's B000x hierarchy validators, wgpu/
    // naga, asset loaders — bypass the capture layer entirely, so
    // log_error/log_warn under-report. Surface it like
    // log_capture_lost: informational (environmental, not a game
    // bug), machine-readable in the report's violations list.
    if log_capture_available
        && !sinks::bridge_won()
        && std::env::var_os(sinks::ENV_ALLOW_MISSING_LOG_CAPTURE).is_none()
    {
        snap.push(crate::state::ViolationEntry {
            rule: Rule::LogBridgeLost.into(),
            target: "world".to_string(),
            first_frame: 0,
            last_frame: 0,
            count: 1,
            detail: "the log→tracing bridge could not be installed (another \
                     `log` crate logger won the global slot): events emitted \
                     through `log` (bevy B000x hierarchy validators, wgpu/naga, \
                     any log-crate user) do not reach the log_error/log_warn \
                     oracles"
                .to_string(),
            last_detail: "log bridge OFF".to_string(),
            meta: None,
            issue: None,
        });
    }

    // render_liveness (informational, `render` feature):
    // the structural camera-health verdict as a violation entry so
    // it rides the same violations list consumers already read. The
    // attachment gate (render sub-app present) is the
    // "not evaluated" tier; the tier/`sim_active` nuance lives in
    // the detail text, and the full evidence ALSO rides the
    // report's `render_liveness` field. Informational by registry
    // (src/rules.rs `is_informational`) — never gates status.
    #[cfg(feature = "render")]
    if let Some(rl) = render_liveness_tracker_result.as_ref() {
        let (detail, last_detail) = match rl.tier {
            crate::discovery::render_liveness::RenderLivenessTier::Live => {
                // Structural findings only; the "live" tier emits
                // NOTHING (refusal over silence: no finding, no noise).
                (String::new(), String::new())
            }
            crate::discovery::render_liveness::RenderLivenessTier::NoCameras => (
                format!(
                    "simulation was observed active during the run ({} \
                     {}) but no camera ever existed in any of them: \
                     the game has nothing wired up to display its state",
                    rl.samples.max(1),
                    if rl.samples.max(1) == 1 {
                        "sample"
                    } else {
                        "samples"
                    }
                ),
                "no camera ever existed".to_string(),
            ),
            crate::discovery::render_liveness::RenderLivenessTier::AllCamerasInactive => (
                format!(
                    "{} camera(s) existed but every sampled camera had \
                     is_active == false: rendering was disabled (a \
                     debug-disabled camera left on, or game logic parking \
                     the camera)",
                    rl.cameras_seen
                ),
                "every sampled camera was inactive".to_string(),
            ),
            crate::discovery::render_liveness::RenderLivenessTier::AllCamerasSkip => (
                format!(
                    "{} camera(s) existed with an active one, but no \
                     sampled active camera used a write-mode \
                     CameraOutputMode, so nothing was written \
                     to any target (may be intentional: compositing or \
                     prepass-only setups park cameras on Skip)",
                    rl.cameras_seen
                ),
                "no sampled active camera wrote output".to_string(),
            ),
        };
        if !detail.is_empty() {
            snap.push(crate::state::ViolationEntry {
                rule: Rule::RenderLiveness.into(),
                target: "world".to_string(),
                first_frame: 0,
                last_frame: state.frame,
                count: 1,
                detail,
                last_detail,
                meta: None,
                issue: None,
            });
        }
    }

    // screen_liveness (informational, `screen` feature):
    // the pixel-observed verdict as a violation entry — same
    // ride-the-violations-list doctrine as render_liveness. The
    // "live" tier emits NOTHING (refusal over silence). The other
    // non-trivial tiers are reported as evidence, never findings
    // that gate status: `not_evaluated_3d` states the 2D-only
    // boundary plainly, and `insufficient_captures` refuses the
    // change-detection question rather than guessing.
    #[cfg(feature = "screen")]
    if let Some(sl) = screen_liveness_result.as_ref() {
        let (detail, last_detail) = match sl.tier {
            crate::discovery::screen_liveness::ScreenLivenessTier::Live => {
                // Pixels drifted (or nothing judgeable happened):
                // no finding, no noise.
                (String::new(), String::new())
            }
            crate::discovery::screen_liveness::ScreenLivenessTier::FrozenWhileSimActive => (
                format!(
                    "the captured 2D screen never changed across all \
                     {} capture(s) (hamming distance 0 between every \
                     consecutive pair) while the simulation was \
                     observed active in the same span: pixels did not \
                     flow despite a stepping world (may be \
                     intentional: menus, dialogue, level-load art)",
                    sl.captures.max(1)
                ),
                "captured screen frozen while sim active".to_string(),
            ),
            crate::discovery::screen_liveness::ScreenLivenessTier::InsufficientCaptures => (
                format!(
                    "only {} usable capture(s) landed before the run \
                     ended: the did-the-screen-ever-change question is \
                     refused, not guessed (ultra-short run, or the GPU \
                     readback wire failed under this adapter)",
                    sl.captures
                ),
                "fewer than two usable captures".to_string(),
            ),
            crate::discovery::screen_liveness::ScreenLivenessTier::NotEvaluated3D => (
                "no 2D game camera was observed at any capture \
                 cadence tick: a harness Camera2d cannot faithfully \
                 mirror a purely-3D view, so this run was not \
                 evaluated for screen liveness (the structural \
                 render_liveness rule still judges camera wiring)"
                    .to_string(),
                "not evaluated (no 2D camera)".to_string(),
            ),
        };
        if !detail.is_empty() {
            snap.push(crate::state::ViolationEntry {
                rule: Rule::ScreenLiveness.into(),
                target: "world".to_string(),
                first_frame: 0,
                last_frame: state.frame,
                count: 1,
                detail,
                last_detail,
                meta: None,
                issue: None,
            });
        }
    }

    // Deterministic ordering: stats accumulate in registry-walk order,
    // which is registration-stable within a run but sort anyway so
    // byte-stability holds across the double run.
    #[cfg(feature = "input-readers")]
    let lw_tap_stats = {
        let mut s = lw_tap_stats;
        s.sort_by(|a, b| (&a.action_map, &a.action).cmp(&(&b.action_map, &b.action)));
        s.dedup();
        s
    };
    // Leafwing reconcile on EVERY run (lw-reader): declared bindings
    // joined with this run's intent-tap evidence. The alarm channel
    // (`declared_but_dead`: proven-dead wiring) needs no probe data.
    // No independent liveness evidence exists, so no
    // `context_unverified` grade is emitted (it would otherwise flag
    // every working binding).
    #[cfg(feature = "input-readers")]
    let lw_reconciled = if lw_declared.is_empty() && lw_tap_stats.is_empty() {
        None
    } else {
        Some(crate::discovery::lw::reconcile_without_liveness(
            &crate::discovery::lw::LwRunEvidence {
                declared: lw_declared.clone(),
                stats: lw_tap_stats.clone(),
            },
        ))
    };
    // BEI reconcile (`input-readers`): declared bindings joined with
    // run tap evidence — DeclaredButDead alarms per the locked
    // six-clause conjunction (memo §3.3), plus chord-class and
    // context-inactive notes.
    #[cfg(feature = "input-readers")]
    let bei_findings = if bei_declared.is_empty() && bei_run_stats.is_empty() {
        None
    } else {
        Some(crate::discovery::bei::reconcile(
            &bei_declared,
            &bei_run_stats,
        ))
    };
    // Held-invariant evidence (passing-invariant trace): collected from the
    // accumulator resource plus the watched bookkeeping AFTER the
    // post-run audits (so `failed` judges against the final, audited
    // violation snapshot — an invariant demoted to Fail by a
    // deadline/vacuity audit must not appear as "held").
    let held_bookkeeping = app
        .world_mut()
        .remove_resource::<crate::held::HeldBookkeeping>()
        .unwrap_or_default();
    let held_invariants = held_bookkeeping.collect(
        &scenario.invariants,
        &books.sources(oracles.iter().find_map(|o| o.dangling_sweep())),
        tps,
        &|name| snap.iter().any(|v| v.target == name),
    );
    let status = crate::verdict::verdict(crash_detected, &snap, escalation, None);
    let mut report = PlaytestReport {
        schema_version: 1,
        status,
        violations: snap,
        metrics,
        frame_count: state.frame,
        tps: state.tps,
        simulated_duration_s: state.frame as f64 / state.tps as f64,
        wall_time_s,
        error: crash_detected.then(|| "run loop panicked".to_string()),
        action_log,
        input_trace,
        choices,
        harness_mode: "in_process".to_string(),
        scenario_source: None,
        effective_params: None,
        log_capture_available: Some(log_capture_available),
        log_bridge_available: Some(sinks::bridge_won()),
        // The driver only ever performs a SINGLE pass — the two-pass
        // replay verification lives in the verify_replay mechanisms
        // (replay.rs in-process, plugin.rs subprocess), which flip this
        // stamp to Some(true) after their compares. A report coming
        // straight out of run_scenario on a verify_replay scenario
        // therefore honestly declares: requested, NOT performed by
        // this path. The loud Some(false) disclosure is the point — a
        // reader must never mistake a single-pass report for a
        // verified one. No request means Nothing to disclose: None.
        replay_verified: if scenario.verify_replay {
            Some(false)
        } else {
            None
        },
        // The report-writing code runs in the game's own binary
        // (in-process here, takeover child elsewhere), so the
        // reporting process's profile IS the game's profile.
        game_build_profile: Some(crate::discovery::surface::BuildProfile::current()),
        state_digest,
        // Filled by the progress oracle below.
        progress_samples: Vec::new(),
        held_invariants,
        // Fulfilled walkthrough captures, from the engine (one row
        // per landed occurrence; empty for capture-less scenarios —
        // skip-serializing keeps older-schema reports byte-
        // compatible). Crafted AFTER the run loop: pre-crash
        // landings ride the crash report (T10).
        captures: capture_rows,
        source_derived_keys: None,
        source_derived_notes: None,
        #[cfg(feature = "input-readers")]
        lw_declared,
        #[cfg(feature = "input-readers")]
        lw_tap_stats,
        #[cfg(feature = "input-readers")]
        lw_reconciled,
        #[cfg(feature = "input-readers")]
        bei_declared,
        #[cfg(feature = "input-readers")]
        bei_run_stats,
        #[cfg(feature = "input-readers")]
        bei_findings,
        state_trace: Some(state_trace.into_inner().into_result()),
        randomness: None,
        exploration: app
            .world()
            .get_resource::<crate::explorer::Explorer>()
            .filter(|e| e.enabled)
            .map(|e| e.summary()),
        capability_census: Some(capability_census),
        #[cfg(feature = "takeover")]
        ui_surface: ui_surface_tracker.into_result(),
        #[cfg(feature = "takeover")]
        a11y_tree: a11y_tree_latest,
        #[cfg(feature = "takeover")]
        entities_on_screen: entities_on_screen_latest,
        #[cfg(feature = "render")]
        render_liveness: render_liveness_tracker_result,
        #[cfg(feature = "screen")]
        screen_liveness: screen_liveness_result,
        // Stamped by compute_finding_summary below — last, after
        // every row it summarizes is final.
        finding_summary: None,
        // Stamped by compute_finding_summary below — the same call
        // that computes finding_summary, so the stamp can never
        // disagree with the split it classifies.
        escalation_context: Default::default(),
        scenario_name: scenario.name.clone(),
        // Issue-DB surfaces: stamped by the gate below (after every
        // row is final); None until then — parity with pre-gate
        // reports when no issues file was consulted.
        issue_gate: None,
        minted_issues: None,
    };
    for oracle in &mut oracles {
        oracle.contribute(&mut report);
    }
    // Top-level finding summary: computed LAST, after every row it
    // summarizes (violations, held_invariants) is final. Uses the
    // SAME escalation context the verdict used, so the counts can
    // never disagree with the status line.
    report.compute_finding_summary(
        scenario.strict_warnings,
        scenario.liveness.progress.require_surface,
    );
    // NewOrRegressed gate (memo §2): issue-file load + adjudication
    // computed on the FINAL violation snapshot, at the same choke
    // point as the summary so the gate's classification and the
    // summary's can never disagree. Unmatched/known-open/muted
    // matchables carry on as today; NEW and REOPENED-findings flip
    // the status to Fail; vacuity/panic/infrastructure never look
    // the file up. Every matchable gate-relevant finding stays in
    // the report (presence pin) with its `issue` block attached.
    // Runs WITHOUT an issues file never enter this branch at all —
    // report bytes identical to today (parity doctrine).
    let mut issues_load = crate::issues::LoadOutcome::resolve(None, scenario.name.as_deref())
        .map_err(ScenarioError::Rejected)?;
    if !issues_load.by_fingerprint.is_empty()
        || !issues_load.dropped_notes.is_empty()
        || !issues_load.entry_drop_notes.is_empty()
    {
        let key = crate::issues::scenario_key(scenario.name.as_deref());
        let gate = crate::issues::adjudicate(
            &report.violations,
            &mut issues_load,
            &key,
            scenario.strict_warnings,
            scenario.liveness.progress.require_surface,
        );
        for (v, m) in report.violations.iter_mut().zip(gate.matches.iter()) {
            v.issue = m.clone();
        }
        // The gate's classification feeds the same verdict: a crash
        // stays terminal (the gate still classifies and reports); NEW or
        // REOPENED findings fail the run; a failing run whose gating
        // findings are all known issues passes (see crate::verdict).
        report.status =
            crate::verdict::verdict(crash_detected, &report.violations, escalation, Some(&gate));
        report.issue_gate = Some(gate);
    }
    // Mint (memo §2.4): only when the opt-in env var is set — the
    // discover->mint->commit flow. Always leaves the loud witness
    // block, even when it minted/refused nothing. Lint mode refuses
    // (plugin-side); a crash never reaches this tail by construction
    // (review round-1 B2 fold: the mint block below is now GATED on
    // the run not having crashed, making the `crashing runs never
    // reach here` doc in issues.rs empirically true — a crash run
    // mints nothing, updates nothing, refuses nothing).
    if report.status != PlaytestStatus::Crash
        && std::env::var_os(crate::issues::ENV_UPDATE_ISSUES).is_some_and(|v| !v.is_empty())
    {
        if let Some(path) = issues_load.path.as_deref() {
            let key = crate::issues::scenario_key(scenario.name.as_deref());
            match crate::issues::mint(
                path,
                &report.violations,
                &key,
                scenario.strict_warnings,
                scenario.liveness.progress.require_surface,
                "in_process",
            ) {
                Ok(m) => report.minted_issues = Some(m),
                Err(note) => {
                    // Loud, never silent: a failed mint surfaces on
                    // the report it was meant to witness.
                    report.minted_issues = Some(crate::issues::MintedIssues {
                        minted: vec![],
                        updated: vec![],
                        refused: vec![note],
                    });
                }
            }
        } else {
            report.minted_issues = Some(crate::issues::MintedIssues {
                minted: vec![],
                updated: vec![],
                refused: vec![format!(
                    "mint refused: no issues file resolvable ({} not set)",
                    crate::issues::ENV_ISSUES_FILE
                )],
            });
        }
    }
    Ok(report)
}

fn is_chaos_bot(scenario: Option<Res<ScenarioResource>>) -> bool {
    // Fleet-aware (memo §3.2): the run condition answers for ANY
    // effective bot — though in v1 a chaos bot can only be the
    // singular one (lint rule 6), so the singular read is
    // equivalent; the fleet form is the forward-honest one.
    scenario.is_some_and(|s| {
        s.0.effective_bots()
            .any(|bot| bot.bot_type == BotType::Chaos)
    })
}

fn is_synthetic_keyboard_bot(scenario: Option<Res<ScenarioResource>>) -> bool {
    // Fleet-aware: ANY synthetic_keyboard effective bot schedules
    // the keyboard system. In v1 that means the singular bot, or
    // every entry of a bots-list fleet (rule 6 restricts entries
    // to synthetic_keyboard).
    scenario.is_some_and(|s| {
        s.0.effective_bots()
            .any(|bot| bot.bot_type == BotType::SyntheticKeyboard)
    })
}

/// Public re-export of the child-side informational classifier for
/// the parent-side sweep gate: the gate must replicate WHICH
/// violations the child treated as gating (contextual: escalated
/// `log_warn`/`progress_surface_empty`), not just which are
/// fingerprintable. Sharing one function is the no-drift guarantee.
pub fn is_progress_informational_public(
    rule: &str,
    strict_warnings: bool,
    require_surface: bool,
) -> bool {
    is_progress_informational(rule, strict_warnings, require_surface)
}

/// Whether a rule is informational (non-gating). When the scenario sets
/// `strict_warnings`, log warnings, progress_surface_empty and
/// stalled_progress_advisory escalate to gating failures
/// (strict_warnings is the generic "everything you report, I mean it"
/// knob).
fn is_informational(rule: &str, strict_warnings: bool) -> bool {
    if strict_warnings
        && (rule == "log_warn"
            || rule == "progress_surface_empty"
            || rule == "stalled_progress_advisory")
    {
        return false;
    }
    // Delegate to the registry-derived classification so the two cannot
    // drift (see Rule::is_informational for the member list).
    Rule::from_name(rule).is_some_and(rules::Rule::is_informational)
}

/// Whether a rule stays non-gating when BOTH escalation knobs are
/// considered: `strict_warnings` (generic) and
/// `liveness.progress.require_surface` (progress-specific — set when
/// the scenario's purpose requires a verifiable progress surface).
fn is_progress_informational(rule: &str, strict_warnings: bool, require_surface: bool) -> bool {
    if require_surface && rule == "progress_surface_empty" {
        return false;
    }
    is_informational(rule, strict_warnings)
}

/// One informational `input_undelivered` finding per key code whose
/// injected presses never reached `ButtonInput`.
fn undelivered_input_findings(
    input_trace: &[crate::state::InputTraceEntry],
) -> Vec<crate::state::ViolationEntry> {
    let mut out = Vec::new();
    // Delivery-trace findings (B1 cheap tier): undelivered presses →
    // one informational `input_undelivered` finding per CODE
    // (deduped across frames — the disclosure names the blind
    // channel; the trace series carries the per-frame facts).
    for code in input_trace
        .iter()
        .filter(|t| t.status == crate::state::InputDeliveryStatus::Undelivered)
        .map(|t| t.code.clone())
        .collect::<std::collections::BTreeSet<_>>()
    {
        let hits: Vec<u64> = input_trace
            .iter()
            .filter(|t| {
                t.status == crate::state::InputDeliveryStatus::Undelivered && t.code == code
            })
            .map(|t| t.frame)
            .collect();
        out.push(crate::state::ViolationEntry {
            rule: Rule::InputUndelivered.into(),
            target: code.clone(),
            first_frame: *hits.first().unwrap_or(&0),
            last_frame: *hits.last().unwrap_or(&0),
            count: hits.len() as u64,
            detail: format!(
                "{} press(es) of '{}' injected but never registered on \
                 ButtonInput (no just_pressed/pressed the frame after; \
                 kind/key per-frame in input_trace). Classic causes: a \
                 missing or doubled InputPlugin, or game code clearing \
                 the channel",
                hits.len(),
                code
            ),
            last_detail: format!("{} undelivered press(es) of '{}'", hits.len(), code),
            meta: None,
            issue: None,
        });
    }
    out
}

/// The run-level vacuity guards: a run that never had a `Transform` or
/// UI entity to check gets `vacuous_run` (unless something else already
/// gates or it crashed), and every declared invariant `vacuous_invariant`.
fn vacuity_findings(
    snap: &mut Vec<crate::state::ViolationEntry>,
    entities_observable: bool,
    crash_detected: bool,
    scenario: &Scenario,
    last_frame: u64,
) {
    // Vacuity guard: if the whole run never had a Transform or UI entity the
    // oracles could check, a Pass proves nothing about the game (bot
    // inputs hitting a void are unobservable activity). Flag loudly.
    // Tracked DURING the run (any-frame observability), not post-hoc:
    // a game whose entities despawn before the end is NOT vacuous.
    // Only on a run with nothing else gating so far: a vacuous run is
    // the reason for a Fail, not one more finding on top of others.
    let gating_so_far = snap
        .iter()
        .any(|v| !is_informational(v.rule.as_str(), scenario.strict_warnings));
    if !crash_detected && !gating_so_far && !entities_observable {
        let remedy = if cfg!(feature = "takeover") {
            "spawn entities with a Transform or UiTransform so oracles have something to check"
        } else {
            "spawn entities with a Transform so oracles have something to check"
        };
        snap.push(crate::state::ViolationEntry {
            rule: Rule::VacuousRun.into(),
            target: "run".to_string(),
            first_frame: 0,
            last_frame,
            count: 1,
            detail: format!("no entities to observe — the run is vacuous; {remedy}"),
            last_detail: "no entities to observe — the run is vacuous".to_string(),
            meta: None,
            issue: None,
        });
    }

    // Per-invariant vacuity guard: an invariant that never had a single
    // entity to check proves nothing. Same any-frame criterion as
    // vacuous_run; reported per invariant name so the offender is named.
    if !entities_observable {
        for inv in &scenario.invariants {
            snap.push(crate::state::ViolationEntry {
                rule: Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' matched zero entities over the whole run; \
                     the check proves nothing until there is something to check",
                    inv.name
                ),
                last_detail: format!("invariant '{}' matched zero entities", inv.name),
                meta: None,
                issue: None,
            });
        }
    }
}

#[cfg(test)]
mod chaos_hold_tests {
    //! Unit tests for the multi-slot chaos hold model: slot capacity,
    //! last-holder-releases refcounting on same-key collisions, and
    //! release-order bookkeeping. These mirror the mouse hold-count
    //! tests at the integration level (`overlapping_mouse_holds_
    //! refcount_per_button`) at the unit level of the state machine.

    use super::*;

    #[test]
    fn press_fills_slots_up_to_capacity() {
        let mut st = ChaosHoldState::default();
        st.press(KeyCode::KeyW, 10);
        st.press(KeyCode::ArrowLeft, 20);
        assert_eq!(st.held.len(), CHAOS_HOLD_SLOTS);
        // Sorted by release frame: earliest expiry pops first.
        assert_eq!(st.held[0], (KeyCode::KeyW, 10));
        assert_eq!(st.held[1], (KeyCode::ArrowLeft, 20));
    }

    #[test]
    fn same_key_in_two_slots_last_holder_releases() {
        let mut st = ChaosHoldState::default();
        // Two slots hold the SAME key with different expiries.
        st.press(KeyCode::KeyW, 10);
        st.press(KeyCode::KeyW, 20);
        // EARLY expiry: the other slot still holds W, so no Released
        // message may fire.
        st.held.remove(0);
        assert!(
            !st.release(KeyCode::KeyW),
            "early release must be swallowed"
        );
        // LATE expiry: last holder lets go, Released fires.
        st.held.remove(0);
        assert!(st.release(KeyCode::KeyW), "last holder must release");
        assert!(st.held.is_empty());
    }

    #[test]
    fn distinct_keys_release_independently() {
        let mut st = ChaosHoldState::default();
        st.press(KeyCode::KeyW, 10);
        st.press(KeyCode::KeyA, 10);
        st.held.remove(0); // W expires
        assert!(st.release(KeyCode::KeyW), "distinct keys never refcount");
        assert_eq!(st.held.len(), 1, "A's hold must survive W's release");
        st.held.remove(0); // A expires
        assert!(st.release(KeyCode::KeyA));
        assert!(st.held.is_empty());
    }

    #[test]
    fn held_stays_sorted_by_release_frame() {
        let mut st = ChaosHoldState::default();
        // Insert out of order; expiry must still pop earliest-first.
        st.press(KeyCode::KeyW, 30);
        st.press(KeyCode::KeyA, 10);
        assert_eq!(st.held.first().unwrap().1, 10);
        // Slot freed, press again later than both remaining expiries:
        st.held.remove(0);
        st.press(KeyCode::KeyS, 40);
        assert_eq!(st.held[0].1, 30);
        assert_eq!(st.held[1].1, 40);
    }
}

/// Runtime backstop proof for the `passive` promise: the scenario
/// validator rejects any scripted input declared alongside
/// `"passive": true` (negative_validation.rs pins that), so these
/// scenarios never reach a real run — but the scripted systems run
/// against the RAW scenario resource, and the promise "a passive
/// bot emits NO inputs" must hold even if a future validation gap
/// lets one through. Each test drives the system directly with the
/// invalid-by-validation scenario and asserts total silence: no key
/// events, no cursor movement, no click presses, and — the subtle
/// half — no hold bookkeeping that a later frame could turn into a
/// `Released` tail.
#[cfg(test)]
mod passive_backstop_tests {
    use super::*;
    use crate::scenario::Scenario;

    /// The invalid-by-validation shape: `passive: true` WITH scripted
    /// inputs — the exact object the loader would reject. Building it
    /// by deserializing and then re-asserting the flag sidesteps the
    /// loader's gate, which is the point: the backstops must hold for
    /// ANY scenario value, not only validated ones.
    fn passive_with_scripted() -> Scenario {
        let mut s: Scenario = serde_json::from_str(
            r#"{"bot":{"type":"synthetic_keyboard","passive":true,
            "key_presses":[{"frame":0,"key":"KeyW"}],
            "mouse_clicks":[{"frame":0,"x":10.0,"y":10.0,"button":"Left"}],
            "mouse_motion":[{"frame":0,"dx":5.0,"dy":5.0}]}}"#,
        )
        .unwrap();
        s.bot.as_mut().unwrap().passive = true;
        s
    }

    fn app_with_bots() -> App {
        // Bare App (house pattern: no plugins — the systems under
        // test only need their resources, and every system param
        // resolves with an empty world plus the inserts below).
        let mut app = App::new();
        // Message flows the writer params declare (a bare App has
        // none): initialize them so the systems' params validate.
        app.add_message::<KeyboardInput>();
        app.add_message::<bevy_input::keyboard::KeyboardFocusLost>();
        app.add_message::<bevy_input::mouse::MouseButtonInput>();
        app.add_message::<bevy_input::mouse::MouseMotion>();
        app.add_message::<bevy_input::mouse::MouseWheel>();
        app.add_message::<bevy_window::WindowEvent>();
        app.init_resource::<KeyboardModifierState>();
        app.insert_resource(RunState::default());
        // Delivery ledger (B1 trace): the writer params require it
        // even on the passive path.
        app.insert_resource(InputDeliveryLedger::default());
        // RunViolations: pre-existing omission (the clicks backstop
        // panicked on the missing resource even before the delivery
        // trace) — seeded so the rig exercises the early-return path
        // rather than aborting the system.
        app.insert_resource(RunViolations::default());
        app.insert_resource(ScenarioResource(std::sync::Arc::new(
            passive_with_scripted(),
        )));
        app.init_resource::<ScheduledHoldState>();
        app.init_resource::<MouseHoldState>();
        app.init_resource::<CursorInputResource>();
        app
    }

    #[test]
    fn passive_backstop_blocks_synth_keys() {
        let mut app = app_with_bots();
        app.add_systems(Update, synthetic_keyboard_bot_system);
        app.update();
        // No hold bookkeeping: an unguarded frame-0 KeyW press would
        // land in `held` for its hold_frames duration. The state is a
        // per-bot fleet (outer = one slot per effective bot); BOTH
        // levels must be empty of holds.
        assert!(
            app.world()
                .resource::<ScheduledHoldState>()
                .held
                .iter()
                .all(|queue| queue.is_empty()),
            "passive backstop: no scheduled hold may linger"
        );
        // And no input was counted: the press arm increments
        // input_count, so zero means the loop never fired.
        assert_eq!(
            app.world().resource::<RunState>().metrics.input_count,
            0,
            "passive backstop: no scripted key may count as an input"
        );
    }

    #[test]
    fn passive_backstop_blocks_scripted_clicks() {
        let mut app = app_with_bots();
        app.add_systems(Update, scripted_mouse_system);
        app.update();
        // No cursor teleport: position stays None (parking never ran).
        assert!(
            app.world()
                .resource::<CursorInputResource>()
                .position()
                .is_none(),
            "passive backstop: cursor must stay parked (position None)"
        );
        // No hold bookkeeping: a pressed-but-never-released pair
        // would leak a Released tail on a later frame.
        assert!(
            app.world().resource::<MouseHoldState>().counts.is_empty(),
            "passive backstop: no scripted hold may start"
        );
        assert!(
            app.world()
                .resource::<MouseHoldState>()
                .scripted_pending
                .is_empty(),
            "passive backstop: no scripted release may be pending"
        );
    }

    #[test]
    fn passive_backstop_blocks_scripted_motion() {
        let mut app = app_with_bots();
        app.add_systems(Update, scripted_motion_system);
        app.update();
        assert!(
            app.world()
                .resource::<CursorInputResource>()
                .position()
                .is_none(),
            "passive backstop: no scripted motion may move the cursor"
        );
    }
}
