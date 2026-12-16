use super::*;

// ---------------------------------------------------------------------------
// pairwise_separation: the coincident-bodies spatial oracle
// ---------------------------------------------------------------------------

/// Bookkeeping for `pairwise_separation` invariants (same doctrine
/// as [`WatchedInvariants`]/[`WatchedResources`]): the per-frame
/// recorder owns one [`crate::episode::EpisodeFolder`] per invariant, and
/// the post-run vacuity audit needs the full-series observability
/// flags.
#[derive(Resource, Default)]
pub struct PairwiseBookkeeping {
    /// Invariant name → the selector resolved AND a pair was
    /// enumerable in at least one observed frame (≥2 checkable
    /// entities: fewer can never violate). Otherwise the invariant
    /// is vacuous — a pairwise rule with nothing to pairwise
    /// proves nothing.
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen during
    /// the run (already reported as `oracle_error`); the audit
    /// suppresses its vacuity entry so the game is not blamed for
    /// an author-side problem (N-B/N-C doctrine).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup
    /// (same doctrine as [`WatchedResources::oracle_error_seen`]).
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the fold engine.
    pub folders: std::collections::HashMap<String, crate::episode::EpisodeFolder>,
    /// Invariant name → the pass-side held statistics (the
    /// passing-invariant trace — see
    /// [`crate::held::EpisodeHeldStats`]). Folds alongside the
    /// engine so sub-soak episodes — the near-misses a passing
    /// run's story is made of — survive the soak judgment that
    /// discards them from the violation list.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
}

/// One frame's pairwise outcome for one invariant (owned-data
/// phase-split doctrine: computed under `&World`, applied after
/// the borrow ends).
struct PwOutcome {
    /// The frame's violating pairs (empty = a clean frame, which
    /// ends any open episode).
    pairs: Vec<crate::episode::Observation<crate::episode::PairKey>>,
    /// The driver-leaf sample in the driver's own unit; `None` on
    /// a gap (driver resource absent / leaf non-finite).
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// The selector resolved AND ≥2 checkable entities co-existed
    /// this frame.
    pairable: bool,
    /// How many checkable (marker + Transform) entities the
    /// enumeration walked this frame — the workload figure behind
    /// `pair_judgments` (n·(n−1)/2 pairs). Zero when not pairable.
    checkable_count: usize,
    /// The frame's smallest pair distance over ALL enumerated
    /// pairs — the held trace's headroom extremum (closest
    /// approach), independent of the `min_distance` predicate: a
    /// distance below `min_distance` here names a transient the
    /// episode fold handled, not a verdict. `None` only on the
    /// non-pairable shapes (err / lone-entity early returns).
    min_pair_distance: Option<f64>,
}

