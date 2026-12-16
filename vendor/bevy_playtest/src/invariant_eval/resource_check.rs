use super::*;

// ---------------------------------------------------------------------------
// Reflected-resource access (resource_check / stagnant_resource)
// ---------------------------------------------------------------------------

/// Resolve a reflected resource by registered type name and return a
/// `&dyn Reflect` view of its current value.
///
/// Resources are found via the same Bevy 0.20 unified lookup the
/// digest uses (`collect_resource_reflections_locked`): the
/// registration's `ComponentId` → the world's `resource_entities()`
/// map → the resource entity → `ReflectComponent::reflect` on that
/// entity. In Bevy 0.20 a reflected resource is DEFINED by its
/// reflected-component registration (`#[derive(Reflect)]` +
/// `#[reflect(Resource)]`), so this path is the only truthful one.
/// Name resolution follows the component rules (full registered path,
/// or an unambiguous short path) via [`resolve_registration`].
///
/// Errors are author-side CONFIG failures reported by the callers as
/// `oracle_error` — an unevaluable authored check is an author-side
/// failure, never a game bug. A resource that is properly reflected
/// but simply ABSENT this frame yields [`ResourceView::Absent`]:
/// the harness defers judgment to the post-run vacuity audit (same
/// doctrine as component_check's zero-matched-entities frames).
#[derive(Debug)]
pub(crate) enum ResourceView<'a> {
    /// The resource's current value.
    Value(&'a dyn bevy_reflect::Reflect),
    /// Properly reflected as a Resource, but not inserted (yet):
    /// nothing to observe this frame, not an error.
    Absent,
}

pub(crate) fn reflect_resource<'a>(
    world: &'a World,
    registry: &TypeRegistry,
    name: &str,
) -> Result<ResourceView<'a>, String> {
    let registration = resolve_registration(registry, name, "resource")?;
    // ReflectResource is only a MARKER in Bevy 0.20 (reading goes
    // through ReflectComponent on the resource entity), but it is
    // exactly the datum that separates "the author named a resource
    // that has not arrived yet" from "the author named something that
    // is not a resource at all" (e.g. a plain Component).
    if registration
        .data::<bevy_ecs::reflect::ReflectResource>()
        .is_none()
    {
        return Err(format!(
            "type '{name}' is registered but is not a reflected Resource — a resource \
             needs #[derive(Reflect)] with #[reflect(Resource)] (named types that are \
             Components or plain data cannot be checked as resources)"
        ));
    }
    let reflect_component = registration
        .data::<bevy_ecs::reflect::ReflectComponent>()
        .ok_or_else(|| {
            format!(
                "type '{name}' is registered as a Resource but has no ReflectComponent \
                 data (Bevy 0.20 reads reflected resources through the component \
                 registration); register the type with app.register_type"
            )
        })?;
    let Some(component_id) = world.components().get_valid_id(registration.type_id()) else {
        // Registered in the game's TypeRegistry, but never inserted
        // as a resource in this world (or inserted and removed). A
        // late-arriving resource is legitimate; the audit decides
        // vacuity if it NEVER arrives.
        return Ok(ResourceView::Absent);
    };
    let Some(resource_entity) = world.resource_entities().get(component_id) else {
        return Ok(ResourceView::Absent);
    };
    let Ok(entity_ref) = world.get_entity(resource_entity) else {
        return Ok(ResourceView::Absent);
    };
    match reflect_component.reflect(entity_ref) {
        Some(value) => Ok(ResourceView::Value(value)),
        // The resource entity exists but no longer holds the
        // component: the game REMOVED the resource mid-run (a legal
        // runtime event — level teardown, returning to menu; Bevy
        // leaves the resource_entities entry behind after
        // remove_resource). Same doctrine as a late arrival: not an
        // author error, not a game finding — the post-run audit
        // decides vacuity if it never comes back.
        None => Ok(ResourceView::Absent),
    }
}

/// Bookkeeping for `resource_check` / `stagnant_resource` invariants
/// across frames (same doctrine as [`WatchedInvariants`]: post-run
/// audits need any-frame observability and full-series history).
#[derive(Resource, Default)]
pub struct WatchedResources {
    /// Invariant name → the resource resolved and the leaf was read
    /// at least once during the run. Otherwise the invariant is
    /// vacuous — it proved nothing.
    pub matched: std::collections::HashSet<String>,
    /// resource_check: name → first frame the predicate held (drives
    /// `eventually_s` satisfaction; the earliest frame wins).
    pub first_held_frame: std::collections::HashMap<String, u64>,
    /// stagnant_resource: name → last observed (watched value, driver
    /// value) pair. Updated every observed frame; the delta of the
    /// driver column feeds the window budget.
    pub last_values: std::collections::HashMap<String, (f64, f64)>,
    /// stagnant_resource: name → driver-leaf advance accumulated
    /// since the watched leaf last changed (the budget consumed by
    /// the current stagnation episode).
    pub driver_elapsed: std::collections::HashMap<String, f64>,
    /// stagnant_resource: name → TOTAL driver-leaf advance observed
    /// over the WHOLE run — a running SUM of every consumed forward
    /// delta, deliberately not last-minus-first (gap re-seeding
    /// resets episodes, so endpoint subtraction undercounts). Drives
    /// the post-run elision audit (`window_unelapsed`): a window the
    /// driver never passed was unjudgeable for this run.
    pub driver_total_advance: std::collections::HashMap<String, f64>,
    /// stagnant_resource: name → the current stagnation episode has
    /// already been reported (cleared when the watched leaf changes;
    /// one finding per episode, never per frame).
    pub fired: std::collections::HashSet<String>,
    /// stagnant_resource: name → the watched leaf resolved at least
    /// once even though a full (watched, driver) pair never did (the
    /// driver resource never arrived). Distinguishes "driver never
    /// observed" from "nothing was observed" in the vacuity audit.
    pub watched_resolved: std::collections::HashSet<String>,
    /// stagnant_resource: name → the last frame was not fully
    /// observed (watched and/or driver resource absent). The window
    /// math cannot span the gap: the next fully-observed frame must
    /// re-seed (fresh window) instead of folding a cross-gap delta.
    pub driver_gaps: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen during
    /// the run (already reported as `oracle_error`); the audit must
    /// not also emit vacuous/deadline entries for it (N-B/N-C
    /// doctrine: never blame the game for an author-side problem).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup
    /// that keeps static authoring failures from inflating `count`
    /// to the frame count. Recorded via the shared report-once
    /// helper for `oracle_error` entries.
    pub oracle_error_seen: std::collections::HashSet<String>,
}

