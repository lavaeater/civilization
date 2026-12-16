//! Invariant evaluation: read scenario invariants, run checks, report violations.
//!
//! Two rules are wired:
//! - `nodes_in_bounds` (scheduled system): AABB check on every entity
//!   with a Transform.
//! - `component_check` (driver-loop RECORDER, not a scheduled system):
//!   a numeric comparison on a reflected component field across the
//!   entities selected by registered type name — the authored-intent
//!   oracle ("holding KeyW must drive the camera forward"). It runs
//!   after `app.update()` in the driver loop (same doctrine as the
//!   replay/digest recorders): `&World` cannot be combined with
//!   `ResMut<RunViolations>` in one system, and no schedule placement
//!   can guarantee ordering after all of the game's own systems.
//! - `resource_check` (driver-loop RECORDER): the resource sibling
//!   of `component_check` — the same predicate vocabulary, applied to
//!   a numeric leaf of a named reflected RESOURCE. Resources are
//!   game-wide singletons (scores, economies, clocks), so there is
//!   exactly one value per frame, never a per-entity sweep.
//! - `stagnant_resource` (driver-loop RECORDER): the rate-form
//!   liveness invariant — a watched leaf on a reflected resource must
//!   change at least once per `window_s` DRIVER-LEAF units while the
//!   driver leaf strictly advances. A scoreboard frozen on a running
//!   match clock is a livelock (a 0–0 scoreboard), and no
//!   change/state oracle can see it: the world churns, the clock
//!   advances, only the VALUE under judgment stands still. The window
//!   is measured in the DRIVER LEAF'S OWN UNITS (a match clock in
//!   seconds makes `window_s` literal seconds of game time) — the
//!   harness never converts through `tps`, so FixedUpdate-heavy or
//!   time-scale-warped games measure honestly in their own clock.
//!
//! Vacuity is NOT checked here: like the run-level `vacuous_run` rule,
//! it must be judged with any-frame observability (a game whose
//! entities spawn after frame 0 — loading screens — is NOT vacuous),
//! so the driver reports it after the run ends.

use bevy_ecs::prelude::*;
use bevy_ecs::reflect::AppTypeRegistry;
use bevy_reflect::TypeRegistry;
use bevy_transform::prelude::Transform;

use crate::driver::{RunState, RunViolations};
use crate::enums::{InvariantRule, TargetSelector};
use crate::scenario::Invariant;

/// Report a static authoring failure (`oracle_error`) once per
/// distinct error class, folding recurrence into the entry instead
/// of inflating `count` (observed: one typo'd path produced
/// `count: 300` on a 5 s run — the mechanism behind a 1200-count
/// report on a 20 s run elsewhere). A config error is a property of
/// the SCENARIO, not of time: `count` stays 1 and the entry's
/// `last_frame` advances so the report still shows the failure's
/// full span.
///
/// `error_class` is the message with dynamic values elided (digits,
/// entity ids, frames — the interpolations that differ between
/// frames of the SAME mistake) via [`error_class_of`]. Words, path
/// strings, type names and punctuation carry the mistake's
/// identity, so two genuinely different mistakes on one invariant
/// stay two findings, each reported once.
fn report_config_error_once(
    violations: &mut crate::state::Violations,
    seen: &mut std::collections::HashSet<String>,
    inv_name: &str,
    detail: &str,
    frame: u64,
) {
    let key = format!("{inv_name}\u{1}{}", error_class_of(detail));
    if !seen.insert(key) {
        // Recurrence of the same error class: fold. Push last_frame
        // forward so the entry spans the failure; leave count and
        // first_detail alone — they already tell the story once.
        if let Some(entry) = violations.entries.get_mut(&(
            crate::rules::Rule::OracleError.name().to_string(),
            inv_name.to_string(),
        )) {
            entry.last_frame = entry.last_frame.max(frame);
        }
        return;
    }
    violations.report(
        crate::rules::Rule::OracleError,
        inv_name,
        detail.to_string(),
        frame,
    );
}

