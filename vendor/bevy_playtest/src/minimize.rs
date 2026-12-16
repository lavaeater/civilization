//! ddmin failure minimizer: shrink a failing run's recorded input
//! stream to the minimal subsequence that still reproduces the SAME
//! failure, and emit it as a ready-to-save regression scenario in
//! the synthetic_keyboard bot format.
//!
//! Adapted to this harness's typed recording substrate: where a
//! string action-log parser must re-derive intent from text, our
//! reports already carry typed [`Choice`] draws — key draws resolve
//! to canonical key names in `label` — so the encoder maps straight
//! to the existing synthetic_keyboard `key_presses` channel; no new
//! bot type is needed.
//!
//! Honesty is the design center:
//! - the FULL input stream must reproduce the failure signature
//!   before any shrinking, else [`MinimizeError::NotReproducible`]
//!   (the failure depends on something outside the recorded
//!   stream: wall clock, process-global state, unseeded RNG) —
//!   never a bogus "minimal" sequence;
//! - a scenario error during probing propagates as
//!   [`MinimizeError::Scenario`], distinct from a clean pass (a
//!   broken candidate tells us nothing about the signature);
//! - exhausting the replay budget returns the best-so-far
//!   minimization together with the number of replays actually
//!   run, never a claim of minimality it didn't achieve;
//! - mouse draws cannot be replayed from the report (resolved
//!   cursor positions index draw-time lists the report does not
//!   contain) and are counted in
//!   [`MinimizeOutcome::dropped_inputs`] — a mouse-dependent
//!   failure therefore surfaces as `NotReproducible` with the drop
//!   disclosed, not a wrong-looking green shrink.
//!
//! The probe loop rebuilds the `App` per replay (the caller supplies
//! the builder), so `run_scenario`'s exclusivity holds naturally and
//! minimization is sequential by design.

// Ported reference: Zeller's ddmin (Zeller & Hildebrandt, 2002).
// Budget discipline matters because a hostile/flaky
// reproduce predicate (alternating booleans) drives worst-case
// O(n²) replays, so every probe call decrements the budget and
// exhaustion freezes the current best.

// Narrow-crate import discipline (the in-process tier deliberately
// avoids the umbrella `bevy` dep — see driver.rs): the minimizer
// rebuilds bare `App`s, never game plugins, so `bevy_app` suffices
// and `--no-default-features --features in-process` stays clean.
use bevy_app::App;

use crate::choice::{Choice, ChoiceKind};
use crate::driver::run_scenario;
use crate::enums::PlaytestStatus;
use crate::scenario::{KeyPressInput, Scenario, ScenarioError};
use crate::state::PlaytestReport;

/// Default replay budget: a generous ceiling for
/// typical logs. Probe cost is dominated by `App` construction plus
/// the scenario duration, so interactive users should pass tighter
/// budgets via [`minimize_failure_with_budget`].
pub const DEFAULT_MAX_REPLAYS: usize = 10_000;

// ---------------------------------------------------------------------------
// Failure signature
// ---------------------------------------------------------------------------

/// What "still failing" means during shrinking. Matching the
/// ORIGINAL failure (not just any failure) prevents slippage to a
/// different bug.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum FailureSignature {
    /// The run crashed.
    Crash,
    /// A violation with this rule is present. `target`: `Some` when
    /// the original finding named a target; `None` is a wildcard
    /// (any target for that rule) — an empty target string in the
    /// original report becomes the wildcard, because shrinking
    /// legitimately shifts WHICH entity first trips a rule.
    Violation {
        rule: String,
        target: Option<String>,
    },
}

impl FailureSignature {
    /// The primary failure of a report: `Crash` if it crashed, else
    /// the earliest violation (`violations` is sorted by
    /// `first_frame`).
    pub fn of(report: &PlaytestReport) -> Option<Self> {
        if report.status == PlaytestStatus::Crash {
            return Some(Self::Crash);
        }
        report.violations.first().map(|v| Self::Violation {
            rule: v.rule.name().to_string(),
            target: if v.target.is_empty() {
                None
            } else {
                Some(v.target.clone())
            },
        })
    }

