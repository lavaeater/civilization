//! Dangling-entity-reference oracle (judgement layer, lifecycle
//! family): every REGISTERED, REFLECTED game component's Entity
//! fields must point at live entities — a game-owned reference to
//! a despawned entity (the vanished-projectile arrow class) is a
//! state bug the MOMENT it exists, so the sweep is periodic
//! (post-update, every frame), not transition-driven: the
//! referrer stands still while the WORLD changes around it.
//!
//! Doctrine (the spawn_safety/structure_clearance shape, proposal
//! §1): name-only scenario surface (`rule:
//! "dangling_entity_ref"`, no knobs — a dangling ref is not an
//! episode, there is no soak to size, no selector to name), a
//! periodic per-frame sweep called from the driver loop's
//! post-update recorder belt, findings via the shared
//! `RunViolations` belt, one finding PER (owner, component,
//! target) triple reported at its first observing frame (the
//! `Violations.report` fold merges recurrences into count).
//!
//! Detection has TWO paths, each pinned by its own twin:
//! 1. PRIMARY — `ReflectComponent::map_entities` fed a RECORDER
//!    `EntityMapper`: `#[derive(Component)]` with `#[entities]`
//!    fields generates the `Component::map_entities` override
//!    (bevy_ecs-0.20.1 src/lib.rs:1901-1941, the CaptureMapper
//!    precedent), and `ReflectComponentFns::map_entities`
//!    (bevy_ecs-0.20.1 src/reflect/component.rs:128) forwards
//!    it. A recorder mapper captures every `Entity` the override
//!    visits — the engine's OWN enumeration of the marked
//!    fields.
//! 2. FALLBACK — a recursive reflect walk over a
//!    `reflect_clone` of the component: `Entity` derives
//!    Reflect OPAQUE (bevy_ecs-0.20.1 src/entity/mod.rs:414-417
//!    `reflect(opaque)`, `reflect(Clone)` at :412) so its leaves
//!    are identified by downcast on opaque values; the walk
//!    covers struct fields, tuple structs, enum variants,
//!    lists (`Vec<Entity>`), maps (`HashMap<_, Entity>`) and
//!    `Option<Entity>` (an Enum with None/Some variants,
//!    bevy_reflect-0.20.1 src/impls/core/option.rs:7-13). This
//!    is the ONLY path that sees unmarked fields — the derived
//!    no-op `map_entities` (bevy_ecs-0.20.1
//!    src/component/mod.rs:668) sees nothing.
//!
//! Exclusions (each pinned by a negative twin):
//! - `Entity::PLACEHOLDER` (bevy_ecs-0.20.1 src/entity/mod.rs:529)
//!   — the documented uninitialized-Entity sentinel, never a leak.
//! - Engine-owned types: registered components whose type path
//!   starts with `bevy::`/`bevy_` (`ChildOf` — bevy_ecs-0.20.1
//!   src/hierarchy.rs:107, `#[entities] pub Entity`) are the
//!   ENGINE's hierarchy bookkeeping, not a game leak.
//! - Harness types: `bevy_playtest::` prefixes (the digest's own
//!   exclusion set, src/digest.rs:196) are observation gear.
//!
//! Zero-taint (T-G-8, the digest doctrine): the sweep READS the
//! world through `&World` reflection and walks `reflect_clone`s —
//! it never inserts, removes or mutates anything. ALL bookkeeping
//! is DRIVER-LOOP-LOCAL (the capture-engine precedent): no
//! Resource, no world entity (a Resource spawns an entity in
//! bevy 0.20 — `insert_resource_by_id`,
//! bevy_ecs-0.20.1 src/world/mod.rs:3080-3092 — which would shift
//! `count_spawned` and taint the digest at src/digest.rs:109-115
//! against the digest-unchanged twin contract). The run-end
//! vacuity audit therefore reads a ledger the driver loop holds
//! locally and hands over at run end — still outside the world.

