use super::*;

// ---------------------------------------------------------------------------
// action_effect: the causal-attribution oracle (judgement layer,
// the agreement/relative-frame family's rung 3, roundtable v0.25
// O3 lane). An injected scripted input — the SAME authored bot
// frame the driver fires on equality — opens an obligation
// window; entities matching `scoped_to` AT THAT FRAME become
// obligated, bound ONCE (late joiners are never swept in; an
// obligated entity that despawns keeps the obligation it
// accrued — the snapshot binds at window-open, not per frame).
// Within `window_s` of DRIVER advance, each obligated entity's
// observable must move in the declared direction.
//
// Uniform machinery: every form reduces to a directed delta d
// with satisfaction ⟺ d > 0 (and, vector form only, d ≥
// min_advancement):
//   leaf:   d = ±(leaf_now − leaf_at_action_frame), sign from
//           the declared direction (increasing: +Δ, decreasing:
//           −Δ) — three-tier leaf resolution, scoped to the
//           entity's scoped_to component → Transform →
//           GlobalTransform (the tracks chain, verbatim).
//   vector: d = dot(world_pos_now − world_pos_action_frame, v).
//   region: d = ±(distance_now − distance_action_frame) to the
//           region center — NEGATIVE for "toward" (shrinking
//           distance is a positive d), positive for "away".
// Ambient subtraction (commitment 2) sits between sample and
// check: the mean d of the non-acted reference population
// (excluding obligated entities) over the same frame pair is
// subtracted from each obligated entity's d before the
// direction check.
//
// Judgment is run-end, eventually_enters-shaped: per-OBLIGATED
// N-of-N. Satisfied = the directed net condition held at ANY
// in-window frame (the satisfaction frame is recorded); a miss
// lists the never-satisfied roster with best-achieved evidence
// in the declared direction. GATING; `warn_only` is not offered
// this slice (the surface is deliberately minimal).
// Vacuity is loud, all three clauses `vacuous_invariant`: the
// run ended before the action frame; a scoped_to that matched
// ZERO entities at the action frame; an ambient_reference that
// matched ZERO entities at the action frame.
// ---------------------------------------------------------------------------

/// One raw observable sample (pre-reduction): the leaf value, or
/// the settled world position (vector/region forms).
#[derive(Clone, Copy, Debug)]
pub enum AeRaw {
    Leaf(f64),
    Pos([f64; 3]),
}

/// Per-entity record for one `action_effect` invariant (keyed by
/// StagKey: index AND generation, the episode-family doctrine —
/// slot recycling never welds a successor to its predecessor's
/// obligation). Used for BOTH populations: obligated records
/// fold bases + best + satisfaction; ambient records fold bases
/// only (the drift estimate reads per-frame deltas).
#[derive(Clone, Debug, Default)]
pub struct AeRecord {
    /// The action-frame base sample (leaf value, or world
    /// position). `None` until the window opens; a record with
    /// no base never yields a delta.
    pub base: Option<AeRaw>,
    /// The best DIRECTED delta seen over in-window frames
    /// (larger is better BY CONSTRUCTION in every form; with
    /// ambient subtraction, the best DRIFT-CORRECTED delta),
    /// with the frame it was achieved at.
    pub best: Option<(f64, u64)>,
    /// The last in-window frame the entity produced a finite
    /// sample.
    pub last_frame: Option<u64>,
    /// The first in-window frame the directed net condition
    /// held (the judge's discharge mark).
    pub satisfied_at: Option<u64>,
}

/// The once-bound window state for one invariant, bound at the
/// action frame: the obligated keys and the ambient-reference
/// keys (MINUS obligated members — the reference population is
/// the NON-acted entities; overlap would credit an acted
/// entity's own response as drift).
#[derive(Clone, Debug, Default)]
pub struct AeScope {
    pub obligated: Vec<crate::episode::StagKey>,
    pub ambient_reference: Vec<crate::episode::StagKey>,
}

/// Driver-fold bookkeeping for `action_effect` invariants: the
/// per-frame recorder folds into it; the run-end miss judgment
/// and the three-clause vacuity audit read it.
#[derive(Resource, Default)]
pub struct ActionEffectBookkeeping {
    /// Per-invariant window scopes, inserted when the action
    /// frame fires in-run.
    pub scopes: std::collections::HashMap<String, AeScope>,
    /// Per-invariant obligated records.
    pub records: std::collections::HashMap<
        String,
        std::collections::HashMap<crate::episode::StagKey, AeRecord>,
    >,
    /// Per-invariant ambient-reference records (bases for the
    /// drift estimate).
    pub ambient_records: std::collections::HashMap<
        String,
        std::collections::HashMap<crate::episode::StagKey, AeRecord>,
    >,
    /// The frame each window opened at (absent = the action
    /// frame never fired; vacuity clause 1).
    pub opened_at: std::collections::HashMap<String, u64>,
    /// The driver sample at window-open (the window's zero on
    /// the driver clock; None = the driver was a gap at open).
    pub opened_driver: std::collections::HashMap<String, Option<f64>>,
    /// Invariants whose runtime resolution failed hard (the
    /// judge and audit suppress them — the oracle_error already
    /// failed the run).
    pub config_errored: std::collections::HashSet<String>,
    /// Dedup set for oracle_error reporting (the error-class
    /// doctrine — one finding per distinct mistake, recurrences
    /// fold into the entry's span).
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Frames the recorder judged this invariant — frames where
    /// the window was open and ≥1 population member produced a
    /// sample. The held trace's workload figure (the EE
    /// `frames_judged` doctrine).
    pub frames_judged: std::collections::HashMap<String, u64>,
    /// Run-total sample folds over judged frames (Σ samples over
    /// both populations) — the `entity_judgments` doctrine: a
    /// workload figure, not a census.
    pub entity_judgments: std::collections::HashMap<String, u64>,
    /// Frames a scope-binding was attempted and the scope came
    /// back EMPTY on the obligated side (zero-match: a citizen
    /// of the vacuity clause-2 exclusion; `None` = never even
    /// attempted — the pre-open exclusion).
    pub scope_attempted: std::collections::HashSet<String>,
}

