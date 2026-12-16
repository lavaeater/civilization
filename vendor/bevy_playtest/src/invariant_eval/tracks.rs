use super::*;

// ---------------------------------------------------------------------
// tracks: the differential leaf-agreement recorder (judgement
// layer, O2, the agreement/relative-frame family's rung 2).
//
// A follower entity's numeric leaf must agree with a leader
// entity's numeric leaf within `tolerance`, judged per frame
// on the settled world (post-update, post-propagation). The
// measured quantity per follower is the CLOSEST-LEADER
// disagreement — min over leaders of |follower − leader|
// (agreeing with ANY leader is agreeing; the follower only
// violates when it disagrees with EVERY leader). Disagreement
// beyond `tolerance` is an excursion observation keyed by the
// follower entity; the fold, soak, drain, vacuity and cost
// doctrines all follow entity_containment verbatim.
//
// The self-pair form (follower and leader the same entity,
// leaves differing) is FIRST-CLASS — the pile discriminator's
// native shape: the composed axis (GlobalTransform) must track
// the local axis (Transform), so a subtree frozen at identity
// while its locals advance is an unbounded disagreement. An
// entity in both sets is judged against its own other leaf AND
// every other leader (never skipped, unlike containment's
// self-pair carve-out: here the self comparison is the POINT).
// ---------------------------------------------------------------------