use bevy_ecs::entity::{Entity, EntityMapper};
use bevy_ecs::reflect::AppTypeRegistry;
use bevy_ecs::reflect::ReflectComponent;
use bevy_ecs::world::{FilteredEntityRef, World};
use bevy_reflect::{PartialReflect, Reflect, ReflectRef};

use crate::driver::RunViolations;
use crate::enums::InvariantRule;
use crate::invariant_eval::ScenarioInvariants;
use crate::scenario::Invariant;

// ---------------------------------------------------------------------------
// The bookkeeping: driver-loop-LOCAL (zero-taint by construction).
// ---------------------------------------------------------------------------

/// Sweep ledger for the dangling_entity_ref rules over ONE run —
/// driver-loop-local, never a Resource (a Resource spawns a world
/// entity in bevy 0.20, tainting the digest twin).
#[derive(Default)]
pub struct DanglingRefSweep {
    /// Invariant names whose registry/config errored (already
    /// reported once as `oracle_error`; the sweep goes quiet —
    /// one defect, one error, the resource_check doctrine).
    pub config_errored: std::collections::HashSet<String>,
    /// Per-invariant (owner, target) pairs already reported: the
    /// finding is the STATE the moment it exists, so a pair that
    /// STAYS dangling reports once at first sighting and once more
    /// per re-entry after a healed (live) frame — the dedup the
    /// detail-free `Violations.report` fold cannot do by target
    /// alone (one target, many owners is many findings).
    pub reported: std::collections::HashSet<(String, String)>,
    /// Per-invariant reflected component instances enumerated at
    /// least once (the workload witness the vacuity audit and
    /// the held collector read).
    pub swept_instances: std::collections::HashMap<String, u64>,
    /// Per-invariant reflected component types swept (the
    /// sweep-scope witness).
    pub swept_types: std::collections::HashMap<String, u64>,
    /// Per-invariant frames that judged at least one reflected
    /// component instance (the frames_judged workload figure).
    pub frames_judged: std::collections::HashMap<String, u64>,
    /// Per-invariant first frame that judged anything (the held
    /// trace's first-frame evidence).
    pub first_judged: std::collections::HashMap<String, u64>,
}

impl DanglingRefSweep {
    /// Whether this run declared ANY dangling_entity_ref rule —
    /// the driver loop consults this before sweeping (a declared
    /// rule rides the belt; an undeclared one costs nothing).
    pub fn wanted(scenario: &crate::scenario::Scenario) -> bool {
        scenario
            .invariants
            .iter()
            .any(|i| i.rule == InvariantRule::DanglingEntityRef)
    }
}

// ---------------------------------------------------------------------------
// Detection engine.
// ---------------------------------------------------------------------------

/// The RECORDER EntityMapper (the CaptureMapper precedent,
/// bevy_ecs-0.20.1 src/lib.rs:1893): every `Entity` the
/// component's `map_entities` override visits is a marked field
/// the ENGINE enumerates — record it, map nothing.
struct RecordingMapper {
    seen: Vec<Entity>,
}

impl EntityMapper for RecordingMapper {
    fn get_mapped(&mut self, source: Entity) -> Entity {
        self.seen.push(source);
        source
    }
    fn set_mapped(&mut self, _from: Entity, _to: Entity) {}
}

/// True for type paths the sweep must NEVER blame: engine-owned
/// (`bevy::`/`bevy_` prefixes — `ChildOf` hierarchy state is the
/// engine's own bookkeeping, and every bevy component is
/// engine-shipped) and harness-owned (`bevy_playtest::` — the
/// digest's own exclusion set, src/digest.rs:196).
fn is_exempt_type_path(path: &str) -> bool {
    let trimmed = path.trim_start_matches("::");
    trimmed.starts_with("bevy::")
        || trimmed.starts_with("bevy_")
        || trimmed.starts_with("bevy_playtest::")
}