/// Read-phase outcome for one invariant on one frame.
struct AeOutcome {
    /// (key, is_obligated, raw sample) for in-window observed
    /// population members. At the action frame this IS the base
    /// fold.
    samples: Vec<(crate::episode::StagKey, bool, AeRaw)>,
    config_error: Option<String>,
    /// True when the samples fold as obligation-window samples
    /// (in-window or base); false when the window has not
    /// opened (pre-action-frame frames: nothing to fold).
    folds: bool,
}

/// Collect the entity keys matching a component-scoped selector
/// (single name or union) at this frame (validation guarantees
/// the component-scoped form; the archetype-enumeration doctrine
/// is tracks'). Dual-marker entities appear once (a set union).
fn ae_collect_scoped(
    world: &World,
    registry: &TypeRegistry,
    selector: Option<&TargetSelector>,
) -> Result<Vec<crate::episode::StagKey>, String> {
    let Some(names) = selector.and_then(|sel| sel.component_names()) else {
        return Ok(vec![]);
    };
    let mut memberships: Vec<bevy_ecs::component::ComponentId> = Vec::new();
    for name in names {
        let type_reg = resolve_registration(registry, name, "component")?;
        if let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) {
            memberships.push(component_id);
        }
    }
    let mut keys = Vec::new();
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for component_id in &memberships {
        for archetype in world.archetypes().iter() {
            if !archetype.components().contains(component_id) {
                continue;
            }
            for entry in archetype.entities() {
                let entity = entry.id();
                if !seen.insert(entity) {
                    continue; // dual-marker: already collected.
                }
                if let Ok(entity_ref) = world.get_entity(entity) {
                    keys.push(crate::episode::StagKey::new(
                        entity_ref.id().index().index(),
                        entity_ref.id().generation().to_bits(),
                    ));
                }
            }
        }
    }
    Ok(keys)
}

/// The directed delta for one sample pair: `None` = the base is
/// missing (never sampled at window-open) or the comparison is
/// not meaningful this frame.
fn ae_directed_delta(inv: &Invariant, base: AeRaw, cur: AeRaw) -> Option<f64> {
    let observable = inv.observable.as_ref()?;
    match (observable, base, cur) {
        (
            crate::scenario::ActionObservable::Leaf {
                direction: crate::scenario::LeafDirection::Increasing,
                ..
            },
            AeRaw::Leaf(b),
            AeRaw::Leaf(c),
        ) => Some(c - b),
        (
            crate::scenario::ActionObservable::Leaf {
                direction: crate::scenario::LeafDirection::Decreasing,
                ..
            },
            AeRaw::Leaf(b),
            AeRaw::Leaf(c),
        ) => Some(b - c),
        (
            crate::scenario::ActionObservable::Vector { vector, .. },
            AeRaw::Pos(b),
            AeRaw::Pos(c),
        ) => {
            let mut d = 0.0f64;
            for i in 0..3 {
                d += (c[i] - b[i]) * vector[i] as f64;
            }
            Some(d)
        }
        (
            crate::scenario::ActionObservable::Region {
                region,
                approach: crate::scenario::ApproachDirection::Toward,
                ..
            },
            AeRaw::Pos(b),
            AeRaw::Pos(c),
        ) => {
            let db = ae_distance(b, region);
            let dc = ae_distance(c, region);
            Some(db - dc)
        }
        (
            crate::scenario::ActionObservable::Region {
                region,
                approach: crate::scenario::ApproachDirection::Away,
                ..
            },
            AeRaw::Pos(b),
            AeRaw::Pos(c),
        ) => {
            let db = ae_distance(b, region);
            let dc = ae_distance(c, region);
            Some(dc - db)
        }
        // Cross-kind samples (a leaf base with a position
        // current): impossible — the form fixes the sample
        // kind; defensive None.
        _ => None,
    }
}

/// Euclidean distance from a world position to a region's
/// CENTER (the contract's distance trajectory is center-based;
/// the half-extents are authoring context only).
fn ae_distance(pos: [f64; 3], region: &crate::scenario::RegionBox) -> f64 {
    let dx = pos[0] - region.center[0] as f64;
    let dy = pos[1] - region.center[1] as f64;
    let dz = pos[2] - region.center[2] as f64;
    (dx * dx + dy * dy + dz * dz).sqrt()
}