/// Driver-loop recorder for `pairwise_separation` invariants: the
/// coincident-bodies spatial oracle. Selects every entity carrying
/// the named registered component and requires every PAIR of
/// selected entities to stay at least `min_distance` apart; frames
/// with violating pairs fold into EPISODES (maximal stretches over
/// time — see [`crate::episode`]) and an episode becomes ONE finding when
/// its `window_s` soak elapses (measured in the declared driver
/// leaf's own units; the frame clock in seconds when no driver is
/// declared).
///
/// Enumeration is `O(n²)` over the selector's entities — the author
/// bounds the cost by choosing the selector (that is why "all" is
/// rejected at load: pairwising every `Transform` in the world —
/// walls, camera, UI — is never what an author means). A sampling
/// stride stays TBD per the design doc's cost-model carve-out;
/// this recorder enumerates exhaustively.
///
/// Soak semantics follow `stagnant_resource`'s window doctrine
/// exactly (never converted through `tps`): forward driver deltas
/// credit the span, retreats advance no budget, and a gap
/// (missing/non-finite driver sample) CLOSES the open episode
/// rather than extending it across an unobservable clock.
/// Sub-soak episodes are discarded as transient fly-bys — the ε
/// doctrine: `min_distance` is "coincident bodies", not "personal
/// space", so the soak filters legitimate fly-bys and only
/// sustained overlap becomes a finding.
pub fn record_pairwise_separation(world: &mut World, frame: u64, tps: u64) {
    // Clone the relevant invariants out so no world borrow survives
    // the phase split below.
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::PairwiseSeparation)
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
        world.resource_scope(|world, mut book: Mut<PairwiseBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("pairwise separation checks");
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
    let mut outcomes: Vec<(Invariant, PwOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_pairwise(world, &registry, inv, frame, tps),
        ));
    }
    drop(registry);

    // Write phase: fold, judge soak, report one finding per
    // soaked episode.
    world.resource_scope(|world, mut book: Mut<PairwiseBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_pw_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Enumerate the frame's violating pairs for one invariant (the
/// read phase).
/// Read the entity's declared-frame translation, or None when it
/// carries no transform of that frame (the bounds-recorder
/// doctrine: not checkable — an authoring gap, not a defect).
fn read_translation(
    entity_ref: &bevy_ecs::world::EntityRef,
    global_frame: bool,
) -> Option<(bevy_math::Vec3,)> {
    if global_frame {
        entity_ref
            .get::<bevy_transform::prelude::GlobalTransform>()
            .map(|g| (g.translation(),))
    } else {
        entity_ref.get::<Transform>().map(|t| (t.translation,))
    }
}

/// Collapse dual-marker duplicates: an entity in two resolved sets
/// appears once per set in `nodes`; keep ONE node carrying the
/// union of its mask bits, so cross-only sees full membership.
fn dedup_nodes_union(nodes: Vec<(u32, [f32; 3], u32)>) -> Vec<(u32, [f32; 3], u32)> {
    let mut seen: std::collections::HashMap<u32, (u32, usize)> = std::collections::HashMap::new();
    let mut out: Vec<(u32, [f32; 3], u32)> = Vec::with_capacity(nodes.len());
    for (idx, pos, mask) in nodes {
        match seen.get_mut(&idx) {
            Some((_mask, slot)) => out[*slot].2 |= mask,
            None => {
                seen.insert(idx, (mask, out.len()));
                out.push((idx, pos, mask));
            }
        }
    }
    out
}

fn eval_pairwise(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> PwOutcome {
    let err = |why: String| PwOutcome {
        pairs: vec![],
        driver: None,
        config_error: Some(why),
        pairable: false,
        checkable_count: 0,
        min_pair_distance: None,
    };
    // Validation guarantees these; the Options are defensive only.
    // Both component-scoped forms enumerate the UNION of their
    // resolved sets (single name = one-element union, which under
    // cross_population_only yields zero pairs — hence the
    // validation-time rejection of that combination).
    let Some(selector) = inv.target_selector.as_ref() else {
        return err("pairwise_separation requires a with_component selector (validated)".into());
    };
    let cross_only = inv.cross_population_only.unwrap_or(false);
    // The frame tier (v0.27 composed-space build): `global` reads
    // the composed position, `local` (default) the historical
    // local read; only the per-entity translation source differs.
    let global_frame = inv.spatial_frame == Some(crate::enums::SpatialFrame::Global);
    let Some(min_distance) = inv.min_distance else {
        return err("pairwise_separation requires 'min_distance' (validated)".into());
    };
    // (entity index, translation, membership mask bit per union name)
    let mut nodes: Vec<(u32, [f32; 3], u32)> = Vec::new();
    match selector {
        crate::enums::TargetSelector::All => {
            return err("pairwise_separation requires a with_component selector (validated)".into())
        }
        crate::enums::TargetSelector::WithComponent { name } => {
            let type_reg = match resolve_registration(registry, name, "component") {
                Ok(t) => t,
                Err(why) => return err(why),
            };
            let cid = world.components().get_valid_id(type_reg.type_id());
            if let Some(component_id) = cid {
                for archetype in world.archetypes().iter() {
                    if !archetype.components().contains(&component_id) {
                        continue;
                    }
                    for entry in archetype.entities() {
                        let Ok(entity_ref) = world.get_entity(entry.id()) else {
                            continue;
                        };
                        if let Some((translation,)) = read_translation(&entity_ref, global_frame) {
                            nodes.push((
                                entity_ref.id().index().index(),
                                [translation.x, translation.y, translation.z],
                                0u32,
                            ));
                        }
                    }
                }
            }
        }
        crate::enums::TargetSelector::WithComponentAny { names } => {
            for (bit, name) in names.iter().enumerate() {
                let type_reg = match resolve_registration(registry, name, "component") {
                    Ok(t) => t,
                    Err(why) => return err(why),
                };
                let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) else {
                    // Registered but never instantiated: zero
                    // entities from this name; others still may.
                    continue;
                };
                for archetype in world.archetypes().iter() {
                    if !archetype.components().contains(&component_id) {
                        continue;
                    }
                    for entry in archetype.entities() {
                        let Ok(entity_ref) = world.get_entity(entry.id()) else {
                            continue;
                        };
                        if let Some((translation,)) = read_translation(&entity_ref, global_frame) {
                            nodes.push((
                                entity_ref.id().index().index(),
                                [translation.x, translation.y, translation.z],
                                1u32 << bit,
                            ));
                        }
                    }
                }
            }
            // DEDUP dual-marker entities: a member of multiple
            // resolved sets carries several mask bits; keep ONE
            // node with the UNION of its bits so cross-only
            // exclusion (mask AND) sees its full membership.
            nodes = dedup_nodes_union(nodes);
        }
    }
    // Registered but never instantiated, or a lone survivor: zero
    // pairs to check — vacuity is the audit's call, frames are
    // clean.
    if nodes.len() < 2 {
        return PwOutcome {
            pairs: vec![],
            driver: frame_clock(frame, tps),
            config_error: None,
            pairable: false,
            checkable_count: nodes.len(),
            min_pair_distance: None,
        };
    }
    let mut pairs: Vec<crate::episode::Observation<crate::episode::PairKey>> = Vec::new();
    // Headroom extremum: the smallest distance over ALL pairs this
    // frame, regardless of the min_distance predicate — the pass-
    // side "how close did it get" witness for clean and transient
    // frames alike. Finite only: NaN translations can reach the
    // pair loop (finite_transforms owns the finding) and their
    // NaN distances must not poison the extremum.
    let mut min_pair_distance: Option<f64> = None;
    for i in 0..nodes.len() {
        for j in (i + 1)..nodes.len() {
            let (a_index, a_pos, a_mask) = nodes[i];
            let (b_index, b_pos, b_mask) = nodes[j];
            // CROSS-POPULATION-ONLY: skip pairs sharing a union
            // membership (same population members — a mutual bit
            // means both entities belong to the same named set).
            // Dual-marker entities carry the union of their bits,
            // so they pair with EVERYONE: an intersection entity
            // and a same-other-population member share no bit and
            // are judged; two members of one population share one
            // and are not. mask AND == 0 ⇔ crossing.
            if cross_only && (a_mask & b_mask) != 0 {
                continue;
            }
            let dx = a_pos[0] - b_pos[0];
            let dy = a_pos[1] - b_pos[1];
            let dz = a_pos[2] - b_pos[2];
            let distance = (dx * dx + dy * dy + dz * dz).sqrt();
            // Headroom extremum: widen the f32 distance once, at
            // the fold boundary (the held stat is f64; the f32
            // sqrt keeps the episode observations at native
            // precision).
            let distance64 = distance as f64;
            if distance.is_finite() && min_pair_distance.is_none_or(|best| distance64 < best) {
                min_pair_distance = Some(distance64);
            }
            // NaN translations yield NaN distances — the
            // finite_transforms oracle owns NaN findings; this
            // recorder must not fold a NaN observation into an
            // episode. Filter rather than report (the NaN family is
            // already gating elsewhere, never double-reported).
            if distance.is_finite() && distance < min_distance {
                pairs.push(crate::episode::Observation {
                    key: crate::episode::PairKey::new(a_index, b_index),
                    value: distance,
                });
            }
        }
    }
    // Driver sample: declared leaf, or the frame clock (seconds).
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                // Absent resource: a gap, not an error (same
                // doctrine as stagnant_resource's late arrivals).
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        // Lint guarantees both halves or neither; defensive only.
        _ => return err("pairwise_separation's driver needs both halves (validated)".into()),
    };
    PwOutcome {
        pairs,
        driver,
        config_error: None,
        pairable: true,
        checkable_count: nodes.len(),
        min_pair_distance,
    }
}