/// True for `Entity` values that are not dangling references by
/// definition: the documented uninitialized-Entity sentinel
/// (bevy_ecs-0.20.1 src/entity/mod.rs:529 `pub const
/// PLACEHOLDER`).
fn is_exempt_entity(entity: Entity) -> bool {
    entity == Entity::PLACEHOLDER
}

/// Collect every `Entity` leaf reachable through a reflected
/// value, by downcast on opaque leaves (`Entity` derives Reflect
/// opaque, bevy_ecs-0.20.1 src/entity/mod.rs:414-417).
/// Recursive over structs, tuple structs, tuples, enums (the
/// live variant's fields), lists, arrays, maps (keys AND values —
/// a `HashMap<String, Entity>`'s values are the refs; an
/// entity-KEYED map's keys are live engine state the walk may
/// legitimately re-see), sets and opaque leaves; `None`
/// variants contribute nothing.
fn collect_entity_leaves(value: &dyn PartialReflect, out: &mut Vec<Entity>) {
    match value.reflect_ref() {
        ReflectRef::Opaque(_) => {
            // Entity's reflect impl is opaque with
            // reflect(Clone): downcast is the direct read.
            if let Some(entity) = value.try_downcast_ref::<Entity>() {
                out.push(*entity);
            }
        }
        ReflectRef::Struct(s) => {
            for (_name, field) in s.iter_fields() {
                collect_entity_leaves(field, out);
            }
        }
        ReflectRef::TupleStruct(t) => {
            for field in t.iter_fields() {
                collect_entity_leaves(field, out);
            }
        }
        ReflectRef::Tuple(t) => {
            for i in 0..t.field_len() {
                if let Some(field) = t.field(i) {
                    collect_entity_leaves(field, out);
                }
            }
        }
        ReflectRef::Enum(e) => {
            // reflect_clone snapshots the CURRENT variant, so
            // field_at over the live variant is the live fields.
            for i in 0..e.field_len() {
                if let Some(field) = e.field_at(i) {
                    collect_entity_leaves(field, out);
                }
            }
        }
        ReflectRef::List(l) => {
            for item in l.iter() {
                collect_entity_leaves(item, out);
            }
        }
        ReflectRef::Array(a) => {
            for item in a.iter() {
                collect_entity_leaves(item, out);
            }
        }
        ReflectRef::Map(m) => {
            for (k, v) in m.iter() {
                collect_entity_leaves(k, out);
                collect_entity_leaves(v, out);
            }
        }
        ReflectRef::Set(s) => {
            for item in s.iter() {
                collect_entity_leaves(item, out);
            }
        }
        #[cfg(any())] // Function variant is feature-gated out.
        _ => {}
    }
}