/// Read-phase evaluation of one `action_effect` invariant on one
/// frame.
///
/// Before the action frame: nothing folds (the window has not
/// opened). At the action frame: bind the scope snapshot once
/// (obligated + ambient-reference keys) and fold BASE samples for
/// both populations. After: fold in-window samples only (driver
/// advance from open ≤ window_s). The scalar reduction (leaf
/// value or world position) happens at sample time; the directed
/// delta and satisfaction check happen in the write phase
/// (records hold the raw bases).
fn ae_eval(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
    book: &mut ActionEffectBookkeeping,
) -> AeOutcome {
    let err = |why: String| AeOutcome {
        samples: vec![],
        config_error: Some(why),
        folds: false,
    };
    let Some(action) = inv.action.as_ref() else {
        return err("action_effect requires 'action' (validated)".into());
    };
    let Some(window_s) = inv.window_s else {
        return err("action_effect requires 'window_s' (validated)".into());
    };
    let Some(scoped_selector) = inv.scoped_to.as_ref() else {
        return err("action_effect requires 'scoped_to' (validated)".into());
    };
    // The window clock's driver: the shared soak grammar — a
    // declared pair, or the frame clock in seconds.
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(v) => v,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        _ => return err("action_effect driver needs both halves (validated)".into()),
    };

    // ---- Window-open: bind the scope ONCE, at the action frame.
    if frame == action.frame && !book.opened_at.contains_key(&inv.name) {
        let obligated = match ae_collect_scoped(world, registry, Some(scoped_selector)) {
            Ok(keys) => keys,
            Err(why) => return err(why),
        };
        let ambient_reference = match inv.ambient_reference.as_ref() {
            Some(sel) => match ae_collect_scoped(world, registry, Some(sel)) {
                Ok(keys) => {
                    // Net of obligated members: the reference
                    // population is the NON-acted entities.
                    let obliged: std::collections::HashSet<_> = obligated.iter().collect();
                    keys.into_iter().filter(|k| !obliged.contains(k)).collect()
                }
                Err(why) => return err(why),
            },
            None => vec![],
        };
        book.opened_at.insert(inv.name.clone(), frame);
        book.opened_driver.insert(inv.name.clone(), driver);
        book.scopes.insert(
            inv.name.clone(),
            AeScope {
                obligated,
                ambient_reference,
            },
        );
        book.scope_attempted.insert(inv.name.clone());
    }

    // ---- Sampling window: base frames (the action frame)
    // always fold; later frames fold while in-window.
    let folds = if book.opened_at.contains_key(&inv.name) {
        let opened_at = book.opened_at[&inv.name];
        if frame == opened_at {
            true
        } else {
            // In-window check on the driver clock; a stalled
            // clock never CLOSES the window (a gap frame is
            // neither in nor out — the samples still fold, the
            // driver-gap doctrine: judgment needs only one
            // in-window frame).
            let opened_driver = book.opened_driver[&inv.name];
            match (driver, opened_driver) {
                (Some(d), Some(od)) => d - od <= window_s as f64,
                _ => true,
            }
        }
    } else {
        false
    };
    if !folds {
        return AeOutcome {
            samples: vec![],
            config_error: None,
            folds: false,
        };
    }

    // ---- Sample both populations (single pass over the world:
    // archetype membership tests per population set).
    let scope = book.scopes.get(&inv.name).cloned().unwrap_or_default();
    let obligated_set: std::collections::HashSet<crate::episode::StagKey> =
        scope.obligated.iter().copied().collect();
    let ambient_set: std::collections::HashSet<crate::episode::StagKey> =
        scope.ambient_reference.iter().copied().collect();
    let mut samples: Vec<(crate::episode::StagKey, bool, AeRaw)> = Vec::new();
    for entity_ref in world.iter_entities() {
        let key = crate::episode::StagKey::new(
            entity_ref.id().index().index(),
            entity_ref.id().generation().to_bits(),
        );
        let is_obligated = obligated_set.contains(&key);
        let is_ambient = ambient_set.contains(&key);
        if !is_obligated && !is_ambient {
            continue;
        }
        // The resolution chain is PER POPULATION, never shared:
        // the obligated side resolves tier-1 through
        // `scoped_to`'s component, the reference side through
        // `ambient_reference`'s own (a shared chain would read a
        // reference leaf through the OBLIGATED marker's
        // component — an unmeasurable reference silently
        // folding to zero drift, the HIGH-1 review finding).
        let raw = match inv.observable.as_ref() {
            Some(crate::scenario::ActionObservable::Leaf { leaf, .. }) => {
                let chain = if is_obligated {
                    Some(scoped_selector)
                } else {
                    inv.ambient_reference.as_ref()
                };
                match tk_resolve_leaf(&entity_ref, registry, chain, leaf) {
                    // Per-instance resolution failure: a GAP
                    // this frame (the tracks judge doctrine —
                    // absence is never an error).
                    Ok(v) if v.is_finite() => Some(AeRaw::Leaf(v)),
                    Ok(_) => None,
                    Err(_) => None,
                }
            }
            // The world-position family: the settled
            // GlobalTransform translation (the EE position
            // doctrine). Absent/NaN = a gap (finite_transforms
            // owns NaN findings, never double-reported).
            _ => ae_world_position(&entity_ref),
        };
        if let Some(raw) = raw {
            samples.push((key, is_obligated, raw));
        }
    }
    AeOutcome {
        samples,
        config_error: None,
        folds: true,
    }
}

/// The settled world position for the vector/region forms.
fn ae_world_position(entity_ref: &bevy_ecs::world::EntityRef) -> Option<AeRaw> {
    let global = entity_ref.get::<bevy_transform::components::GlobalTransform>()?;
    let p = global.translation();
    let pos = [p.x as f64, p.y as f64, p.z as f64];
    pos.iter().all(|c| c.is_finite()).then_some(AeRaw::Pos(pos))
}