    /// Does this report exhibit the same failure?
    pub fn matches(&self, report: &PlaytestReport) -> bool {
        match self {
            Self::Crash => report.status == PlaytestStatus::Crash,
            Self::Violation { rule, target } => report.violations.iter().any(|v| {
                v.rule == *rule
                    && match target {
                        Some(t) => v.target == *t,
                        None => true,
                    }
            }),
        }
    }
}

// ---------------------------------------------------------------------------
// ddmin core (pure: no harness coupling)
// ---------------------------------------------------------------------------

/// Minimize an input sequence that reproduces a failure.
/// `reproduce` receives candidate subsequences. Returns the
/// smallest found subsequence (per ddmin granularity refinement plus
/// a final 1-minimality pass) that still reproduces.
pub fn ddmin_minimize<T: Clone>(actions: &[T], reproduce: impl FnMut(&[T]) -> bool) -> Vec<T> {
    ddmin_minimize_with_budget(actions, reproduce, DEFAULT_MAX_REPLAYS)
}

/// Budgeted ddmin: at most `max_replays` calls to `reproduce`.
/// Exhausting the budget returns the best-so-far minimization — the
/// honest answer when a hostile predicate would otherwise drive
/// worst-case O(n²) replays.
pub fn ddmin_minimize_with_budget<T: Clone>(
    actions: &[T],
    mut reproduce: impl FnMut(&[T]) -> bool,
    max_replays: usize,
) -> Vec<T> {
    let mut budget = max_replays;
    let mut call = |c: &[T]| -> bool {
        if budget == 0 {
            // Budget exhausted: treat as non-reproducing, freezing
            // the best-so-far. (Whether the frozen result claims
            // minimality is the CALLER's disclosure job — see
            // MinimizeOutcome.replays_run.)
            return false;
        }
        budget -= 1;
        reproduce(c)
    };

    let mut cur: Vec<T> = actions.to_vec();
    if cur.is_empty() || !call(&cur) {
        return cur; // empty, or not reproducible at full length
    }
    let mut n = 2usize;
    while cur.len() > 1 {
        let chunk = (cur.len() as f64 / n as f64).ceil() as usize;
        let mut removed = false;
        let mut i = 0;
        while i < cur.len() {
            let end = (i + chunk).min(cur.len());
            let candidate: Vec<T> = cur
                .iter()
                .enumerate()
                .filter(|(j, _)| *j < i || *j >= end)
                .map(|(_, a)| a.clone())
                .collect();
            if call(&candidate) {
                cur = candidate;
                removed = true;
                // Removal worked: restart chunking from the shorter
                // sequence with finer granularity.
                break;
            }
            i += chunk;
        }
        if removed {
            n = (n - 1).max(2);
        } else {
            if n >= cur.len() {
                break; // 1-progress: fall to the single-pass below
            }
            n = (n * 2).min(cur.len());
        }
    }
    // Final 1-minimality pass: try removing each single remaining
    // input. ddmin's granularity loop already terminates here, but
    // the pass guarantees minimality wrt single removals.
    loop {
        let mut single_removed = false;
        for i in 0..cur.len() {
            let candidate: Vec<T> = cur
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, a)| a.clone())
                .collect();
            if call(&candidate) {
                cur = candidate;
                single_removed = true;
                break;
            }
        }
        if !single_removed {
            break;
        }
    }
    cur
}

// ---------------------------------------------------------------------------
// Recorded-input encoder (typed choices -> scripted key presses)
// ---------------------------------------------------------------------------

/// Encoded replay inputs: scripted key presses with the hold the
/// original run DELIVERED.
#[derive(Clone, Debug)]
pub struct ReplayInputs {
    /// Key presses in frame order, the replay scenario's
    /// `key_presses` payload.
    pub key_presses: Vec<KeyPressInput>,
    /// Draws that could not be replayed: mouse positions/buttons
    /// (their values index draw-time coordinate lists the report
    /// does not contain; mouse draws carry no label) and stray
    /// hold draws / unlabeled draws. Disclosed so a
    /// mouse-dependent failure surfaces as `NotReproducible` with
    /// the drop visible, never a silently wrong green shrink.
    pub dropped_mouse: usize,
}

