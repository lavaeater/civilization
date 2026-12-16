use super::*;

// ---------------------------------------------------------------------
// derived_transform_consistency: the compositional-identity recorder
// (judgement layer, slice 2, part 3).
//
// Doctrine: observe POST-UPDATE — the recorder runs from the driver
// loop after `app.update()` returns, so both sides of the identity
// are read at the same SETTLED frame (post-PostUpdate,
// post-TransformPropagate). The check asks "is the stored
// (Transform, GlobalTransform, parent's GlobalTransform) triple
// internally consistent", NEVER "did the game call propagate": a
// naive Update-scheduled direct write self-repairs by
// PostUpdate/propagation in the same frame and is invisible here —
// only divergence that SURVIVES propagation is observable, and that
// is precisely the class the rule means to catch (stale globals:
// writes the game performs after propagation, or propagation runs
// that skipped a subtree).
// ---------------------------------------------------------------------

/// Bookkeeping for `derived_transform_consistency` invariants across
/// frames (the pairwise bookkeeping doctrine, one shape per rule):
/// observability for the vacuity audit, once-per-error-class dedup,
/// and the per-invariant fold engine.
#[derive(Resource, Default)]
pub struct ConsistencyBookkeeping {
    /// Invariant name → at least one parented, checkable entity was
    /// observed in at least one judged frame. Otherwise the world
    /// is flat and the audit reports `hierarchy_absent`
    /// (informational — a flat world is a coherent scene the rule
    /// cannot judge, not a misauthored invariant).
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → at least one in-scope parented entity was
    /// seen whose parent was never observable with a
    /// GlobalTransform. When `matched` is ALSO empty the world is
    /// NOT flat — the audit reports `unjudgeable_parent` instead of
    /// the flattering `hierarchy_absent`; when `matched` is set,
    /// the audit still discloses the partial blindness once.
    pub unjudgeable_parent: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen during
    /// the run (already reported as `oracle_error`); the audit
    /// suppresses its vacuity entry so the game is not blamed for
    /// an author-side problem.
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the fold engine (entity keys, worst = the
    /// MAXIMUM deviation — compositional severity is incoherence).
    pub folders: std::collections::HashMap<String, crate::episode::EpisodeFolder<u32>>,
    /// Invariant name → the pass-side held statistics (the
    /// passing-invariant trace — see
    /// [`crate::held::EpisodeHeldStats`]), the same doctrine as
    /// pairwise's.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
}

impl ConsistencyBookkeeping {
    /// The folder shape for a consistency invariant: entity keys,
    /// larger-is-worse. Constructed explicitly (not via Default) so
    /// the direction choice stays visible at the type-erased
    /// HashMap boundary.
    fn new_folder() -> crate::episode::EpisodeFolder<u32> {
        crate::episode::EpisodeFolder::new(
            crate::episode::DEFAULT_ROSTER_CAP,
            crate::episode::WorstDirection::LargerIsWorse,
        )
    }
}

/// One frame's consistency outcome for one invariant (the
/// owned-data phase-split doctrine: computed under `&World`, applied
/// after the borrow ends).
struct DtcOutcome {
    /// The frame's violating observations: (entity index, deviation
    /// magnitude — the largest per-element affine delta between the
    /// observed and parent-composed GlobalTransform). Empty = a
    /// clean frame, which ends any open episode.
    obs: Vec<crate::episode::Observation<u32>>,
    /// The driver-leaf sample in the driver's own unit; `None` on a
    /// gap (driver resource absent / leaf non-finite).
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// At least one parented, checkable entity was observed this
    /// frame (observability for the vacuity audit).
    parented_seen: bool,
    /// At least one in-scope parented entity was seen this frame
    /// whose PARENT was unobservable (no readable GlobalTransform)
    /// — the anti-false-confidence signal that distinguishes a
    /// broken-but-unreadable hierarchy from a flat world.
    unjudgeable_parent: bool,
    /// How many parented, checkable entities the walk judged this
    /// frame — the workload figure behind `entity_judgments`. Zero
    /// when nothing was checkable.
    checkable_count: usize,
}

/// The default ε when the author omits `tolerance`: 1e-4 absolute
/// per element. Healthy f32 composition of sane-magnitude chains
/// reproduces propagation's own arithmetic (same `mul_transform`
/// path) and sits at ~0..1e-5; real misses (frozen globals under a
/// moving parent) diverge by whole units. The default separates
/// noise from signal on both sides; deep hierarchies or
/// large-coordinate scenes loosen it explicitly (a deliberate
/// author decision, not a hidden growth formula).
pub const DEFAULT_CONSISTENCY_TOLERANCE: f32 = 1e-4;

/// The default startup-settle skip when the author omits
/// `grace_frames`: the first 3 frames. Relationship application and
/// the first propagation settle asynchronously during the startup
/// sequence, so the earliest frames can legitimately disagree; three
/// frames covers a warm-up + first-propagation cycle at any sane tps
/// without opening a blind spot an author must remember to close.
pub const DEFAULT_GRACE_FRAMES: u32 = 3;

/// Per-entity opt-out honored by `derived_transform_consistency` in
/// ANY selection mode: attach it once to an entity that legitimately
/// writes its `GlobalTransform` after transform propagation (camera
/// smoothing ghosts, interpolation layers) and the rule ignores that
/// entity, scoped to that rule alone — no other enumeration or
/// oracle consults it. Reflect-registered under takeover so the
/// selector/exclude grammar can coherently co-name it, but never a
/// requirement: the component is plain ECS, usable whether or not
/// this game reflects its own types.
///
/// Lives here — not in the takeover-gated `plugin` module — because
/// this recorder (always compiled, every feature combination,
/// including in-process builds with no `plugin` module) resolves
/// the marker's component ID to honor it. `plugin` re-exports the
/// type under its original crate path, so consumer code is
/// unchanged.
#[derive(
    bevy_ecs::component::Component,
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    bevy_reflect::Reflect,
)]
#[reflect(bevy_ecs::reflect::ReflectComponent)]
pub struct SkipDerivedConsistency;