/// Write-phase fold of one frame's samples for one invariant:
/// bind bases at the action frame; on later frames compute the
/// directed delta per sample, apply the ambient correction, and
/// mark satisfaction. All verdict logic lives here.
///
/// The ambient estimate: the MEAN directed delta over the
/// reference population's sampled-this-frame deltas — computed
/// PER FRAME against each entity's own base (the same frame
/// pair: now vs action frame), then subtracted from the
/// obligated entity's delta before the direction check. An
/// entity the drift estimate has consumed (delta ≈ mean drift)
/// ends at zero — exactly the intended division-out.
fn ae_fold(inv: &Invariant, outcome: &AeOutcome, frame: u64, book: &mut ActionEffectBookkeeping) {
    // ---- Workload tallies (the EE `frames_judged` /
    // `entity_judgments` held-trace doctrine): one judged frame
    // per fold with ≥1 sample; Σ samples over both populations.
    if !outcome.samples.is_empty() {
        *book.frames_judged.entry(inv.name.clone()).or_insert(0) += 1;
        *book.entity_judgments.entry(inv.name.clone()).or_insert(0) += outcome.samples.len() as u64;
    }
    let records = book.records.entry(inv.name.clone()).or_default();
    let ambient_records = book.ambient_records.entry(inv.name.clone()).or_default();
    // ---- Ambient drift estimate (before obligation checks so
    // the same frame's evidence corrects the same frame).
    let subtracting = inv.ambient.is_some();
    let drift: Option<f64> = if subtracting {
        let deltas: Vec<f64> = outcome
            .samples
            .iter()
            .filter(|(key, is_obligated, _)| !is_obligated && ambient_records.contains_key(key))
            .filter_map(|(key, _, cur)| {
                let rec = &ambient_records[key];
                rec.base
                    .and_then(|base| ae_directed_delta(inv, base, *cur))
                    .filter(|d| d.is_finite())
            })
            .collect::<Vec<_>>();
        if deltas.is_empty() {
            // No measurable drift this frame: nothing to
            // subtract (an absent estimate is treated as zero —
            // the common case long before the reference
            // population despawns).
            Some(0.0)
        } else {
            Some(deltas.iter().sum::<f64>() / deltas.len() as f64)
        }
    } else {
        None
    };
    // ---- Population fold, two passes (separate maps — an
    // ambient entity is never an obligated record and vice
    // versa). Pass one: bases for BOTH populations (the first
    // observed sample becomes the base — an entity
    // unobservable at the action frame bases from its first
    // in-window sighting; the gap doctrine: absence is never an
    // error, and a late base is honest about when observation
    // became possible).
    for (key, is_obligated, cur) in &outcome.samples {
        let rec = if *is_obligated {
            records.entry(*key).or_default()
        } else {
            ambient_records.entry(*key).or_default()
        };
        if rec.base.is_none() {
            rec.base = Some(*cur);
        }
        rec.last_frame = Some(frame);
    }
    // Pass two (obligated only): directed deltas against the
    // base, ambient-corrected, satisfaction + best-evidence
    // folds.
    //
    // Satisfaction = the directed net condition at ANY
    // in-window frame: corrected > 0 (strictly positive
    // movement in the declared direction — an explicit
    // min_advancement 0 still demands positive movement per
    // the grammar), reaching the vector form's declared
    // threshold when one exists.
    let threshold = match inv.observable.as_ref() {
        Some(crate::scenario::ActionObservable::Vector {
            min_advancement: Some(min_adv),
            ..
        }) => *min_adv as f64,
        _ => 0.0,
    };
    for (key, is_obligated, cur) in &outcome.samples {
        if !(*is_obligated) {
            continue;
        }
        let Some(rec) = records.get_mut(key) else {
            continue;
        };
        let Some(base) = rec.base else { continue };
        let Some(delta) = ae_directed_delta(inv, base, *cur) else {
            continue;
        };
        let corrected = delta - drift.unwrap_or(0.0);
        if !corrected.is_finite() {
            continue;
        }
        if corrected > 0.0 && corrected >= threshold && rec.satisfied_at.is_none() {
            rec.satisfied_at = Some(frame);
        }
        // Best-achieved in the declared direction: larger
        // corrected delta is better in EVERY form (the sign is
        // folded into the delta arithmetic).
        match rec.best {
            Some((b, _)) if b >= corrected => {}
            _ => rec.best = Some((corrected, frame)),
        }
    }
}

/// The driver-loop recorder for `action_effect` invariants (the
/// same doctrine as the other recorders: `&World` reflection
/// post-update, no scheduled system). One pass per frame: read
/// phase for every AE invariant, then the write-phase fold.
pub fn record_action_effect(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::ActionEffect)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<ActionEffectBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                let why = no_atr_message("action effect checks");
                report_config_error_once(
                    &mut violations.0,
                    &mut book.oracle_error_seen,
                    &inv.name,
                    &why,
                    frame,
                );
            }
        });
        return;
    };
    let registry = atr.0.read();
    let mut outcomes: Vec<(Invariant, AeOutcome)> = Vec::with_capacity(invariants.len());
    world.resource_scope(|world, mut book: Mut<ActionEffectBookkeeping>| {
        for inv in &invariants {
            let outcome = ae_eval(world, &registry, inv, frame, tps, &mut book);
            outcomes.push((inv.clone(), outcome));
        }
    });
    world.resource_scope(|_world, mut book: Mut<ActionEffectBookkeeping>| {
        let mut violations = _world.resource_mut::<RunViolations>();
        for (inv, outcome) in &outcomes {
            if let Some(why) = &outcome.config_error {
                report_config_error_once(
                    &mut violations.0,
                    &mut book.oracle_error_seen,
                    &inv.name,
                    &format!("invariant '{}': {why}", inv.name),
                    frame,
                );
            }
        }
    });
    world.resource_scope(|_world, mut book: Mut<ActionEffectBookkeeping>| {
        for (inv, outcome) in &outcomes {
            if outcome.config_error.is_some() {
                book.config_errored.insert(inv.name.clone());
            }
            if outcome.folds {
                ae_fold(inv, outcome, frame, &mut book);
            }
        }
    });
}