/// Chaos hold delivery floor: every delivered hold is at least 2
/// frames so `ButtonInput` sees a full `Pressed` frame (the
/// driver's `CHAOS_HOLD_MIN_FRAMES` contract — holds below 2 can
/// cancel same-frame press+release and vanish from the game's
/// view). An absent hold draw encodes AT the floor, never the
/// serde default of 1: chaos never delivered below 2.
const HOLD_FLOOR: u64 = 2;

/// Whether `key` was a probe in the exploring run: in the
/// explorer's built-in prior, not declared, not already
/// productive (`keys_found` = prior keys that led to novelty).
fn is_probe(key: &str, declared: &std::collections::BTreeSet<&str>, keys_found: &[String]) -> bool {
    // The explorer's prior is `PRIOR_CANDIDATE_KEYS` minus
    // Escape/Tab (explorer.rs prior_keys) — but probe KEY DRAWS
    // only ever come from the offer pool, which is that same
    // prior, so membership in the candidate list is the prior
    // test. Case-insensitive like the surface normalization.
    let in_prior = crate::explorer::PRIOR_CANDIDATE_KEYS
        .iter()
        .any(|p| p.eq_ignore_ascii_case(key));
    let productive = keys_found.iter().any(|k| k == key);
    in_prior && !declared.contains(key) && !productive
}

// ---------------------------------------------------------------------------
// Regression scenario reconstruction
// ---------------------------------------------------------------------------
/// Build a synthetic_keyboard replay scenario from encoded inputs,
/// preserving the original scenario's behavior-bearing fields.
/// Cloning wholesale (then swapping only the bot's actuation fields)
/// is deliberate: field-listing risks dropping a future
/// behavior-bearing addition.
pub fn replay_scenario(scenario: &Scenario, inputs: &[KeyPressInput], duration_s: f32) -> Scenario {
    let mut regression = scenario.clone();
    regression.duration_s = duration_s;
    // R2 (memo §6): single-bot regression reconstruction — the
    // input-minimizer operates on ONE stream of labeled inputs,
    // so the regression replay is the SINGULAR-bot form. A
    // multi-bot scenario reaching here means a caller bypassed
    // the `MultiBotNotSupported` rejection upstream; fail loudly
    // rather than reconstructing a silent single-bot forgery of
    // a co-op script (the ddmin surface REJECTS multi-bot with
    // its own error arm before ever calling here).
    let bot = regression
        .bot
        .as_mut()
        .expect("replay_scenario: multi-bot scenarios were rejected before reaching here (MinimizeError::MultiBotNotSupported)");
    bot.bot_type = crate::enums::BotType::SyntheticKeyboard;
    bot.key_presses = inputs.to_vec();
    bot.mouse_clicks = Vec::new();
    bot.mouse_motion = Vec::new();
    bot.mouse_scrolls = Vec::new();
    bot.gamepad_connects = Vec::new();
    bot.gamepad_buttons = Vec::new();
    bot.gamepad_axes = Vec::new();
    bot.raw_surface = None;
    bot.explore = false;
    // Empty candidate: the zero-press minimum. Validation forbids an
    // empty scripted bot WITHOUT the passive opt-in (accidental-typo
    // guard), but an intentionally input-free regression is exactly
    // what "passive" MEANS — the observe-only contract. Marking it
    // keeps ddmin's empty-candidate probe VALID (a scenario error
    // there would abort a legitimate shrink: the input-INdependent
    // failure, whose true minimum is empty) and makes the
    // zero-press regression scenario honest: emits no inputs,
    // reports a first-frame violation.
    bot.passive = inputs.is_empty();
    regression
}

// ---------------------------------------------------------------------------
// Minimize orchestration
// ---------------------------------------------------------------------------