/// Write-phase fold of one frame's pairwise outcome: feed the
/// engine, judge any closed episode against the soak, report ONE
/// finding with the episode's evidence.
fn apply_pw_outcome(
    inv: &Invariant,
    outcome: &PwOutcome,
    frame: u64,
    book: &mut PairwiseBookkeeping,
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
    // Held-trace workload fold: judged frames and pair-judgments.
    // Only pairable frames count (a frame without two checkable
    // entities judged nothing — mirroring the flat tiers'
    // "judged something" semantics).
    if outcome.pairable {
        let n = outcome.checkable_count as u64;
        let stats = book.episode_stats.entry(inv.name.clone()).or_default();
        stats.observe_frame(Some(n * (n - 1) / 2), None);
        // Headroom extremum fold: closest approach over ALL judged
        // frames (the frame's min pair distance, predicate-
        // independent). Only pairable frames contribute — a frame
        // without two entities has no pair distance at all.
        if let Some(distance) = outcome.min_pair_distance {
            stats.observe_closest_approach(distance, frame);
        }
    }
    let folder = book.folders.entry(inv.name.clone()).or_default();
    // Frame order is guaranteed by the driver loop; push can close
    // an episode only via this frame (violation ends, gap, or the
    // non-consecutive close-and-reopen).
    let closed = folder.push(frame, outcome.driver, &outcome.pairs);
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        judge_closed_episode(inv, &closed, violations);
    }
}