/// One never-satisfied obligated entity on a miss roster.
#[derive(Clone, Debug)]
struct AeMissRow {
    key: crate::episode::StagKey,
    /// The best drift-corrected directed delta achieved
    /// in-window (`None` = no measurable evidence at all — no
    /// base or no in-window sample).
    best: Option<f64>,
    best_frame: Option<u64>,
    last_frame: Option<u64>,
}

/// The canonical triage rank for AE miss rows: best-achieved
/// FIRST (closest to having satisfied — the largest corrected
/// delta leads), sample-less last, ties broken on the entity
/// key so the order is total and process-independent.
fn ae_triage_rank(row: &AeMissRow) -> (f64, u32, u32) {
    (
        -row.best.unwrap_or(f64::NEG_INFINITY),
        row.key.index,
        row.key.generation,
    )
}

fn ae_triage_cmp(a: &AeMissRow, b: &AeMissRow) -> std::cmp::Ordering {
    ae_triage_rank(a)
        .partial_cmp(&ae_triage_rank(b))
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// One observable-form description sentence for findings (also
/// the held-evidence predicate source — one grammar everywhere).
pub(crate) fn ae_observable_desc(inv: &Invariant) -> String {
    match inv.observable.as_ref() {
        Some(crate::scenario::ActionObservable::Leaf { leaf, direction }) => format!(
            "leaf '{leaf}' {}",
            match direction {
                crate::scenario::LeafDirection::Increasing => "increasing",
                crate::scenario::LeafDirection::Decreasing => "decreasing",
            }
        ),
        Some(crate::scenario::ActionObservable::Vector {
            vector,
            min_advancement,
        }) => format!(
            "world displacement along {:?}{}",
            vector,
            match min_advancement {
                Some(m) => format!(" reaching min_advancement {m}"),
                None => String::new(),
            }
        ),
        Some(crate::scenario::ActionObservable::Region { region, approach }) => format!(
            "{} region centered {:?}",
            match approach {
                crate::scenario::ApproachDirection::Toward => "approach toward",
                crate::scenario::ApproachDirection::Away => "receding away from",
            },
            region.center
        ),
        None => "an undeclared observable".to_string(),
    }
}

/// Run-end miss judgment for `action_effect` invariants (the
/// eventually_enters shape): the window is over, the fold closed
// — the per-obligated N-of-N question has its final answer.
/// Every OBLIGATED key that never satisfied is a miss; zero
/// never-satisfying keys is a pass. Fires under the gating name
/// `action_effect` (no advisory companion this slice). The
/// action frame, window and scope posture are echoed in every
/// miss; the roster `_meta` carries the best-achieved evidence.
pub fn judge_action_effect(world: &mut World, last_frame: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::ActionEffect)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, book: Mut<ActionEffectBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for inv in &invariants {
            if book.config_errored.contains(&inv.name) {
                continue; // The oracle_error already failed the run.
            }
            let Some(opened_at) = book.opened_at.get(&inv.name) else {
                // The window never opened — the vacuity audit
                // owns clause 1; no miss on top of air.
                continue;
            };
            let Some(scope) = book.scopes.get(&inv.name) else {
                continue;
            };
            let records = book.records.get(&inv.name).cloned().unwrap_or_default();
            // The roster is SCOPE-COMPLETE, never records-only:
            // an obligated key that never folded a record (its
            // observable never resolved at any tier on any
            // in-window frame) still owes its obligation — it
            // joins the misses with null evidence rather than
            // vanishing from the story (MED-2). When EVERY
            // obligated key is record-less the population was
            // wholly unobservable and the vacuity audit's
            // clause 4 owns the finding — a miss here would
            // compete with the vacuous truth (HIGH-2).
            let misses: Vec<AeMissRow> = scope
                .obligated
                .iter()
                .filter_map(|key| {
                    let rec = records.get(key);
                    // Skip only a DISCHARGED record: a record-less
                    // key STAYS (null-evidence row — scope-complete).
                    if rec.is_some_and(|r| r.satisfied_at.is_some()) {
                        return None;
                    }
                    Some(AeMissRow {
                        key: *key,
                        best: rec.and_then(|r| r.best.map(|(v, _)| v)),
                        best_frame: rec.and_then(|r| r.best.map(|(_, f)| f)),
                        last_frame: rec.and_then(|r| r.last_frame),
                    })
                })
                .collect();
            if misses.is_empty() {
                continue; // Every obligation discharged — a pass.
            }
            let wholly_unmeasured = misses.iter().all(|r| r.last_frame.is_none())
                && misses.len() == scope.obligated.len();
            if wholly_unmeasured {
                // Wholly-unmeasurable population: not one sample
                // folded — clause 4 says it loudly; no silent
                // pass (the judge skipped), no miss on top.
                continue;
            }
            let mut misses = misses;
            misses.sort_by(ae_triage_cmp);
            let worst = &misses[0];
            let window_s = inv.window_s.unwrap_or(0.0);
            let drift_sentence = if inv.ambient.is_some() {
                " net of ambient drift (subtract)"
            } else {
                ""
            };
            // The observable description carries the direction as an
            // adjective ("leaf 'x' increasing") — good for the vacuity
            // clauses and the held predicate, but composing it after
            // the direction VERB above duplicated the direction
            // ("never increased leaf 'x' increasing"). The miss keeps
            // the verb alone for the leaf arm (the other arms' verbs —
            // advanced/approached/receded — never collide with their
            // descriptions, so they keep the full description).
            let observable_phrase = match inv.observable.as_ref() {
                Some(crate::scenario::ActionObservable::Leaf { leaf, .. }) => {
                    format!("leaf '{leaf}'")
                }
                _ => ae_observable_desc(inv),
            };
            let detail = format!(
                "invariant '{}' MISSED: {} of {} obligated {} (scoped_to at frame {}) never \
                 {} {} within {} driver-unit window_s after the action; worst {} (gen {}) \
                 achieved {} — best in the declared direction, first never-satisfied leads \
                 the roster{}; last seen frame {}. The action's effect is the causal claim \
                 the run had to prove and did not",
                inv.name,
                misses.len(),
                scope.obligated.len(),
                if scope.obligated.len() == 1 {
                    "entity"
                } else {
                    "entities"
                },
                opened_at,
                match inv.observable.as_ref() {
                    Some(crate::scenario::ActionObservable::Leaf { direction, .. }) =>
                        match direction {
                            crate::scenario::LeafDirection::Increasing => "increased",
                            crate::scenario::LeafDirection::Decreasing => "decreased",
                        },
                    Some(crate::scenario::ActionObservable::Vector { .. }) => "advanced",
                    Some(crate::scenario::ActionObservable::Region { approach, .. }) =>
                        match approach {
                            crate::scenario::ApproachDirection::Toward => "approached",
                            crate::scenario::ApproachDirection::Away => "receded",
                        },
                    None => "moved",
                },
                observable_phrase,
                window_s,
                worst.key.index,
                worst.key.generation,
                match worst.best {
                    Some(v) =>
                        format!("{v:.3} at frame {}", worst.best_frame.unwrap_or(*opened_at)),
                    None => "no measurable evidence (no base or no in-window sample ever folded)"
                        .to_string(),
                },
                drift_sentence,
                worst
                    .last_frame
                    .map(|f| f.to_string())
                    .unwrap_or_else(|| "never".to_string()),
            );
            violations.0.report(
                crate::rules::Rule::ActionEffect,
                &inv.name,
                detail,
                worst.last_frame.unwrap_or(last_frame),
            );
            // Attach the miss evidence (`_meta`) — first-write-wins,
            // the pairwise doctrine.
            if let Some(entry) = violations.0.entries.get_mut(&(
                crate::rules::Rule::ActionEffect.name().to_string(),
                inv.name.clone(),
            )) {
                if entry.meta.is_none() {
                    let cap = crate::episode::DEFAULT_ROSTER_CAP;
                    entry.meta = Some(crate::discovery::surface::ViolationMeta {
                        stepping: None,
                        pairwise_episode: None,
                        structure_episode: None,
                        consistency_episode: None,
                        forbidden_episode: None,
                        containment_episode: None,
                        tracks_episode: None,
                        stagnation_episode: None,
                        occupancy_episode: None,
                        eventually_enters_miss: None,
                        action_effect_miss: Some(crate::discovery::surface::ActionEffectMissMeta {
                            action_frame: *opened_at,
                            window_s,
                            obligated_entities: scope.obligated.len() as u64,
                            observable: ae_observable_desc(inv),
                            ambient_subtracted: inv.ambient.is_some(),
                            roster: misses
                                .iter()
                                .take(cap)
                                .map(|r| crate::discovery::surface::ActionEffectMissRosterEntry {
                                    entity: r.key.index,
                                    generation: r.key.generation,
                                    best_value: r.best.map(|v| v as f32),
                                    best_frame: r.best_frame,
                                    last_frame: r.last_frame,
                                })
                                .collect(),
                            roster_truncated: misses.len() > cap,
                        }),
                        unpromoted_rule: None,
                    });
                }
            }
        }
    });
}