/// Elide the dynamic interpolations from an `oracle_error` detail so
/// the SAME authoring mistake produces ONE error class across the
/// frames it recurs on (the dedup key for
/// [`report_config_error_once`]). Digits (numbers, thresholds,
/// offsets), entity ids and frame indices all vary between frames
/// of one mistake; words, path strings, type names and punctuation
/// carry the mistake's identity. Alphabetic tokens are preserved
/// exactly; every maximal run of digits becomes a single `#`
/// placeholder (so `entity 3v1` and `entity 12v4` are one class,
/// while any word difference yields a different class).
fn error_class_of(detail: &str) -> String {
    let mut class = String::with_capacity(detail.len());
    let mut in_digits = false;
    for c in detail.chars() {
        if c.is_ascii_digit() {
            if !in_digits {
                class.push('#');
                in_digits = true;
            }
        } else {
            in_digits = false;
            class.push(c);
        }
    }
    class
}

/// Evaluate the `nodes_in_bounds` invariants each frame. The
/// `component_check` invariants are evaluated by
/// [`record_component_checks`] in the driver loop; this system skips
/// them (they never reached the schedule-only path — validation
/// rejects a component_check without a component selector).
pub fn evaluate_invariants_system(
    state: Res<RunState>,
    mut violations: ResMut<RunViolations>,
    invariants: Res<ScenarioInvariants>,
    // Optional: the driver initializes the accumulator, but an App
    // driven outside `run_scenario` (manual test setups) may lack it.
    // A missing accumulator must not crash the judge — held
    // evidence is additive, never load-bearing.
    mut held: Option<ResMut<crate::held::HeldBookkeeping>>,
    q_all: Query<(Entity, &Transform)>,
) {
    for inv in &invariants.0 {
        if inv.rule != InvariantRule::NodesInBounds {
            continue;
        }
        let selector = inv.target_selector.clone().unwrap_or_default();
        match selector {
            TargetSelector::All => {
                let held = held.as_deref_mut();
                evaluate_bounds(inv, state.frame, &mut violations, held, &mut q_all.iter());
            }
            TargetSelector::WithComponent { .. } => {
                // Handled by the driver-loop recorder
                // [`record_bounds_with_component`]: resolving a
                // component TYPE NAME dynamically requires `&World`
                // registry access, which cannot coexist with
                // `ResMut<RunViolations>` in one system (same doctrine
                // as the component_check recorder).
                continue;
            }
            TargetSelector::WithComponentAny { .. } => {
                // Same driver-loop recorder doctrine as the single-
                // name form: the recorder walks union names through
                // the identical resolve_registration + ComponentId
                // path.
                continue;
            }
        }
    }
}

/// Evaluate a single bounds invariant.
fn evaluate_bounds(
    inv: &Invariant,
    frame: u64,
    violations: &mut RunViolations,
    held: Option<&mut crate::held::HeldBookkeeping>,
    transforms: &mut dyn Iterator<Item = (Entity, &Transform)>,
) {
    let min_x = inv.min_x.unwrap_or(-1000.0);
    let max_x = inv.max_x.unwrap_or(1000.0);
    let min_y = inv.min_y.unwrap_or(-1000.0);
    let max_y = inv.max_y.unwrap_or(1000.0);
    let min_z = inv.min_z.unwrap_or(-1000.0);
    let max_z = inv.max_z.unwrap_or(1000.0);
    let mut judged = 0usize;
    for (entity, transform) in transforms {
        judged += 1;
        let t = transform.translation;
        let out =
            t.x < min_x || t.x > max_x || t.y < min_y || t.y > max_y || t.z < min_z || t.z > max_z;
        if out {
            violations.0.report(
                inv.rule.as_rule(),
                &inv.name,
                format!(
                    "entity {:?} out of bounds [{:.2},{:.2}]×[{:.2},{:.2}]×[{:.2},{:.2}]: ({:.2},{:.2},{:.2})",
                    entity, min_x, max_x, min_y, max_y, min_z, max_z, t.x, t.y, t.z
                ),
                frame,
            );
        }
    }
    // Held-invariant evidence (the component tier's passing trace):
    // the judge's workload for this frame — counted only when the
    // scope judged something, matching the with_component recorder's
    // existence semantics. Absent accumulator ⇒ no evidence, no
    // crash (additive, never load-bearing).
    if judged > 0 {
        if let Some(held) = held {
            held.observe_component_frame(&inv.name, judged, frame, None);
        }
    }
}

/// Resource carrying the scenario's invariants into the run loop.
#[derive(Resource)]
pub struct ScenarioInvariants(pub Vec<Invariant>);

