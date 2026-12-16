use super::*;

// ---------------------------------------------------------------------
// entity_containment: the entity-anchored box oracle
// (judgement layer, agreement/relative-frame family, rung 1 per
// the roundtable-0.25 ballot — the family that judges AGREEMENT
// between two things, which every pre-0.25 oracle failed to
// judge). Same EpisodeFolder doctrine as forbidden_region: one
// folder PER INVARIANT keyed by TARGET ENTITY INDEX, per-frame
// every-frame push, window_s soak, first-write-wins meta.
//
// The differences from forbidden_region are exactly two:
//   1. the box is CENTERED on an anchor entity's LIVE
//      translation each frame (FR's box is world-fixed) — the
//      moving-anchor relation (camera follow, riders, escort
//      zones) and, inverted, the moving exclusion (personal
//      space, solid overlap);
//   2. the polarity is REQUIRED and explicit (`must_stay`):
//      inside = the follower relation (violation = escape
//      beyond a face), outside = the exclusion relation
//      (violation = penetration, FR-identical). One oracle,
//      polarity-selected at eval time; the severity value is
//      always "distance from the required side", LargerIsWorse.
// ---------------------------------------------------------------------

/// Bookkeeping for `entity_containment` invariants (the
/// forbidden_region bookkeeping doctrine verbatim): observability
/// for the vacuity audit (matched separately for targets and
/// anchors — an anchor that never appears is its own vacuity
/// story), once-per-error-class dedup, the per-invariant fold
/// engine, and the pass-side held stats.
#[derive(Resource, Default)]
pub struct EntityContainmentBookkeeping {
    /// Invariant name → the target selector resolved AND at
    /// least one checkable target (marker + Transform) existed
    /// in some observed frame.
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → at least one anchor entity (marker +
    /// Transform) existed in some observed frame. A run with
    /// live targets but a never-appearing anchor is judged
    /// vacuous on the ANCHOR clause: a box centered on nothing
    /// verifies nothing.
    pub anchor_matched: std::collections::HashSet<String>,
    /// Invariant name → at least one NON-SELF (target, anchor)
    /// pair was actually judged (self-pairs are skipped). The
    /// third vacuity clause reads this: a world whose only
    /// target is its own anchor verifies nothing about any
    /// other entity's containment.
    pub pair_judged: std::collections::HashSet<String>,
    /// Invariant name → run-wide DISTINCT anchor entity
    /// indices seen (the meta's `anchors` echo).
    pub anchors_seen: std::collections::HashMap<String, std::collections::HashSet<u32>>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`);
    /// the audit suppresses its vacuity entries (N-B/N-C).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported
    /// as `oracle_error` this run — the once-per-distinct-error
    /// dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the fold engine. One folder per
    /// invariant: one box grammar per invariant, so folder
    /// identity IS box grammar identity (two boxes = two named
    /// invariants), same doctrine as forbidden_region.
    pub folders: std::collections::HashMap<String, crate::episode::EpisodeFolder<u32>>,
    /// Invariant name → pass-side held statistics.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
}

impl EntityContainmentBookkeeping {
    /// The folder shape: entity keys, LargerIsWorse (the
    /// observation value is excursion magnitude — FARTHER from
    /// the required side is WORSE, either polarity).
    fn new_folder() -> crate::episode::EpisodeFolder<u32> {
        crate::episode::EpisodeFolder::new(
            crate::episode::DEFAULT_ROSTER_CAP,
            crate::episode::WorstDirection::LargerIsWorse,
        )
    }
}

/// One frame's entity_containment outcome for one invariant
/// (the FrOutcome phase-split doctrine).
struct EcOutcome {
    /// The frame's excursive entities (empty = a clean frame,
    /// which closes any open episode).
    excursions: Vec<crate::episode::Observation<u32>>,
    /// The frame's distinct anchor indices (fold into
    /// `anchors_seen`).
    frame_anchors: Vec<u32>,
    /// The driver-leaf sample; `None` on a gap.
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// The target selector resolved AND at least one checkable
    /// target (marker + Transform) existed this frame (the FR
    /// `checkable` semantics verbatim).
    checkable: bool,
    /// At least one non-self (target, anchor) pair was judged
    /// this frame. NOT mere presence: a world whose only target
    /// IS its only anchor skips the self-pair and judges
    /// nothing — the third vacuity clause reads this.
    judged: bool,
    /// How many checkable targets the enumeration walked this
    /// frame (the held trace's per-frame count).
    checkable_count: usize,
}

/// Driver-loop recorder for `entity_containment` invariants: the
/// entity-anchored box oracle. Selects every entity carrying
/// the target marker; centers the box on every entity carrying
/// the ANCHOR marker (its live translation, read at the same
/// settled observation point — post-update, propagated); judges
/// each target per frame against each anchor box:
///
///   inside  → violation when the target lies beyond ANY face
///             of ANY anchor box (escape), severity = distance
///             beyond the NEAREST face (how far it must travel
///             to come back through the closest face);
///   outside → violation when the target lies inside ANY anchor
///             box, boundaries INCLUDED (the FR on-edge
///             doctrine), severity = penetration depth to the
///             nearest face, deeper is worse.
///
/// A target that IS one of the anchor entities is SKIPPED
/// (self-containment is vacuously satisfied and — for the
/// outside form — unfalsifiable: an entity is always inside its
/// own box by construction). Multiple anchors mean any
/// violating anchor counts; the typical authoring has one.
/// With MULTIPLE anchors and `inside` polarity, each target is
/// judged against each box and may satisfy each — a target in
/// NO box escapes; a target in SOME box satisfies that box
/// (escort-zone union semantics). With MULTIPLE anchors and
/// `outside`, any box containing the target violates.
///
/// Episodes, soak, vacuity, cost, the every-frame push, and
/// the first-write-wins meta all follow forbidden_region
/// verbatim; see [`record_forbidden_region`].
pub fn record_entity_containment(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EntityContainment)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<EntityContainmentBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("entity containment checks");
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

    let mut outcomes: Vec<(Invariant, EcOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_entity_containment(world, &registry, inv, frame, tps),
        ));
    }
    drop(registry);

    world.resource_scope(|world, mut book: Mut<EntityContainmentBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_ec_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Collect (entity, translation) pairs for every entity
/// carrying the named marker and a Transform (the bounds
/// recorder's doctrine: marker without Transform = not
/// checkable). Reused for both targets and anchors.
fn ec_collect_nodes(
    world: &World,
    type_regs: &[bevy_reflect::TypeRegistration],
) -> Vec<(Entity, [f32; 3])> {
    // UNION walk over every named registration: dual-marker
    // entities appear once (a set union — the second walk would
    // duplicate both the excursion census and the anchor center).
    let mut nodes: Vec<(Entity, [f32; 3])> = Vec::new();
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for type_reg in type_regs {
        let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) else {
            continue; // registered, not instantiated: contributes none.
        };
        for archetype in world.archetypes().iter() {
            if !archetype.components().contains(&component_id) {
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
                nodes.push((
                    entity_ref.id(),
                    [
                        transform.translation.x,
                        transform.translation.y,
                        transform.translation.z,
                    ],
                ));
            }
        }
    }
    nodes
}

/// Enumerate the frame's excursive entities for one invariant
/// (the read phase).
fn eval_entity_containment(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> EcOutcome {
    let err = |why: String| EcOutcome {
        excursions: vec![],
        frame_anchors: vec![],
        driver: None,
        config_error: Some(why),
        checkable: false,
        judged: false,
        checkable_count: 0,
    };
    // Validation guarantees these; the Options are defensive only.
    // Union-or-nothing per selector: any unresolvable name on
    // EITHER side rejects the whole invariant, loudly.
    let target_names: Vec<String> = match inv
        .target_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        Some(ns) => ns.to_vec(),
        None => {
            return err(
                "entity_containment requires a with_component target selector (validated)".into(),
            )
        }
    };
    let anchor_names: Vec<String> = match inv
        .anchor_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        Some(ns) => ns.to_vec(),
        None => {
            return err(
                "entity_containment requires a with_component anchor_selector (validated)".into(),
            )
        }
    };
    let Some(half) = inv.anchor_half_extents else {
        return err("entity_containment requires 'anchor_half_extents' (validated)".into());
    };
    let side = inv
        .must_stay
        .unwrap_or(crate::enums::ContainmentSide::Inside);
    let mut target_regs: Vec<bevy_reflect::TypeRegistration> = Vec::new();
    for name in &target_names {
        match resolve_registration(registry, name, "component") {
            Ok(t) => target_regs.push(t.clone()),
            Err(why) => return err(why),
        }
    }
    let mut anchor_regs: Vec<bevy_reflect::TypeRegistration> = Vec::new();
    for name in &anchor_names {
        match resolve_registration(registry, name, "component") {
            Ok(t) => anchor_regs.push(t.clone()),
            Err(why) => return err(why),
        }
    }
    let targets = ec_collect_nodes(world, &target_regs);
    let anchors = ec_collect_nodes(world, &anchor_regs);
    // Empty-set doctrine: targets present but NO anchor this
    // frame → frames are clean-but-still-pushed (open episodes
    // close; the run-end audit judges the never-anchored story
    // via `anchor_matched`), so a late-spawning anchor can never
    // weld two excursions across the gap.
    if targets.is_empty() && anchors.is_empty() {
        return EcOutcome {
            excursions: vec![],
            frame_anchors: vec![],
            driver: frame_clock(frame, tps),
            config_error: None,
            checkable: false,
            judged: false,
            checkable_count: 0,
        };
    }
    let frame_anchors: Vec<u32> = anchors.iter().map(|(e, _)| e.index().index()).collect();
    if targets.is_empty() {
        // Anchors exist, no targets: not vacuous on targets
        // forever — the audit decides; this frame is clean.
        return EcOutcome {
            excursions: vec![],
            frame_anchors,
            driver: frame_clock(frame, tps),
            config_error: None,
            checkable: false,
            judged: false,
            checkable_count: 0,
        };
    }
    if anchors.is_empty() {
        // Targets exist, no anchor: a box centered on nothing
        // verifies nothing this frame — clean frame, episode
        // closes, `anchor_matched` stays unset so the audit can
        // name the never-anchored story.
        return EcOutcome {
            excursions: vec![],
            frame_anchors,
            driver: frame_clock(frame, tps),
            config_error: None,
            checkable: true,
            judged: false,
            checkable_count: targets.len(),
        };
    }
    let mut excursions: Vec<crate::episode::Observation<u32>> = Vec::new();
    let checkable_count = targets.len();
    // Did the frame actually JUDGE at least one non-self
    // (target, anchor) pair? Presence alone does not count: a
    // world whose only target is its only anchor skips the
    // self-pair and judges nothing (the vacuity audit reads
    // this, not mere existence).
    let mut judged = false;
    for (target_entity, pos) in &targets {
        // Self-containment skipped: an entity carrying BOTH the
        // target marker and the anchor marker is judged against
        // OTHER anchors' boxes only (never its own), and with
        // no other anchor it simply isn't checkable this frame.
        let mut worst: Option<f32> = None;
        for (anchor_entity, anchor_pos) in &anchors {
            if anchor_entity == target_entity {
                continue;
            }
            judged = true;
            let dx = (pos[0] - anchor_pos[0]).abs();
            let violates = match side {
                // Escape: beyond at least one face. NaN
                // positions never violate (comparisons false;
                // the finite_transforms oracle owns NaN).
                crate::enums::ContainmentSide::Inside => {
                    dx > half[0]
                        || (pos[1] - anchor_pos[1]).abs() > half[1]
                        || (pos[2] - anchor_pos[2]).abs() > half[2]
                }
                // Penetration: inside the box, boundaries
                // INCLUDED (FR's on-edge doctrine).
                crate::enums::ContainmentSide::Outside => {
                    dx <= half[0]
                        && (pos[1] - anchor_pos[1]).abs() <= half[1]
                        && (pos[2] - anchor_pos[2]).abs() <= half[2]
                }
            };
            if !violates {
                // Inside form: satisfying this anchor's box is a
                // GOOD outcome; keep scanning — a target may be
                // out of THIS box but in another (union
                // semantics), or genuinely escaped from all.
                continue;
            }
            // Severity = distance from the required side:
            //   inside  → how far beyond the nearest face it
            //             escaped (must travel to come back);
            //   outside → how far it must travel to exit
            //             through the nearest face (depth to
            //             the nearest face, deeper is worse).
            let magnitude = {
                let over_axes = [
                    dx - half[0],
                    (pos[1] - anchor_pos[1]).abs() - half[1],
                    (pos[2] - anchor_pos[2]).abs() - half[2],
                ];
                match side {
                    crate::enums::ContainmentSide::Inside => {
                        // Max over faces of the overflow beyond
                        // each violated face; ≥ smallest positive
                        // overflow among violated axes (equal on
                        // a face-rest). Never NaN: violating
                        // means at least one axis strictly > 0.
                        over_axes
                            .iter()
                            .filter(|v| v.is_finite())
                            .fold(0.0f32, |acc, v| acc.max(*v))
                    }
                    crate::enums::ContainmentSide::Outside => {
                        // Penetration depth to the NEAREST face
                        // (the FR severity doctrine): on-face = 0,
                        // at center = smallest half extent.
                        (half[0] - dx)
                            .min(half[1] - (pos[1] - anchor_pos[1]).abs())
                            .min(half[2] - (pos[2] - anchor_pos[2]).abs())
                    }
                }
            };
            if !magnitude.is_finite() || magnitude < 0.0 {
                // Defensive: a non-finite or negative
                // magnitude cannot happen on the violated-path
                // arithmetic; drop rather than poison the fold.
                continue;
            }
            // Multi-anchor: WORST violating anchor counts.
            worst = Some(match worst {
                Some(w) if w >= magnitude => w,
                _ => magnitude,
            });
        }
        if let Some(magnitude) = worst {
            excursions.push(crate::episode::Observation {
                key: target_entity.index().index(),
                value: magnitude,
            });
        }
    }
    // Driver sample: declared leaf, or the frame clock.
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        _ => return err("entity_containment's driver needs both halves (validated)".into()),
    };
    EcOutcome {
        excursions,
        frame_anchors,
        driver,
        config_error: None,
        checkable: true,
        judged,
        checkable_count,
    }
}

/// Write-phase fold of one frame's outcome (the apply_fr_outcome
/// doctrine verbatim, plus the anchor bookkeeping).
fn apply_ec_outcome(
    inv: &Invariant,
    outcome: &EcOutcome,
    frame: u64,
    book: &mut EntityContainmentBookkeeping,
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
    for idx in &outcome.frame_anchors {
        book.anchors_seen
            .entry(inv.name.clone())
            .or_default()
            .insert(*idx);
    }
    if !outcome.frame_anchors.is_empty() {
        book.anchor_matched.insert(inv.name.clone());
    }
    if outcome.checkable {
        book.matched.insert(inv.name.clone());
    }
    if outcome.judged {
        book.pair_judged.insert(inv.name.clone());
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_frame(None, Some(outcome.checkable_count as u64));
    }
    let folder = book
        .folders
        .entry(inv.name.clone())
        .or_insert_with(EntityContainmentBookkeeping::new_folder);
    let closed = folder.push(frame, outcome.driver, &outcome.excursions);
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        let anchors = book
            .anchors_seen
            .get(&inv.name)
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        judge_ec_episode(inv, &closed, anchors, violations);
    }
}

/// Judgment and finding emission for one closed excursion
/// episode (the judge_fr_episode doctrine verbatim; the detail
/// names the polarity so the evidence reads correctly either
/// way). `anchors` is the run-wide distinct-anchor count for the
/// meta echo.
fn judge_ec_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<u32>,
    anchors: u64,
    violations: &mut crate::state::Violations,
) {
    // Validation guarantees these; defensive only.
    let Some(side) = inv.must_stay else {
        return;
    };
    let (zone_word, tail) = match inv.window_s {
        Some(window_s) => {
            if ep.driver_span < window_s as f64 {
                return;
            }
            let (span, span_unit) = match inv.driver_path.as_deref() {
                Some(_) => (ep.driver_span, " driver units"),
                None => (ep.driver_span, "s of frame clock"),
            };
            (
                format!("sustained for {span:.3}{span_unit} "),
                "lingering outside the anchored box is a state bug, not a fly-by",
            )
        }
        None => (
            String::new(),
            "leaving the anchored box at all is a state bug — \
             the instant form has no minimum dwell",
        ),
    };
    let (relation, worst_word) = match side {
        crate::enums::ContainmentSide::Inside => {
            ("escaped the anchored containment box", "escape distance")
        }
        crate::enums::ContainmentSide::Outside => {
            ("penetrated the anchored exclusion box", "penetration depth")
        }
    };
    let worst_frame = ep.worst.frame;
    violations.report(
        crate::rules::Rule::EntityContainment,
        &inv.name,
        format!(
            "entity #{} {relation} (anchor-centered, \
             half_extents {:?}, must_stay {side}), reaching a \
             {worst_word} of {:.3} (worst at frame {}), {}across \
             frames {}–{} ({} excursive entit{}); {}",
            ep.worst.key,
            inv.anchor_half_extents.unwrap_or([0.0; 3]),
            ep.worst.value,
            worst_frame,
            zone_word,
            ep.start_frame,
            ep.end_frame,
            ep.distinct_keys,
            if ep.distinct_keys == 1 { "y" } else { "ies" },
            tail,
        ),
        ep.start_frame,
    );
    if let Some(entry) = violations.entries.get_mut(&(
        crate::rules::Rule::EntityContainment.name().to_string(),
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
                containment_episode: Some(containment_meta_of(inv, ep, anchors)),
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

/// The `_meta` evidence block for one closed excursion episode
/// (the forbidden_meta_of doctrine, polarity-echoed; `anchors`
/// is the run-wide distinct-anchor count for the echo).
fn containment_meta_of(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<u32>,
    anchors: u64,
) -> crate::discovery::surface::ContainmentEpisodeMeta {
    crate::discovery::surface::ContainmentEpisodeMeta {
        sampled_entities: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::ContainmentRosterEntry {
                entity: r.key,
                first_frame: r.first_frame,
                worst_excursion: r.worst_value,
                worst_frame: r.worst_frame,
                violating_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
        must_stay: inv.must_stay,
        anchors,
    }
}

/// Run-end drain: an excursion still open at the last frame is
/// judged like any other closed episode (the
/// close_forbidden_region_episodes doctrine).
pub fn close_entity_containment_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EntityContainment)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<EntityContainmentBookkeeping>| {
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
                let anchors = book
                    .anchors_seen
                    .get(&inv.name)
                    .map(|s| s.len() as u64)
                    .unwrap_or(0);
                judge_ec_episode(inv, &closed, anchors, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `entity_containment` invariants: three
/// vacuity stories, named per invariant, config-errored
/// invariants suppressed (N-B/N-C doctrine). The never-anchored
/// story is its OWN clause — the anti-gaming argument: without
/// it, an author could satisfy the vacuity bar by shipping a
/// scenario whose anchor component never spawns while targets
/// galore read green; the anchor tally is the proof the box had
/// a center.
pub fn audit_entity_containment(
    invariants: &[Invariant],
    book: &EntityContainmentBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::EntityContainment)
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
                    "invariant '{}' never resolved a checkable target entity over the \
                     whole run; the containment rule proves nothing until there is \
                     something to select",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never resolved a checkable target entity",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
            continue;
        }
        if !book.anchor_matched.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never observed an anchor entity over the \
                     whole run; a box centered on nothing verifies nothing",
                    inv.name
                ),
                last_detail: format!("invariant '{}' never observed an anchor entity", inv.name),
                meta: None,
                issue: None,
            });
            continue;
        }
        if !book.pair_judged.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never judged a non-self target-anchor pair \
                     over the whole run; every target WAS an anchor (self-pairs \
                     are skipped), so no entity's containment was ever checked",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never judged a non-self target-anchor pair",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}