/// Post-run audit for `action_effect` invariants: the
/// loud-failure doctrine, all five vacuity clauses
/// `vacuous_invariant` (GATING — never silence):
///
/// 1. The window never opened: the run ended before the action
///    frame — the obligation never began, so nothing was judged
///    (a miss would be on air; a pass would be unearned).
/// 2. A scoped_to that matched ZERO entities at the action
///    frame — an obligation about nothing proves nothing.
/// 3. An ambient subtract whose ambient_reference matched ZERO
///    entities at the action frame — a drift estimate from a
///    reference population that never existed.
/// 4. A bound, non-empty scope whose observable never resolved
///    for ANY obligated member on ANY in-window frame — zero
///    records folded. An obligation nothing observable ever
///    discharged is unjudgeable either way (a miss would have no
///    evidence to cite; a pass would certify a claim the run
///    never observed — the review's HIGH-2: never silence).
/// 5. An ambient subtract whose reference population matched
///    at the action frame but never yielded ONE measurable
///    sample across the window — the drift estimate folded to
///    the nothing-to-subtract zero the whole run. A silent
///    zero is a stolen vacuity verdict (the review's HIGH-1):
///    the subtraction is not happening; saying so beats
///    pretending it divided something out.
///
/// Config-errored invariants are suppressed (their oracle_error
/// already told the story).
pub fn audit_action_effect(
    invariants: &[Invariant],
    book: &ActionEffectBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::ActionEffect)
    {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        let mut push_vacuous = |detail: String, last_detail: String| {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail,
                last_detail,
                meta: None,
                issue: None,
            });
        };
        let Some(opened_at) = book.opened_at.get(&inv.name).copied() else {
            // Clause 1: the run ended before (or exactly AT)
            // the action frame — the window never opened.
            // Boundary-honest: at equality (run end == action
            // frame) the plain "before" would be an arithmetic
            // lie (LOW-1); "never reached" is true at BOTH
            // strict-before and at-equality.
            let frame = inv.action.as_ref().map(|a| a.frame).unwrap_or(0);
            push_vacuous(
                format!(
                    "invariant '{}' never had its action frame fire: the run ended \
                     (frame {}) with the action's authored injection frame ({}) \
                     never reached — the obligation window never opened and the \
                     rule judged nothing",
                    inv.name, last_frame, frame
                ),
                format!(
                    "invariant '{}' action frame {} never reached (run ended at {})",
                    inv.name, frame, last_frame
                ),
            );
            continue;
        };
        let Some(scope) = book.scopes.get(&inv.name) else {
            continue;
        };
        if scope.obligated.is_empty() {
            // Clause 2: zero-match scoped_to at the action frame.
            let name = inv
                .scoped_to
                .as_ref()
                .map(|sel| sel.render())
                .unwrap_or_else(|| "the selector".to_string());
            push_vacuous(
                format!(
                    "invariant '{}' scoped_to ('{name}') matched ZERO entities at the \
                     action frame ({opened_at}); an obligation about nothing proves \
                     nothing — a pass would read as a verified effect that never had \
                     a subject",
                    inv.name
                ),
                format!(
                    "invariant '{}' scoped_to matched zero entities at frame {}",
                    inv.name, opened_at
                ),
            );
        }
        if inv.ambient.is_some() && scope.ambient_reference.is_empty() {
            // Clause 3: zero-match ambient_reference at the
            // action frame.
            let name = inv
                .ambient_reference
                .as_ref()
                .map(|sel| sel.render())
                .unwrap_or_else(|| "the selector".to_string());
            push_vacuous(
                format!(
                    "invariant '{}' declared ambient \"subtract\" whose ambient_reference \
                     ('{name}') matched ZERO entities at the action frame ({opened_at}) \
                     (net of the obligated population); a drift estimate with no \
                     reference population divides out nothing and judges nothing",
                    inv.name
                ),
                format!(
                    "invariant '{}' ambient_reference matched zero entities at frame {}",
                    inv.name, opened_at
                ),
            );
        }
        // Clause 4: a bound, non-empty scope that never folded
        // ONE obligated record across the window — the
        // observable never resolved at any tier for any member
        // (HIGH-2: without this clause the run reads as a
        // silent PASS — a certified causal claim nothing ever
        // observed).
        if !scope.obligated.is_empty() {
            let records = book.records.get(&inv.name);
            let folded = records
                .is_some_and(|recs| scope.obligated.iter().any(|key| recs.contains_key(key)));
            if !folded {
                push_vacuous(
                    format!(
                        "invariant '{}' bound {} obligated {} at the action frame \
                         ({opened_at}) but the observable ({}) never resolved for \
                         any of them on any in-window frame — an obligation nothing \
                         observable ever discharged proves nothing; a pass would be \
                         an unseen causal claim",
                        inv.name,
                        scope.obligated.len(),
                        if scope.obligated.len() == 1 {
                            "entity"
                        } else {
                            "entities"
                        },
                        ae_observable_desc(inv),
                    ),
                    format!(
                        "invariant '{}' observable never resolved for any obligated entity",
                        inv.name
                    ),
                );
            }
        }
        // Clause 5: the reference population matched at the
        // action frame but never produced ONE measurable sample
        // across the window (HIGH-1): the per-population leaf
        // fix reads the reference through its OWN component, so
        // a post-fix unmeasurable reference is genuinely absent
        // data — but a drift estimate that stayed at the
        // nothing-to-subtract zero the whole run is a silent
        // vacuity (the subtraction is not happening).
        if inv.ambient.is_some() && !scope.ambient_reference.is_empty() {
            let ambient_records = book.ambient_records.get(&inv.name);
            let measured = ambient_records.is_some_and(|recs| {
                scope
                    .ambient_reference
                    .iter()
                    .any(|key| recs.contains_key(key))
            });
            if !measured {
                let name = inv
                    .ambient_reference
                    .as_ref()
                    .map(|sel| sel.render())
                    .unwrap_or_else(|| "the selector".to_string());
                push_vacuous(
                    format!(
                        "invariant '{}' declared ambient \"subtract\" whose \
                         ambient_reference ('{name}') matched {} {} at the action \
                         frame ({opened_at}) but the observable ({}) never resolved \
                         for any of them on any in-window frame — the drift estimate \
                         folded to zero the whole run; a subtraction that never \
                         measured anything cannot divide anything out",
                        inv.name,
                        scope.ambient_reference.len(),
                        if scope.ambient_reference.len() == 1 {
                            "entity"
                        } else {
                            "entities"
                        },
                        ae_observable_desc(inv),
                    ),
                    format!(
                        "invariant '{}' ambient_reference never yielded a measurable sample",
                        inv.name
                    ),
                );
            }
        }
    }
    entries
}

