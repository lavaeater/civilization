use super::*;

// ---------------------------------------------------------------------------
// The L4 temporal operators: growing_since / response / stays /
// declared_reset — resource-leaf episode rules on the
// stagnant_resource recorder doctrine (O5, judgement layer).
//
// All four watch a NUMERIC LEAF on a reflected resource and judge
// TEMPORAL OBLIGATIONS against a driver clock (the frame clock in
// seconds by default, a declared resource leaf otherwise — the
// forbidden_region grammar). The window soaks in the DRIVER'S OWN
// UNITS, the harness never converts through `tps`; non-advancing
// drivers freeze windows, retreating drivers reset them, and
// observation gaps (absent resource, non-finite sample, absent
// driver) break continuity so no obligation is judged across
// unknowable time.
//
// Verdict doctrine (locked memo spec, 2026-11-29):
// - growing_since: an episode opens when the leaf RISES above the
//   OBSERVED pre-growth resting baseline by more than `tolerance`
//   (optional, default 0) and closes on return to
//   baseline+tolerance; judged at close against `window_s` —
//   shorter closures are fly-by bobbles, discarded. A leaf that
//   never rises is CLEAN, never vacuous. An episode still open at
//   run end is judged on its accrued span (the never-draining
//   backlog fires).
// - response: arms when the leaf rises above `arm_above`; the
//   obligation is a fall by ≥ `drop` from the ARMED value within
//   `window_s` of driver advance. One finding per unfulfilled
//   arming, signature = worst shortfall (drop − largest achieved
//   fall). Never-armed is green (the fixture owns the
//   trigger-proof).
// - stays: the `check`/`value` predicate, once first true,
//   must KEEP holding for `window_s` of driver advance — one false
//   sample inside the window is one finding AT the escape frame,
//   signature = worst excursion from the boundary. Surviving the
//   full window fulfills and re-arms (keeps-holding renews). The
//   predicate never true across a whole run is vacuous (gating).
// - declared_reset: each increment of the numeric `signal_path`
//   leaf (same resource) opens a restore obligation — the watched
//   leaf must reach `restore_to` within `tolerance` inside
//   `window_s` of driver advance. One finding per unrestored
//   increment, signature = worst deviation. A signal that never
//   increments is vacuous (gating).
// ---------------------------------------------------------------------------

/// One frame's temporal-operator observation for one invariant
/// (the owned-data phase-split doctrine: no world borrow crosses
/// the read/write seam).
struct T4Outcome {
    /// The watched leaf's value (present when resource + path
    /// resolved this frame).
    watched: Option<f64>,
    /// The driver sample (frame-clock seconds, or the declared
    /// driver leaf). `None` = a gap this frame.
    driver: Option<f64>,
    /// declared_reset only: the signal leaf's value (present when
    /// the watched leaf resolved — the signal lives on the SAME
    /// resource).
    signal: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
}