/// Errors from failure minimization.
#[derive(Debug)]
pub enum MinimizeError {
    /// The recording contains no replayable inputs (all mouse
    /// draws, or unlabeled key draws).
    NoReplayableInputs,
    /// `max_replays` was zero: even the honor check cannot run.
    /// Loud rather than returning an unverifiable "outcome".
    BudgetExhaustedBeforeHonorCheck,
    /// Replaying the full input stream does not reproduce the
    /// signature. The failure depends on something outside the
    /// recorded stream (wall clock, process-global state, unseeded
    /// RNG, or dropped mouse inputs).
    NotReproducible { signature: FailureSignature },
    /// The replay scenario itself failed to RUN (load/validation/
    /// setup). Distinct from a clean pass: a broken candidate tells
    /// us nothing about the signature.
    Scenario(ScenarioError),
    /// The scenario being minimized is MULTI-BOT (a `bots` fleet).
    /// v1 minimization operates on ONE labeled input stream; a
    /// co-op script (per-bot streams, possible same-key overlaps
    /// that make labels ambiguous) cannot be honestly collapsed
    /// to a single-bot replay. LOUD by design (R2, memo §6):
    /// never silently collapse a fleet into `bot` — the author
    /// must restate the minimized failure as a single-bot scenario.
    MultiBotNotSupported,
    /// An issue-DB env var (`BEVY_PLAYTEST_ISSUES_FILE` /
    /// `BEVY_PLAYTEST_UPDATE_ISSUES`) is active in this process.
    /// Minimize probes reproduce candidate scenarios and read their
    /// verdicts; under the gate a KNOWN finding's probe run would
    /// report Pass and the shrink predicate could be softened by
    /// author data instead of the failure itself. Today's signature
    /// arms are presence-based (safe by construction); this refusal
    /// exists so a FUTURE arm reading `status` cannot inherit the
    /// blind spot. Loud: the author unsets the vars and retries.
    IssuesGateActive,
}

impl std::fmt::Display for MinimizeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoReplayableInputs => {
                write!(f, "no replayable inputs in the recording")
            }
            Self::NotReproducible { .. } => write!(
                f,
                "the full input stream does not reproduce the failure — \
                 it depends on something outside the recording (wall \
                 clock, unseeded RNG, process-global state, or dropped \
                 mouse inputs)"
            ),
            Self::Scenario(e) => write!(f, "{e}"),
            Self::MultiBotNotSupported => write!(
                f,
                "multi-bot scenarios ('bots' fleets) are not minimizable in v1 — \
                 restate the minimized failure as a single-bot scenario"
            ),
            Self::IssuesGateActive => write!(
                f,
                "the issue-DB gate is active in this process \
                 (BEVY_PLAYTEST_ISSUES_FILE / BEVY_PLAYTEST_UPDATE_ISSUES); unset it — \
                 minimize probes must judge candidates on the failure alone, not on \
                 author-adjudicated issue data"
            ),
            Self::BudgetExhaustedBeforeHonorCheck => {
                write!(f, "max_replays is zero: even the honor check cannot run")
            }
        }
    }
}
impl std::error::Error for MinimizeError {}

/// Outcome of a failure-minimization session.
#[derive(Debug, Clone)]
pub struct MinimizeOutcome {
    /// The signature every probe was held to.
    pub signature: FailureSignature,
    /// Minimal subsequence of scripted key presses still
    /// reproducing the failure. May legitimately be EMPTY: the
    /// failure reproduces with no player input at all.
    pub minimal_inputs: Vec<KeyPressInput>,
    /// Ready-to-save regression scenario replaying the minimal
    /// input stream at the trimmed (or original) duration.
    pub regression_scenario: Scenario,
    /// Replay runs the minimization performed (budget honesty).
    pub replays_run: usize,
    /// Mouse draws the encoder dropped (cursor positions index
    /// draw-time lists the report does not contain). If the
    /// failure depended on one of them, the result surfaced as
    /// `NotReproducible` rather than a wrong-looking shrink.
    pub dropped_inputs: usize,
}

/// First frame at which the signature's failure occurs.
fn first_failure_frame(report: &PlaytestReport, sig: &FailureSignature) -> u64 {
    match sig {
        FailureSignature::Crash => report.frame_count,
        FailureSignature::Violation { rule, target } => report
            .violations
            .iter()
            .find(|v| {
                v.rule == *rule
                    && match target {
                        Some(t) => v.target == *t,
                        None => true,
                    }
            })
            .map(|v| v.first_frame)
            .unwrap_or(0),
    }
}

/// Shrink a failure found by a prior run, default budget.
pub fn minimize_failure(
    app_builder: impl Fn() -> App,
    scenario: &Scenario,
    report: &PlaytestReport,
    signature: Option<FailureSignature>,
) -> Result<MinimizeOutcome, MinimizeError> {
    minimize_failure_with_budget(
        app_builder,
        scenario,
        report,
        signature,
        DEFAULT_MAX_REPLAYS,
    )
}