/// Bookkeeping for `component_check` invariants across frames, kept
/// as a resource so the driver's post-run audit can judge vacuity
/// and deadlines with any-frame observability:
/// - `matched`: the selector matched at least one entity at some
///   frame during the run. An invariant that never matched anything
///   is vacuous — it proves nothing (the vacuous_invariant guard).
/// - `first_held_frame`: the first frame the predicate held for ALL
///   matched entities simultaneously. `eventually_s` invariants are
///   satisfied by this happening within the deadline (frames), not
///   merely before the run ends.
/// - `config_errored`: the invariant hit a resolution/config failure
///   at some frame (already reported as `oracle_error`). The audit
///   must NOT also emit vacuous/deadline entries for such an
///   invariant: those would tell a contradictory story (blaming the
///   game for what is an oracle-evaluability failure).
#[derive(Resource, Default)]
pub struct WatchedInvariants {
    /// Invariant name → matched ≥1 entity at least one frame.
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → frame the predicate first held for every
    /// matched entity (drives `eventually_s` satisfaction; the entry
    /// is inserted once, at the earliest such frame).
    pub first_held_frame: std::collections::HashMap<String, u64>,
    /// Invariant name → the run saw a config/resolution error for
    /// this invariant (drives audit-entry suppression; the
    /// `oracle_error` itself is reported during the run).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup
    /// that keeps static authoring failures from inflating `count`
    /// to the frame count. Recorded via the shared report-once
    /// helper for `oracle_error` entries.
    pub oracle_error_seen: std::collections::HashSet<String>,
}

/// One frame's evaluation result for a single `component_check`
/// invariant. Computed in the immutable (read-only world) phase; the
/// mutation phase turns it into bookkeeping and violations. Carrying
/// the outcome as owned data is what lets the read phase end all
/// world borrows before violations are written.
struct CcOutcome {
    /// Entities matched by the selector this frame.
    matched: usize,
    /// Whether the predicate held for every matched entity this frame.
    all_held: bool,
    /// First violating (entity, value) witness this frame, if any.
    example_bad: Option<(Entity, f64)>,
    /// Nearest-margin HOLDING sample this frame: the smallest
    /// |value − threshold| among matched entities whose predicate
    /// held — the "how close did any judged entity come to
    /// violating" evidence a passing run's held record reports.
    /// `None` when any entity violated (a held record only exists
    /// for passing runs, so violating frames contribute no
    /// nearest-margin evidence) or when no entity held.
    nearest_margin: Option<f64>,
    /// Per-frame cross-entity leaf extrema: the smallest and
    /// largest numeric value any matched entity presented this
    /// frame (None when nothing matched). Feeds the held record's
    /// observed_min/observed_max — the component tier's numeric
    /// arc, folded across (frames x entities) by
    /// [`HeldBookkeeping`](crate::held::HeldBookkeeping) with the
    /// earliest-frame-tie doctrine. Unlike `nearest_margin`, this
    /// folds EVERY judged frame regardless of hold-state: the
    /// extrema describe the OBSERVED series (the module's
    /// resolved-never-conflated-with-held doctrine), so a passing
    /// eventually_s run can disclose a pre-crossing dip below the
    /// threshold — the same honesty the pairwise
    /// closest_approach field practices.
    sample_min: Option<f64>,
    /// The high half of `sample_min`'s pair.
    sample_max: Option<f64>,
    /// Configuration/resolution failure (unknown component, bad
    /// path, non-numeric leaf...): reported instead of the check.
    config_error: Option<String>,
}