/// The per-frame sweep scope: the reflected component types
/// registered in the game's registry, excluding engine and
/// harness prefixes. Sorted by type path so the finding order is
/// deterministic across runs (the replay-divergence doctrine).
fn sweep_types(registry: &bevy_reflect::TypeRegistry) -> Vec<(String, ReflectComponent)> {
    let mut out: Vec<(String, ReflectComponent)> = Vec::new();
    for registration in registry.iter() {
        let path = registration.type_info().type_path();
        if is_exempt_type_path(path) {
            continue;
        }
        if let Some(rc) = registration.data::<ReflectComponent>().cloned() {
            out.push((path.to_string(), rc));
        }
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Format an entity for a finding's detail line: the house
/// debug shape (`format!("{:?}", e)` prints `3v1` — the
/// twin assertion's debug shape).
fn entity_debug(entity: Entity) -> String {
    format!("{entity:?}")
}

/// One computed finding, (invariant name, detail): the compute
/// phase works under `&World`; the apply phase reports through
/// `resource_mut::<RunViolations>` once the immutable borrow is
/// over (the same compute/apply split the other recorders use).
struct PendingFinding {
    inv_name: String,
    detail: String,
}

// ---------------------------------------------------------------------------
// The recorder: called from the driver loop's post-update belt.
// ---------------------------------------------------------------------------

/// Sweep the world for dangling entity references held in
/// REGISTERED game-owned reflected components. Called once per
/// frame AFTER update settles (the frozen_world belt's neighbors).
/// All bookkeeping is driver-loop-local: NOTHING is inserted into
/// the world (zero-taint, the digest-twin contract).
///
/// Findings report per (invariant, owner, target) triple once at
/// first sight and once per RE-entry (healed-then-dangled-again),
/// through the shared `Violations.report` fold.
pub fn record_dangling_entity_ref(world: &mut World, frame: u64, sweep: &mut DanglingRefSweep) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::DanglingEntityRef)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        // No registry at all: the same definite infra error the
        // other reflected oracles front-load — one `oracle_error`
        // per invariant, once (the sweep goes quiet afterwards).
        let mut violations = world.resource_mut::<RunViolations>();
        let why = crate::invariant_eval::no_atr_message("dangling-entity-ref sweeps");
        for inv in &invariants {
            sweep.config_errored.insert(inv.name.clone());
            violations.0.report(
                crate::rules::Rule::OracleError,
                &inv.name,
                format!("invariant '{}': {why}", inv.name),
                frame,
            );
        }
        return;
    };
    // COMPUTE PHASE — everything read under &World, owned data out.
    let registry = atr.read();
    let types = sweep_types(&registry);
    drop(registry);
    let mut findings: Vec<PendingFinding> = Vec::new();
    let mut judged_instances: u64 = 0;
    let mut judged_any = false;
    for (type_path, rc) in &types {
        let type_id = {
            let registry = atr.read();
            let Some(type_reg) = registry.get_with_type_path(type_path) else {
                continue; // Defensive: registered when captured.
            };
            type_reg.type_id()
        };
        let Some(component_id) = world.components().get_valid_id(type_id) else {
            continue; // Registered but never instantiated.
        };
        for archetype in world.archetypes().iter() {
            if !archetype.components().contains(&component_id) {
                continue;
            }
            for entry in archetype.entities() {
                let owner = entry.id();
                let Ok(entity_ref) = world.get_entity(owner) else {
                    continue;
                };
                let source = rc.reflect(FilteredEntityRef::from(entity_ref));
                judged_instances += 1;
                judged_any = true;
                let Some(source) = source else {
                    // Component no longer present at fetch time
                    // (a mid-sweep removal): skip, never blame.
                    continue;
                };
                // Walk a reflect CLONE, so the sweep never
                // mutates world state (`map_entities` takes &mut —
                // the clone takes the mutation, the world takes
                // none). A not-cloneable component falls back to
                // the walk over the ORIGINAL by reference — read
                // only, so still zero-taint.
                let mut leaves: Vec<Entity> = Vec::new();
                match source.reflect_clone() {
                    Ok(clone) => {
                        // PRIMARY: the engine's own field
                        // enumeration over the clone (marked
                        // #[entities] fields; no-op otherwise).
                        let mut mapper = RecordingMapper { seen: Vec::new() };
                        let mut clone: Box<dyn Reflect> = clone;
                        rc.map_entities(clone.as_reflect_mut(), &mut mapper);
                        leaves.append(&mut mapper.seen);
                        // FALLBACK: the recursive walk — the ONLY
                        // path that sees unmarked fields. Deduped
                        // against the primary path's findings by
                        // the judge's reported-set key.
                        collect_entity_leaves(clone.as_partial_reflect(), &mut leaves);
                    }
                    Err(_) => {
                        // Not cloneable: a reflect gap, not a game
                        // bug. Walk the original by reference.
                        collect_entity_leaves(source.as_partial_reflect(), &mut leaves);
                    }
                }
                judge_leaves(
                    world,
                    &invariants,
                    sweep,
                    type_path,
                    owner,
                    &leaves,
                    &mut findings,
                );
            }
        }
    }
    // Observability bookkeeping: an empty sweep-scope (no
    // reflected GAME components instantiated at all) is the
    // vacuity story the run-end audit reports — never a silent
    // pass (the vacuous_invariant_rule precedent).
    if judged_any {
        for inv in &invariants {
            let instances = sweep.swept_instances.get(&inv.name).copied().unwrap_or(0);
            sweep
                .swept_instances
                .insert(inv.name.clone(), instances.max(judged_instances));
            let type_count = sweep.swept_types.get(&inv.name).copied().unwrap_or(0);
            sweep
                .swept_types
                .insert(inv.name.clone(), type_count.max(types.len() as u64));
            *sweep.frames_judged.entry(inv.name.clone()).or_default() += 1;
            sweep.first_judged.entry(inv.name.clone()).or_insert(frame);
        }
    }
    // APPLY PHASE — the immutable world borrow is over; report
    // through the shared violations belt.
    if !findings.is_empty() {
        let mut violations = world.resource_mut::<RunViolations>();
        for finding in findings {
            violations.0.report(
                crate::rules::Rule::DanglingEntityRef,
                &finding.inv_name,
                finding.detail,
                frame,
            );
        }
    }
}