/// Record one frame of `derived_transform_consistency` evidence.
/// Driver-loop recorder doctrine (see the pairwise recorder): the
/// driver calls this AFTER `app.update()` returns, with the frame
/// index and tps, so both sides of the identity are read at the
/// same settled, post-propagation frame.
pub fn record_derived_transform_consistency(world: &mut World, frame: u64, tps: u64) {
    // Clone the relevant invariants out so no world borrow survives
    // the phase split below. Grace frames are per-invariant (each
    // authoring decides its own startup-settle window): an invariant
    // whose grace has not elapsed is simply not judged this frame.
    // Skipping without observing cannot close an open episode —
    // grace frames always precede an invariant's first judged frame
    // (frames increase monotonically), so none can be open.
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::DerivedTransformConsistency)
                .filter(|i| frame >= i.grace_frames.unwrap_or(DEFAULT_GRACE_FRAMES) as u64)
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
        // per invariant, once per distinct error class.
        world.resource_scope(|world, mut book: Mut<ConsistencyBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("derived-transform consistency checks");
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

    // Read phase: enumerate under &World, no mutable borrows.
    let mut outcomes: Vec<(Invariant, DtcOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_consistency(world, &registry, inv, frame, tps),
        ));
    }
    drop(registry);

    // Write phase: fold, judge soak, report one finding per
    // soaked episode.
    world.resource_scope(|world, mut book: Mut<ConsistencyBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_dtc_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Enumerate the frame's incoherent parent-child triples for one
/// invariant (the read phase). Selection: an optional
/// `with_component` selector (absent or `all` = every parented
/// entity — the whole hierarchy is exactly what this rule is for),
/// minus `exclude_components` prefix matches, minus the per-instance
/// `SkipDerivedConsistency` marker.
fn eval_consistency(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> DtcOutcome {
    let err = |why: String| DtcOutcome {
        obs: vec![],
        driver: None,
        config_error: Some(why),
        parented_seen: false,
        unjudgeable_parent: false,
        checkable_count: 0,
    };
    // Driver sample: declared leaf, or the frame clock (seconds) —
    // pairwise's grammar verbatim.
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                // Absent resource: a gap, not an error (late
                // arrivals, mid-run removal, teardown).
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        // Lint guarantees both halves or neither; defensive only.
        _ => {
            return err(
                "derived_transform_consistency's driver needs both halves (validated)".into(),
            )
        }
    };
    // The selector, when present, names a component TYPE the entity
    // must carry (validation + lint guarantee resolution when the
    // type exists at all). Absent or `all` = the whole hierarchy.
    // A union selector = ANY-member archetype membership (a set
    // union: an entity bearing any named marker is in scope).
    let mut selector_ids: Vec<bevy_ecs::component::ComponentId> = Vec::new();
    if let Some(names) = inv
        .target_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        for name in names {
            let type_reg = match resolve_registration(registry, name, "component") {
                Ok(t) => t,
                Err(why) => return err(why),
            };
            match world.components().get_valid_id(type_reg.type_id()) {
                Some(id) => selector_ids.push(id),
                // Registered but carrying no component role in this
                // app: NO entity can bear it, so it contributes no
                // entities (other names still may — union-or-
                // nothing holds the resolution, not instantiation).
                None => continue,
            }
        }
    }
    // exclude_components: component IDs resolved from the prefixes'
    // matched TYPE PATHS. A prefix can name a whole module, so
    // exclusion is decided per TYPE PATH (any registered type whose
    // path starts with a prefix — the progress-surface exclude
    // semantics), then reduced to the component IDs entities
    // actually carry. Prefixes are deliberately NOT lint-probed:
    // exact resolution is the wrong question for a prefix.
    let exclude_ids: Vec<bevy_ecs::component::ComponentId> = if inv.exclude_components.is_empty() {
        Vec::new()
    } else {
        registry
            .iter()
            .filter(|r| {
                inv.exclude_components.iter().any(|prefix| {
                    !prefix.trim().is_empty()
                        && r.type_info()
                            .type_path()
                            .starts_with(prefix.trim_start_matches("::"))
                })
            })
            .filter_map(|r| world.components().get_valid_id(r.type_id()))
            .collect()
    };
    // The relationship triple's component IDs. Absent IDs mean this
    // app has no hierarchy at all (or no transforms) — a flat scene,
    // the vacuity audit's call; frames are clean.
    let (Some(childof_id), Some(transform_id), Some(global_id)) = (
        world
            .components()
            .component_id::<bevy_ecs::hierarchy::ChildOf>(),
        world
            .components()
            .component_id::<bevy_transform::prelude::Transform>(),
        world
            .components()
            .component_id::<bevy_transform::prelude::GlobalTransform>(),
    ) else {
        return DtcOutcome {
            obs: vec![],
            driver,
            config_error: None,
            parented_seen: false,
            unjudgeable_parent: false,
            checkable_count: 0,
        };
    };
    // The per-instance opt-out marker (registered under takeover;
    // None = no entity has ever carried it — nothing to skip).
    let skip_id = world.components().component_id::<SkipDerivedConsistency>();
    let tolerance = inv.tolerance.unwrap_or(DEFAULT_CONSISTENCY_TOLERANCE);
    let mut obs: Vec<crate::episode::Observation<u32>> = Vec::new();
    let mut parented_seen = false;
    let mut unjudgeable_parent = false;
    // The per-frame judged-entity count — the workload figure for
    // the held record (entities re-walked each frame are
    // re-counted, the component tier's entity_judgments doctrine).
    let mut checkable_count: usize = 0;
    // Walk every archetype bearing the parent link (the pairwise
    // enumerator's doctrine: component-ID set tests at the
    // archetype, typed reads per entity).
    for archetype in world.archetypes().iter() {
        if !archetype.components().contains(&childof_id) {
            continue;
        }
        // The triple must be checkable; the marker opts the whole
        // entity out; the selector (when declared) must match; the
        // exclude prefixes subtract. All archetype-level, decided
        // before any per-entity work.
        if !archetype.components().contains(&transform_id)
            || !archetype.components().contains(&global_id)
        {
            continue;
        }
        if let Some(skip_id) = skip_id {
            if archetype.components().contains(&skip_id) {
                continue;
            }
        }
        if !selector_ids.is_empty()
            && !selector_ids
                .iter()
                .any(|id| archetype.components().contains(id))
        {
            continue;
        }
        if !exclude_ids.is_empty()
            && archetype
                .iter_components()
                .any(|id| exclude_ids.contains(&id))
        {
            continue;
        }
        for entry in archetype.entities() {
            let Ok(entity_ref) = world.get_entity(entry.id()) else {
                continue;
            };
            let Some(child_of) = entity_ref.get::<bevy_ecs::hierarchy::ChildOf>() else {
                continue;
            };
            // The triple must be readable on the child; only then
            // can the PARENT's observability decide judgeability.
            let Some(transform) = entity_ref.get::<bevy_transform::prelude::Transform>() else {
                continue;
            };
            let Some(global) = entity_ref.get::<bevy_transform::prelude::GlobalTransform>() else {
                continue;
            };
            // The parent must be observable with a GlobalTransform;
            // an orphaned/dead parent link is bevy's own
            // maintenance bug family (relationship validators,
            // staged child disposal) — not a compositional miss.
            // Unobservable THIS frame means no evidence in EITHER
            // direction for that entity.
            let Some(parent_global) =
                world.get::<bevy_transform::prelude::GlobalTransform>(child_of.parent())
            else {
                // Disclosed blindness, not a silent skip: an
                // in-scope parented entity exists but the
                // compositional identity cannot be judged for it.
                unjudgeable_parent = true;
                continue;
            };
            parented_seen = true;
            checkable_count += 1;
            // The identity: observed vs parent-composed — the same
            // `mul_transform` arithmetic propagation itself uses, so
            // a propagated-then-untouched triple agrees exactly and
            // only divergence that survived propagation shows up.
            // The ε contract is ELEMENTWISE on the affine delta:
            // translation and each basis column count separately,
            // and the observation value is the largest of the four
            // (the severity a report should name).
            let expected = parent_global.mul_transform(*transform);
            let obs_aff = global.affine();
            let exp_aff = expected.affine();
            let dev_x = (obs_aff.matrix3.x_axis - exp_aff.matrix3.x_axis).length();
            let dev_y = (obs_aff.matrix3.y_axis - exp_aff.matrix3.y_axis).length();
            let dev_z = (obs_aff.matrix3.z_axis - exp_aff.matrix3.z_axis).length();
            let dev_t = (obs_aff.translation - exp_aff.translation).length();
            let deviation = dev_x.max(dev_y).max(dev_z).max(dev_t);
            // NaN deltas (NaN Transform family) prove nothing — the
            // finite_transforms oracle owns NaN findings; filter
            // rather than double-report.
            if !deviation.is_finite() {
                continue;
            }
            if deviation > tolerance {
                obs.push(crate::episode::Observation {
                    key: entity_ref.id().index().index(),
                    value: deviation,
                });
            }
        }
    }
    DtcOutcome {
        obs,
        driver,
        config_error: None,
        parented_seen,
        unjudgeable_parent,
        checkable_count,
    }
}