/// Driver-loop recorder for `nodes_in_bounds` invariants with a
/// `with_component` selector: same doctrine as
/// [`record_component_checks`] — the selector names a component TYPE
/// that must be resolved dynamically against the game's registry,
/// which needs `&World` and cannot coexist with
/// `ResMut<RunViolations>` in a scheduled system.
///
/// Frames where the named component is absent or unresolved do not
/// count; vacuity is judged by the post-run audit
/// ([`audit_component_checks`]) with any-frame observability.
pub fn record_bounds_with_component(world: &mut World, frame: u64) {
    // Clone the relevant invariants out so no world borrow survives
    // the phase split below (read phase: &World; write phase: &mut).
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| {
                    i.rule == InvariantRule::NodesInBounds
                        && i.target_selector
                            .as_ref()
                            .is_some_and(|sel| sel.component_names().is_some())
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut watched: Mut<WatchedInvariants>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                watched.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("with_component bounds checks");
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

    // Read phase (all world access immutable; registry guard lives
    // only as long as the outcome data below is owned).
    let registry = atr.0.read();
    // Per invariant: (config error, checkable-entity count, out-of-
    // bounds witnesses). `checkable` — entities carrying the named
    // component AND a Transform — drives vacuity judgment in the
    // audit; it is tracked INDEPENDENTLY of witnesses so an invariant
    // whose scope held the whole run is not misjudged as vacuous.
    type BoundsFinding<'a> = (
        &'a Invariant,
        Option<String>,
        usize,
        Vec<(Entity, [f32; 3])>,
    );
    let mut findings: Vec<BoundsFinding> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        // Both component-scoped forms enumerate the UNION of their
        // resolved sets (single name = one-element union). Any
        // unresolvable name is a config error for the whole
        // invariant — union-or-nothing (the load-time doctrine);
        // a name registered but never instantiated contributes
        // zero entities (not vacuous if another name matched).
        let names: Vec<String> = match inv
            .target_selector
            .as_ref()
            .and_then(|sel| sel.component_names())
        {
            Some(ns) => ns.to_vec(),
            None => continue, // `all` shape handled elsewhere; unreachable here.
        };
        let bounds = bounds_of(inv);
        let mut config_error: Option<String> = None;
        let mut checkable = 0usize;
        let mut witnesses: Vec<(Entity, [f32; 3])> = Vec::new();
        let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
            std::collections::HashSet::new();
        'names: for name in &names {
            let type_reg = match resolve_registration(&registry, name, "component") {
                Ok(t) => t,
                Err(problem) => {
                    config_error = Some(problem);
                    break 'names;
                }
            };
            let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) else {
                // This name is registered but not instantiated — it
                // contributes zero entities this frame; other names
                // still may (see BN-r: never silently DROP a name at
                // resolution; here resolution succeeded).
                continue;
            };
            for archetype in world.archetypes().iter() {
                if !archetype.components().contains(&component_id) {
                    continue;
                }
                for entry in archetype.entities() {
                    let entity = entry.id();
                    // A dual-marker entity (in two resolved sets) is
                    // judged ONCE: the union is a set union, and the
                    // second walk would double-count it into both
                    // checkable and witnesses.
                    if !seen.insert(entity) {
                        continue;
                    }
                    let Ok(entity_ref) = world.get_entity(entity) else {
                        continue;
                    };
                    let Some(transform) = entity_ref.get::<Transform>() else {
                        continue; // Carries the marker but no Transform: not checkable.
                    };
                    checkable += 1;
                    let t = transform.translation;
                    let [mn, mx] = bounds;
                    let out = t.x < mn[0]
                        || t.x > mx[0]
                        || t.y < mn[1]
                        || t.y > mx[1]
                        || t.z < mn[2]
                        || t.z > mx[2];
                    if out {
                        witnesses.push((entity, [t.x, t.y, t.z]));
                    }
                }
            }
        }
        findings.push((inv, config_error, checkable, witnesses));
    }
    drop(registry);

    // Write phase: report out-of-bounds entities + track vacuity.
    world.resource_scope(|world, mut watched: Mut<WatchedInvariants>| {
        world.resource_scope(|world, mut held: Mut<crate::held::HeldBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for (inv, config_error, checkable, witnesses) in findings {
                if let Some(why) = config_error {
                    watched.config_errored.insert(inv.name.clone());
                    report_config_error_once(
                        &mut violations.0,
                        &mut watched.oracle_error_seen,
                        &inv.name,
                        &format!("invariant '{}': {why}", inv.name),
                        frame,
                    );
                    continue;
                }
                // Selector observability: at least one CHECKABLE entity
                // (named component + Transform) existed at some frame.
                // Independent of witnesses — an invariant whose scope held
                // the whole run is not vacuous, exactly like
                // component_check's `matched`.
                if checkable > 0 {
                    watched.matched.insert(inv.name.clone());
                    // Held-invariant evidence (component-tier passing
                    // trace): the judge's workload for this frame. No
                    // margin sample — bounds checks judge containment,
                    // not a thresholded leaf.
                    held.observe_component_frame(&inv.name, checkable, frame, None);
                }
                for (entity, [x, y, z]) in witnesses {
                    let [mn, mx] = bounds_of(inv);
                    violations.0.report(
                        crate::rules::Rule::NodesInBounds,
                        &inv.name,
                        format!(
                        "entity {entity:?} out of bounds [{:.2},{:.2}]x[{:.2},{:.2}]x[{:.2},{:.2}] \
                         via with_component '{}': ({x:.2},{y:.2},{z:.2})",
                        mn[0], mx[0], mn[1], mx[1], mn[2], mx[2],
                        inv.target_selector
                            .as_ref()
                            .map(|sel| sel.render())
                            .unwrap_or_else(|| "?".to_string())
                    ),
                        frame,
                    );
                }
            }
        });
    });
}