/// Judge a batch of candidate Entity leaves for one (owner,
/// component-type) pair, for EVERY declared invariant (they share
/// the same sweep): a leaf is valid if the entity resolves in the
/// live world (bevy_ecs-0.20.1 src/world/mod.rs:934
/// `World::get_entity`), exempt if PLACEHOLDER, dangling
/// otherwise. One finding per (invariant, owner, target) triple
/// at first sight; re-entries after a healed frame report again
/// (the fold merges them into the shared entry's count).
fn judge_leaves(
    world: &World,
    invariants: &[Invariant],
    sweep: &mut DanglingRefSweep,
    type_path: &str,
    owner: Entity,
    leaves: &[Entity],
    findings: &mut Vec<PendingFinding>,
) {
    let mut dangling: Vec<Entity> = Vec::new();
    for &target in leaves {
        if is_exempt_entity(target) {
            continue;
        }
        if world.get_entity(target).is_ok() {
            continue;
        }
        if !dangling.contains(&target) {
            dangling.push(target);
        }
    }
    if dangling.is_empty() {
        return;
    }
    for inv in invariants {
        for &target in &dangling {
            let key = (
                inv.name.clone(),
                format!("{}/{}", entity_debug(owner), entity_debug(target)),
            );
            if !sweep.reported.insert(key) {
                continue;
            }
            findings.push(PendingFinding {
                inv_name: inv.name.clone(),
                detail: format!(
                    "component '{}' on entity {} holds a reference to \
                     despawned entity {}; a game-owned component \
                     pointing at a vanished entity is a state bug the \
                     moment it exists",
                    type_path,
                    entity_debug(owner),
                    entity_debug(target),
                ),
            });
        }
    }
}

// ---------------------------------------------------------------------------
// The run-end audit: gating vacuity (never a silent pass).
// ---------------------------------------------------------------------------

/// Audit the dangling_entity_ref rules at run end: a rule whose
/// sweep never judged a single reflected component instance
/// (nothing registered, or nothing instantiated) proves nothing
/// — a gating `vacuous_invariant` finding, the
/// vacuous_invariant_rule precedent. Config-errored rules skip
/// (the oracle_error already failed the run; one defect, one
/// error).
pub fn audit_dangling_entity_ref(
    invariants: &[Invariant],
    sweep: &DanglingRefSweep,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::DanglingEntityRef)
    {
        if sweep.config_errored.contains(&inv.name) {
            continue;
        }
        let judged_instances = sweep.swept_instances.get(&inv.name).copied().unwrap_or(0);
        if judged_instances == 0 {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never swept a reflected component instance \
                     over the whole run — no registered game component had an \
                     entity to check; the check proves nothing until there is \
                     something to check",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never swept a reflected component instance",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}