/// Write-phase fold of one frame's consistency outcome: feed the
/// engine, judge any closed episode against the soak, report ONE
/// finding with the episode's evidence.
fn apply_dtc_outcome(
    inv: &Invariant,
    outcome: &DtcOutcome,
    frame: u64,
    book: &mut ConsistencyBookkeeping,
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
    if outcome.parented_seen {
        book.matched.insert(inv.name.clone());
    }
    if outcome.unjudgeable_parent {
        book.unjudgeable_parent.insert(inv.name.clone());
    }
    // Held-trace workload fold: judged frames and entity-judgments.
    // Only frames that judged ≥1 checkable parented entity count
    // (the flat tiers' "judged something" semantics).
    if outcome.checkable_count > 0 {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_frame(None, Some(outcome.checkable_count as u64));
    }
    let closed = {
        let folder = book
            .folders
            .entry(inv.name.clone())
            .or_insert_with(ConsistencyBookkeeping::new_folder);
        // Frame order is guaranteed by the driver loop; push can close
        // an episode only via this frame (violation ends, gap, or the
        // non-consecutive close-and-reopen).
        folder.push(frame, outcome.driver, &outcome.obs)
    };
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        judge_dtc_episode(inv, &closed, violations);
    }
}

/// Soak judgment and finding emission for one closed consistency
/// episode: discard sub-soak episodes as transients (a frame hitch
/// during relationship churn, a teleport settling); report one
/// finding with the worst deviation and the roster evidence.
fn judge_dtc_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<u32>,
    violations: &mut crate::state::Violations,
) {
    let Some(window_s) = inv.window_s else {
        return; // Validated required; defensive only.
    };
    if ep.driver_span < window_s as f64 {
        // Sub-soak: a transient divergence the persistence doctrine
        // discards.
        return;
    }
    let worst = &ep.worst;
    let tolerance = inv.tolerance.unwrap_or(DEFAULT_CONSISTENCY_TOLERANCE);
    // The soak span unit doctrine: the driver leaf's OWN unit —
    // seconds only for the frame-clock default.
    let (span, span_unit) = match inv.driver_path.as_deref() {
        Some(_) => (ep.driver_span, " driver units"),
        None => (ep.driver_span, "s of frame clock"),
    };
    violations.report(
        crate::rules::Rule::DerivedTransformConsistency,
        &inv.name,
        format!(
            "entity #{}'s GlobalTransform diverged from its parent-composed \
             expectation by up to {:.6} (> {}) for {:.3}{} across frames {}–{} \
             ({} diverging entit{}, worst deviation {:.6}); a divergence this \
             persistent is a stale or foreign-written global, not a settling \
             transient",
            worst.key,
            worst.value,
            tolerance,
            span,
            span_unit,
            ep.start_frame,
            ep.end_frame,
            ep.distinct_keys,
            if ep.distinct_keys == 1 { "y" } else { "ies" },
            worst.value,
        ),
        ep.start_frame,
    );
    // Attach the roster evidence (`_meta`) to the just-reported
    // entry — one finding, full story. First-write-wins, mirroring
    // the pairwise detail doctrine: a second soaked episode extends
    // last_frame but never swaps the evidence out from under the
    // first finding.
    if let Some(entry) = violations.entries.get_mut(&(
        crate::rules::Rule::DerivedTransformConsistency
            .name()
            .to_string(),
        inv.name.clone(),
    )) {
        entry.last_frame = entry.last_frame.max(ep.end_frame);
        if entry.meta.is_none() {
            entry.meta = Some(crate::discovery::surface::ViolationMeta {
                stepping: None,
                pairwise_episode: None,
                structure_episode: None,
                consistency_episode: Some(consistency_meta_of(ep)),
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

/// The `_meta` evidence block for one closed consistency episode:
/// the roster maps the generic engine fields into the wire-stable
/// names (entity, worst_deviation).
fn consistency_meta_of(
    ep: &crate::episode::ClosedEpisode<u32>,
) -> crate::discovery::surface::ConsistencyEpisodeMeta {
    crate::discovery::surface::ConsistencyEpisodeMeta {
        sampled_entities: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::ConsistencyRosterEntry {
                entity: r.key,
                first_frame: r.first_frame,
                worst_deviation: r.worst_value,
                worst_frame: r.worst_frame,
                violating_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
    }
}

/// Run-end drain: any consistency episode still open at the last
/// frame is a complete stretch on its own; fold it out and judge it
/// like any other closed episode. Called once, after the driver
/// loop ends and before the bookkeeping is audited.
pub fn close_consistency_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::DerivedTransformConsistency)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<ConsistencyBookkeeping>| {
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
                judge_dtc_episode(inv, &closed, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `derived_transform_consistency` invariants:
/// a world where no parented, checkable entity was EVER observed is
/// a flat scene the rule cannot judge — reported as the INFORMATIONAL
/// `hierarchy_absent` (never gating `vacuous_invariant`: a flat
/// world is a coherent scene, not a misauthored invariant, and a
/// gating vacuity would punish every legitimately hierarchy-free
/// game that scopes the rule). Config-errored invariants are
/// suppressed (their `oracle_error` already told the story).
pub fn audit_derived_transform_consistency(
    invariants: &[Invariant],
    book: &ConsistencyBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::DerivedTransformConsistency)
    {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        if !book.matched.contains(&inv.name) {
            // Vocabulary split (anti-false-confidence): a world with
            // NO parented entity at all is flat — the coherent-
            // scene `hierarchy_absent` note. A world that DID have
            // an in-scope parented entity whose parent was never
            // observable is NOT flat — the note must say so, or a
            // broken-but-unreadable hierarchy reads as a coherent
            // flat world.
            if book.unjudgeable_parent.contains(&inv.name) {
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::UnjudgeableParent.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: format!(
                        "invariant '{}' found a parented entity in scope but \
                         its parent was never observable with a GlobalTransform \
                         over the whole run; the compositional identity could not \
                         be judged for that subtree — this is not a flat world. \
                         Give the parent a readable GlobalTransform, or scope the \
                         rule away from the unjudgeable subtree",
                        inv.name
                    ),
                    last_detail: format!(
                        "invariant '{}' never saw a readable parent GlobalTransform",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            } else {
                entries.push(crate::state::ViolationEntry {
                    rule: crate::rules::Rule::HierarchyAbsent.into(),
                    target: inv.name.clone(),
                    first_frame: 0,
                    last_frame,
                    count: 1,
                    detail: format!(
                        "invariant '{}' never found a parented entity to check over \
                         the whole run; a flat world is a coherent scene this rule \
                         cannot judge — scope the rule to a hierarchy-bearing \
                         selector, or drop it from this scenario",
                        inv.name
                    ),
                    last_detail: format!(
                        "invariant '{}' never found a parented entity to check",
                        inv.name
                    ),
                    meta: None,
                    issue: None,
                });
            }
        } else if book.unjudgeable_parent.contains(&inv.name) {
            // Partial blindness: some parented entities were judged
            // but at least one in-scope subtree stayed unreadable —
            // disclosed once, never allowed to silently vanish into
            // a green run.
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::UnjudgeableParent.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' judged some parented entities, but at least \
                     one in-scope parented entity's parent was unobservable with \
                     a GlobalTransform in at least one judged frame; the \
                     compositional identity went unchecked whenever that parent \
                     was unreadable — a partial verdict, not a full one",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' has an unchecked subtree: an in-scope \
                     parent was unobservable with a GlobalTransform in at \
                     least one judged frame",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}

// ===========================================================================
// entity_stagnation (judgement layer, second vocabulary)
// ===========================================================================
//
// Per-entity rate-form liveness: each selected entity's watched leaf
// must not stay digest-constant while the driver advances. The
// reviewed semantics (proposal §7, spec, review-corrected):
//
// - SCOPED WATCH: `watch_path` names the leaf whose digest is
//   compared across samples; a mutation anywhere outside the path
//   does not clear stagnation.
// - leaf_where PRECONDITION: only entities whose `path == Variant`
//   holds are watched; a definite-resolution failure is an
//   oracle_error (probe-time doctrine), never a silent pass.
// - DESPAWN = ACQUITTAL: a vanished key ends its stint; its accrued
//   span freezes into the roster but the JUDGMENT rides the shared
//   episode (aggregate-first). Turnover never refunds the span —
//   an episode whose last key despawns is judged on the span it
//   already accrued. Equally: CHANGE = the stint ends; a re-stuck
//   key starts a FRESH stint (a new observation with value 0
//   re-enters the set only once it is stuck across two samples
//   again).
// - AGGREGATE-FIRST SHARED TIMELINE: one folder per invariant,
//   K = (index, generation), obs = the still-stuck set; empty obs
//   closes the episode. A RELAY — obs never empties while no
//   individual entity soaks — FIRES once the union span crosses
//   window_s: the authored invariant says "this watch must not
//   stay stagnant continuously for window_s", and in a relay some
//   guest is frozen at every instant. Deliberate doctrine, pinned
//   by the battery (the batched-service-tick false-positive trap).
// - OBSERVATION VALUE = the entity's ACCRUED stuck-span in driver
//   units, LargerIsWorse — the fold's `worst` naturally names the
//   longest-stuck guest and `worst_frame` lands at its stint end.
// - SAMPLED CADENCE: the leaf is read every sampling_s of driver
//   advance (scheduled as a frame stride); two consecutive
//   equal-digest samples credit driver(k) − driver(k−1), and the
//   episode's telescoped span is compared against window_s. The
//   folder is a `with_step` folder — the stride generalizes the
//   consecutiveness check, it does not remove it.

/// Bookkeeping for the entity_stagnation recorders: the fold
/// engines plus the per-invariant SAMPLER state. Sampling is
/// per-invariant (each invariant declares its own cadence), so
/// the state cannot ride the world — it lives beside the fold.
#[derive(bevy_ecs::resource::Resource, Default)]
pub struct StagnationBookkeeping {
    /// Invariant name → the selector resolved AND ≥1 watchable
    /// entity was enumerated in at least one sampled frame
    /// (vacuity evidence — the selector never resolving is
    /// `vacuous_invariant`; the selector resolving but
    /// leaf_where never holding is a PASS with evidence, a
    /// held-trace workload fact, NOT vacuity).
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → the selector resolved at least once
    /// (distinct from `matched`: leaf_where may never hold, the
    /// held trace tells that story).
    pub selector_resolved: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`); the
    /// audit suppresses its vacuity entry (N-B/N-C doctrine).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the sampled-cadence fold engine.
    pub folders:
        std::collections::HashMap<String, crate::episode::EpisodeFolder<crate::episode::StagKey>>,
    /// Invariant name → the pass-side held statistics.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
    /// Invariant name → per-key sampler state: the previous
    /// sample's digest (None until the first digest is taken).
    pub last_digest:
        std::collections::HashMap<String, std::collections::HashMap<crate::episode::StagKey, u64>>,
    /// Invariant name → per-key accrued stuck-span in driver
    /// units, and the DRIVER LEAF VALUE at the key's last sample
    /// (the inter-sample delta base). Reset (removed) on change;
    /// a key absent from a sample is REMOVED (its stint ended —
    /// despawn, precondition lapse, or selector exit are
    /// indistinguishable at this layer and all acquit).
    pub stint: std::collections::HashMap<
        String,
        std::collections::HashMap<crate::episode::StagKey, (f64 /* span */, f64 /* driver_base */)>,
    >,
    /// Invariant name → the frame stride the cadence resolves to
    /// (cached at first use; the folder's `step`).
    pub strides: std::collections::HashMap<String, u64>,
}

/// One frame's stagnation outcome for one invariant (the
/// owned-data phase-split doctrine: computed under `&World`,
/// applied after the borrow ends). The digests are the raw
/// &World-derived data; stint accrual (which needs the previous
/// sample) happens in the write phase against the bookkeeping.
struct StagOutcome {
    /// The frame's per-entity leaf digests (raw; every
    /// precondition-satisfying, path-resolvable entity).
    digests: Vec<(crate::episode::StagKey, u64)>,
    /// Whether THIS frame was a sampling frame for the invariant.
    sampled: bool,
    /// The driver-leaf sample (driver units) on a sampled frame.
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// How many selector-component entities the enumeration
    /// walked this sampled frame (precondition or not — the
    /// held-trace workload figure and the selector-resolves
    /// evidence).
    enumerated: usize,
}

/// Driver-loop recorder for `entity_stagnation` invariants: the
/// per-entity rate-form liveness oracle (second vocabulary). The
/// cadence is per-invariant: the watched leaf is digest-read only
/// on SAMPLING frames (a frame stride resolved from sampling_s,
/// the driver's rate, and tps), and the still-stuck set folds
/// into the shared-timeline episode via `with_step` — the stride
/// generalizes consecutiveness, the sampler defines continuity.
pub fn record_entity_stagnation(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EntityStagnation)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<StagnationBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("entity stagnation checks");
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

    // Read phase: every invariant is evaluated for cadence; only
    // sampling frames walk entities and take digests.
    let mut outcomes: Vec<(Invariant, StagOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_stagnation(world, &registry, inv, frame, tps),
        ));
    }
    drop(registry);

    // Write phase: fold, judge soak, report.
    world.resource_scope(|world, mut book: Mut<StagnationBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_stag_outcome(&inv, outcome, frame, tps, &mut book, &mut violations.0);
        }
    });
}

/// The frame stride a stagnation invariant's cadence resolves to:
/// sampling_s driver units -> wall seconds (via the driver's
/// declared rate) -> frames (via tps), rounded, floored at 1.
/// Validation guarantees rate > 0.
fn stagnation_stride(inv: &Invariant, tps: u64) -> u64 {
    let sampling_s = inv.sampling_s.unwrap_or(1.0) as f64;
    let rate = match inv.driver.as_deref() {
        Some("resource") => inv.driver_units_per_second.unwrap_or(1.0) as f64,
        _ => 1.0,
    };
    let frame_s = 1.0 / tps as f64;
    ((sampling_s / rate) / frame_s).round().max(1.0) as u64
}

/// Resolve the scoped watch leaf on one live component value.
/// bevy_reflect's path grammar has NO variant dispatch — it
/// assumes the variant is known ahead of time — so a
/// variant-qualified authoring path (`state.Queued.waited`)
/// needs its own walk: a segment naming the LIVE variant is a
/// confirmation (the leaf_where precondition in path form), and
/// field segments route to the active variant through the
/// ordinary path machinery. Any failure — a different live
/// variant, a missing field inside it — is a PRECONDITION LAPSE
/// (the entity is not watchable this frame), never an error.
fn scoped_watch_leaf<'a>(
    component: &'a dyn bevy_reflect::Reflect,
    path: &str,
) -> Option<&'a dyn bevy_reflect::PartialReflect> {
    use bevy_reflect::GetPath;
    let mut current: &dyn bevy_reflect::Reflect = component;
    for segment in path.split('.').filter(|s| !s.is_empty()) {
        if let bevy_reflect::ReflectRef::Enum(e) = current.as_partial_reflect().reflect_ref() {
            if e.variant_name() == segment {
                // Variant confirmation: consume the segment and
                // stay on the enum — the next field segment
                // routes to the active variant.
                continue;
            }
        }
        let seg = format!(".{segment}");
        let next = current.reflect_path(seg.as_str()).ok()?.try_as_reflect()?;
        current = next;
    }
    Some(current.as_partial_reflect())
}

/// Read phase: one invariant's frame outcome. Non-sampling frames
/// are cheap no-ops for the watch itself — digest reads are the
/// cost being sampled away. The first sample lands at the first
/// frame divisible by the stride, then every stride-th frame
/// after; the schedule is deterministic from frame 0 and cannot
/// drift.
fn eval_stagnation(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> StagOutcome {
    use bevy_reflect::GetPath;
    let err = |why: String, sampled: bool| StagOutcome {
        digests: vec![],
        sampled,
        driver: None,
        config_error: Some(why),
        enumerated: 0,
    };
    // Validation guarantees these; the Options are defensive only.
    // Union-or-nothing with two-tier path resolution (decision 10):
    // every named component resolves BOTH its type registration AND
    // its own leaf tier (selector component first, Transform
    // fallback) — one name failing either rejects the WHOLE rule,
    // loudly, naming the offender. Heterogeneous tiering across
    // names is LEGAL: name A may resolve on its marker's reflect
    // data while name B watches the same path on the entity's
    // Transform.
    let Some(selector) = inv.target_selector.as_ref() else {
        return err(
            "entity_stagnation requires a with_component selector (validated)".into(),
            false,
        );
    };
    let names: Vec<String> = match selector.component_names() {
        Some(ns) => ns.to_vec(),
        None => {
            return err(
                "entity_stagnation requires a with_component selector (validated)".into(),
                false,
            )
        }
    };
    let Some(watch_path) = inv.watch_path.as_deref() else {
        return err(
            "entity_stagnation requires 'watch_path' (validated)".into(),
            false,
        );
    };
    // Per-name tiered resolution: (name, reflect component data).
    // Names WITHOUT reflect data watch the path on the entity's
    // Transform (the tier fallback) — probe_watch_path_on_type
    // guaranteed per-name resolution at lint; the recorder holds
    // the same doctrine defensively.
    let mut tiers: Vec<(String, Option<bevy_ecs::reflect::ReflectComponent>)> = Vec::new();
    for name in &names {
        let type_reg = match resolve_registration(registry, name, "component") {
            Ok(t) => t,
            Err(why) => return err(why, false),
        };
        let reflect_component = type_reg
            .data::<bevy_ecs::reflect::ReflectComponent>()
            .cloned();
        // Decision 10(a): the watch_path must resolve on EVERY
        // named component — names WITHOUT reflect data, or whose
        // static probe fails, reject the whole rule LOUDLY at
        // probe time. There is NO Transform-tier fallback here:
        // stagnation reads the path off the MARKER's own reflect
        // data (the single-name doctrine carried over per name).
        if let Err(why) = probe_entity_watch_path(registry, name, watch_path) {
            return err(why, false);
        }
        let Some(reflect_component) = reflect_component else {
            return err(not_a_reflected_component_message(name), false);
        };
        tiers.push((name.clone(), Some(reflect_component)));
    }
    // Cadence: the stride, cached per-invariant in the bookkeeping
    // (write phase), is recomputed here cheaply and must agree —
    // it is a pure function of the immutable invariant + tps.
    let stride = stagnation_stride(inv, tps);
    let sampled = frame.is_multiple_of(stride);
    if !sampled {
        return StagOutcome {
            digests: vec![],
            sampled: false,
            driver: None,
            config_error: None,
            enumerated: 0,
        };
    }
    // leaf_where parses to (path, variant); validation guaranteed
    // the `path == Variant` shape, the probe guaranteed definite
    // resolution. Variant-equality is checked against the LIVE
    // value each sample — the precondition is a per-frame fact.
    let leaf_where = inv.leaf_where.as_deref().map(|lw| {
        let (p, v) = lw.split_once("==").expect("validated shape");
        (p.trim().to_string(), v.trim().to_string())
    });
    let mut digests: Vec<(crate::episode::StagKey, u64)> = Vec::new();
    let mut enumerated = 0usize;
    // UNION walk: every named component's resolved set, dual-marker
    // entities digested ONCE (a set union). Tier-per-name: a name
    // WITH reflect data reads its marker's scoped leaf; a name
    // WITHOUT reflects the Transform tier (the same per-name rule
    // the single-selector form applies, applied per name).
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for (name, reflect_component) in &tiers {
        let Some(type_reg) = resolve_registration(registry, name, "component").ok() else {
            continue;
        };
        let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) else {
            // Registered but not instantiated: this name contributes
            // no entities this frame; other names still may.
            continue;
        };
        for archetype in world.archetypes().iter() {
            if !archetype.components().contains(&component_id) {
                continue;
            }
            for entry in archetype.entities() {
                let entity = entry.id();
                if !seen.insert(entity) {
                    continue; // dual-marker: already digested once.
                }
                let Ok(entity_ref) = world.get_entity(entity) else {
                    continue;
                };
                enumerated += 1;
                // Per-tier scoped watch leaf: the MARKER's own
                // reflect data first (decision 10(a): every name
                // carries the path). Below, the two-tier fallback
                // (onze's tier feature, merged in): a path that
                // fails on the marker data falls back to the
                // entity's Transform — per entity, never per name.
                let Some(rc) = reflect_component else {
                    // Defensive: the tier loop guaranteed reflect
                    // data above (probe-time rejection otherwise).
                    continue;
                };
                let Some(source) = rc
                    .reflect(entity_ref)
                    .map(|r| r.as_reflect() as &dyn bevy_reflect::Reflect)
                else {
                    continue; // No reflect source this frame: not digestible.
                };
                // leaf_where precondition: `path == Variant` must
                // hold NOW (variant-equality only). Under a union
                // the precondition is per ENTITY SOURCE — the marker
                // whose set the entity came from.
                if let Some((lw_path, lw_variant)) = &leaf_where {
                    let holds = source
                        .reflect_path(lw_path.as_str())
                        .ok()
                        .and_then(|leaf| {
                            leaf.try_as_reflect().map(|r| {
                                matches!(
                                    r.as_partial_reflect().reflect_ref(),
                                    bevy_reflect::ReflectRef::Enum(e)
                                        if e.variant_name() == lw_variant
                                )
                            })
                        })
                        .unwrap_or(false);
                    if !holds {
                        continue;
                    }
                }
                // The scoped watch leaf, variant-aware. An entity
                // in the WRONG enum variant fails resolution
                // legitimately — the precondition lapsed (the
                // leaf_where mechanism when the watch path is
                // variant-qualified), not an error.
                //
                // SECOND TIER (the tracks doctrine, imported for
                // entity_stagnation): a watch_path that fails on the
                // SELECTOR COMPONENT (under a union: the tier's own
                // marker reflect data) falls back to the ENTITY'S
                // Transform before giving up. Without it a marker
                // whose only reflect data is a constant (bone tags
                // like AnimationTargetId — a UUID that never changes)
                // cannot express "the selected entities' POSES must
                // churn": the author would need a bespoke mirror
                // component on every bone, which the game must then
                // keep honest BY HAND — an oracle that audits a
                // hand-maintained copy of the truth it means to
                // check. Order-preserving like the tracks third tier:
                // only paths that fail on the marker tier's own
                // reflect data ever reach the Transform, so existing
                // scenarios keep their exact behavior. Under a union
                // the fallback applies per entity (the tier that
                // owned it plus its own Transform), never per name.
                let leaf = match scoped_watch_leaf(source, watch_path) {
                    Some(leaf) => Some(leaf),
                    None => entity_ref
                        .get::<bevy_transform::components::Transform>()
                        .and_then(|tf| scoped_watch_leaf(tf, watch_path)),
                };
                let Some(leaf) = leaf else {
                    continue;
                };
                let mut hasher = crate::digest::fnv_hasher();
                crate::digest::hash_canonical(leaf, &mut hasher);
                digests.push((
                    crate::episode::StagKey::new(
                        entity_ref.id().index().index(),
                        entity_ref.id().generation().to_bits(),
                    ),
                    hasher,
                ));
            }
        }
    }
    // Driver sample: the declared resource leaf, or the frame
    // clock (seconds) — read on sampled frames only.
    let driver = match inv.driver.as_deref() {
        Some("resource") => {
            let (res_name, path) = (
                inv.driver_resource.as_deref().expect("validated"),
                inv.driver_path.as_deref().expect("validated"),
            );
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                // Absent resource: a gap, not an error.
                Ok(None) => None,
                Err(why) => return err(why, true),
            }
        }
        _ => frame_clock(frame, tps),
    };
    StagOutcome {
        digests,
        sampled: true,
        driver,
        config_error: None,
        enumerated,
    }
}

/// Write-phase fold of one frame's stagnation outcome: digest
/// diffs against the previous sample accrue per-key stints, the
/// still-stuck set is pushed into the sampled-cadence folder, and
/// any closed episode is judged against the soak.
///
/// A `None` driver on a sampled frame is a GAP: stints do not
/// accrue (the clock is unobservable) and the folder closes its
/// open episode (the engine's own gap doctrine); digests still
/// UPDATE (the sample happened) so the next interval is measured
/// from this frame's value.
fn apply_stag_outcome(
    inv: &Invariant,
    outcome: StagOutcome,
    frame: u64,
    tps: u64,
    book: &mut StagnationBookkeeping,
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
    let stride = stagnation_stride(inv, tps);
    book.strides.entry(inv.name.clone()).or_insert(stride);
    if !outcome.sampled {
        return;
    }
    // Selector-resolution evidence: the enumeration walked ≥1
    // selector-component entity. `matched` (watchability: the
    // rule actually judged digests) requires ≥1 digest — a
    // resolved selector whose entities never satisfy
    // leaf_where is a PASS with evidence: the held entry must
    // still exist (frames_judged counts the sampled frames the
    // selector enumerated, entity_judgments stays 0), so the
    // collector admits on EITHER marker. Distinct from the DTC
    // mirror where zero judged frames means never exercised:
    // here the watch WAS live — the world simply never offered a
    // qualifying leaf.
    if outcome.enumerated > 0 {
        book.selector_resolved.insert(inv.name.clone());
        if !outcome.digests.is_empty() {
            book.matched.insert(inv.name.clone());
        }
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_frame(None, Some(outcome.digests.len() as u64));
    }
    let last_digest = book.last_digest.entry(inv.name.clone()).or_default();
    let stint = book.stint.entry(inv.name.clone()).or_default();
    // Step 1: close stints for keys ABSENT from this sample
    // (despawn, precondition lapse, selector exit — all
    // acquittal; the span is already banked in the roster and
    // the key leaves the stuck set).
    let present: std::collections::HashSet<crate::episode::StagKey> =
        outcome.digests.iter().map(|(k, _)| *k).collect();
    stint.retain(|k, _| present.contains(k));
    // Step 2: accrue or reset stints from the digest diff.
    let mut stuck: Vec<crate::episode::Observation<crate::episode::StagKey>> = Vec::new();
    for (key, digest) in &outcome.digests {
        let prev = last_digest.get(key);
        match prev {
            Some(prev_digest) if prev_digest == digest => {
                // Still stuck: accrue the inter-sample driver
                // delta onto the stint.
                if let Some(driver) = outcome.driver {
                    let entry = stint.entry(*key).or_insert((0.0, driver));
                    // Gap handling: if the stint's base is ahead
                    // of the driver (a retreat or a gap in
                    // between), credit no negative span — forward
                    // deltas only (the episode engine's doctrine).
                    let delta = driver - entry.1;
                    if delta > 0.0 {
                        entry.0 += delta;
                    }
                    entry.1 = driver;
                    stuck.push(crate::episode::Observation {
                        key: *key,
                        value: entry.0 as f32,
                    });
                } else {
                    // A gap this sample: the stint survives (the
                    // digest did not change) but accrues nothing
                    // and the key enters the push with its
                    // CURRENT accrued span so the folder can
                    // close the episode (its gap doctrine).
                    if let Some(entry) = stint.get(key) {
                        stuck.push(crate::episode::Observation {
                            key: *key,
                            value: entry.0 as f32,
                        });
                    }
                }
            }
            _ => {
                // Changed (or first sample): a FRESH stint base.
                // First sample seeds the digest with span 0; the
                // key becomes stuck only when the NEXT sample's
                // digest is equal.
                stint.remove(key);
                if let Some(driver) = outcome.driver {
                    // Seed the base so the NEXT equal sample
                    // accrues from here; span stays 0 until then.
                    stint.insert(*key, (0.0, driver));
                }
            }
        }
    }
    // Step 3: update the digest memory (the sample happened).
    last_digest.clear();
    for (key, digest) in &outcome.digests {
        last_digest.insert(*key, *digest);
    }
    // Step 4: push the still-stuck set into the sampled-cadence
    // folder. Empty stuck set closes any open episode; a gap
    // (driver None) also closes (the engine's gap doctrine).
    let folder = book
        .folders
        .entry(inv.name.clone())
        .or_insert_with(|| StagnationBookkeeping::folder_for(stride));
    let closed = folder.push(frame, outcome.driver, &stuck);
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        judge_stag_episode(inv, &closed, violations);
    }
}

impl StagnationBookkeeping {
    /// The sampled-cadence folder for one stagnation invariant:
    /// composite entity keys, LargerIsWorse (the accrued span
    /// grows within a stint; the worst observation naturally
    /// names the longest-stuck guest), constructed with the
    /// invariant's stride so pushes weld ON-cadence and an
    /// off-cadence push still closes-and-reopens.
    fn folder_for(stride: u64) -> crate::episode::EpisodeFolder<crate::episode::StagKey> {
        crate::episode::EpisodeFolder::with_step(
            crate::episode::DEFAULT_ROSTER_CAP,
            crate::episode::WorstDirection::LargerIsWorse,
            stride,
        )
    }
}

/// Soak judgment and finding emission for one closed stagnation
/// episode: sub-soak stretches are lulls, discarded; a soaked
/// episode is ONE finding naming the longest-stuck guest, with
/// the roster carrying every participant (a crowd is one
/// incident, many participants — aggregate-first doctrine).
fn judge_stag_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<crate::episode::StagKey>,
    violations: &mut crate::state::Violations,
) {
    let Some(window_s) = inv.window_s else {
        return; // Validated required; defensive only.
    };
    if ep.driver_span < window_s as f64 {
        // Sub-soak: a lull the window doctrine discards.
        return;
    }
    let worst = &ep.worst;
    // The soak span is in the DRIVER LEAF'S OWN UNIT — seconds
    // only for the frame-clock default.
    let (span, span_unit) = match inv.driver.as_deref() {
        Some("resource") => (ep.driver_span, " driver units"),
        _ => (ep.driver_span, "s of frame clock"),
    };
    violations.report(
        crate::rules::Rule::EntityStagnation,
        &inv.name,
        format!(
            "entity #{} (gen {}) stayed digest-constant on its watched leaf for {:.3}{} \
             (worst single-entity stuck-span; the EPISODE's union span across all \
             {} stuck entit{} is {:.3}{}, frames {}-{} ({} frame{})); a stagnation \
             this long while the driver advanced is a per-entity livelock, not a lull",
            worst.key.index,
            worst.key.generation,
            worst.value,
            span_unit,
            ep.distinct_keys,
            if ep.distinct_keys == 1 { "y" } else { "ies" },
            span,
            span_unit,
            ep.start_frame,
            ep.end_frame,
            ep.end_frame - ep.start_frame + 1,
            if ep.end_frame - ep.start_frame == 0 {
                ""
            } else {
                "s"
            },
        ),
        ep.start_frame,
    );
    if let Some(entry) = violations.entries.get_mut(&(
        crate::rules::Rule::EntityStagnation.name().to_string(),
        inv.name.clone(),
    )) {
        entry.last_frame = entry.last_frame.max(ep.end_frame);
        if entry.meta.is_none() {
            entry.meta = Some(crate::discovery::surface::ViolationMeta {
                stepping: None,
                pairwise_episode: None,
                structure_episode: None,
                consistency_episode: None,
                forbidden_episode: None,
                containment_episode: None,
                tracks_episode: None,
                stagnation_episode: Some(stagnation_meta_of(ep)),
                occupancy_episode: None,
                eventually_enters_miss: None,
                action_effect_miss: None,
                unpromoted_rule: None,
            });
        }
    }
}

/// Convert a closed stagnation episode into its `_meta` evidence
/// block. The roster's per-entry span is the accrued stuck-span
/// frozen at the key's stint end (change, despawn, or run end) —
/// a participant that left mid-episode keeps its personal soak
/// measure readable even though the shared timeline continued.
fn stagnation_meta_of(
    ep: &crate::episode::ClosedEpisode<crate::episode::StagKey>,
) -> crate::discovery::surface::StagnationEpisodeMeta {
    crate::discovery::surface::StagnationEpisodeMeta {
        sampled_entities: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::StagnationRosterEntry {
                entity: r.key.index,
                generation: r.key.generation,
                first_frame: r.first_frame,
                last_frame: r.worst_frame,
                stuck_span: r.worst_value,
                stuck_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
    }
}

/// Run-end drain: an episode still open at the last frame is a
/// complete stretch on its own — fold it out and judge it (the
/// pairwise/consistency doctrine verbatim).
pub fn close_stagnation_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EntityStagnation)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<StagnationBookkeeping>| {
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
                judge_stag_episode(inv, &closed, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `entity_stagnation` invariants: a selector
/// that never RESOLVED proves nothing — `vacuous_invariant`. A
/// selector that resolved but whose entities never satisfied
/// leaf_where (or the watch path) is a PASS with evidence (the
/// held trace carries the story); a rule whose selector resolved
/// and whose entities were watched but nothing was stuck ALSO
/// passes — stagnation is an absence finding, a clean world is
/// the success case.
pub fn audit_entity_stagnation(
    invariants: &[Invariant],
    book: &StagnationBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::EntityStagnation)
    {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        if !book.selector_resolved.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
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
    entries
}
