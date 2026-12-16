use super::*;

// ---------------------------------------------------------------------------
// structure_clearance: the variable-margin spatial oracle
// (judgement layer, spatial family — the v0.27 first-build of the
// same queue; pairwise_separation's episode/soak doctrine
// transposed to per-entity margins read live from a reflected
// leaf). The motivating defect (overmind, RED twin 2de6471): a
// founding gate exempting one founding path (vent-anchored
// extractors) lets structures complete interpenetrating — the
// pair-sum rule a flat min_distance cannot scale (a bastion's
// hull is not a storehouse's). Observation value = penetration
// DEPTH (margin_sum − distance), LargerIsWorse — the
// forbidden_region fold doctrine, so the worst observation is
// the deepest interpenetration, not the nearest shave.
// ---------------------------------------------------------------------------

/// Bookkeeping for `structure_clearance` invariants (same
/// doctrine as [`PairwiseBookkeeping`]): per-frame recorder
/// ownership, full-series observability flags for the vacuity
/// audit, one fold engine per invariant.
#[derive(Resource, Default)]
pub struct StructureClearanceBookkeeping {
    /// Invariant name → the selector resolved AND a pair was
    /// checkable in at least one observed frame (≥2 checkable
    /// entities: marker + variant (when restricted) + Transform +
    /// readable margin leaf). Otherwise vacuous — a clearance
    /// rule with nothing to pairwise proves nothing (the zero-or-
    /// one-structure run never silently passes).
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`); the
    /// audit suppresses its vacuity entry (N-B/N-C doctrine).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the fold engine. One folder per
    /// invariant (keyed by PairKey — entity-index ordered pairs).
    pub folders:
        std::collections::HashMap<String, crate::episode::EpisodeFolder<crate::episode::PairKey>>,
    /// Invariant name → the pass-side held statistics, folding
    /// alongside the engine so sub-soak interpenetrations survive
    /// the soak judgment as near-miss story.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
}

impl StructureClearanceBookkeeping {
    /// The fold engine's vocabulary: PairKey (ordered entity-index
    /// pairs) with LargerIsWorse — the observation is a
    /// penetration DEPTH (margin_sum − distance), so the worst
    /// observation is the DEEPEST interpenetration. `Default`'s
    /// SmallerIsWorse is the pairwise DISTANCE convention and
    /// would name the shallowest graze as worst (the
    /// ConsistencyBookkeeping::new_folder doctrine, made explicit
    /// at the type-erased HashMap boundary).
    fn new_folder() -> crate::episode::EpisodeFolder<crate::episode::PairKey> {
        crate::episode::EpisodeFolder::new(
            crate::episode::DEFAULT_ROSTER_CAP,
            crate::episode::WorstDirection::LargerIsWorse,
        )
    }
}

/// One frame's structure_clearance outcome for one invariant
/// (owned-data phase-split doctrine).
struct ScOutcome {
    /// The frame's violating pairs, observed as penetration DEPTH
    /// (margin_sum − distance > 0).
    pairs: Vec<crate::episode::Observation<crate::episode::PairKey>>,
    /// The driver-leaf sample in the driver's own unit; `None` on
    /// a gap.
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// The selector resolved AND ≥2 checkable entities co-existed
    /// this frame.
    pairable: bool,
    /// How many checkable entities the enumeration walked this
    /// frame — the workload figure behind `pair_judgments`.
    checkable_count: usize,
    /// The frame's smallest CLEARANCE HEADROOM over all enumerated
    /// pairs — distance − margin_sum (smallest = closest graze;
    /// negative = interpenetrating, and the episode fold owns
    /// that verdict). Predicate-independent (the held trace's
    /// closest-approach analog: the most-negative/most-grazed
    /// pair, NOT the most-cleared one). `None` only on the
    /// non-pairable shapes.
    min_headroom: Option<f64>,
}

/// Driver-loop recorder for `structure_clearance` invariants:
/// selects every entity carrying the named registered component
/// (optionally restricted to live enum variants named in
/// `variant_any` — the leaf_where variant-equality code
/// generalized to set membership), requires every PAIR to keep
/// distance ≥ the SUM of their per-entity margins (read live from
/// the reflected `margin_component`.`margin_path` leaf), folds
/// violating frames into episodes, and judges each closed episode
/// against the `window_s` soak in driver units — pairwise's
/// doctrine verbatim, with per-entity margins where pairwise has
/// one flat `min_distance`.
///
/// Enumeration cost is the same O(n²) the author bounds by choosing
/// the selector; `all` is rejected at load. Entities carrying the
/// selector marker but no Transform, or no readable margin leaf,
/// are NOT CHECKABLE (skipped) — the bounds-recorder doctrine, an
/// authoring gap disclosed by vacuity, never a per-frame error.
pub fn record_structure_clearance(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::StructureClearance)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<StructureClearanceBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("structure clearance checks");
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
    let registry = atr.read();

    let mut outcomes: Vec<(Invariant, ScOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_structure_clearance(world, &registry, inv, frame, tps),
        ));
    }
    drop(registry);

    world.resource_scope(|world, mut book: Mut<StructureClearanceBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_sc_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Enumerate the frame's violating pairs for one invariant (the
/// read phase): variant filter, margin leaf per entity, pair-sum
/// predicate, depth observations.
fn eval_structure_clearance(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> ScOutcome {
    let err = |why: String| ScOutcome {
        pairs: vec![],
        driver: None,
        config_error: Some(why),
        pairable: false,
        checkable_count: 0,
        min_headroom: None,
    };
    let target_names: Vec<String> = match inv
        .target_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        Some(ns) => ns.to_vec(),
        None => {
            return err("structure_clearance requires a with_component selector (validated)".into())
        }
    };
    let Some(margin_component) = inv.margin_component.as_deref() else {
        return err("structure_clearance requires 'margin_component' (validated)".into());
    };
    let Some(margin_path) = inv.margin_path.as_deref() else {
        return err("structure_clearance requires 'margin_path' (validated)".into());
    };
    // Per-name reflective tiers (union-or-nothing: every name
    // resolves its registration + ReflectComponent data — the
    // margin read goes through the MARGIN component, orthogonal
    // to the selector union; see the marker-union memo's G2
    // orthogonality ruling).
    let mut tiers: Vec<bevy_ecs::reflect::ReflectComponent> = Vec::new();
    let mut memberships: Vec<bevy_ecs::component::ComponentId> = Vec::new();
    for name in &target_names {
        let type_reg = match resolve_registration(registry, name, "component") {
            Ok(t) => t,
            Err(why) => return err(why),
        };
        let Some(reflect_component) = type_reg
            .data::<bevy_ecs::reflect::ReflectComponent>()
            .cloned()
        else {
            return err(not_a_reflected_component_message(name));
        };
        tiers.push(reflect_component);
        if let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) {
            memberships.push(component_id);
        }
    }
    let margin_reg = match resolve_registration(registry, margin_component, "component") {
        Ok(t) => t,
        Err(why) => return err(why),
    };
    let Some(margin_reflect) = margin_reg.data::<bevy_ecs::reflect::ReflectComponent>() else {
        return err(not_a_reflected_component_message(margin_component));
    };
    // Cache the numeric-leaf resolution strings per archetype walk
    // below: resolve_entity_numeric_path mirrors the margin leaf
    // against the margin component first, so the leaf form `0` on a
    // newtype resolves exactly as tracks' follower leaf does.
    // Collect (entity index, translation, margin) for every entity
    // carrying the marker AND a Transform AND a readable numeric
    // margin leaf — the not-checkable doctrine skips the rest.
    let mut nodes: Vec<(u32, [f32; 3], f64)> = Vec::new();
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for (tier_i, component_id) in memberships.iter().enumerate() {
        let reflect_component = &tiers[tier_i];
        for archetype in world.archetypes().iter() {
            if !archetype.components().contains(component_id) {
                continue;
            }
            for entry in archetype.entities() {
                let entity = entry.id();
                if !seen.insert(entity) {
                    continue; // dual-marker: already collected.
                }
                let Ok(entity_ref) = world.get_entity(entity) else {
                    continue;
                };
                let Some(transform) = entity_ref.get::<Transform>() else {
                    continue;
                };
                let Some(margin_view) = margin_reflect.reflect(entity_ref) else {
                    continue;
                };
                let margin = match resolve_entity_numeric_path(
                    margin_view.as_reflect(),
                    &entity_ref,
                    margin_path,
                ) {
                    Ok(v) => v,
                    // Wrong-variant/unresolvable ON THIS INSTANCE:
                    // a skip, not an error (the tracks doctrine —
                    // per-instance leaf failures never blame the
                    // game).
                    Err(_) => continue,
                };
                if !margin.is_finite() || margin <= 0.0 {
                    continue;
                }
                // variant_any: live variant-set membership — the
                // leaf_where variant-equality code generalized.
                // The selector component ROOT is the enum; the
                // live variant name must be a member.
                if let Some(variants) = inv.variant_any.as_deref() {
                    let Some(marker_reflect) = reflect_component.reflect(entity_ref) else {
                        continue;
                    };
                    let holds = matches!(
                        marker_reflect.as_reflect().as_partial_reflect().reflect_ref(),
                        bevy_reflect::ReflectRef::Enum(e)
                            if variants.iter().any(|v| e.variant_name() == v)
                    );
                    if !holds {
                        continue;
                    }
                }
                let translation = transform.translation;
                nodes.push((
                    entity_ref.id().index().index(),
                    [translation.x, translation.y, translation.z],
                    margin,
                ));
            }
        }
    }
    // Registered but never instantiated, or a lone survivor: zero
    // pairs to check — vacuity is the audit's call, frames are
    // clean.
    if nodes.len() < 2 {
        return ScOutcome {
            pairs: vec![],
            driver: frame_clock(frame, tps),
            config_error: None,
            pairable: false,
            checkable_count: nodes.len(),
            min_headroom: None,
        };
    }
    let mut pairs: Vec<crate::episode::Observation<crate::episode::PairKey>> = Vec::new();
    // Headroom extremum: the smallest clearance (distance −
    // margin_sum) over ALL pairs this frame — the CLOSEST GRAZE,
    // the held trace's closest-approach analog. Finite only: NaN
    // must not poison the extremum (finite_transforms owns NaN
    // findings).
    let mut min_headroom: Option<f64> = None;
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            let (a_index, a_pos, a_margin) = nodes[i];
            let (b_index, b_pos, b_margin) = nodes[j];
            let dx = a_pos[0] - b_pos[0];
            let dy = a_pos[1] - b_pos[1];
            let dz = a_pos[2] - b_pos[2];
            let distance = (dx * dx + dy * dy + dz * dz).sqrt();
            if !distance.is_finite() {
                continue;
            }
            // Clearance headroom: distance − margin_sum (smallest
            // = the closest graze, the held trace's witness; a
            // NEGATIVE value here is the same fact as a positive
            // depth below — the episode fold owns that verdict).
            let headroom = distance as f64 - a_margin - b_margin;
            if min_headroom.is_none_or(|best| headroom < best) {
                min_headroom = Some(headroom);
            }
            // The episode observation is the penetration DEPTH,
            // the same magnitude with the OPPOSITE sign, so the
            // LargerIsWorse folder's worst is the deepest
            // interpenetration.
            let depth = a_margin + b_margin - distance as f64;
            if depth > 0.0 && depth.is_finite() {
                pairs.push(crate::episode::Observation {
                    key: crate::episode::PairKey::new(a_index, b_index),
                    value: depth as f32,
                });
            }
        }
    }
    // Driver sample: declared leaf, or the frame clock (seconds).
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        _ => return err("structure_clearance's driver needs both halves (validated)".into()),
    };
    ScOutcome {
        pairs,
        driver,
        config_error: None,
        pairable: true,
        checkable_count: nodes.len(),
        min_headroom,
    }
}

/// Write-phase fold of one frame's outcome: feed the engine, judge
/// any closed episode against the soak, report ONE finding with
/// the episode's evidence.
fn apply_sc_outcome(
    inv: &Invariant,
    outcome: &ScOutcome,
    frame: u64,
    book: &mut StructureClearanceBookkeeping,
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
    if outcome.pairable {
        book.matched.insert(inv.name.clone());
    }
    if outcome.pairable {
        let n = outcome.checkable_count as u64;
        let stats = book.episode_stats.entry(inv.name.clone()).or_default();
        stats.observe_frame(Some(n * (n - 1) / 2), None);
        // Headroom extremum fold: closest graze over ALL judged
        // frames, in the closest-approach slot (the same pass-side
        // witness — here distance − margin_sum; smaller = closer
        // to interpenetration, negative once inside).
        if let Some(headroom) = outcome.min_headroom {
            stats.observe_closest_approach(headroom, frame);
        }
    }
    let folder = book
        .folders
        .entry(inv.name.clone())
        .or_insert_with(StructureClearanceBookkeeping::new_folder);
    let closed = folder.push(frame, outcome.driver, &outcome.pairs);
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        judge_sc_episode(inv, &closed, violations);
    }
}

/// Soak judgment and finding emission for one closed episode:
/// discard sub-soak episodes as transient fly-bys; report one
/// finding naming the worst pair, its depth, and the roster
/// evidence. The folder was constructed LargerIsWorse (depth), so
/// `worst` is the deepest interpenetration in the episode.
fn judge_sc_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<crate::episode::PairKey>,
    violations: &mut crate::state::Violations,
) {
    let Some(window_s) = inv.window_s else {
        return; // Validated required; defensive only.
    };
    if ep.driver_span < window_s as f64 {
        // Sub-soak: a transient fly-by the doctrine discards.
        return;
    }
    let worst = &ep.worst;
    let (span, span_unit) = match inv.driver_path.as_deref() {
        Some(_) => (ep.driver_span, " driver units"),
        None => (ep.driver_span, "s of frame clock"),
    };
    violations.report(
        crate::rules::Rule::StructureClearance,
        &inv.name,
        format!(
            "entities #{} and #{} interpenetrated by {:.3} (distance < \
             the sum of their margins), sustained for {:.3}{} across \
             frames {}–{} ({} violating pair{}, worst depth {:.3}); \
             structures this close occupy the same space, not a \
             fly-by",
            worst.key.low,
            worst.key.high,
            worst.value,
            span,
            span_unit,
            ep.start_frame,
            ep.end_frame,
            ep.distinct_keys,
            if ep.distinct_keys == 1 { "" } else { "s" },
            worst.value,
        ),
        ep.start_frame,
    );
    if let Some(entry) = violations.entries.get_mut(&(
        crate::rules::Rule::StructureClearance.name().to_string(),
        inv.name.clone(),
    )) {
        entry.last_frame = entry.last_frame.max(ep.end_frame);
        if entry.meta.is_none() {
            entry.meta = Some(crate::discovery::surface::ViolationMeta {
                stepping: None,
                pairwise_episode: None,
                structure_episode: Some(sc_meta_of(ep)),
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

/// Convert a closed episode into its `_meta` evidence block. The
/// roster's wire field is `worst_depth` (NOT pairwise's
/// `worst_distance` — the observation is a depth, larger worse;
/// reusing the distance name would silently invert the reader's
/// arithmetic).
fn sc_meta_of(
    ep: &crate::episode::ClosedEpisode<crate::episode::PairKey>,
) -> crate::discovery::surface::StructureEpisodeMeta {
    crate::discovery::surface::StructureEpisodeMeta {
        sampled_pairs: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::StructureRosterEntry {
                low: r.key.low,
                high: r.key.high,
                first_frame: r.first_frame,
                worst_depth: r.worst_value,
                worst_frame: r.worst_frame,
                violating_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
    }
}

/// Run-end drain: an episode still open at the last frame is a
/// complete stretch on its own (pairwise's drain doctrine).
pub fn close_structure_clearance_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::StructureClearance)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<StructureClearanceBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for inv in &invariants {
            let closed = book
                .folders
                .get_mut(&inv.name)
                .and_then(|folder| folder.close_run());
            if let Some(closed) = closed {
                book.episode_stats
                    .entry(inv.name.clone())
                    .or_default()
                    .observe_episode_span(closed.driver_span, closed.start_frame);
                judge_sc_episode(inv, &closed, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `structure_clearance` invariants (mirrors
/// [`audit_pairwise_separation`]): a selector that never had a
/// pair to check proves nothing — the zero-or-one-structure run
/// reports `vacuous_invariant`, never a silent pass.
pub fn audit_structure_clearance(
    invariants: &[Invariant],
    book: &StructureClearanceBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::StructureClearance)
    {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        if !book.matched.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never had a pair to check over the whole run; \
                     the check proves nothing until there are two checkable \
                     entities",
                    inv.name
                ),
                last_detail: format!("invariant '{}' never had a pair to check", inv.name),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}