/// Soak judgment and finding emission for one closed episode:
/// discard sub-soak episodes as transient fly-bys; report one
/// finding with the worst observation and the roster evidence.
fn judge_closed_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<crate::episode::PairKey>,
    violations: &mut crate::state::Violations,
) {
    let Some(window_s) = inv.window_s else {
        return; // Validated required; defensive only.
    };
    if ep.driver_span < window_s as f64 {
        // Sub-soak: a transient fly-by the ε doctrine discards.
        return;
    }
    let worst = &ep.worst;
    let min_distance = inv.min_distance.unwrap_or(0.0);
    // The soak span is in the DRIVER LEAF'S OWN UNIT — seconds only
    // for the frame-clock default. Suffixing a game-clock soak with
    // "s" would lie about the unit (the tests drive minutes).
    let (span, span_unit) = match inv.driver_path.as_deref() {
        Some(_) => (ep.driver_span, " driver units"),
        None => (ep.driver_span, "s of frame clock"),
    };
    violations.report(
        crate::rules::Rule::PairwiseSeparation,
        &inv.name,
        format!(
            "entities #{} and #{} came within {:.3} (< {}) of each other, sustained \
             for {:.3}{} across frames {}–{} ({} violating pair{}, \
             worst distance {:.3}); a coincidence this long is bodies occupying the \
             same space, not a fly-by",
            worst.key.low,
            worst.key.high,
            worst.value,
            min_distance,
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
    // Attach the roster evidence (`_meta`) to the just-reported
    // entry — one finding, full story (a handoff A–B → A–C cannot
    // hide the persistent offender A). First-write-wins, mirroring
    // the detail doctrine: `report` keeps the FIRST episode's
    // detail/first_frame, so the meta must describe the same
    // episode — a second soaked episode extends last_frame (its
    // detail span already told the reader there was more) but
    // never swaps the evidence out from under the first finding.
    if let Some(entry) = violations.entries.get_mut(&(
        crate::rules::Rule::PairwiseSeparation.name().to_string(),
        inv.name.clone(),
    )) {
        entry.last_frame = entry.last_frame.max(ep.end_frame);
        if entry.meta.is_none() {
            entry.meta = Some(crate::discovery::surface::ViolationMeta {
                stepping: None,

                pairwise_episode: Some(pairwise_meta_of(ep)),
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

/// Convert a closed episode into its `_meta` evidence block.
fn pairwise_meta_of(
    ep: &crate::episode::ClosedEpisode<crate::episode::PairKey>,
) -> crate::discovery::surface::PairwiseEpisodeMeta {
    crate::discovery::surface::PairwiseEpisodeMeta {
        sampled_pairs: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::PairwiseRosterEntry {
                low: r.key.low,
                high: r.key.high,
                first_frame: r.first_frame,
                worst_distance: r.worst_value,
                worst_frame: r.worst_frame,
                violating_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
    }
}

/// Run-end drain: any episode still open at the last frame is a
/// complete stretch on its own (frames `start..=end`); the
/// non-consecutive doctrine never spans the unobserved beyond, so
/// fold it out and judge it like any other closed episode. Called
/// once, after the driver loop ends and before the bookkeeping is
/// audited.
pub fn close_pairwise_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::PairwiseSeparation)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<PairwiseBookkeeping>| {
        // RunState is already drained at this point (the driver
        // removes it before the audits); no frame count is needed —
        // the episode's own end_frame is the authoritative end.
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
                judge_closed_episode(inv, &closed, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `pairwise_separation` invariants (mirrors
/// [`audit_component_checks`]): a selector that never had a pair to
/// check proves nothing — reported as `vacuous_invariant`, named
/// per invariant. Config-errored invariants are suppressed (their
/// `oracle_error` already told the story).
pub fn audit_pairwise_separation(
    invariants: &[Invariant],
    book: &PairwiseBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::PairwiseSeparation)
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
                     the check proves nothing until there is something to check",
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
