use super::*;

// ---------------------------------------------------------------------------
// stagnant_resource: the rate-form livelock invariant
// ---------------------------------------------------------------------------

/// One frame's outcome for one `stagnant_resource` invariant (same
/// owned-data phase-split doctrine).
struct SrOutcome {
    /// The watched leaf's numeric value (present when both the
    /// resource and the watched path resolved).
    watched: Option<f64>,
    /// The driver leaf's numeric value (present when the driver
    /// resource+path resolved).
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
}

/// Driver-loop recorder for `stagnant_resource` invariants: the
/// rate-form livelock catcher. A watched numeric leaf on a reflected
/// resource must CHANGE at least once per `window_s`-worth of driver
/// leaf advance. A scoreboard frozen on a running match clock is a
/// livelock — the world churns, the clock advances, only the value
/// under judgment stands still — and no motion/state oracle can see
/// it.
///
/// Window mechanics (all in the DRIVER LEAF'S OWN UNITS — the
/// harness never converts through `tps`, so the author's clock
/// domain is authoritative):
/// - Each observed frame records the (watched, driver) pair. The
///   driver DELTA since the previous observed frame is added to the
///   stagnation budget when the watched leaf is UNCHANGED, and
///   RESET to zero when it changes (budget reset, episode ends).
/// - When the budget exceeds `window_s`, the violation is reported
///   ONCE per episode (one finding per stagnation episode, never
///   per frame — same dedup-by-target discipline as the oracles).
///   The watched leaf changing later clears the episode and starts
///   a fresh window.
/// - A NON-ADVANCING driver freezes the window: time stopped, so
///   stagnation is no longer provable (pause screens, victory
///   states) and the check holds its peace until time resumes.
///   A paused clock may legitimately hold a frozen scoreboard.
/// - A RETREATING driver (delta < 0) resets the budget: clock
///   rewinds (seek, replay) rather than time flowing forward.
pub fn record_stagnant_resources(world: &mut World, frame: u64) {
    // Clone the invariants out so no world borrow survives the phase
    // split below.
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::StagnantResource)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut watched: Mut<WatchedResources>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                watched.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("reflected resource checks");
                report_config_error_once(
                    &mut violations.0,
                    &mut watched.oracle_error_seen,
                    &inv.name,
                    why,
                    frame,
                );
            }
        });
        return;
    };

    // Read phase: resolve both leaves for every invariant.
    let registry = atr.0.read();
    let mut outcomes: Vec<SrOutcome> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push(eval_stagnant_pair(world, &registry, inv));
    }
    drop(registry);

    // Write phase: fold into bookkeeping and violations.
    world.resource_scope(|world, mut watched: Mut<WatchedResources>| {
        world.resource_scope(|world, mut held: Mut<crate::held::HeldBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for (inv, outcome) in invariants.iter().zip(outcomes.iter()) {
                apply_sr_outcome(
                    inv,
                    outcome,
                    frame,
                    &mut watched,
                    &mut violations,
                    &mut held,
                );
            }
        });
    });
}