/// Bookkeeping for the four L4 temporal operators (the
/// stagnant_resource doctrine: per-frame recorder ownership, one
/// state machine per invariant, full-series observability flags
/// for the vacuity audit).
#[derive(Resource, Default)]
pub struct TemporalBookkeeping {
    /// Invariant name → the resource AND watched leaf resolved in
    /// at least one observed frame (existence evidence; the
    /// audit's anti-vacuity input).
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`); the
    /// audit suppresses its vacuity entry so the game is not
    /// blamed twice.
    pub config_errored: std::collections::HashSet<String>,
    /// Invariant name → the once-per-error-class seen-set for
    /// `report_config_error_once` (this book owns recurrence
    /// folding the same way `WatchedResources::oracle_error_seen`
    /// does for the resource tier).
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → a prior frame was only partially observed
    /// (absent resource, non-finite sample, absent driver): the
    /// obligation clock cannot span it. A gap-resume frame re-seeds
    /// state instead of folding a cross-gap delta.
    pub gaps: std::collections::HashSet<String>,
    /// Invariant name → run-total positive driver advance (held
    /// evidence; also proves the run COULD elapse obligations —
    /// a run whose driver never advanced proves nothing temporal
    /// either way).
    pub driver_total_advance: std::collections::HashMap<String, f64>,
    /// Invariant name → run-total fully observed frames (held
    /// evidence).
    pub frames_matched: std::collections::HashMap<String, u64>,
    /// Invariant name → the worst run-total sample, with the
    /// frame FIRST seen at (the extrema doctrine): growing_since —
    /// the highest baseline-relative peak reached while elevated;
    /// response — the largest fall achieved while armed (the
    /// "how close to servicing" trace); stays — the worst
    /// excursion; declared_reset — the worst deviation from
    /// restore_to. Finding-grade samples ride the findings; this
    /// is the passing run's near-miss trace.
    pub worst_sample: std::collections::HashMap<String, (f64, u64)>,
    /// Invariant name → per-invariant state machine.
    pub machines: std::collections::HashMap<String, T4Machine>,
    /// Invariant name → vacuity-relevant fact flags, filled by
    /// the per-frame fold: `stays_established` — the predicate
    /// became true at least once; `reset_signal_incremented` —
    /// the signal leaf incremented at least once. The audit
    /// reads these (the machine's CURRENT phase is a poor
    /// discriminator: phases legitimately return to their seeds
    /// after closures).
    pub facts: std::collections::HashMap<String, T4Facts>,
}

/// Whole-run fact flags one temporal machine accumulates (the
/// vacuity audit's inputs — never resettable by episodes).
#[derive(Default, Clone, Copy)]
pub struct T4Facts {
    /// stays: the predicate was true in at least one observed
    /// frame (established at least once).
    pub stays_established: bool,
    /// declared_reset: the signal leaf incremented at least once.
    pub reset_signal_incremented: bool,
}

/// The per-invariant temporal state machine. `last` is the
/// previous fully-observed (watched, driver) sample — the seam
/// every driver-delta is attributed across.
pub struct T4Machine {
    /// growing_since only: the resting baseline episodes measure
    /// FROM (observed, refreshed on closure/gap; None until
    /// seeded).
    baseline: Option<f64>,
    /// The previous fully-observed (watched, driver) sample.
    last: Option<(f64, f64)>,
    /// The frame of the last fully-observed sample (the drain's
    /// honest report frame — the judgment moment at run end).
    last_frame: u64,
    /// declared_reset only: the signal leaf's last witnessed value
    /// (the seed increment detection diffs against — machine-
    /// level because BOTH phases need it, and a gap-resume or
    /// fulfillment refreshes it without disturbing the phase).
    last_signal: Option<f64>,
    /// The operator-specific phase.
    phase: T4Phase,
}

/// The operator phasing (one variant family per rule; a phase
/// never crosses rules — the fold matches on the pair).
pub enum T4Phase {
    /// growing_since: resting at/below baseline.
    GrowingResting,
    /// growing_since: elevated — episode open since
    /// `origin_driver`.
    GrowingEpisode { origin_driver: f64 },
    /// response: idle (re-arms on the next rise above arm_above).
    ResponseIdle,
    /// response: armed at `armed_value` since `origin_driver`;
    /// `best_fall` = the largest fall achieved from the armed
    /// value so far (the shortfall signature's input).
    ResponseArmed {
        armed_value: f64,
        origin_driver: f64,
        best_fall: f64,
    },
    /// stays: predicate never true yet.
    StaysUnestablished,
    /// stays: predicate established since `origin_driver` — must
    /// keep holding for window_s of driver advance.
    StaysEstablished { origin_driver: f64 },
    /// declared_reset: idle (the seed the signal diff runs
    /// against lives on the machine's `last_signal`).
    DeclaredResetIdle,
    /// declared_reset: obligation open since `origin_driver` (the
    /// signal incremented); `worst_deviation` = the largest |leaf
    /// − restore_to| observed since (the signature). Increment
    /// detection in this phase uses the machine's `last_signal`
    /// too — first-decree-wins-timer.
    DeclaredResetObligated {
        origin_driver: f64,
        worst_deviation: f64,
    },
}

/// Driver-loop recorder for the four L4 temporal operators (the
/// stagnant_resource recorder doctrine verbatim: read phase
/// resolves leaves against the registry, write phase folds into
/// the per-invariant machine).
pub fn record_temporal_operators(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| {
                    matches!(
                        i.rule,
                        InvariantRule::GrowingSince
                            | InvariantRule::Response
                            | InvariantRule::Stays
                            | InvariantRule::DeclaredReset
                    )
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<TemporalBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("L4 temporal operators");
                report_config_error_once(
                    &mut violations.0,
                    &mut book.oracle_error_seen,
                    &inv.name,
                    why,
                    frame,
                );
            }
        });
        return;
    };
    let registry = atr.0.read();
    let mut outcomes: Vec<T4Outcome> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push(eval_temporal(world, &registry, inv, frame, tps));
    }
    drop(registry);
    world.resource_scope(|world, mut book: Mut<TemporalBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in invariants.iter().zip(outcomes.iter()) {
            apply_t4_outcome(inv, outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Read-phase evaluation of one L4 invariant: resolve the watched
/// leaf, the driver sample, and (declared_reset) the signal leaf.
fn eval_temporal(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> T4Outcome {
    let err = |why: String| T4Outcome {
        watched: None,
        driver: None,
        signal: None,
        config_error: Some(why),
    };
    let Some(resource_name) = inv.resource.as_deref() else {
        return err("temporal operators require 'resource' (validated)".into());
    };
    let Some(watched_path) = inv.path.as_deref() else {
        return err("temporal operators require 'path' (validated)".into());
    };
    let resource = match reflect_resource(world, registry, resource_name) {
        Ok(ResourceView::Value(r)) => r,
        Ok(ResourceView::Absent) => {
            // Late-arrival/removal/teardown: a gap, never an
            // error (the post-run audit decides vacuity).
            return T4Outcome {
                watched: None,
                driver: None,
                signal: None,
                config_error: None,
            };
        }
        Err(why) => return err(why),
    };
    let watched = match reflect_numeric_path(resource, watched_path, "resource") {
        Ok(v) => v,
        Err(why) => return err(why),
    };
    let signal = if inv.rule == InvariantRule::DeclaredReset {
        let Some(signal_path) = inv.signal_path.as_deref() else {
            return err("declared_reset requires 'signal_path' (validated)".into());
        };
        match reflect_numeric_path(resource, signal_path, "resource") {
            Ok(v) => Some(v),
            Err(why) => return err(why),
        }
    } else {
        None
    };
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                // Absent resource / non-finite sample: a gap, not
                // an error (the pairwise/FR doctrine).
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        // Validation guarantees both halves or neither; defensive
        // only.
        _ => return err("temporal driver needs both halves (validated)".into()),
    };
    T4Outcome {
        watched: Some(watched),
        driver,
        signal,
        config_error: None,
    }
}

/// Write-phase fold of one frame's temporal outcome. Owns ALL
/// verdict logic; held evidence is a pure side-read (computed
/// before the machines consume the frame).
#[allow(clippy::too_many_lines)]
fn apply_t4_outcome(
    inv: &Invariant,
    outcome: &T4Outcome,
    frame: u64,
    book: &mut TemporalBookkeeping,
    violations: &mut crate::state::Violations,
) {
    if let Some(why) = &outcome.config_error {
        book.config_errored.insert(inv.name.clone());
        report_config_error_once(
            violations,
            &mut book.oracle_error_seen,
            &inv.name,
            &format!("invariant '{}': {why}", inv.name),
            frame,
        );
        return;
    }
    // Absent resource = a gap (late arrival, teardown): no
    // attributable observation this frame.
    let Some(watched_value) = outcome.watched else {
        book.gaps.insert(inv.name.clone());
        return;
    };
    // Absent/non-finite driver = a gap: the window math cannot
    // span it (the sample_declared_driver doctrine: non-finite
    // driver samples arrive as None).
    let Some(driver_value) = outcome.driver else {
        book.gaps.insert(inv.name.clone());
        return;
    };
    if !watched_value.is_finite() || !driver_value.is_finite() {
        // The stagnant NaN doctrine: a non-finite WATCHED sample
        // poisons every later comparison (a NaN baseline reads as
        // both "changed" and "resting"; a NaN origin makes all
        // elapses NaN, freezing windows forever in silence), and
        // folding across the frame would credit driver advance
        // that was never witnessed. Judge loudly (once) and treat
        // the frame as a GAP: the next clean sample re-seeds the
        // machine.
        book.gaps.insert(inv.name.clone());
        if !book.config_errored.contains(&inv.name) {
            book.config_errored.insert(inv.name.clone());
            let (owner, path) = if !watched_value.is_finite() {
                (
                    inv.resource.as_deref().unwrap_or("?"),
                    inv.path.as_deref().unwrap_or("?"),
                )
            } else {
                (
                    inv.driver_resource.as_deref().unwrap_or(""),
                    inv.driver_path.as_deref().unwrap_or(""),
                )
            };
            let driver_note = if watched_value.is_finite() {
                format!(
                    "driver {}.{} went non-finite",
                    if owner.is_empty() {
                        "frame clock"
                    } else {
                        owner
                    },
                    if path.is_empty() { "(seconds)" } else { path }
                )
            } else {
                format!("watched leaf {owner}.{path} went non-finite")
            };
            report_config_error_once(
                violations,
                &mut book.oracle_error_seen,
                &inv.name,
                &format!(
                    "invariant '{}': {driver_note} — the temporal operator \
                     cannot judge it (investigate the game's arithmetic: division \
                     by zero, uninitialized accumulator); later non-finite \
                     samples are covered by this one finding",
                    inv.name
                ),
                frame,
            );
        }
        return;
    }
    book.matched.insert(inv.name.clone());
    *book.frames_matched.entry(inv.name.to_string()).or_insert(0) += 1;
    // Phase-split inside the book: take the machine OUT (no
    // aliased borrows — t4_step needs `book` for the held
    // trackers) and put it back after the fold.
    let mut machine = book
        .machines
        .remove(&inv.name)
        .unwrap_or_else(|| T4Machine {
            baseline: None,
            last: None,
            last_frame: frame,
            last_signal: None,
            phase: t4_initial_phase(inv),
        });
    // Continuity: a gap-resume frame carries NO attributable
    // advance (whatever happened during the gap is unknowable).
    let gap_resume = book.gaps.remove(&inv.name);
    if gap_resume {
        t4_reseed(
            &mut machine,
            inv,
            watched_value,
            driver_value,
            outcome.signal,
        );
        book.machines.insert(inv.name.clone(), machine);
        return;
    }
    // Held evidence: the run-total positive advance, attributed
    // exactly the way the machines attribute it (across the
    // `last` seam, positive deltas only, retreats never debit).
    if let Some((_, last_driver)) = machine.last {
        let delta = driver_value - last_driver;
        if delta > 0.0 {
            *book
                .driver_total_advance
                .entry(inv.name.clone())
                .or_insert(0.0) += delta;
        }
    }
    t4_step(
        &mut machine,
        inv,
        outcome,
        watched_value,
        driver_value,
        frame,
        book,
        violations,
    );
    book.machines.insert(inv.name.clone(), machine);
}

/// The seed phase for a fresh machine (validation guarantees the
/// operator fields; the Options are defensive only).
fn t4_initial_phase(inv: &Invariant) -> T4Phase {
    match inv.rule {
        InvariantRule::GrowingSince => T4Phase::GrowingResting,
        InvariantRule::Response => T4Phase::ResponseIdle,
        InvariantRule::Stays => T4Phase::StaysUnestablished,
        InvariantRule::DeclaredReset => T4Phase::DeclaredResetIdle,
        _ => unreachable!("recorder filters to the four L4 rules"),
    }
}

/// Seed/re-seed the machine after a continuity break (gap resume
/// — the first observed frame has `last = None` and seeds inside
/// `t4_step` instead).
fn t4_reseed(
    machine: &mut T4Machine,
    inv: &Invariant,
    watched_value: f64,
    driver_value: f64,
    signal: Option<f64>,
) {
    machine.last = Some((watched_value, driver_value));
    match inv.rule {
        InvariantRule::GrowingSince => {
            // The resting baseline rests wherever the leaf now is
            // (the pre-growth level is empirical; after a gap the
            // leaf may have moved — the re-seed honest-rests at
            // the current value rather than folding a cross-gap
            // elevation).
            machine.baseline = Some(watched_value);
            machine.phase = T4Phase::GrowingResting;
        }
        InvariantRule::Response => {
            // An armed obligation's window cannot span a gap:
            // disarm without a finding (unknowable, not guilty —
            // the obligation re-arms on the next rise).
            machine.phase = T4Phase::ResponseIdle;
        }
        InvariantRule::Stays => {
            machine.phase = T4Phase::StaysUnestablished;
        }
        InvariantRule::DeclaredReset => {
            // Idle at the current signal level (increments during
            // the gap are unknowable; the obligation reopens on
            // the NEXT witnessed increment). An obligation that
            // was open before the gap does NOT survive it: its
            // window could have elapsed during the gap either
            // way, and folding across would fabricate or launder
            // the verdict. The signal increment itself is the
            // game's declaration — the NEXT one re-arms.
            machine.last_signal = signal;
            machine.phase = T4Phase::DeclaredResetIdle;
        }
        _ => unreachable!("recorder filters to the four L4 rules"),
    }
}

/// One step of the machine on a continuous observed frame.
#[allow(clippy::too_many_lines)]
#[allow(clippy::too_many_arguments)] // the fold signature: machine+invariant+outcome+seam+book+violations
fn t4_step(
    machine: &mut T4Machine,
    inv: &Invariant,
    outcome: &T4Outcome,
    watched_value: f64,
    driver_value: f64,
    frame: u64,
    book: &mut TemporalBookkeeping,
    violations: &mut crate::state::Violations,
) {
    let window_s = inv.window_s.map(|w| w as f64).unwrap_or(f64::INFINITY);
    let driver_label = t4_driver_label(inv);
    let resource_label = format!(
        "{}.{}",
        inv.resource.as_deref().unwrap_or("?"),
        inv.path.as_deref().unwrap_or("?")
    );
    // First observed frame (or the machine's bookkeeping seam is
    // empty): seed `last` and the operator's resting state. The
    // operator-specific seed:
    // - growing_since: baseline = the first witnessed value.
    // - response/stays: idle/unestablished.
    // - declared_reset: idle with last_signal = the first
    //   witnessed signal (the increment detector's seed).
    let Some((last_watched, last_driver)) = machine.last else {
        machine.last = Some((watched_value, driver_value));
        machine.last_frame = frame;
        machine.last_signal = outcome.signal;
        // growing_since: baseline = the first witnessed value
        // (the episode origin doctrine).
        if inv.rule == InvariantRule::GrowingSince {
            machine.baseline = Some(watched_value);
        }
        // stays: a first-frame-true predicate ESTABLISHES at this
        // frame — the establishment check is the step's own.
        if inv.rule == InvariantRule::Stays {
            if let (Some(check), Some(threshold)) = (inv.check, cc_threshold(inv)) {
                if check.holds(watched_value, threshold) {
                    book.facts
                        .entry(inv.name.clone())
                        .or_default()
                        .stays_established = true;
                    machine.phase = T4Phase::StaysEstablished {
                        origin_driver: driver_value,
                    };
                }
            }
        }
        return;
    };
    let driver_delta = driver_value - last_driver;
    // Consume the observed sample: every subsequent delta is
    // measured from HERE (the stagnant doctrine — the sample is
    // consumed even on retreat/freeze so no advance is
    // double-counted).
    machine.last = Some((watched_value, driver_value));
    machine.last_frame = frame;
    // Retreat: the clock rewinds — no obligation can elapse
    // across a rewind. Origins re-anchor at the current sample
    // (obligations SURVIVE with refreshed timers, except where
    // noted; the stagnant "fresh window" doctrine adapted: the
    // obligation attached to game DECLARED evidence (a signal
    // increment, an armed rise) survives, its window timer
    // restarts; purely observational timers (growing_since's
    // episode span, stays' establishment window) are void — they
    // measured time, not a declaration).
    if driver_delta < 0.0 {
        match inv.rule {
            InvariantRule::GrowingSince => {
                // An open growth episode's span is void — close it
                // silently and re-rest at the current value (the
                // leaf's level across the rewind is the new
                // resting truth).
                machine.baseline = Some(watched_value);
                machine.phase = T4Phase::GrowingResting;
            }
            InvariantRule::Response => {
                // Disarm without a finding (seek/replay: demand
                // observed, time rewound — unverifiable, not
                // guilty). Re-arms on the next rise above
                // arm_above.
                machine.phase = T4Phase::ResponseIdle;
            }
            InvariantRule::Stays => {
                // Establishment span void; the predicate
                // re-establishes on the next true sample
                // post-rewind.
                machine.phase = T4Phase::StaysUnestablished;
            }
            InvariantRule::DeclaredReset => {
                // The obligation survives (the signal increment
                // is the game's own declaration — it happened),
                // its window timer re-anchors at the current
                // driver sample.
                if let T4Phase::DeclaredResetObligated {
                    ref mut origin_driver,
                    ..
                } = machine.phase
                {
                    *origin_driver = driver_value;
                }
            }
            _ => unreachable!("recorder filters to the four L4 rules"),
        }
        return;
    }
    // Freeze (delta == 0): time stopped — no window advances.
    // Growing_since still tracks baselines and episode
    // transitions (levels can change while time is frozen — a
    // pause-screen leaf can still move if game systems run);
    // window ELAPSE judgments all no-op. The step machinery
    // handles this naturally: `advance` guards every elapse
    // check.
    let advance = driver_delta > 0.0;
    match inv.rule {
        InvariantRule::GrowingSince => {
            let tolerance = inv.tolerance.map(|t| t as f64).unwrap_or(0.0);
            match machine.phase {
                T4Phase::GrowingResting => {
                    let baseline = machine.baseline.unwrap_or(watched_value);
                    if watched_value > baseline + tolerance {
                        machine.phase = T4Phase::GrowingEpisode {
                            origin_driver: driver_value,
                        };
                    } else if watched_value < baseline {
                        // Sank at rest: the resting level is
                        // empirical — follow it down.
                        machine.baseline = Some(watched_value);
                    }
                }
                T4Phase::GrowingEpisode { origin_driver } => {
                    let baseline = machine.baseline.unwrap_or(watched_value);
                    if watched_value <= baseline + tolerance {
                        // Closed: judge the episode's soak.
                        let elapsed = driver_value - origin_driver;
                        if elapsed >= window_s {
                            // Sustained elevation: the soft-lock
                            // signature. The peak is the
                            // run-worst elevation on record
                            // (tracked while elevated below).
                            let peak_elevation = book
                                .worst_sample
                                .get(&inv.name)
                                .map(|(p, _)| *p)
                                .unwrap_or(watched_value - baseline);
                            violations.report(
                                crate::rules::Rule::GrowingSince,
                                &inv.name,
                                format!(
                                    "{resource_label} rose from baseline \
                                     {baseline:.3} to {peak:.3} (+{elevation:.3}) \
                                     and stayed elevated for {elapsed:.3} driver \
                                     units (≥ window {window_s:.3}) — a backlog \
                                     that never drained within its window \
                                     (driver: {driver_label})",
                                    peak = baseline + peak_elevation,
                                    elevation = peak_elevation,
                                ),
                                frame,
                            );
                        } else {
                            // Fly-by bobble: discarded.
                        }
                        // Either way the episode closed: the
                        // baseline refreshes to the returned-to
                        // value.
                        machine.baseline = Some(watched_value);
                        machine.phase = T4Phase::GrowingResting;
                    } else {
                        // Still elevated: track the running peak
                        // elevation (strictly greater replaces —
                        // the extrema doctrine) so the closure
                        // judgment sees the worst excursion.
                        let elevation = watched_value - baseline;
                        t4_track_worst(book, &inv.name, elevation, frame);
                    }
                }
                _ => unreachable!("growing_since phase pairing"),
            }
        }
        InvariantRule::Response => {
            let arm_above = inv.arm_above.unwrap_or(f64::INFINITY);
            let drop = inv.drop_amount.unwrap_or(f64::INFINITY);
            match machine.phase {
                T4Phase::ResponseIdle => {
                    if watched_value > arm_above {
                        machine.phase = T4Phase::ResponseArmed {
                            armed_value: watched_value,
                            origin_driver: driver_value,
                            best_fall: 0.0,
                        };
                    }
                }
                T4Phase::ResponseArmed {
                    armed_value,
                    origin_driver,
                    ref mut best_fall,
                } => {
                    let fall = armed_value - watched_value;
                    if fall > *best_fall {
                        *best_fall = fall;
                        // Largest achieved fall: the held trace's
                        // near-miss ("how close to servicing").
                        t4_track_worst(book, &inv.name, fall, frame);
                    }
                    if fall >= drop {
                        // Serviced in time: fulfilled, back to
                        // idle (re-arms on the next rise).
                        machine.phase = T4Phase::ResponseIdle;
                    } else if advance && driver_value - origin_driver >= window_s {
                        // Window elapsed unserviced: ONE finding,
                        // the shortfall the signature.
                        let shortfall = drop - *best_fall;
                        violations.report(
                            crate::rules::Rule::Response,
                            &inv.name,
                            format!(
                                "{resource_label} rose above arm_above \
                                 {arm_above:.3} (armed at {armed_value:.3}) but \
                                 fell only {fall:.3} of the required {drop:.3} \
                                 within window {window_s:.3} (shortfall \
                                 {shortfall:.3}) — armed demand was not serviced \
                                 in time (driver: {driver_label})",
                                fall = *best_fall,
                            ),
                            frame,
                        );
                        machine.phase = T4Phase::ResponseIdle;
                    }
                    // Else: obligation open, window not yet
                    // elapsed (or frozen).
                }
                _ => unreachable!("response phase pairing"),
            }
        }
        InvariantRule::Stays => {
            let Some(check) = inv.check else {
                return;
            };
            let Some(threshold) = cc_threshold(inv) else {
                return;
            };
            match machine.phase {
                T4Phase::StaysUnestablished => {
                    if check.holds(watched_value, threshold) {
                        book.facts
                            .entry(inv.name.clone())
                            .or_default()
                            .stays_established = true;
                        machine.phase = T4Phase::StaysEstablished {
                            origin_driver: driver_value,
                        };
                    }
                }
                T4Phase::StaysEstablished { origin_driver } => {
                    if check.holds(watched_value, threshold) {
                        if advance && driver_value - origin_driver >= window_s {
                            // Survived the full window intact:
                            // fulfilled. Keeps-holding RENEWS —
                            // the next true sample re-establishes
                            // a fresh obligation (a leaf that
                            // keeps flipping must keep re-paying;
                            // a leaf that holds forever passes
                            // trivially, which is the point).
                            machine.phase = T4Phase::StaysUnestablished;
                        }
                    } else {
                        // ESCAPE: ONE finding AT the escape frame,
                        // instant-form; the worst excursion
                        // (boundary-relative, signed outward) is
                        // the signature.
                        let excursion = t4_escape_excursion(check, watched_value, threshold);
                        violations.report(
                            crate::rules::Rule::Stays,
                            &inv.name,
                            format!(
                                "{resource_label} established {sym} \
                                 {threshold:.3} but escaped to \
                                 {watched_value:.3} (excursion \
                                 {excursion:.3}) after {elapsed:.3} of driver \
                                 advance (< window {window_s:.3}) — the \
                                 predicate did not stay (driver: {driver_label})",
                                sym = check.symbol(),
                                elapsed = driver_value - origin_driver,
                            ),
                            frame,
                        );
                        t4_track_worst(book, &inv.name, excursion, frame);
                        machine.phase = T4Phase::StaysUnestablished;
                    }
                }
                _ => unreachable!("stays phase pairing"),
            }
        }
        InvariantRule::DeclaredReset => {
            let restore_to = inv.restore_to.unwrap_or(0.0);
            let tolerance = inv.tolerance.map(|t| t as f64).unwrap_or(0.0);
            // Witnessed increment detection: the machine's
            // `last_signal` seam (None = never witnessed; the
            // first witness is a seed, NOT an increment — the
            // fixture's own counter baseline).
            let incremented = match (machine.last_signal, outcome.signal) {
                (Some(prev), Some(sig)) => sig > prev,
                _ => false,
            };
            if let Some(sig) = outcome.signal {
                machine.last_signal = Some(sig);
            }
            if incremented {
                book.facts
                    .entry(inv.name.clone())
                    .or_default()
                    .reset_signal_incremented = true;
            }
            match machine.phase {
                T4Phase::DeclaredResetIdle => {
                    if incremented {
                        // A witnessed increment: the game
                        // declared a reset — the restore
                        // obligation opens NOW.
                        machine.phase = T4Phase::DeclaredResetObligated {
                            origin_driver: driver_value,
                            worst_deviation: (watched_value - restore_to).abs(),
                        };
                    }
                }
                T4Phase::DeclaredResetObligated {
                    origin_driver,
                    ref mut worst_deviation,
                } => {
                    let deviation = (watched_value - restore_to).abs();
                    if deviation > *worst_deviation {
                        *worst_deviation = deviation;
                    }
                    // A SECOND witnessed increment while the
                    // obligation is open is handled ABOVE (the
                    // machine-level detector folded its fact;
                    // first-decree-wins-timer — the open
                    // obligation keeps its origin and window:
                    // restart on every decree would let a
                    // toggle-happy reset launder the elapsed
                    // clock, and the drain judges the restore
                    // against the ORIGINAL decree).
                    if deviation <= tolerance {
                        // Restored in time: fulfilled. Back to
                        // idle (no phantom re-arm: the last
                        // witnessed signal is already the seam).
                        t4_track_worst(book, &inv.name, *worst_deviation, frame);
                        machine.phase = T4Phase::DeclaredResetIdle;
                    } else if advance && driver_value - origin_driver >= window_s {
                        // Window elapsed unrestored: ONE finding,
                        // the worst deviation the signature. The
                        // entry lands at the elapse frame (the
                        // judgment moment).
                        violations.report(
                            crate::rules::Rule::DeclaredReset,
                            &inv.name,
                            format!(
                                "{resource_label} did not reach restore_to \
                                 {restore_to:.3} (±{tolerance:.3}) within window \
                                 {window_s:.3} after the declared reset (worst \
                                 deviation {worst_dev:.3}) — the reset signal \
                                 fired but the state was never restored (driver: \
                                 {driver_label})",
                                worst_dev = *worst_deviation,
                            ),
                            frame,
                        );
                        machine.phase = T4Phase::DeclaredResetIdle;
                    }
                    // Else: obligation open, window not yet
                    // elapsed (or frozen).
                }
                _ => unreachable!("declared_reset phase pairing"),
            }
        }
        _ => unreachable!("recorder filters to the four L4 rules"),
    }
    // `last_watched` participated in the delta attribution seam
    // above; retained for signature clarity (the fold compares
    // levels, never infs them with the driver).
    let _ = last_watched;
}

/// Strictly-greater sample replaces; ties keep the earlier frame
/// (the extrema doctrine).
fn t4_track_worst(book: &mut TemporalBookkeeping, name: &str, value: f64, frame: u64) {
    match book.worst_sample.get(name) {
        Some((best, _)) if value <= *best => {}
        _ => {
            book.worst_sample.insert(name.to_string(), (value, frame));
        }
    }
}

/// Signed outward excursion from the stays boundary: positive =
/// how far OUTSIDE the band the escape sample sat.
fn t4_escape_excursion(check: crate::enums::CheckOp, value: f64, threshold: f64) -> f64 {
    match check {
        crate::enums::CheckOp::Lt | crate::enums::CheckOp::Le => value - threshold,
        crate::enums::CheckOp::Gt | crate::enums::CheckOp::Ge => threshold - value,
        // equals/ne are rejected at validation (no band
        // semantics); defensive only.
        _ => f64::NAN,
    }
}

/// The human-facing driver label for findings ("frame clock" or
/// "resource.path").
pub(crate) fn t4_driver_label(inv: &Invariant) -> String {
    match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res), Some(path)) => format!("{res}.{path}"),
        _ => "frame clock (seconds)".to_string(),
    }
}

/// Run-end drain for the L4 temporal operators: obligations still
/// open at the last frame are judged on the spans they accrued
/// (the pairwise drain doctrine — an open episode is a complete
/// stretch on its own).
///
/// - growing_since: an episode still open is the
///   never-closing-backlog shape — judged on its accrued span
///   against the window (slow monotonic growth fires even though
///   the leaf never returned).
/// - response: an armed obligation still open at run end is
///   judged if its span reached the window (the run ending is
///   not a service; time simply ran out).
/// - stays: established-but-unexpired is NOT a finding — the
///   obligation had time left; survival to run end is the pass
///   (only ESCAPE findings fired, during the run).
/// - declared_reset: an unrestored obligation still open is
///   judged if its span reached the window.
pub fn close_temporal_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| {
                    matches!(
                        i.rule,
                        InvariantRule::GrowingSince
                            | InvariantRule::Response
                            | InvariantRule::Stays
                            | InvariantRule::DeclaredReset
                    )
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<TemporalBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for inv in &invariants {
            let machine = book
                .machines
                .remove(&inv.name)
                .unwrap_or_else(|| T4Machine {
                    baseline: None,
                    last: None,
                    last_frame: 0,
                    last_signal: None,
                    phase: t4_initial_phase(inv),
                });
            let window_s = inv.window_s.map(|w| w as f64).unwrap_or(f64::INFINITY);
            let resource_label = format!(
                "{}.{}",
                inv.resource.as_deref().unwrap_or("?"),
                inv.path.as_deref().unwrap_or("?")
            );
            let driver_label = t4_driver_label(inv);
            // The last observed sample the machine consumed —
            // the drain measures accrued spans against it; a
            // machine that never observed anything is re-filed
            // untouched (the audit owns the never-resolved
            // vacuity).
            let Some((_, last_driver)) = machine.last else {
                book.machines.insert(inv.name.clone(), machine);
                continue;
            };
            let drain_frame = machine.last_frame;
            match machine.phase {
                T4Phase::GrowingEpisode { origin_driver }
                    if inv.rule == InvariantRule::GrowingSince =>
                {
                    let elapsed = last_driver - origin_driver;
                    if elapsed >= window_s {
                        let baseline = machine.baseline.unwrap_or(0.0);
                        let peak_elevation = book
                            .worst_sample
                            .get(&inv.name)
                            .map(|(p, _)| *p)
                            .unwrap_or(0.0);
                        violations.0.report(
                            crate::rules::Rule::GrowingSince,
                            &inv.name,
                            format!(
                                "{resource_label} rose from baseline {baseline:.3} \
                                 to {peak:.3} (+{elevation:.3}) and stayed \
                                 elevated through the END OF THE RUN \
                                 ({elapsed:.3} driver units, ≥ window \
                                 {window_s:.3}) — a backlog that never drained \
                                 (driver: {driver_label})",
                                peak = baseline + peak_elevation,
                                elevation = peak_elevation,
                            ),
                            drain_frame,
                        );
                    }
                }
                T4Phase::ResponseArmed {
                    armed_value,
                    origin_driver,
                    best_fall,
                } if inv.rule == InvariantRule::Response => {
                    let drop = inv.drop_amount.unwrap_or(f64::INFINITY);
                    let elapsed = last_driver - origin_driver;
                    if best_fall < drop && elapsed >= window_s {
                        let shortfall = drop - best_fall;
                        violations.0.report(
                            crate::rules::Rule::Response,
                            &inv.name,
                            format!(
                                "{resource_label} rose above arm_above (armed \
                                 at {armed_value:.3}) and stayed unserviced \
                                 through run end — best fall {best_fall:.3} of \
                                 required {drop:.3} within window \
                                 {window_s:.3} (shortfall {shortfall:.3}; \
                                 driver: {driver_label})",
                            ),
                            drain_frame,
                        );
                    }
                }
                T4Phase::DeclaredResetObligated {
                    origin_driver,
                    worst_deviation,
                } if inv.rule == InvariantRule::DeclaredReset => {
                    let restore_to = inv.restore_to.unwrap_or(0.0);
                    let tolerance = inv.tolerance.map(|t| t as f64).unwrap_or(0.0);
                    let elapsed = last_driver - origin_driver;
                    if worst_deviation > tolerance && elapsed >= window_s {
                        violations.0.report(
                            crate::rules::Rule::DeclaredReset,
                            &inv.name,
                            format!(
                                "{resource_label} did not reach restore_to \
                                 {restore_to:.3} (±{tolerance:.3}) through run \
                                 end after the declared reset (worst deviation \
                                 {worst_deviation:.3}; driver: {driver_label})",
                            ),
                            drain_frame,
                        );
                    }
                }
                // stays: established-through-run-end with the
                // predicate intact is the PASS — no drain
                // finding (escape findings fired during the run,
                // at their frames).
                _ => {}
            }
            // Re-file the machine (the held collector reads
            // `worst_sample`/facts from the book; the machine
            // itself is book-owned state either way).
            book.machines.insert(inv.name.clone(), machine);
        }
    });
}

/// Post-run audit for the L4 temporal operators. Vacuity is
/// OPERATOR-SPECIFIC (the locked doctrine):
/// - never resolved (resource/leaf absent the whole run): the
///   resource-tier vacuity, gating (a rule with nothing to watch
///   proves nothing).
/// - growing_since never-rising: CLEAN — the leaf rested, exactly
///   what the rule asserts; no entry.
/// - response never-armed: green — the fixture owns the
///   trigger-proof; no entry.
/// - stays never-established: `vacuous_invariant` (gating) — a
///   stays-rule whose subject never appeared verifies nothing.
/// - declared_reset signal-never-incremented:
///   `vacuous_invariant` (gating) — the declared reset never
///   happened and the rule judged nothing.
pub fn audit_temporal_operators(
    invariants: &[Invariant],
    book: &TemporalBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants.iter().filter(|i| {
        matches!(
            i.rule,
            InvariantRule::GrowingSince
                | InvariantRule::Response
                | InvariantRule::Stays
                | InvariantRule::DeclaredReset
        )
    }) {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        if !book.matched.contains(&inv.name) {
            entries.push(vacuous_resource_entry(&inv.name, last_frame));
            continue;
        }
        let facts = book.facts.get(&inv.name).copied().unwrap_or_default();
        match inv.rule {
            InvariantRule::Stays if !facts.stays_established => {
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::VacuousInvariant.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: format!(
                        "invariant '{}' declared a stays predicate its leaf \
                         never satisfied across the whole run — the rule \
                         verified nothing (the predicate never became true, so \
                         there was nothing to keep)",
                        inv.name
                    ),
                    last_detail: format!(
                        "invariant '{}': stays predicate never established",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            }
            InvariantRule::DeclaredReset if !facts.reset_signal_incremented => {
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::VacuousInvariant.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: format!(
                        "invariant '{}' declared a reset signal that never \
                         incremented across the whole run — the rule verified \
                         nothing (no reset ever happened to owe a restore)",
                        inv.name
                    ),
                    last_detail: format!(
                        "invariant '{}': declared_reset signal never incremented",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            }
            _ => {}
        }
    }
    entries
}