/// Min/max bounds per axis from the invariant (mirrors
/// [`evaluate_bounds`]'s defaults).
fn bounds_of(inv: &Invariant) -> [[f32; 3]; 2] {
    [
        [
            inv.min_x.unwrap_or(-1000.0),
            inv.min_y.unwrap_or(-1000.0),
            inv.min_z.unwrap_or(-1000.0),
        ],
        [
            inv.max_x.unwrap_or(1000.0),
            inv.max_y.unwrap_or(1000.0),
            inv.max_z.unwrap_or(1000.0),
        ],
    ]
}

// Cross-family driver-leaf sampling helpers (pairwise, structure_clearance,
// forbidden_region, entity_containment, tracks, occupancy, eventually_enters,
// action_effect all sample a driver leaf for soak windows).

/// The default driver: the frame clock, in seconds.
pub(crate) fn frame_clock(frame: u64, tps: u64) -> Option<f64> {
    Some(frame as f64 / tps as f64)
}

/// Resolve and read the declared driver leaf. `Ok(None)` = the
/// resource is absent this frame (a gap, not an error — late
/// arrival, mid-run removal, teardown); `Err` = a resolution
/// failure (a config error). Non-finite samples become `None` — a
/// gap — so the fold closes the episode rather than crediting a
/// bogus budget.
pub(crate) fn sample_declared_driver(
    world: &World,
    registry: &TypeRegistry,
    resource_name: &str,
    path: &str,
) -> Result<Option<f64>, String> {
    let resource = match reflect_resource(world, registry, resource_name) {
        Ok(ResourceView::Value(r)) => r,
        Ok(ResourceView::Absent) => return Ok(None),
        Err(why) => return Err(why),
    };
    match reflect_numeric_path(resource, path, "resource") {
        Ok(v) => Ok(v.is_finite().then_some(v)),
        Err(why) => Err(why),
    }
}

/// Vacuity entry for a resource invariant whose leaf never resolved.
pub(crate) fn vacuous_resource_entry(name: &str, last_frame: u64) -> crate::state::ViolationEntry {
    crate::state::ViolationEntry {
        rule: crate::rules::Rule::VacuousInvariant.into(),
        target: name.to_string(),
        first_frame: 0,
        last_frame,
        count: 1,
        detail: format!(
            "invariant '{name}' never resolved its resource/leaf over the whole run; \
             the check proves nothing until there is something to check"
        ),
        last_detail: format!("invariant '{name}' never resolved its resource/leaf"),
        meta: None,
        issue: None,
    }
}

// ---------------------------------------------------------------------------
// Family modules — each rule family is a self-contained cluster
// (Bookkeeping + Outcome + record/eval/apply/judge/close/audit).
// Re-exported below so every pre-split path
// (`crate::invariant_eval::X`) keeps resolving unchanged.
// ---------------------------------------------------------------------------

mod action_effect;
mod consistency;
mod dangling_ref;
mod entity_containment;
mod eventually_enters;
mod forbidden_region;
mod occupancy;
mod pairwise;
mod resource_check;
mod spawn_safety;
mod stagnant_resource;
mod structure_clearance;
mod temporal;
mod tracks;

pub use action_effect::*;
pub use consistency::*;
pub use dangling_ref::*;
pub use entity_containment::*;
pub use eventually_enters::*;
pub use forbidden_region::*;
pub use occupancy::*;
pub use pairwise::*;
pub use resource_check::*;
pub use spawn_safety::*;
pub use stagnant_resource::*;
pub use structure_clearance::*;
pub use temporal::*;
pub use tracks::*;