/// Shrink a failure found by a prior run, explicit replay budget.
///
/// 1. Honor check: the FULL input stream must reproduce the
///    signature, else `Err(NotReproducible)` — never a bogus
///    "minimal" log.
/// 2. ddmin over the encoded key presses at the original duration.
///    A scenario error during probing aborts the whole
///    minimization (latched and propagated as
///    `MinimizeError::Scenario`).
/// 3. Duration trim: failure frame + 1s margin, if it still
///    reproduces; else the original duration (honest fallback).
pub fn minimize_failure_with_budget(
    app_builder: impl Fn() -> App,
    scenario: &Scenario,
    report: &PlaytestReport,
    signature: Option<FailureSignature>,
    max_replays: usize,
) -> Result<MinimizeOutcome, MinimizeError> {
    // R2 (memo §6): multi-bot scenarios are REJECTED loudly — the
    // input-minimizer operates on ONE stream of labeled inputs,
    // and a fleet's per-bot streams (with possible same-key
    // overlaps) cannot be honestly collapsed into a single-bot
    // replay. This is the gate; everything below assumes `bot`.
    if scenario.is_multi_bot() {
        return Err(MinimizeError::MultiBotNotSupported);
    }
    // Issue DB (issue-db memo): minimize probes are VERDICT-SENSITIVE
    // only through the failure signature, which matches on violation
    // PRESENCE (never suppressed by the gate) or Crash (never
    // softened) — so probes are safe by construction. Belt and
    // braces: a caller that exported the issues env vars into this
    // process would give KNOWN findings a softer probe verdict at
    // `sig.matches`... except no signature arm consults `status`.
    // Still refuse to run under the vars: a FUTURE signature arm
    // that reads `status` must not inherit this blind spot, and a
    // crash-probe that mints nothing keeps this cheap. The refusal
    // is loud, not silent (MinimizeError::IssuesGateActive).
    if std::env::var_os(crate::issues::ENV_ISSUES_FILE).is_some()
        || std::env::var_os(crate::issues::ENV_UPDATE_ISSUES).is_some()
    {
        return Err(MinimizeError::IssuesGateActive);
    }
    let sig = signature.or_else(|| FailureSignature::of(report)).ok_or(
        MinimizeError::NotReproducible {
            signature: FailureSignature::Crash,
        },
    )?;

    // Explorer context, when the run explored: probe status is
    // reconstructible from the summary's keys_found (prior keys
    // that led to novelty = productive).
    let explored = report.exploration.is_some();
    let keys_found: Vec<String> = report
        .exploration
        .as_ref()
        .map(|e| e.keys_found.clone())
        .unwrap_or_default();

    let encoded = encode_with_probes(choices_of(report), scenario, explored, &keys_found);
    if encoded.key_presses.is_empty() {
        return Err(MinimizeError::NoReplayableInputs);
    }

    let replays = std::cell::Cell::new(0usize);
    // Remaining replay allowance: shared by the honor check, the
    // ddmin loop, AND the duration-trim probe, so `replays_run`
    // bounds EVERY replay the minimizer performs. Charging them
    // from one pool means `max_replays` bounds the whole call,
    // not a per-phase quota. An exhausted budget treats a probe as
    // non-reproducing (keeps best-so-far; never inflates the
    // minimal set) and the trim falls back to the original
    // duration, which the honor check already proved reproduces.
    let budget = std::cell::Cell::new(max_replays);
    // Ok(true) = reproduced, Ok(false) = clean run, Err = the replay
    // scenario itself failed to RUN (load/validation/setup) — a
    // harness/setup fault, not evidence about reproducibility.
    let reproduce = |cand: &[KeyPressInput], dur: f32| -> Result<bool, ScenarioError> {
        if budget.get() == 0 {
            return Ok(false);
        }
        budget.set(budget.get() - 1);
        replays.set(replays.get() + 1);
        let mut app = app_builder();
        let rs = replay_scenario(scenario, cand, dur);
        match run_scenario(&mut app, &rs) {
            Ok(r) => Ok(sig.matches(&r)),
            Err(e) => Err(e),
        }
    };

    // 1. Honor check on the FULL stream. Budget == 0 up front is
    // rejected loudly: with no replays allowed the minimizer can
    // prove NOTHING (not even reproduction), and returning an
    // empty "outcome" would be a lie.
    if max_replays == 0 {
        return Err(MinimizeError::BudgetExhaustedBeforeHonorCheck);
    }
    match reproduce(&encoded.key_presses, scenario.duration_s) {
        Ok(true) => {}
        Ok(false) => return Err(MinimizeError::NotReproducible { signature: sig }),
        Err(e) => return Err(MinimizeError::Scenario(e)),
    }

    // 2. ddmin over the encoded presses.
    let minimal = {
        let mut probe_err: Option<ScenarioError> = None;
        let minimal = ddmin_minimize_with_budget(
            &encoded.key_presses,
            |c| match reproduce(c, scenario.duration_s) {
                Ok(m) => m,
                Err(e) => {
                    if probe_err.is_none() {
                        probe_err = Some(e);
                    }
                    false
                }
            },
            // The honor check already consumed one replay: ddmin
            // gets what REMAINS of the shared budget, so its own
            // cutoff agrees with `replays_run`.
            budget.get(),
        );
        if let Some(e) = probe_err {
            return Err(MinimizeError::Scenario(e));
        }
        minimal
    };

    // 3. Duration trim: failure frame + 1s margin, honest fallback.
    let fail_frame = first_failure_frame(report, &sig);
    let trimmed = ((fail_frame as f32 / scenario.tps as f32) + 1.0).min(scenario.duration_s);
    let duration = match reproduce(&minimal, trimmed) {
        Ok(true) => trimmed,
        Ok(false) => scenario.duration_s,
        Err(e) => return Err(MinimizeError::Scenario(e)),
    };

    Ok(MinimizeOutcome {
        signature: sig,
        minimal_inputs: minimal.clone(),
        regression_scenario: replay_scenario(scenario, &minimal, duration),
        replays_run: replays.get(),
        dropped_inputs: encoded.dropped_mouse,
    })
}