/// Read-phase evaluation of one `stagnant_resource` invariant:
/// resolve the watched leaf (on `resource`) and the driver leaf (on
/// `driver_resource`, defaulting to `resource`).
fn eval_stagnant_pair(world: &World, registry: &TypeRegistry, inv: &Invariant) -> SrOutcome {
    let err = |watched: Option<f64>, driver: Option<f64>, why: Option<String>| SrOutcome {
        watched,
        driver,
        config_error: why,
    };
    // Validation guarantees these; the Options are defensive only.
    let Some(resource_name) = inv.resource.as_deref() else {
        return err(
            None,
            None,
            Some("stagnant_resource requires 'resource' (validated)".into()),
        );
    };
    let Some(watched_path) = inv.path.as_deref() else {
        return err(
            None,
            None,
            Some("stagnant_resource requires 'path' (validated)".into()),
        );
    };
    let Some(driver_path) = inv.driver_path.as_deref() else {
        return err(
            None,
            None,
            Some("stagnant_resource requires 'driver_path' (validated)".into()),
        );
    };
    let driver_resource_name = inv.driver_resource.as_deref().unwrap_or(resource_name);
    let resource = match reflect_resource(world, registry, resource_name) {
        Ok(ResourceView::Value(r)) => r,
        Ok(ResourceView::Absent) => {
            // Late-arriving resource: no observation this frame; the
            // post-run audit decides vacuity.
            return SrOutcome {
                watched: None,
                driver: None,
                config_error: None,
            };
        }
        Err(why) => return err(None, None, Some(why)),
    };
    let watched = match reflect_numeric_path(resource, watched_path, "resource") {
        Ok(v) => v,
        Err(why) => return err(None, None, Some(why)),
    };
    let driver = if driver_resource_name == resource_name {
        // Same resource: already resolved.
        match reflect_numeric_path(resource, driver_path, "resource") {
            Ok(v) => v,
            Err(why) => return err(Some(watched), None, Some(why)),
        }
    } else {
        let driver_resource = match reflect_resource(world, registry, driver_resource_name) {
            Ok(ResourceView::Value(r)) => r,
            Ok(ResourceView::Absent) => {
                // The driver resource is absent this frame (late
                // arrival, mid-run removal, teardown): the watched
                // sample CANNOT be judged — no driver means no
                // provable window math. Return it UNconsumed so the
                // fold marks a gap; the next fully-observed frame
                // starts a fresh window instead of folding a
                // cross-gap delta (finding: gaps corrupted budgets and
                // hid changes).
                return SrOutcome {
                    watched: Some(watched),
                    driver: None,
                    config_error: None,
                };
            }
            Err(why) => return err(Some(watched), None, Some(why)),
        };
        match reflect_numeric_path(driver_resource, driver_path, "resource") {
            Ok(v) => v,
            Err(why) => return err(Some(watched), None, Some(why)),
        }
    };
    SrOutcome {
        watched: Some(watched),
        driver: Some(driver),
        config_error: None,
    }
}