#[cfg(test)]
mod ae_audit_tests {
    //! White-box tests for the `audit_action_effect` vacuity
    //! clauses that are load-unreachable through validated
    //! scenarios (clause 1 died to the MED-1 action-frame fit
    //! check; 4 and 5 need a hand-built bookkeeping state the
    //! run loop would never produce on its own). The judge-side
    //! integration shapes (clauses 2–5, mixed rosters) live in
    //! tests/it/action_effect.rs.
    use super::*;

    fn inv_from(json: serde_json::Value) -> Invariant {
        serde_json::from_value(json).expect("test invariant authoring")
    }

    fn ae_inv() -> Invariant {
        inv_from(serde_json::json!({
            "name": "press_moves_racers",
            "rule": "action_effect",
            "action": {"kind": "key", "code": "space", "frame": 150},
            "scoped_to": {"with_component": {"name": "AeRacer"}},
            "observable": {"kind": "leaf", "leaf": "translation.x", "direction": "increasing"},
            "window_s": 1.0,
        }))
    }

    fn book_with(
        inv: &Invariant,
        obligated: &[crate::episode::StagKey],
        ambient: &[crate::episode::StagKey],
        obligated_records: &[crate::episode::StagKey],
        ambient_records: &[crate::episode::StagKey],
    ) -> ActionEffectBookkeeping {
        let mut book = ActionEffectBookkeeping::default();
        book.opened_at.insert(inv.name.clone(), 120);
        book.opened_driver.insert(inv.name.clone(), Some(2.0));
        book.scopes.insert(
            inv.name.clone(),
            AeScope {
                obligated: obligated.to_vec(),
                ambient_reference: ambient.to_vec(),
            },
        );
        let recs = book.records.entry(inv.name.clone()).or_default();
        for key in obligated_records {
            recs.insert(
                *key,
                AeRecord {
                    base: Some(AeRaw::Leaf(0.0)),
                    best: Some((0.0, 120)),
                    last_frame: Some(120),
                    satisfied_at: None,
                },
            );
        }
        let amb = book.ambient_records.entry(inv.name.clone()).or_default();
        for key in ambient_records {
            amb.insert(
                *key,
                AeRecord {
                    base: Some(AeRaw::Leaf(0.0)),
                    best: None,
                    last_frame: Some(120),
                    satisfied_at: None,
                },
            );
        }
        book
    }