// The report exposes `choices`; adapter so the encoder signature
// stays testable on plain slices.
fn choices_of(report: &PlaytestReport) -> &[Choice] {
    &report.choices
}

/// Encoder with explicit productive-prior context (the summary's
/// `keys_found`): probe = in built-in prior, not declared, not
/// productive.
fn encode_with_probes(
    choices: &[Choice],
    scenario: &Scenario,
    explored: bool,
    keys_found: &[String],
) -> ReplayInputs {
    // Declared keys, NORMALIZED through the explorer's own alias
    // pass (explorer.rs key_pool: canonicalize with raw fallback):
    // a surface may spell keys by alias ("w", "space", "esc"), and
    // the runtime probe test (Explorer::is_probe_key) consults the
    // NORMALIZED set. A raw-spelling set here would misclassify
    // alias-declared keys as probes and pin their holds at the
    // floor where the run delivered floor+draw — understated
    // holds can flip a reproducer clean and surface as spurious
    // NotReproducible (review round-1 G2).
    let owned: Vec<String> = scenario
        .single_bot()
        .raw_surface
        .as_ref()
        .map(|s| {
            s.keys
                .iter()
                .map(|k| {
                    crate::scenario::normalize_key_name(k)
                        .map(str::to_string)
                        .unwrap_or_else(|| k.to_string())
                })
                .collect()
        })
        .unwrap_or_default();
    let declared: std::collections::BTreeSet<&str> = owned.iter().map(|k| k.as_str()).collect();

    let mut key_presses = Vec::new();
    let mut dropped_mouse = 0usize;
    let mut iter = choices.iter().peekable();
    while let Some(c) = iter.next() {
        match c.kind {
            ChoiceKind::Key => {
                let Some(label) = c.label.as_deref() else {
                    dropped_mouse += 1;
                    continue;
                };
                let hold = match iter.peek().copied() {
                    Some(next)
                        if next.kind == ChoiceKind::KeyHoldFrames && next.frame == c.frame =>
                    {
                        let paired = iter.next().expect("peeked");
                        // Probe tap: the drawn value is discarded;
                        // delivery pinned to the floor.
                        if explored && is_probe(label, &declared, keys_found) {
                            HOLD_FLOOR
                        } else {
                            // Delivered hold = FLOOR + the recorded
                            // draw (chaos draws record the value
                            // REDUCED by the floor — driver adds it
                            // back on delivery).
                            HOLD_FLOOR + paired.value
                        }
                    }
                    _ => HOLD_FLOOR,
                };
                key_presses.push(KeyPressInput {
                    frame: c.frame,
                    key: label.to_string(),
                    hold_frames: hold,
                });
            }
            ChoiceKind::KeyCombo => {
                let Some(label) = c.label.as_deref() else {
                    dropped_mouse += 1;
                    continue;
                };
                let Some((modifier, key)) = label.split_once('+') else {
                    dropped_mouse += 1;
                    continue;
                };
                // Consume the combo's trailing KeyHoldFrames draw if
                // present: the driver draws it then DISCARDS the
                // value (combos pin the floor on delivery —
                // driver.rs), so it is a bookkeeping artifact of the
                // recording, not an input we failed to replay.
                // Counting it "dropped" inflated the disclosure
                // (review round-1 NG-1).
                if matches!(
                    iter.peek(),
                    Some(next) if next.kind == ChoiceKind::KeyHoldFrames && next.frame == c.frame
                ) {
                    iter.next();
                }
                key_presses.push(KeyPressInput {
                    frame: c.frame,
                    key: modifier.to_string(),
                    hold_frames: HOLD_FLOOR,
                });
                key_presses.push(KeyPressInput {
                    frame: c.frame,
                    key: key.to_string(),
                    hold_frames: HOLD_FLOOR,
                });
            }
            ChoiceKind::MousePosition | ChoiceKind::MouseButton => {
                dropped_mouse += 1;
            }
            // A bare KeyHoldFrames with no preceding key/combo draw
            // reached here only by iteration order anomaly (regular
            // and combo arms consume their pairs); count it honestly
            // rather than silently skipping.
            ChoiceKind::KeyHoldFrames => {
                dropped_mouse += 1;
            }
        }
    }
    ReplayInputs {
        key_presses,
        dropped_mouse,
    }
}