/// Write-phase fold of one frame's stagnation outcome.
fn apply_sr_outcome(
    inv: &Invariant,
    outcome: &SrOutcome,
    frame: u64,
    watched: &mut WatchedResources,
    violations: &mut RunViolations,
    held: &mut crate::held::HeldBookkeeping,
) {
    if let Some(why) = &outcome.config_error {
        watched.config_errored.insert(inv.name.clone());
        report_config_error_once(
            &mut violations.0,
            &mut watched.oracle_error_seen,
            &inv.name,
            &format!("invariant '{}': {why}", inv.name),
            frame,
        );
        return;
    }
    let (Some(watched_value), Some(driver_value)) = (outcome.watched, outcome.driver) else {
        // Partial observation (driver absent, watched present): mark
        // a GAP — the stagnation window math cannot span it. Also
        // record that the watched leaf DID resolve, so the vacuity
        // audit can distinguish "driver never observed" from
        // "nothing was observed". Fully absent (watched None): a
        // possibly late-arriving resource, also a gap.
        if outcome.watched.is_some() {
            watched.watched_resolved.insert(inv.name.clone());
        }
        watched.driver_gaps.insert(inv.name.clone());
        return;
    };
    watched.matched.insert(inv.name.clone());
    // Held-invariant evidence (passing-invariant trace): resolution count
    // plus run-total driver advance. The delta fed here mirrors the
    // window state machine's own attribution exactly — computed
    // BEFORE it consumes the observed values, so gaps and re-seeds
    // are excluded from the total by the same rules.
    let held_delta: Option<f64> = if watched.driver_gaps.contains(&inv.name) {
        // Gap-resume frame: continuity broken, no attributable
        // advance (the state machine re-seeds below).
        None
    } else {
        watched
            .last_values
            .get(&inv.name)
            .map(|(_, last_driver)| driver_value - last_driver)
    };
    held.observe_stagnant_frame(&inv.name, held_delta);
    let window_s = inv.window_s.map(|w| w as f64).unwrap_or(f64::INFINITY);
    if !watched_value.is_finite() || !driver_value.is_finite() {
        // A non-finite sample — NaN or infinity in EITHER leaf — is
        // an arithmetic fault in the game and an unattributable
        // observation. Letting it through poisons the state machine
        // from both sides: a NaN watched leaf reads as a "change"
        // every frame (NaN != NaN) and permanently disarms the
        // window; a NaN driver seeds a NaN baseline so every later
        // delta is NaN and the window freezes forever in silence.
        // Folding across the frame would also credit driver advance
        // that was never witnessed. Judge it loudly (once) and treat
        // the frame as a GAP: the next clean sample re-seeds a fresh
        // window (same doctrine as a resource-absence gap).
        watched.driver_gaps.insert(inv.name.clone());
        if !watched.config_errored.contains(&inv.name) {
            watched.config_errored.insert(inv.name.clone());
            let (owner, path) = if !watched_value.is_finite() {
                (
                    inv.resource.as_deref().unwrap_or("?"),
                    inv.path.as_deref().unwrap_or("?"),
                )
            } else {
                (
                    inv.driver_resource
                        .as_deref()
                        .unwrap_or_else(|| inv.resource.as_deref().unwrap_or("?")),
                    inv.driver_path.as_deref().unwrap_or("?"),
                )
            };
            violations.0.report(
                crate::rules::Rule::OracleError,
                &inv.name,
                format!(
                    "invariant '{}': {} leaf {}.{} went non-finite — the \
                     stagnation check cannot judge it (investigate the game's \
                     arithmetic: division by zero, uninitialized accumulator). \
                     Later non-finite samples on either leaf are covered by \
                     this one finding.",
                    inv.name,
                    if !watched_value.is_finite() {
                        "watched"
                    } else {
                        "driver"
                    },
                    owner,
                    path
                ),
                frame,
            );
        }
        return;
    }
    if watched.driver_gaps.remove(&inv.name) {
        // A prior frame was only partially observed: continuity is
        // broken. Whatever happened during the gap is unknowable —
        // changes may have been missed, driver advance is not
        // attributable. Start a FRESH window from this frame instead
        // of folding a cross-gap delta (a falsely large budget, a
        // falsely claimed "stayed X for Y" episode).
        watched
            .last_values
            .insert(inv.name.clone(), (watched_value, driver_value));
        watched.driver_elapsed.remove(&inv.name);
        watched.fired.remove(&inv.name);
        return;
    }
    match watched.last_values.get_mut(&inv.name) {
        Some((last_watched, last_driver)) => {
            let driver_delta = driver_value - *last_driver;
            if watched_value != *last_watched {
                // Change observed: episode over, budget reset, a
                // fresh window begins this frame. Forward driver
                // motion still counts toward the run total (the
                // elision audit compares the run's NET forward
                // advance against the window — forward deltas
                // accumulate across episodes and retreats do not
                // debit the total, so an oscillating driver can
                // reach the window on paper without ever passing it
                // within one continuous stretch; the stagnation
                // oracle itself resets on retreat, so a value that
                // keeps moving never fires regardless).
                if driver_delta > 0.0 {
                    *watched
                        .driver_total_advance
                        .entry(inv.name.clone())
                        .or_insert(0.0) += driver_delta;
                }
                *last_watched = watched_value;
                *last_driver = driver_value;
                watched.driver_elapsed.remove(&inv.name);
                watched.fired.remove(&inv.name);
            } else {
                match driver_delta.partial_cmp(&0.0) {
                    Some(std::cmp::Ordering::Greater) => {
                        // Forward time: consume budget. Overshoot past
                        // window_s is irrelevant once the finding is
                        // out — one report per episode. The delta
                        // also feeds the run-total advance (the
                        // elision-audit accumulator — an honest sum,
                        // never endpoint subtraction).
                        let budget = watched
                            .driver_elapsed
                            .entry(inv.name.clone())
                            .or_insert(0.0);
                        *budget += driver_delta;
                        *watched
                            .driver_total_advance
                            .entry(inv.name.clone())
                            .or_insert(0.0) += driver_delta;
                        // Consume the observed driver value: the next
                        // frame's delta must be measured from HERE.
                        *last_driver = driver_value;
                        if *budget > window_s && !watched.fired.contains(&inv.name) {
                            watched.fired.insert(inv.name.clone());
                            violations.0.report(
                                crate::rules::Rule::StagnantResource,
                                &inv.name,
                                format!(
                                    "{}.{path} stayed {value:.3} for {elapsed:.3} of \
                                     driver advance on {driver_res}.{driver_path}",
                                    inv.resource.as_deref().unwrap_or("?"),
                                    path = inv.path.as_deref().unwrap_or("?"),
                                    value = *last_watched,
                                    elapsed = *budget,
                                    driver_res = inv
                                        .driver_resource
                                        .as_deref()
                                        .unwrap_or_else(|| inv.resource.as_deref().unwrap_or("?")),
                                    driver_path = inv.driver_path.as_deref().unwrap_or("?"),
                                ),
                                frame,
                            );
                        }
                    }
                    Some(std::cmp::Ordering::Less) => {
                        // Retreating driver (seek/replay): rewind
                        // implies time is not flowing forward; treat
                        // as a fresh window.
                        *last_watched = watched_value;
                        *last_driver = driver_value;
                        watched.driver_elapsed.remove(&inv.name);
                        watched.fired.remove(&inv.name);
                    }
                    _ => {
                        // Non-advancing driver (delta exactly 0):
                        // time stopped, window frozen. (A non-finite
                        // sample never reaches the state machine —
                        // guarded above as an unattributable gap.) A
                        // paused clock may hold a frozen scoreboard
                        // (the deliberate distinction from
                        // frozen-world).
                    }
                }
            }
        }
        None => {
            // First observed frame of the window.
            watched
                .last_values
                .insert(inv.name.clone(), (watched_value, driver_value));
            watched.driver_elapsed.remove(&inv.name);
            watched.fired.remove(&inv.name);
        }
    }
}