/// Bookkeeping for the tracks recorder, the containment
/// doctrine applied to the two-sided grammar: three vacuity
/// clauses (never-resolved follower set, never-resolved leader
/// set, never-judged pair), the config-errored suppression, and
/// one episode folder per invariant keyed by follower index.
#[derive(Resource, Default)]
pub struct TracksBookkeeping {
    /// Invariant name → the follower selector resolved AND at
    /// least one checkable follower (marker/entity + resolvable
    /// follower leaf... existence is per-frame; the leaf itself
    /// may go unresolvable on a per-instance basis legitimately
    /// — wrong-variant — which is a GAP, not a vacuity).
    pub follower_matched: std::collections::HashSet<String>,
    /// Invariant name → at least one leader entity (selector
    /// resolved + a live sample on the leader leaf) existed in
    /// some observed frame. A run with live followers but a
    /// never-appearing leader is judged vacuous on the LEADER
    /// clause: a reference that never appeared verifies nothing.
    pub leader_matched: std::collections::HashSet<String>,
    /// Invariant name → at least one (follower, leader) pair
    /// was actually judged this run (existence evidence —
    /// `frames_matched` in the report's held trace counts the
    /// frames BOTH sides resolved with a resolvable pair).
    pub pair_judged: std::collections::HashSet<String>,
    /// Invariant name → run-wide DISTINCT leader entity indices
    /// seen (the meta's `leaders` echo).
    pub leaders_seen: std::collections::HashMap<String, std::collections::HashSet<u32>>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`);
    /// the audit suppresses its vacuity entries (N-B/N-C).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error
    /// dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the fold engine. One folder per
    /// invariant: one agreement grammar per invariant, so
    /// folder identity IS grammar identity, containment's
    /// doctrine.
    pub folders: std::collections::HashMap<String, crate::episode::EpisodeFolder<u32>>,
    /// Invariant name → pass-side held statistics.
    pub episode_stats: std::collections::HashMap<String, crate::held::EpisodeHeldStats>,
}

impl TracksBookkeeping {
    /// The folder shape: entity keys, LargerIsWorse (the
    /// observation value is disagreement beyond the band —
    /// FARTHER from the reference is WORSE).
    fn new_folder() -> crate::episode::EpisodeFolder<u32> {
        crate::episode::EpisodeFolder::new(
            crate::episode::DEFAULT_ROSTER_CAP,
            crate::episode::WorstDirection::LargerIsWorse,
        )
    }
}

/// One frame's tracks outcome for one invariant (the
/// EcOutcome phase-split doctrine).
struct TkOutcome {
    /// The frame's disagreeing followers (empty = a clean
    /// frame, which closes any open episode).
    excursions: Vec<crate::episode::Observation<u32>>,
    /// The frame's distinct leader indices (fold into
    /// `leaders_seen`).
    frame_leaders: Vec<u32>,
    /// The driver-leaf sample; `None` on a gap.
    driver: Option<f64>,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// The follower selector resolved AND at least one
    /// checkable follower existed this frame.
    checkable: bool,
    /// At least one (follower, leader) pair was judged this
    /// frame — both sides resolvable, both leaves readable.
    judged: bool,
    /// How many checkable followers the enumeration walked this
    /// frame (the held trace's per-frame count).
    checkable_count: usize,
}

/// Driver-loop recorder for `tracks` invariants. Selects the
/// leader set via `leader_selector` and the follower set via
/// `follower_selector` (with_component for leaders — `all` is
/// not offered; `all` allowed for followers — everything must
/// track), resolves the two numeric leaves per entity (selector
/// component first, Transform fallback — the
/// `resolve_entity_numeric_path` doctrine), and folds
/// disagreement observations into episodes soaked by `window_s`.
pub fn record_tracks(world: &mut World, frame: u64, tps: u64) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::Tracks)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<TracksBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("tracks differential agreement checks");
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

    let mut outcomes: Vec<(Invariant, TkOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((inv.clone(), eval_tracks(world, &registry, inv, frame, tps)));
    }
    drop(registry);

    world.resource_scope(|world, mut book: Mut<TracksBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_tk_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Collect (entity, root-component name) pairs for the selector:
/// with_component names a marker; `all` yields every entity with
/// a Transform. The leaf is resolved per entity in the judge
/// phase (component first, Transform fallback — per-instance
/// failures are gaps, not errors).
fn tk_collect_entities(
    world: &World,
    registry: &TypeRegistry,
    selector: Option<&crate::enums::TargetSelector>,
) -> Result<Vec<Entity>, String> {
    let collect_by_name = |name: &str, entities: &mut Vec<Entity>| -> Result<(), String> {
        let type_reg = resolve_registration(registry, name, "component")?;
        if let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) {
            for archetype in world.archetypes().iter() {
                if !archetype.components().contains(&component_id) {
                    continue;
                }
                for entry in archetype.entities() {
                    if let Ok(entity_ref) = world.get_entity(entry.id()) {
                        entities.push(entity_ref.id());
                    }
                }
            }
        }
        Ok(())
    };
    match selector {
        // Both component-scoped forms enumerate the UNION of their
        // resolved sets (a single name is a one-element union);
        // duplicates in a union list dedup naturally — the same
        // entity pushed twice is skipped at the judged/seen-set
        // level. Every name resolves or the whole call errs
        // (union-or-nothing, the load-time doctrine).
        Some(crate::enums::TargetSelector::WithComponent { name }) => {
            let mut entities: Vec<Entity> = Vec::new();
            collect_by_name(name, &mut entities)?;
            Ok(entities)
        }
        Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
            let mut entities: Vec<Entity> = Vec::new();
            for name in names {
                collect_by_name(name, &mut entities)?;
            }
            Ok(entities)
        }
        Some(crate::enums::TargetSelector::All) => {
            let mut entities: Vec<Entity> = Vec::new();
            for archetype in world.archetypes().iter() {
                for entry in archetype.entities() {
                    if let Ok(entity_ref) = world.get_entity(entry.id()) {
                        if entity_ref.get::<Transform>().is_some() {
                            entities.push(entity_ref.id());
                        }
                    }
                }
            }
            Ok(entities)
        }
        None => Err("tracks requires leader/follower selectors (validated)".into()),
    }
}

/// Resolve the numeric leaf for one entity of one side: the
/// SELECTOR COMPONENT first, Transform fallback — the
/// `resolve_entity_numeric_path` doctrine, with the marker's
/// reflect data fetched via ReflectComponent (the per-instance
/// accessor — the selector already guaranteed the entity
/// carries it) — plus a TRACKS-ONLY third tier: when the path
/// resolves on neither, try the entity's GlobalTransform (the
/// composed axis — the tuple-struct descent `0.translation.x`).
/// Without it the locked pile authoring (both selectors naming
/// the sprite marker, the follower set sprite-scoped) is
/// unauthorable: the composed leaf fails both tiers at load and
/// the only working shape is the entity-wide GlobalTransform
/// selector, whose follower set is the whole scene — every
/// bystander (a parked camera at the origin, props,
/// backgrounds) becomes a false follower and fires by
/// construction on any real scene (the O2 dogfood wall; three
/// seats hit it independently). Order-preserving: only paths
/// that failed both prior tiers ever reach the third, so
/// existing resolutions keep their exact behavior and error
/// strings.
pub(crate) fn tk_resolve_leaf(
    entity_ref: &bevy_ecs::world::EntityRef,
    registry: &TypeRegistry,
    side_selector: Option<&crate::enums::TargetSelector>,
    path: &str,
) -> Result<f64, String> {
    let global_tier = |prior_err: String| -> Result<f64, String> {
        entity_ref
            .get::<bevy_transform::components::GlobalTransform>()
            .map(|g| g as &dyn bevy_reflect::Reflect)
            .ok_or_else(|| prior_err.clone())
            .and_then(|gt| reflect_numeric_path(gt, path, "component"))
            .map_err(|gt_err| format!("{prior_err}; then the entity's GlobalTransform: {gt_err}"))
    };
    match side_selector {
        Some(crate::enums::TargetSelector::WithComponent { name }) => {
            let type_reg = resolve_registration(registry, name, "component")?;
            let Some(reflect_component) = type_reg.data::<bevy_ecs::reflect::ReflectComponent>()
            else {
                return Err(crate::invariant_eval::not_a_reflected_component_message(
                    name,
                ));
            };
            match reflect_component.reflect(entity_ref) {
                Some(component) => {
                    resolve_entity_numeric_path(component.as_reflect(), entity_ref, path)
                        .or_else(&global_tier)
                }
                // Per-instance absence: the selector matched this
                // entity in an EARLIER frame; this frame the marker
                // is gone (despawn/removed mid-run). Fall through
                // to the same fallback chain, third tier included.
                None => entity_ref
                    .get::<Transform>()
                    .map(|t| t as &dyn bevy_reflect::Reflect)
                    .ok_or_else(|| {
                        format!(
                            "entity {:?} carries neither the selector \
                             component nor a Transform",
                            entity_ref.id()
                        )
                    })
                    .and_then(|tf| reflect_numeric_path(tf, path, "component"))
                    .or_else(&global_tier),
            }
        }
        Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
            // Per-name tier walk (decision 10: every name must
            // carry the path or the rule rejects loudly at probe
            // time; at RUN time an entity came from some name's
            // resolved set — try names in authored order, first
            // successful resolution wins. An entity carrying
            // several named markers resolves on the first name
            // that both reflects AND resolves the path; names
            // whose marker the entity lacks are skipped, not
            // errors — the entity never belonged to their sets).
            // Registered-but-uninstantiated names contribute no
            // entities and are never walked here.
            let mut first_err: Option<String> = None;
            for name in names {
                let Ok(type_reg) = resolve_registration(registry, name, "component") else {
                    // Union-or-nothing held at probe time; a name
                    // vanishing from the registry mid-run is not a
                    // supported runtime event — keep the loudest
                    // story: record the first error and try the
                    // remaining names' tiers (Transform tier
                    // still resolves).\
                    if first_err.is_none() {
                        first_err = Some(format!("selector name '{name}' no longer resolves"));
                    }
                    continue;
                };
                let Some(reflect_component) =
                    type_reg.data::<bevy_ecs::reflect::ReflectComponent>()
                else {
                    // Name without reflect data: its entities watch
                    // through the Transform tier — try it below.
                    continue;
                };
                if let Some(component) = reflect_component.reflect(entity_ref) {
                    match resolve_entity_numeric_path(component.as_reflect(), entity_ref, path) {
                        Ok(v) => return Ok(v),
                        Err(e) => {
                            if first_err.is_none() {
                                first_err = Some(e);
                            }
                            continue;
                        }
                    }
                }
            }
            // No named marker resolved the path: the Transform /
            // GlobalTransform fallback tiers (the same chain
            // the single-name form uses when its marker is
            // absent on this instance).
            entity_ref
                .get::<Transform>()
                .map(|t| t as &dyn bevy_reflect::Reflect)
                .ok_or_else(|| {
                    first_err.clone().unwrap_or_else(|| {
                        format!(
                            "entity {:?} carries no selector marker and no Transform",
                            entity_ref.id()
                        )
                    })
                })
                .and_then(|tf| reflect_numeric_path(tf, path, "component"))
                .or_else(&global_tier)
                .map_err(|e| {
                    if let Some(fe) = &first_err {
                        format!("{fe}; then the entity's Transform tiers: {e}")
                    } else {
                        e
                    }
                })
        }
        // 'all' followers (or a selector-less side): the
        // Transform-rooted generic path — resolve_entity_numeric_
        // path's selector-component-first doctrine degenerates
        // to the Transform root.
        _ => {
            let Some(tf) = entity_ref.get::<Transform>() else {
                return Err(format!("entity {:?} has no Transform", entity_ref.id()));
            };
            reflect_numeric_path(tf as &dyn bevy_reflect::Reflect, path, "component")
        }
    }
}

/// Enumerate the frame's disagreeing followers for one invariant
/// (the read phase).
fn eval_tracks(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
) -> TkOutcome {
    let err = |why: String| TkOutcome {
        excursions: vec![],
        frame_leaders: vec![],
        driver: None,
        config_error: Some(why),
        judged: false,
        checkable: false,
        checkable_count: 0,
    };
    // Validation guarantees these; the Options are defensive only.
    // Union-aware (review round-1 G1): the leader set may be a
    // `with_component_any` union — the gate routes through
    // component_names() so no future selector form silently
    // forks the lifecycle (the G1 silent-gate doctrine).
    if inv
        .leader_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
        .is_none()
    {
        return err("tracks requires a with_component leader_selector (validated)".into());
    }
    let followers = match tk_collect_entities(world, registry, inv.follower_selector.as_ref()) {
        Ok(f) => f,
        Err(why) => return err(why),
    };
    let leaders = match tk_collect_entities(world, registry, inv.leader_selector.as_ref()) {
        Ok(l) => l,
        Err(why) => return err(why),
    };
    let Some(leader_path) = inv.leader_path.as_deref() else {
        return err("tracks requires 'leader_path' (validated)".into());
    };
    let Some(follower_path) = inv.follower_path.as_deref() else {
        return err("tracks requires 'follower_path' (validated)".into());
    };
    let Some(tolerance) = inv.tolerance else {
        return err("tracks requires 'tolerance' (validated)".into());
    };
    let tolerance = tolerance as f64;
    let frame_leaders: Vec<u32> = leaders.iter().map(|e| e.index().index()).collect();
    // Both sides empty: nothing to observe; still push a clean
    // frame with the driver sample (the empty-set doctrine).
    if followers.is_empty() && leaders.is_empty() {
        return TkOutcome {
            excursions: vec![],
            frame_leaders,
            driver: frame_clock(frame, tps),
            config_error: None,
            checkable: false,
            judged: false,
            checkable_count: 0,
        };
    }
    // Resolve leader samples first (per-instance failure on a
    // LEADER is a gap: a leader whose leaf goes unreadable
    // proves nothing this frame).
    let mut leader_samples: Vec<(Entity, f64)> = Vec::new();
    for leader in &leaders {
        let Ok(entity_ref) = world.get_entity(*leader) else {
            continue;
        };
        match tk_resolve_leaf(
            &entity_ref,
            registry,
            inv.leader_selector.as_ref(),
            leader_path,
        ) {
            Ok(v) if v.is_finite() => leader_samples.push((*leader, v)),
            Ok(_) => {}  // non-finite leader sample: gap for this leader
            Err(_) => {} // unresolvable on this instance: gap
        }
    }
    let mut excursions: Vec<crate::episode::Observation<u32>> = Vec::new();
    let mut judged = false;
    let checkable_count = followers.len();
    for follower in &followers {
        let Ok(entity_ref) = world.get_entity(*follower) else {
            continue;
        };
        let Ok(fv) = tk_resolve_leaf(
            &entity_ref,
            registry,
            inv.follower_selector.as_ref(),
            follower_path,
        ) else {
            continue;
        };
        if !fv.is_finite() {
            continue;
        }
        let mut worst: Option<f64> = None;
        for (_, lv) in &leader_samples {
            judged = true;
            let d = (fv - lv).abs();
            if worst.is_none() || d < worst.unwrap() {
                worst = Some(d);
            }
        }
        if let Some(disagreement) = worst {
            let beyond = disagreement - tolerance;
            if beyond > 0.0 && beyond.is_finite() {
                excursions.push(crate::episode::Observation {
                    key: follower.index().index(),
                    value: beyond as f32,
                });
            }
        }
    }
    let driver = match (inv.driver_resource.as_deref(), inv.driver_path.as_deref()) {
        (Some(res_name), Some(path)) => {
            match sample_declared_driver(world, registry, res_name, path) {
                Ok(Some(v)) => Some(v),
                Ok(None) => None,
                Err(why) => return err(why),
            }
        }
        (None, None) => frame_clock(frame, tps),
        _ => return err("tracks' driver needs both halves (validated)".into()),
    };
    TkOutcome {
        excursions,
        frame_leaders,
        driver,
        config_error: None,
        checkable: !followers.is_empty(),
        judged,
        checkable_count,
    }
}

/// Write-phase fold of one frame's outcome (the apply_ec_outcome
/// doctrine verbatim, plus the leader bookkeeping).
fn apply_tk_outcome(
    inv: &Invariant,
    outcome: &TkOutcome,
    frame: u64,
    book: &mut TracksBookkeeping,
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
    for idx in &outcome.frame_leaders {
        book.leaders_seen
            .entry(inv.name.clone())
            .or_default()
            .insert(*idx);
    }
    if !outcome.frame_leaders.is_empty() {
        book.leader_matched.insert(inv.name.clone());
    }
    if outcome.checkable {
        book.follower_matched.insert(inv.name.clone());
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
        .or_insert_with(TracksBookkeeping::new_folder);
    let closed = folder.push(frame, outcome.driver, &outcome.excursions);
    if let Some(closed) = closed {
        book.episode_stats
            .entry(inv.name.clone())
            .or_default()
            .observe_episode_span(closed.driver_span, closed.start_frame);
        let leaders = book
            .leaders_seen
            .get(&inv.name)
            .map(|s| s.len() as u64)
            .unwrap_or(0);
        judge_tk_episode(inv, &closed, leaders, violations);
    }
}

/// Judgment and finding emission for one closed disagreement
/// episode (the judge_ec_episode doctrine verbatim). The finding
/// text names both leaves and the entity indices.
fn judge_tk_episode(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<u32>,
    leaders: u64,
    violations: &mut crate::state::Violations,
) {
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
                "a sustained disagreement is a broken relation, not a legal \
                 catch-up lag inside the window",
            )
        }
        None => (
            String::new(),
            "leaving the agreement band at all is a state bug — the \
             instant form has no minimum dwell",
        ),
    };
    let worst_frame = ep.worst.frame;
    let tolerance = inv.tolerance.unwrap_or(0.0);
    violations.report(
        crate::rules::Rule::Tracks,
        &inv.name,
        format!(
            "follower #{} disagreed with its leader leaf \
             (follower leaf '{}/{}' vs leader leaf '{}/{}', \
             tolerance {tolerance:.3}, {} leader{} in the pool), \
             reaching a disagreement \
             of {:.3} beyond the band (worst at frame {}), {}across \
             frames {}–{} ({} disagreeing entit{}); {}",
            ep.worst.key,
            follower_selector_name(inv),
            inv.follower_path.as_deref().unwrap_or("?"),
            leader_selector_name(inv),
            inv.leader_path.as_deref().unwrap_or("?"),
            leaders,
            if leaders == 1 { "" } else { "s" },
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
        crate::rules::Rule::Tracks.name().to_string(),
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
                tracks_episode: Some(tracks_meta_of(inv, ep, leaders)),
                stagnation_episode: None,
                occupancy_episode: None,
                eventually_enters_miss: None,
                action_effect_miss: None,
                unpromoted_rule: None,
            });
        }
    }
}

/// Build the tracks episode meta from a closed episode (the
/// containment_meta_of doctrine, transposed).
fn tracks_meta_of(
    inv: &Invariant,
    ep: &crate::episode::ClosedEpisode<u32>,
    leaders: u64,
) -> crate::discovery::surface::TracksEpisodeMeta {
    crate::discovery::surface::TracksEpisodeMeta {
        sampled_entities: ep.distinct_keys,
        roster: ep
            .roster
            .iter()
            .map(|r| crate::discovery::surface::TracksRosterEntry {
                entity: r.key,
                first_frame: r.first_frame,
                worst_disagreement: r.worst_value,
                worst_frame: r.worst_frame,
                violating_frames: r.violating_frames,
            })
            .collect(),
        roster_truncated: ep.roster_truncated,
        leaders,
        follower_leaf: format!(
            "{}/{}",
            follower_selector_name(inv),
            inv.follower_path.as_deref().unwrap_or("?")
        ),
        leader_leaf: format!(
            "{}/{}",
            leader_selector_name(inv),
            inv.leader_path.as_deref().unwrap_or("?")
        ),
        tolerance: inv.tolerance.unwrap_or(0.0),
    }
}

/// Extract the selector's marker name (the message's provenance
/// echo), "?" on the wide form.
fn follower_selector_name(inv: &Invariant) -> String {
    inv.follower_selector
        .as_ref()
        .map(|sel| sel.render())
        .unwrap_or_else(|| "all".into())
}

fn leader_selector_name(inv: &Invariant) -> String {
    inv.leader_selector
        .as_ref()
        .map(|sel| sel.render())
        .unwrap_or_else(|| "?".into())
}

/// Run-end drain: a disagreement still open at the last frame is
/// judged like any other closed episode (the
/// close_entity_containment_episodes doctrine).
pub fn close_tracks_episodes(world: &mut World) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::Tracks)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, mut book: Mut<TracksBookkeeping>| {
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
                let leaders = book
                    .leaders_seen
                    .get(&inv.name)
                    .map(|s| s.len() as u64)
                    .unwrap_or(0);
                judge_tk_episode(inv, &closed, leaders, &mut violations.0);
            }
        }
    });
}

/// Post-run audit for `tracks` invariants: the three-clause
/// containment doctrine, transposed — never-resolved follower
/// set; never-resolved leader set ("a leader that never appeared
/// verifies nothing"); never-judged pair (existence evidence).
/// Config-errored invariants suppressed (N-B/N-C).
pub fn audit_tracks(
    invariants: &[Invariant],
    book: &TracksBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::Tracks)
    {
        if book.config_errored.contains(&inv.name) {
            continue;
        }
        if !book.follower_matched.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never resolved a checkable follower entity over \
                     the whole run; the agreement rule proves nothing until there is \
                     something to select",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never resolved a checkable follower entity",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
            continue;
        }
        if !book.leader_matched.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never observed a leader entity over the whole \
                     run; a leader that never appeared verifies nothing",
                    inv.name
                ),
                last_detail: format!("invariant '{}' never observed a leader entity", inv.name),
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
                    "invariant '{}' never judged a (follower, leader) pair over the \
                     whole run; both sides resolvable but no frame judged a pair — \
                     check per-entity leaf resolution (wrong-variant records can \
                     leave every follower's leaf unreadable while the entities \
                     exist)",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never judged a (follower, leader) pair",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}