// ---------------------------------------------------------------------------
// Unit tests (pure core; the harness-shaped battery lives in
// tests/it/minimize.rs)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests_ml5 {
    use super::*;

    /// ml5: budget exhausts and returns the best-so-far
    /// minimization instead of driving worst-case O(n²) probes on
    /// an adversarial predicate.
    #[test]
    fn ddmin_budget_stops_adversarial_loop() {
        // Reproduces ONLY at full length: the honor check passes,
        // then every ddmin probe (always a strict subset) fails —
        // hundreds of calls across the halving schedule on 500
        // actions. The budget must cap it EXACTLY (each probe
        // consumes one unit; a decrement-less budget mutates the
        // count upward and this equality is the flip) and return
        // the best-so-far (the full sequence: nothing ever
        // reproduced).
        let actions: Vec<u32> = (0..500).collect();
        let calls = std::cell::RefCell::new(0usize);
        let result = ddmin_minimize_with_budget(
            &actions,
            |c| {
                *calls.borrow_mut() += 1;
                c.len() == 500
            },
            50,
        );
        assert_eq!(
            *calls.borrow(),
            50,
            "only-the-full-set predicate drives the FULL ddmin schedule; \
             only the budget stops it, so the cap must be hit exactly"
        );
        assert_eq!(result.len(), 500, "best-so-far (nothing removed) returned");
    }

    /// A budget high enough behaves like the unbudgeted variant.
    #[test]
    fn ddmin_budget_large_behaves_same() {
        let actions = vec![1u32, 2, 3, 4, 5];
        let a = ddmin_minimize(&actions, |c| c.contains(&5) && c.len() >= 2);
        let b = ddmin_minimize_with_budget(&actions, |c| c.contains(&5) && c.len() >= 2, 10_000);
        assert_eq!(a, b);
    }

    /// An unreachable predicate returns the input unchanged
    /// (not-reproducible passthrough for the pure core).
    #[test]
    fn ddmin_unreachable_passthrough() {
        let actions = vec![7u32, 8, 9];
        let out = ddmin_minimize(&actions, |_| false);
        assert_eq!(out, actions);
    }
}