/// Post-run audit for `resource_check` and `stagnant_resource`
/// invariants (mirrors [`audit_component_checks`]): full-run-history
/// judgments the per-frame recorders cannot make.
///
/// - An invariant whose resource/leaf never resolved across the
///   whole run is vacuous (reported as `vacuous_invariant`, per
///   invariant name).
/// - A `resource_check` with `eventually_s` that never held within
///   the deadline: `resource_check` violation, deadline-miss shape
///   (same message doctrine as component_check).
///
/// `stagnant_resource` needs no deadline audit: its verdict is
/// complete per episode (fired episodes were reported during the
/// run; episodes still under budget at run end simply never reached
/// the bar — which is the property holding, not a miss).
pub fn audit_resource_checks(
    invariants: &[Invariant],
    watched: &WatchedResources,
    tps: u64,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants.iter().filter(|i| {
        i.rule == InvariantRule::ResourceCheck || i.rule == InvariantRule::StagnantResource
    }) {
        // Config errors were already reported during the run; emitting
        // vacuous/deadline entries on top would blame the game for an
        // author-side/evaluability problem (N-B/N-C doctrine).
        if watched.config_errored.contains(&inv.name) {
            continue;
        }
        if !watched.matched.contains(&inv.name) {
            if inv.rule == InvariantRule::StagnantResource
                && watched.watched_resolved.contains(&inv.name)
            {
                // The watched leaf resolved; the DRIVER never did.
                // Factually distinct from full vacuity — and
                // deliberately different in verdict from a PRESENT
                // but non-advancing driver (freeze semantics: a
                // paused clock holds the invariant's peace). An
                // absent driver proves nothing either way, so the
                // run still fails as unproven, but the message must
                // name the real culprit.
                let driver = inv
                    .driver_resource
                    .as_deref()
                    .unwrap_or_else(|| inv.resource.as_deref().unwrap_or("?"));
                let driver_path = inv.driver_path.as_deref().unwrap_or("?");
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::VacuousInvariant.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: format!(
                        "invariant '{}' watched its leaf resolve but its driver \
                         {driver}.{driver_path} never did — no window could elapse, \
                         so stagnation is unprovable (a driver that is PRESENT but \
                         frozen legitimately holds the invariant's peace; one that \
                         never arrives proves nothing)",
                        inv.name
                    ),
                    last_detail: format!(
                        "invariant '{}': driver {driver}.{driver_path} never resolved",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            } else {
                entries.push(vacuous_resource_entry(&inv.name, last_frame));
            }
            continue;
        }
        if inv.rule == InvariantRule::ResourceCheck {
            if let Some(deadline_s) = inv.eventually_s {
                let deadline_frames = (deadline_s * tps as f32).ceil() as u64;
                let held_in_time = watched
                    .first_held_frame
                    .get(&inv.name)
                    .is_some_and(|frame| *frame <= deadline_frames);
                if !held_in_time {
                    let held_note = match watched.first_held_frame.get(&inv.name) {
                        Some(frame) => format!(
                            "the predicate first held only at frame {frame}, past the \
                             ~{deadline_frames}-frame deadline"
                        ),
                        None => "the predicate never held".to_string(),
                    };
                    entries.push(crate::state::ViolationEntry {
                        rule: crate::rules::Rule::ResourceCheck.into(),
                        target: inv.name.clone(),
                        first_frame: 0,
                        last_frame: deadline_frames.min(last_frame),
                        count: 1,
                        detail: format!(
                            "authored intent missed its {deadline_s}s deadline \
                             (~{deadline_frames} frames): {held_note}. The check was \
                             authored as game intent and the game failed to fulfill it \
                             in time"
                        ),
                        last_detail: format!("{held_note} within the {deadline_s}s deadline"),
                        meta: None,
                        issue: None,
                    });
                }
            }
        }
        if inv.rule == InvariantRule::StagnantResource {
            // Post-run elision audit (the fallback when no rate is
            // declared): the window is consumed in
            // DRIVER-LEAF units, so it is judgeable only if the
            // driver's TOTAL advance over the run reached the
            // window. It never did → the stagnation verdict is
            // unjudgeable FOR THIS RUN — an INFORMATIONAL note
            // (window_unelapsed), never a failure: a driver that
            // legitimately rests or runs slower than assumed is
            // game behavior, not a bug, and the frozen-driver
            // doctrine keeps such passes silent (a deliberate
            // choice: do NOT
            // reuse the gating vacuous_invariant rule here).
            // Not reached for config-errored invariants (suppressed
            // above) nor for fired ones (a fired episode means the
            // window DID elapse).
            let total_advance = watched
                .driver_total_advance
                .get(&inv.name)
                .copied()
                .unwrap_or(0.0);
            let window = inv.window_s.unwrap_or(0.0) as f64;
            if !watched.fired.contains(&inv.name) && total_advance < window && total_advance >= 0.0
            {
                let driver = inv
                    .driver_resource
                    .as_deref()
                    .unwrap_or_else(|| inv.resource.as_deref().unwrap_or("?"));
                let driver_path = inv.driver_path.as_deref().unwrap_or("?");
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::WindowUnelapsed.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: if total_advance == 0.0 {
                        format!(
                            "invariant '{}': window ({window} driver units) never elapsed — \
                             the driver '{driver}.{driver_path}' never advanced over the \
                             whole run (frozen or paused the entire time; if that is \
                             expected game behavior this note can be ignored) — the \
                             check was unjudgeable (otherwise: lengthen the run or \
                             shrink the window)",
                            inv.name
                        )
                    } else {
                        format!(
                            "invariant '{}': window ({window} driver units) never elapsed — \
                             the driver '{driver}.{driver_path}' advanced only \
                             {total_advance:.3} units over the whole run; the check was \
                             unjudgeable (lengthen the run or shrink the window)",
                            inv.name
                        )
                    },
                    last_detail: format!(
                        "invariant '{}': driver advanced {total_advance:.3} of the \
                         {window}-unit window",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            }
        }
    }
    entries
}