/// One frame's outcome for one `resource_check` invariant. Owned data
/// ends all world borrows before violations are written (same
/// phase-split doctrine as [`CcOutcome`]).
struct RcOutcome {
    /// The resource resolved and the leaf was read.
    matched: bool,
    /// Predicate verdict this frame (meaningful only when matched).
    held: bool,
    /// Current leaf value (report evidence).
    value: Option<f64>,
    /// Resolution/config failure, reported instead of the check.
    config_error: Option<String>,
}

/// Driver-loop recorder for `resource_check` invariants: the
/// authored-predicate tier over reflected resources (always, or
/// eventually within a deadline) — the resource sibling of
/// [`record_component_checks`]. Resources are game-wide singletons
/// (scores, economies, cooldowns), so there is exactly one value per
/// frame, never a per-entity sweep.
pub fn record_resource_checks(world: &mut World, frame: u64) {
    // Clone the invariants out so no world borrow survives the phase
    // split below (read phase: &World; write phase: resource_scope).
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::ResourceCheck)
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

    // Read phase: all world access immutable; outcomes are owned.
    let registry = atr.0.read();
    let mut outcomes: Vec<RcOutcome> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push(eval_resource_check(world, &registry, inv));
    }
    drop(registry);

    // Write phase: fold outcomes into bookkeeping and violations.
    world.resource_scope(|world, mut watched: Mut<WatchedResources>| {
        world.resource_scope(|world, mut held: Mut<crate::held::HeldBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for (inv, outcome) in invariants.iter().zip(outcomes.iter()) {
                apply_rc_outcome(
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

/// Read-phase evaluation of one `resource_check` invariant.
fn eval_resource_check(world: &World, registry: &TypeRegistry, inv: &Invariant) -> RcOutcome {
    let err = |why: String| RcOutcome {
        matched: false,
        held: true,
        value: None,
        config_error: Some(why),
    };
    // Validation guarantees these; the Options are defensive only.
    let Some(name) = inv.resource.as_deref() else {
        return err("resource_check requires 'resource' (validated)".into());
    };
    let Some(path) = inv.path.as_deref() else {
        return err("resource_check requires 'path' (validated)".into());
    };
    let Some(check) = inv.check else {
        return err("resource_check requires 'check' (validated)".into());
    };
    let Some(threshold) = cc_threshold(inv) else {
        return err("resource_check requires a numeric 'value' (validated)".into());
    };
    let resource = match reflect_resource(world, registry, name) {
        Ok(ResourceView::Value(r)) => r,
        Ok(ResourceView::Absent) => {
            // Late-arriving resource: nothing to observe this frame;
            // the post-run audit decides vacuity with any-frame
            // observability.
            return RcOutcome {
                matched: false,
                held: true,
                value: None,
                config_error: None,
            };
        }
        Err(why) => return err(why),
    };
    let value = match reflect_numeric_path(resource, path, "resource") {
        Ok(v) => v,
        Err(why) => return err(why),
    };
    RcOutcome {
        matched: true,
        held: check.holds(value, threshold),
        value: Some(value),
        config_error: None,
    }
}

/// Write-phase fold of one frame's outcome (mirrors `apply_outcome`).
fn apply_rc_outcome(
    inv: &Invariant,
    outcome: &RcOutcome,
    frame: u64,
    watched: &mut WatchedResources,
    violations: &mut RunViolations,
    held: &mut crate::held::HeldBookkeeping,
) {
    if let Some(why) = &outcome.config_error {
        watched.config_errored.insert(inv.name.clone());
        // Scenario-property doctrine: once per distinct error class,
        // never per frame (the dogfooded finding — one typo'd
        // resource_check path produced `count: 300` on a 5 s run;
        // the same mechanism scaled to 1200 on a 20 s run).
        report_config_error_once(
            &mut violations.0,
            &mut watched.oracle_error_seen,
            &inv.name,
            &format!("invariant '{}': {why}", inv.name),
            frame,
        );
        return;
    }
    if !outcome.matched {
        // Not necessarily vacuous: the resource may appear later
        // (inserted after a loading state). The post-run audit
        // decides with any-frame observability.
        return;
    }
    watched.matched.insert(inv.name.clone());
    // Held-invariant evidence (passing-invariant trace): a pure read of this
    // frame's observation — no verdict logic, nothing consumed.
    // Config-errored and unresolved frames never reach here, so the
    // extrema and resolution count describe exactly the frames the
    // audit would call observable.
    if let Some(value) = outcome.value {
        held.observe_resource_leaf(&inv.name, value, frame);
    }
    if outcome.held {
        // Earliest-holding frame wins: late frames cannot restart the
        // clock (same doctrine as component_check).
        watched
            .first_held_frame
            .entry(inv.name.clone())
            .or_insert(frame);
    } else if inv.eventually_s.is_none() {
        // Always-mode: report immediately. Eventually-mode misses are
        // judged only at the deadline (post-run audit).
        let path = inv.path.as_deref().unwrap_or("?");
        let check = inv.check.unwrap_or(crate::enums::CheckOp::Le);
        let threshold = cc_threshold(inv).unwrap_or(f64::NAN);
        let value = outcome.value.unwrap_or(f64::NAN);
        violations.0.report(
            crate::rules::Rule::ResourceCheck,
            &inv.name,
            format!(
                "{}.{path} = {value:.3} violates {check} {threshold:.3}",
                inv.resource.as_deref().unwrap_or("?"),
            ),
            frame,
        );
    }
}

/// Driver-loop recorder for `component_check` invariants. Called
/// after `app.update()` every frame (see the module docs for why a
/// recorder and not a scheduled system).
///
/// `frame` is the number of the frame that just ran (matches
/// `RunState::frame` at this point in the loop).
pub fn record_component_checks(world: &mut World, frame: u64) {
    // Clone the component_check invariants out so NO world borrow is
    // held across the phases below (the read phase needs &World, the
    // write phase needs &mut World).
    let cc_invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::ComponentCheck)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if cc_invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        // A run with component_checks but no type registry cannot
        // evaluate them: infrastructure failure, not a game bug.
        world.resource_scope(|world, mut watched: Mut<WatchedInvariants>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &cc_invariants {
                watched.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("reflected component checks");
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

    // Read phase: everything below borrows the world immutably. The
    // registry read guard stays alive while TypeRegistration refs are
    // used; outcomes are owned so all borrows end before the write
    // phase.
    let registry = atr.0.read();
    let mut outcomes: Vec<CcOutcome> = Vec::new();
    for inv in &cc_invariants {
        outcomes.push(eval_one(world, &registry, inv));
    }
    drop(registry);

    // Write phase: turn outcomes into bookkeeping and violations. All
    // world borrows ended above; only owned data is used here.
    world.resource_scope(|world, mut watched: Mut<WatchedInvariants>| {
        world.resource_scope(|world, mut held: Mut<crate::held::HeldBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for (inv, outcome) in cc_invariants.iter().zip(outcomes.iter()) {
                apply_outcome(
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

/// Fold one frame's outcome for one invariant into the watched
/// bookkeeping and (for always-mode violations) the run violations.
fn apply_outcome(
    inv: &Invariant,
    outcome: &CcOutcome,
    frame: u64,
    watched: &mut WatchedInvariants,
    violations: &mut RunViolations,
    held: &mut crate::held::HeldBookkeeping,
) {
    if let Some(why) = &outcome.config_error {
        // Remember the failure so the post-run audit stays silent
        // about this invariant: a config error already failed the
        // run; vacuous/deadline entries on top would misattribute
        // an author-side problem to the game (N-B/N-C from review).
        watched.config_errored.insert(inv.name.clone());
        // A config error is a property of the scenario, not of
        // time: report the first occurrence per distinct error
        // class, never once per frame (finding: per-frame reporting
        // inflated `count` to the frame count — 300+ per typo).
        report_config_error_once(
            &mut violations.0,
            &mut watched.oracle_error_seen,
            &inv.name,
            &format!("invariant '{}': {why}", inv.name),
            frame,
        );
        return;
    }
    if outcome.matched == 0 {
        // Not necessarily vacuous: the component may spawn later.
        // The post-run audit decides with any-frame observability.
        return;
    }
    watched.matched.insert(inv.name.clone());
    // Held-invariant evidence (the component tier's passing-invariant
    // trace): workload counts plus the nearest-margin sample, folded
    // only for frames where the selector resolved and matched ≥1
    // entity. The margin rides only all-held frames — a held record
    // exists only for passing runs, and the predicate's operator is
    // cached for the collector's direction interpretation.
    // config_error already returned early above, so `all_held`
    // alone gates the margin: a frame with any violation carries
    // no nearest-margin evidence (the held record only exists for
    // passing runs).
    let margin = if outcome.all_held {
        outcome.nearest_margin
    } else {
        None
    };
    held.observe_component_frame(&inv.name, outcome.matched, frame, margin);
    // Numeric arc: the component tier's extrema — min/max across
    // (frames x entities), the resource tier's extrema doctrine
    // extended to the per-entity sweep (strictly smaller/larger
    // replaces, ties keep the earliest frame). Folds every judged
    // frame, hold-state irrelevant — nearest_margin keeps its
    // stricter all-held gate above.
    if let (Some(lo), Some(hi)) = (outcome.sample_min, outcome.sample_max) {
        held.observe_cc_extrema(&inv.name, lo, hi, frame);
    }
    if outcome.all_held {
        // Earliest-holding frame wins: insert only on the first
        // sighting so late frames cannot "restart the clock".
        watched
            .first_held_frame
            .entry(inv.name.clone())
            .or_insert(frame);
    } else if inv.eventually_s.is_none() {
        // Always-mode: report immediately. Eventually-mode misses
        // are judged only at the deadline (post-run audit).
        if let Some((entity, value)) = outcome.example_bad {
            let (path, check, threshold) =
                cc_fields(inv).unwrap_or(("", crate::enums::CheckOp::Le, 0.0));
            violations.0.report(
                crate::rules::Rule::ComponentCheck,
                &inv.name,
                format!(
                    "{}.{} = {value:.3} on entity {entity:?} violates {} {threshold:.3} \
                     (path '{path}')",
                    inv.target_selector
                        .as_ref()
                        .map(|sel| sel.render())
                        .unwrap_or_else(|| "?".to_string()),
                    path,
                    check
                ),
                frame,
            );
        }
    }
}

/// Threshold from the scenario's reserved `value` field. Validated to
/// be a JSON number at load; the Option is defensive only.
pub(crate) fn cc_threshold(inv: &Invariant) -> Option<f64> {
    inv.value.as_ref().and_then(|v| v.as_f64())
}

/// (path, check, threshold) for a component_check invariant, if fully
/// specified (validation guarantees presence).
fn cc_fields(inv: &Invariant) -> Option<(&str, crate::enums::CheckOp, f64)> {
    Some((inv.path.as_deref()?, inv.check?, cc_threshold(inv)?))
}

/// Immutable-phase evaluation of one component_check invariant.
fn eval_one(world: &World, registry: &TypeRegistry, inv: &Invariant) -> CcOutcome {
    let names: Vec<String> = match inv
        .target_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        Some(ns) => ns.to_vec(),
        None => {
            return CcOutcome {
                matched: 0,
                all_held: true,
                example_bad: None,
                nearest_margin: None,
                sample_min: None,
                sample_max: None,
                config_error: Some(
                    "component_check requires a with_component target selector".into(),
                ),
            }
        }
    };
    let Some((path, check, threshold)) = cc_fields(inv) else {
        return CcOutcome {
            matched: 0,
            all_held: true,
            example_bad: None,
            nearest_margin: None,
            sample_min: None,
            sample_max: None,
            config_error: Some(
                "component_check requires 'path', 'check' and a numeric 'value'".into(),
            ),
        };
    };
    // Per-name reflective tiers (union-or-nothing: every name
    // resolves registration + ReflectComponent data — the rule
    // READS component values, so every marker must be readable).
    let mut tiers: Vec<bevy_ecs::reflect::ReflectComponent> = Vec::new();
    for name in &names {
        let registration = match resolve_registration(registry, name, "component") {
            Ok(r) => r,
            Err(why) => {
                return CcOutcome {
                    matched: 0,
                    all_held: true,
                    example_bad: None,
                    nearest_margin: None,
                    sample_min: None,
                    sample_max: None,
                    config_error: Some(why),
                };
            }
        };
        let Some(reflect_component) = registration
            .data::<bevy_ecs::reflect::ReflectComponent>()
            .cloned()
        else {
            return CcOutcome {
                matched: 0,
                all_held: true,
                example_bad: None,
                nearest_margin: None,
                sample_min: None,
                sample_max: None,
                config_error: Some(not_a_reflected_component_message(name)),
            };
        };
        tiers.push(reflect_component);
    }

    let mut outcome = CcOutcome {
        matched: 0,
        all_held: true,
        example_bad: None,
        nearest_margin: None,
        sample_min: None,
        sample_max: None,
        config_error: None,
    };
    // UNION walk: every tier's reflected set, dual-marker entities
    // judged ONCE (first tier that reflects it wins — the
    // name-order tiebreak, deterministic as the authored list).
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for reflect_component in &tiers {
        for entity_ref in world.iter_entities() {
            let Some(reflect) = reflect_component.reflect(entity_ref) else {
                // This entity is not in THIS tier's set — the
                // dedup slot is NOT consumed (membership gates
                // the dedup, review round-1 G2: inserting
                // before the reflect check let tier 1 starve
                // every later tier, silently narrowing the
                // union to its first name in authored order).
                continue;
            };
            if !seen.insert(entity_ref.id()) {
                continue; // dual-marker: already judged.
            }
            outcome.matched += 1;
            // The selector component IDENTIFIES the entity; the numeric
            // leaf may live on it (e.g. a game component with a `hp`
            // field) or on the entity's Transform (the universal spatial
            // component). Try the selector component first, then the
            // spatial fallback — this lets identity components like
            // `Camera3d` select while the check reads `translation.z`.
            // The error names BOTH attempted roots so the author can see
            // which one (or both) failed and on WHICH entity.
            let value = resolve_entity_numeric_path(reflect, &entity_ref, path);
            match value {
                Ok(current) => {
                    // Cross-entity extrema fold: track the smallest
                    // and largest FINITE sample ANY matched entity
                    // presented this frame — the per-frame seed of
                    // the held record's observed_min/observed_max
                    // (the numeric-arc evidence; every judged frame
                    // folds, hold-state irrelevant — the resolved-
                    // never-conflated-with-held doctrine). NaN
                    // comparisons are false, so a NaN at THIS fold
                    // would either seed the per-frame pair with a
                    // poison value (min/max frozen for the frame)
                    // or, worse, one that survives into the held
                    // map and freezes the whole run's arc. Finite
                    // samples only — the observe_closest_approach
                    // doctrine (a non-finite leaf is the oracle's /
                    // violation channel's finding, never held-side
                    // evidence). A `ne` predicate can hold a NaN
                    // value, so a PASSING run can legitimately mix
                    // a NaN sample with finite ones — the NaN is
                    // discarded here, keeping the finite
                    // population's arc.
                    if current.is_finite() {
                        outcome.sample_min = Some(match outcome.sample_min {
                            Some(lo) if current >= lo => lo,
                            _ => current,
                        });
                        outcome.sample_max = Some(match outcome.sample_max {
                            Some(hi) if current <= hi => hi,
                            _ => current,
                        });
                    }
                    if check.holds(current, threshold) {
                        // Nearest-margin tracking: among entities that
                        // held, keep the sample closest to the threshold
                        // — the held record's "how close did it get"
                        // evidence. Violating frames contribute no
                        // margin (the held record only exists for
                        // passing runs).
                        let margin = (current - threshold).abs();
                        if outcome.nearest_margin.is_none_or(|m| margin < m) {
                            outcome.nearest_margin = Some(margin);
                        }
                    } else {
                        outcome.all_held = false;
                        if outcome.example_bad.is_none() {
                            outcome.example_bad = Some((entity_ref.id(), current));
                        }
                    }
                }
                Err(why) => {
                    // Config error: the check as authored cannot be
                    // evaluated for this entity. Reported instead of the
                    // predicate result — but WITHOUT discarding the
                    // witnesses already collected: they are folded into
                    // the message so earlier entities' genuine
                    // violations stay visible.
                    let witness = match outcome.example_bad {
                        Some((entity, value)) => format!(
                            " (among them, entity {entity:?} = {value:.3} violates {} \
                         {threshold:.3})",
                            check
                        ),
                        None => String::new(),
                    };
                    let others = outcome.matched - 1;
                    let other_word = if others == 1 { "entity" } else { "entities" };
                    let violations_note = if outcome.example_bad.is_some() {
                        "with at least one violation"
                    } else {
                        "with no violations"
                    };
                    outcome.config_error = Some(format!(
                        "{why}; note: {others} other matched {other_word} evaluated \
                     fine this frame {violations_note}{witness}"
                    ));
                    outcome.matched = 0;
                    outcome.all_held = true;
                    outcome.sample_min = None;
                    outcome.sample_max = None;
                    return outcome;
                }
            }
        }
    }
    outcome
}

/// Resolve a component type name against the GAME's own registry.
/// Accepts the full registered type path, or the short path (final
/// segment) when it is unambiguous — a short name matching several
/// registered types is rejected loudly instead of silently picking
/// one, because the author's intent would be ambiguous.
///
/// `noun` names WHAT the author was resolving — "component" for
/// per-entity selectors (component_check / nodes_in_bounds),
/// "resource" for reflected resources (resource_check /
/// stagnant_resource). The author of a typo'd resource name must
/// not be told to register a component; the caller owns the noun
/// for the same reason `reflect_numeric_path` takes one.
pub(crate) fn resolve_registration<'a>(
    registry: &'a TypeRegistry,
    name: &str,
    noun: &str,
) -> Result<&'a bevy_reflect::TypeRegistration, String> {
    // Full-path lookup first: registry-keyed, unique by construction.
    if let Some(full) = registry.get_with_type_path(name) {
        return Ok(full);
    }
    // Short-path lookup: only when exactly one registered type has
    // this final path segment.
    let paths: Vec<&bevy_reflect::TypeRegistration> = registry
        .iter()
        .filter(|r| r.type_info().type_path_table().short_path() == name)
        .collect();
    match paths.as_slice() {
        [one] => Ok(*one),
        [] => {
            let mut msg = format!(
                "unknown {noun} '{name}' — not registered in this game's TypeRegistry \
                 ({noun}s need #[derive(Reflect)] and App::register_type, or the name \
                 must be the full registered type path)"
            );
            // Did-you-mean: the short-name scan above is exact-match
            // only, so "Time" is technically "unknown" (not
            // "ambiguous") even though Time<()>, Time<Real>,
            // Time<Virtual> and Time<Fixed> are all sitting right
            // there. Typos ("Kils" for "Kills", "Playre" for
            // "Player") get a Levenshtein ≤ 2 suggestion — the same
            // capped-distance helper the config validator uses for
            // key/button names — with a substring fallback for
            // prefixes and truncations ("Kill" for "Kills"). Purely
            // advisory: resolution semantics never change.
            let shorts: Vec<String> = registry
                .iter()
                .map(|r| r.type_info().type_path_table().short_path().to_string())
                .collect();
            // A full path that failed lookup may be a full-path TYPO
            // (`my_game::Reserve` for `my_game::Reservoir`) — the
            // error message itself recommends full paths, so leaving
            // them suggestion-less is worse than odd. Compare the
            // FINAL SEGMENT against the registered short names the
            // same way; a module typo (`my_gane::Reservoir`) matches
            // by segment and still suggests. When the queried name is
            // a full path, a correct full-path suggestion beats a
            // bare short name — offer the full path of the best
            // candidate. Generic ARGS are stripped before segment
            // extraction (`Time<…Virtuall>` probes as `Time`, not
            // `Virtuall>`) so the suggestion is the CONTAINER — the
            // container's spelling is the only string an author can
            // paste back into the field verbatim; the argument alone
            // is not a valid resource name.
            let base = match name.find('<') {
                Some(open) => &name[..open],
                None => name,
            };
            let (probe, full_probe) = match base.rsplit_once("::") {
                Some((_, last)) => (last, true),
                None => (base, false),
            };
            let full_for = |short: &str| {
                registry
                    .iter()
                    .find(|r| r.type_info().type_path_table().short_path() == short)
                    .map(|r| r.type_info().type_path_table().path().to_string())
                    .unwrap_or_else(|| short.to_string())
            };
            // Prefix/truncation first: a name that is a PREFIX of
            // several registered types ("Time" for Time<()>,
            // Time<Real>, …) is best served by listing those exact
            // generic spellings — an unrelated Levenshtein near-match
            // ("Timer") would shadow the author's real target. Rank
            // candidates that START with the probe ahead of mere
            // containment ("Time" lists the Time<...> containers
            // before Timer/TimedAnimationEvent), so the take-cap
            // spends its slots on the closest kin.
            let mut similar: Vec<String> = shorts
                .iter()
                .filter(|short| short.contains(probe))
                .cloned()
                .collect();
            // Rank: candidates whose OWN name segment (container name
            // — after the last `::`, before any `<args>`) matches the
            // probe exactly (`Time<...>` for probe "Time") outrank
            // longer names that merely extend it ("Timer",
            // "TimedAnimationEvent") — the author who typed `Time`
            // means a Time, and the generic spellings are the exact
            // strings to paste. Registry order breaks ties (stable
            // sort).
            fn own_segment(s: &str) -> &str {
                let container = s.split('<').next().unwrap_or(s);
                container.rsplit("::").next().unwrap_or(container)
            }
            similar.sort_by_key(|short| own_segment(short) != probe);
            similar.truncate(4);
            if !similar.is_empty() {
                let shown: Vec<String> = if full_probe {
                    similar.iter().map(|s| full_for(s)).collect()
                } else {
                    similar
                };
                msg.push_str(&format!(
                    "; known similar registered types: {}",
                    shown.join(", ")
                ));
            } else if let Some(best) = crate::scenario::suggest_similar(probe, &shorts) {
                // Pure typo ("Kils" for "Kills"): no substring hit,
                // but the capped-distance helper the config
                // validator uses for keys/buttons catches it.
                let best = if full_probe { full_for(&best) } else { best };
                msg.push_str(&format!("; did you mean '{best}'?"));
            }
            Err(msg)
        }
        many => {
            let full: Vec<String> = many
                .iter()
                .map(|r| r.type_info().type_path_table().path().to_string())
                .collect();
            Err(format!(
                "{noun} short name '{name}' is ambiguous among {} registered types — \
                 use the full type path (one of: {})",
                full.len(),
                full.join(", ")
            ))
        }
    }
}

/// Extract a numeric leaf from a reflected value via a dotted
/// reflect path (`translation.z`, `health`, `velocity.x`). Floats
/// widen to f64; integers convert losslessly; any other leaf type is
/// an error — never silently coerced to a number.
///
/// `noun` names WHAT the path resolves against in the error message —
/// "component" for per-entity component roots (component_check and
/// the with_component bounds recorder), "resource" for reflected
/// resources (resource_check / stagnant_resource). Dogfood finding:
/// resource_check errors used to say "does not resolve on this
/// component" — true for two of the three call sites, misleading for
/// the resource ones. The caller owns the noun; there is no
/// blanket default to drift again.
/// The message the run's oracles emit when the game has no
/// AppTypeRegistry, parameterized by the tier of checks it makes
/// impossible. One builder shared by every emitter (resource oracle,
/// component oracle, bounds recorder, lint's registry probe) so the
/// wording cannot drift between them. `tier` phrases to complete
/// "the game has no AppTypeRegistry: {tier} are impossible …" —
/// e.g. "reflected resource checks", "with_component bounds checks".
pub(crate) fn no_atr_message(tier: &str) -> String {
    format!(
        "the game has no AppTypeRegistry: {tier} are \
         impossible (register types with App::register_type)"
    )
}

/// The message for a type that IS registered but lacks component
/// reflection data. Shared by the component oracle, the stagnation
/// walker, occupancy's defensive gate and lint's registry probe so
/// the wording cannot drift.
pub(crate) fn not_a_reflected_component_message(name: &str) -> String {
    format!(
        "type '{name}' is registered in the game's TypeRegistry but is not a \
         reflected component (missing ReflectComponent data — add \
         #[reflect(Component)] alongside #[derive(Reflect)], then \
         App::register_type. The value-reading rules (component_check, \
         entity_stagnation) and occupancy_cap's defensive gate need this \
         attribute; the marker-membership rules (pairwise_separation, \
         forbidden_region, nodes_in_bounds, spawn_safety, \
         derived_transform_consistency) accept the registration alone)"
    )
}

/// Definite resolution of an entity_stagnation watch path against
/// the registry — NO live instance needed. Walks the path's static
/// type information: struct fields via `StructInfo::field`, enum
/// VARIANT names via `EnumInfo::variant` (the variant-qualified
/// path `state.Queued.waited` walks component field `state` →
/// variant `Queued` → field `waited`), and struct-variant fields
/// via `StructVariantInfo::field`. This is leaf_where's safety
/// hinge: a variant typo in either `watch_path` or `leaf_where`
/// is a CONFIG error caught at probe time, never a silent
/// "never true" that masquerades as a passing workload fact. A
/// path that resolves here can STILL fail per-instance at run
/// time (an entity whose enum currently holds a different
/// variant) — that is the leaf_where precondition, not an error.
/// Static probe for a tracks leaf path: walk the dotted path
/// against a component's reflect TYPE INFO without a live
/// instance, supporting BOTH named-field descent (structs,
/// struct variants) and NUMERIC INDEX descent (tuple structs
/// — the `0.translation.x` shape on GlobalTransform, the pile
/// form's native leaf). This is `probe_entity_watch_path`'s
/// tracks sibling: same registry machinery, same definite-
/// error-only doctrine (a typo here would otherwise
/// masquerade as "never agreed" for a whole run), widened for
/// index segments because the follower leaf's canonical home
/// is a tuple-struct field.
pub(crate) fn probe_tracks_leaf_path(
    registry: &TypeRegistry,
    component: &str,
    path: &str,
) -> Result<(), String> {
    use bevy_reflect::TypeInfo;
    let registration = resolve_registration(registry, component, "component")?;
    let mut ty: &TypeInfo = registration.type_info();
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Err(format!(
            "tracks leaf path '{path}' is empty — a blank path \
             resolves the component root, never a watchable leaf"
        ));
    }
    let mut i = 0;
    while i < segments.len() {
        let segment = segments[i];
        // Numeric index: tuple-struct (or tuple) field descent.
        if let Ok(index) = segment.parse::<usize>() {
            match ty {
                TypeInfo::TupleStruct(info) => {
                    let Some(field) = info.field_at(index) else {
                        return Err(format!(
                            "tracks leaf path '{path}' does not resolve on \
                             component '{component}': tuple struct has no \
                             field at index {index} (arity: {})",
                            info.field_len()
                        ));
                    };
                    let Some(next) = field.type_info() else {
                        return Err(format!(
                            "tracks leaf path '{path}': field '{index}' on \
                             component '{component}' carries no static type \
                             information — its leaf cannot be resolved at \
                             probe time"
                        ));
                    };
                    ty = next;
                    i += 1;
                }
                other => {
                    return Err(format!(
                        "tracks leaf path '{path}' does not resolve on \
                         component '{component}': index segment '{segment}' \
                         descends into a {}, which carries no indexed fields \
                         — use a named field",
                        match other {
                            TypeInfo::Struct(_) => "struct",
                            TypeInfo::Enum(_) => "enum",
                            TypeInfo::Tuple(_) =>
                                "tuple (not yet probed: \
                             tuples appear only on unregistered local values)",
                            _ => "non-composite value",
                        }
                    ));
                }
            }
            continue;
        }
        match ty {
            TypeInfo::Struct(info) => {
                let Some(field) = info.field(segment) else {
                    return Err(format!(
                        "tracks leaf path '{path}' does not resolve on \
                         component '{component}': struct has no field named \
                         '{segment}' (fields: {})",
                        info.field_names().join(", ")
                    ));
                };
                let Some(next) = field.type_info() else {
                    return Err(format!(
                        "tracks leaf path '{path}': field '{segment}' on \
                         component '{component}' carries no static type \
                         information — its leaf cannot be resolved at probe time"
                    ));
                };
                ty = next;
                i += 1;
            }
            TypeInfo::TupleStruct(info) => {
                return Err(format!(
                    "tracks leaf path '{path}' does not resolve on \
                     component '{component}': segment '{segment}' names a \
                     field on a tuple struct, which carries unnamed fields — \
                     address it by index (0..{})",
                    info.field_len()
                ));
            }
            TypeInfo::Enum(info) => {
                let Some(variant) = info.variant(segment) else {
                    return Err(format!(
                        "tracks leaf path '{path}' does not resolve on \
                         component '{component}': enum '{}' has no variant \
                         named '{segment}' (variants: {})",
                        ty.type_path(),
                        info.iter()
                            .map(|v| v.name().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                };
                if i + 1 == segments.len() {
                    return Ok(());
                }
                let struct_variant = variant.as_struct_variant().map_err(|_| {
                    format!(
                        "tracks leaf path '{path}' resolves into variant \
                         '{segment}', which is not a struct variant — only \
                         struct variants carry named fields to continue the \
                         path"
                    )
                })?;
                let next_segment = segments[i + 1];
                let Some(field) = struct_variant.field(next_segment) else {
                    return Err(format!(
                        "tracks leaf path '{path}' does not resolve on \
                         component '{component}': variant '{segment}' has \
                         no field named '{next_segment}' (fields: {})",
                        struct_variant.field_names().join(", ")
                    ));
                };
                let Some(next) = field.type_info() else {
                    return Err(format!(
                        "tracks leaf path '{path}': field '{next_segment}' \
                         inside variant '{segment}' carries no static type \
                         information — its leaf cannot be resolved at probe \
                         time"
                    ));
                };
                ty = next;
                i += 2;
            }
            other => {
                return Err(format!(
                    "tracks leaf path '{path}' does not resolve on \
                     component '{component}': segment '{segment}' descends \
                     into a {}, which carries no named fields or variants — \
                     the path cannot continue",
                    match other {
                        TypeInfo::Tuple(_) => "tuple",
                        TypeInfo::List(_) => "list",
                        TypeInfo::Array(_) => "array",
                        TypeInfo::Map(_) => "map",
                        TypeInfo::Set(_) => "set",
                        TypeInfo::Opaque(_) => "leaf value",
                        TypeInfo::Struct(_) | TypeInfo::Enum(_) | TypeInfo::TupleStruct(_) => {
                            unreachable!()
                        }
                    }
                ));
            }
        }
    }
    Ok(())
}

/// Fallback-aware wrapper: probe a tracks leaf path against the
/// SELECTOR COMPONENT first, falling back to Transform — the
/// exact resolution doctrine `resolve_entity_numeric_path`
/// enforces at run time, mirrored at probe time. A path that
/// fails on BOTH roots is a definite authoring error naming
/// both attempted roots (the shared-message doctrine); a path
/// that fails on the component but resolves on Transform is
/// the LEGAL fallback form (e.g. leader_path "translation.x"
/// with a marker component that carries no such field).
pub(crate) fn probe_tracks_leaf_with_fallback(
    registry: &TypeRegistry,
    component: &str,
    path: &str,
) -> Result<(), String> {
    match probe_tracks_leaf_path(registry, component, path) {
        Ok(()) => Ok(()),
        Err(component_err) => match probe_tracks_leaf_path(registry, "Transform", path) {
            Ok(()) => Ok(()),
            Err(tf_err) => match probe_tracks_leaf_path(registry, "GlobalTransform", path) {
                // Third tier (tracks-only): the composed axis —
                // the locked pile authoring names the sprite
                // marker on both sides, so the composed leaf
                // (`0.translation.x`) reaches only through the
                // entity's GlobalTransform. Order-preserving:
                // only paths that failed BOTH prior tiers reach
                // this arm; the two-tier error strings stand.
                Ok(()) => Ok(()),
                Err(gt_err) => Err(format!(
                    "path '{path}' resolves on neither the selector \
                     component ({component_err}), nor the entity's \
                     Transform ({tf_err}), nor the entity's \
                     GlobalTransform ({gt_err})"
                )),
            },
        },
    }
}

pub(crate) fn probe_entity_watch_path(
    registry: &TypeRegistry,
    component: &str,
    path: &str,
) -> Result<(), String> {
    // SECOND TIER (the tracks/resolve_entity_numeric_path doctrine,
    // mirrored for the stagnation watch): a path that fails on the
    // selector component falls back to the ENTITY'S Transform before
    // rejecting — so a marker whose reflect data is a constant (bone
    // tags like AnimationTargetId — a UUID that never changes) can
    // still author "the selected entities' POSES must churn"
    // (watch_path: "rotation"). Probe-first on the component keeps
    // every existing scenario's resolution — and error string —
    // byte-identical.
    let registration = resolve_registration(registry, component, "component")?;
    probe_watch_path_on_type(registration.type_info(), path, component).or_else(|component_err| {
        let tf_info = <Transform as bevy_reflect::Typed>::type_info();
        probe_watch_path_on_type(tf_info, path, "Transform (the entity's)").map_err(|tf_err| {
            format!(
                "watch path '{path}' resolves on neither the selector \
                         component ({component_err}) nor the entity's \
                         Transform ({tf_err})"
            )
        })
    })
}

/// The registry probe half of the watch-path resolution: the same
/// segment walk the live scoped_watch_leaf performs, but on STATIC
/// type information, so a typo dies at lint instead of starving
/// the recorder into silence.
fn probe_watch_path_on_type(
    ty_start: &'static bevy_reflect::TypeInfo,
    path: &str,
    component: &str,
) -> Result<(), String> {
    use bevy_reflect::TypeInfo;
    let mut ty: &TypeInfo = ty_start;
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    if segments.is_empty() {
        return Err(format!(
            "watch path '{path}' is empty — a blank path resolves the \
             component root, never a watchable leaf"
        ));
    }
    // Manual index loop: an ENUM segment consumes TWO segments (the
    // variant name and the field inside it), which a for-loop
    // cannot express.
    let mut i = 0;
    while i < segments.len() {
        let segment = segments[i];
        match ty {
            TypeInfo::Struct(info) => {
                let Some(field) = info.field(segment) else {
                    return Err(format!(
                        "watch path '{path}' does not resolve on component \
                         '{component}': struct has no field named '{segment}' \
                         (fields: {})",
                        info.field_names().join(", ")
                    ));
                };
                let Some(next) = field.type_info() else {
                    return Err(format!(
                        "watch path '{path}': field '{segment}' on component \
                         '{component}' carries no static type information — \
                         its leaf cannot be resolved at probe time"
                    ));
                };
                ty = next;
                i += 1;
            }
            TypeInfo::Enum(info) => {
                let Some(variant) = info.variant(segment) else {
                    return Err(format!(
                        "watch path '{path}' does not resolve on component \
                         '{component}': enum '{}' has no variant named \
                         '{segment}' (variants: {})",
                        ty.type_path(),
                        info.iter()
                            .map(|v| v.name().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                };
                // The variant name itself can be the watch leaf
                // (`watch_path: "state" == leaf_where's variant) —
                // resolved, nothing more to descend.
                if i + 1 == segments.len() {
                    return Ok(());
                }
                // Continue INSIDE the variant: only struct variants
                // carry named fields — the same constraint the live
                // path resolver enforces on enum field access.
                let struct_variant = variant.as_struct_variant().map_err(|_| {
                    format!(
                        "watch path '{path}' resolves into variant \
                         '{segment}', which is not a struct variant — only \
                         struct variants carry named fields to continue the \
                         path"
                    )
                })?;
                let next_segment = segments[i + 1];
                let Some(field) = struct_variant.field(next_segment) else {
                    return Err(format!(
                        "watch path '{path}' does not resolve on component \
                         '{component}': variant '{segment}' has no field named \
                         '{next_segment}' (fields: {})",
                        struct_variant.field_names().join(", ")
                    ));
                };
                let Some(next) = field.type_info() else {
                    return Err(format!(
                        "watch path '{path}': field '{next_segment}' inside \
                         variant '{segment}' carries no static type \
                         information — its leaf cannot be resolved at probe \
                         time"
                    ));
                };
                ty = next;
                i += 2;
            }
            other => {
                return Err(format!(
                    "watch path '{path}' does not resolve on component \
                     '{component}': segment '{segment}' descends into a {}, \
                     which carries no named fields or variants — the path \
                     cannot continue",
                    match other {
                        TypeInfo::TupleStruct(_) => "tuple struct",
                        TypeInfo::Tuple(_) => "tuple",
                        TypeInfo::List(_) => "list",
                        TypeInfo::Array(_) => "array",
                        TypeInfo::Map(_) => "map",
                        TypeInfo::Set(_) => "set",
                        TypeInfo::Opaque(_) => "leaf value",
                        TypeInfo::Struct(_) | TypeInfo::Enum(_) => unreachable!(),
                    }
                ));
            }
        }
    }
    Ok(())
}

/// Resolve a numeric path on a matched entity: selector component
/// first, Transform fallback — the doctrine BOTH the run's
/// component oracle and lint's registry probe follow, extracted so
/// the message (which names both attempted roots AND the entity)
/// cannot drift between them.
pub(crate) fn resolve_entity_numeric_path(
    reflect: &dyn bevy_reflect::Reflect,
    entity_ref: &bevy_ecs::world::EntityRef,
    path: &str,
) -> Result<f64, String> {
    reflect_numeric_path(reflect, path, "component").or_else(|selector_err| {
        let tf_result = entity_ref
            .get::<Transform>()
            .map(|t| t as &dyn bevy_reflect::Reflect)
            .ok_or_else(|| format!("entity {:?} has no Transform", entity_ref.id()))
            .and_then(|tf| reflect_numeric_path(tf, path, "component"));
        match tf_result {
            Err(tf_err) => Err(format!(
                "path '{path}' resolves on neither the selector component \
                 ({selector_err}) nor the entity's Transform ({tf_err}) \
                 [entity {:?}]",
                entity_ref.id()
            )),
            ok => ok,
        }
    })
}

pub(crate) fn reflect_numeric_path(
    root: &dyn bevy_reflect::Reflect,
    path: &str,
    noun: &str,
) -> Result<f64, String> {
    use bevy_reflect::GetPath;
    let leaf: &dyn bevy_reflect::PartialReflect = root
        .reflect_path(path)
        .map_err(|e| format!("path '{path}' does not resolve on this {noun}: {e}"))?;
    // Integer leaves: any width converts losslessly to f64 for the
    // magnitudes games use (up to 2^53).
    macro_rules! int_leaf {
        ($($t:ty),*) => { $(
            if let Some(v) = leaf.try_downcast_ref::<$t>() {
                return Ok(*v as f64);
            }
        )* };
    }
    if let Some(v) = leaf.try_downcast_ref::<f32>() {
        Ok(*v as f64)
    } else if let Some(v) = leaf.try_downcast_ref::<f64>() {
        Ok(*v)
    } else {
        int_leaf!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize);
        Err(format!(
            "path '{path}' resolves to non-numeric type '{}' — checks over \
             this {noun} compare numeric leaves only",
            leaf.reflect_type_path()
        ))
    }
}

/// Post-run audit for `component_check` invariants, called by the
/// driver before the violation snapshot is finalized. Returns the
/// entries to append (already-shaped `ViolationEntry`s, same shape as
/// the driver's own post-run guards). Judges with any-frame
/// observability (mirrors the vacuous_run guard):
///
/// - An invariant that matched zero entities across the WHOLE run is
///   vacuous: it proved nothing (reported per invariant, under the
///   invariant's name, as vacuous_invariant).
/// - An `eventually_s` invariant that never held for all matched
///   entities at once missed its deadline: reported as a
///   component_check violation.
pub fn audit_component_checks(
    invariants: &[Invariant],
    watched: &WatchedInvariants,
    tps: u64,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants.iter().filter(|i| {
        i.rule == InvariantRule::ComponentCheck
            || (i.rule == InvariantRule::NodesInBounds
                && i.target_selector
                    .as_ref()
                    .is_some_and(|sel| sel.component_names().is_some()))
    }) {
        // A config/resolution error was already reported during the
        // run (oracle_error, gating). Emitting a vacuous or deadline
        // entry here would blame the game for an author-side or
        // evaluability problem — contradictory report noise.
        if watched.config_errored.contains(&inv.name) {
            continue;
        }
        if !watched.matched.contains(&inv.name) {
            // If the run ALSO never had any observable entity, the
            // driver's run-level guard already reported every
            // invariant as vacuous: report the component_check one
            // anyway (named target), matching that guard's behavior
            // of reporting per invariant name.
            entries.push(vacuous_entry(&inv.name, last_frame));
            continue;
        }
        if let Some(deadline_s) = inv.eventually_s {
            let deadline_frames = (deadline_s * tps as f32).ceil() as u64;
            // The deadline is the temporal bound the author wrote:
            // satisfaction requires the predicate to have first held
            // for all matched entities AT or BEFORE this frame —
            // holding "sometime before the run ends" is NOT enough.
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
                    rule: crate::rules::Rule::ComponentCheck.into(),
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
    entries
}

fn vacuous_entry(name: &str, last_frame: u64) -> crate::state::ViolationEntry {
    crate::state::ViolationEntry {
        rule: crate::rules::Rule::VacuousInvariant.into(),
        target: name.to_string(),
        first_frame: 0,
        last_frame,
        count: 1,
        detail: format!(
            "invariant '{name}' matched zero entities over the whole run; \
             the check proves nothing until there is something to check"
        ),
        last_detail: format!("invariant '{name}' matched zero entities"),
        meta: None,
        issue: None,
    }
}