    fn k(index: u32) -> crate::episode::StagKey {
        crate::episode::StagKey::new(index, 0)
    }

    /// Clause 1 keeps its equality-honest wording even when a
    /// direct caller (no validator) hands the audit a window
    /// that never opened. The message must NOT claim "before"
    /// when the run ends exactly AT the action frame.
    #[test]
    fn audit_clause_1_wording_is_honest_at_equality() {
        let inv = ae_inv();
        let book = ActionEffectBookkeeping::default();
        // Run ends exactly at the action frame (150).
        let entries = audit_action_effect(std::slice::from_ref(&inv), &book, 150);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].rule, "vacuous_invariant");
        assert!(
            entries[0]
                .detail
                .contains("never had its action frame fire"),
            "{}",
            entries[0].detail
        );
        assert!(
            entries[0]
                .detail
                .contains("run ended (frame 150) with the action's authored injection frame (150) never reached"),
            "at equality the wording must be \"never reached\", never \"before\": {}",
            entries[0].detail
        );
        assert!(
            !entries[0].detail.contains("before"),
            "the arithmetic claim must not lie at the boundary: {}",
            entries[0].detail
        );
    }

    /// Clause 4: a bound, non-empty, wholly unobservable scope is
    /// NEVER a silent pass — even when only the audit is asked
    /// (the judge-side twin is the integration probe-D test).
    #[test]
    fn audit_clause_4_fires_on_wholly_unmeasurable_scope() {
        let inv = ae_inv();
        // Scope bound with two members, but not ONE record folded.
        let book = book_with(&inv, &[k(1), k(2)], &[], &[], &[]);
        let entries = audit_action_effect(std::slice::from_ref(&inv), &book, 240);
        assert_eq!(entries.len(), 1);
        assert!(
            entries[0].detail.contains("bound 2 obligated entities"),
            "{}",
            entries[0].detail
        );
        assert!(
            entries[0].detail.contains("never resolved for any of them"),
            "{}",
            entries[0].detail
        );
    }

    /// Clause 4 stays QUIET when the population WAS observable
    /// (records folded) — vacuity never competes with a real
    /// judged miss.
    #[test]
    fn audit_clause_4_quiet_when_records_folded() {
        let inv = ae_inv();
        let book = book_with(&inv, &[k(1)], &[], &[k(1)], &[]);
        let entries = audit_action_effect(std::slice::from_ref(&inv), &book, 240);
        assert!(
            entries.is_empty(),
            "an observable scope's story belongs to the judge, not the audit: {entries:?}"
        );
    }

    /// Clause 5: the reference population matched at the action
    /// frame but never yielded one measurable sample — the drift
    /// estimate folded to zero all run; a silent zero is a
    /// stolen vacuity verdict.
    #[test]
    fn audit_clause_5_fires_on_never_measurable_reference() {
        let mut inv = ae_inv();
        inv.ambient = Some(crate::scenario::AmbientMode::Subtract);
        inv.ambient_reference = Some(crate::enums::TargetSelector::WithComponent {
            name: "AeScenery".into(),
        });
        // Ambitious: reference matched (2 keys), records for the
        // OBLIGATED side folded (observable there), but the
        // ambient side never produced a sample.
        let book = book_with(&inv, &[k(1)], &[k(7), k(8)], &[k(1)], &[]);
        let entries = audit_action_effect(std::slice::from_ref(&inv), &book, 240);
        assert_eq!(entries.len(), 1);
        assert!(
            entries[0]
                .detail
                .contains("ambient_reference ('AeScenery') matched 2 entities"),
            "{}",
            entries[0].detail
        );
        assert!(
            entries[0]
                .detail
                .contains("a subtraction that never measured anything"),
            "{}",
            entries[0].detail
        );
    }

    /// Clause 5 stays QUIET when the reference population folded
    /// real samples — the subtraction happened; no vacuity.
    #[test]
    fn audit_clause_5_quiet_when_reference_measured() {
        let mut inv = ae_inv();
        inv.ambient = Some(crate::scenario::AmbientMode::Subtract);
        inv.ambient_reference = Some(crate::enums::TargetSelector::WithComponent {
            name: "AeScenery".into(),
        });
        let book = book_with(&inv, &[k(1)], &[k(7)], &[k(1)], &[k(7)]);
        let entries = audit_action_effect(std::slice::from_ref(&inv), &book, 240);
        assert!(
            entries.is_empty(),
            "a working subtraction is never vacuous: {entries:?}"
        );
    }
}
