use super::*;

// ---------------------------------------------------------------------------
// eventually_enters: the at-least-once region-membership oracle
// (judgement layer, spatial family — the pass-side counterpart of
// `forbidden_region`: the SAME RegionBox machinery judged for
// ENTRY instead of absence). GATING posture with a per-invariant
// `warn_only` downgrade to the advisory name. No episodes, no
// soak — at-least-once means the grazing one-frame clip counts
// exactly as much as a committed stay — so the fold is plain
// per-entity bookkeeping over the window, not an EpisodeFolder
// push. The window (`after_s`/`before_s`, frame-clock seconds,
// default 0..duration) is ECHOED in every finding: a defaulted
// window is a printed fact, never an assumption.
// ---------------------------------------------------------------------------

/// Per-entity observation record for one `eventually_enters`
/// invariant (keyed by StagKey: index AND generation, so slot
/// recycling never welds a successor to its predecessor's
/// story). One record per entity ever observed in-window, whether
/// obligated, entering, or merely selected — every record can
/// serve the miss roster, so the read phase folds one per entity.
#[derive(Clone, Debug, Default)]
pub struct EeEntityRecord {
    /// Smallest region-distance seen over the entity's judged
    /// in-window frames, and the frame of that sample — the
    /// triage extremum (strictly smaller replaces, ties keep
    /// the earlier frame). `None` until the first observation;
    /// 0.0 would BE an entry.
    pub nearest: Option<(f32, u64)>,
    /// Position at the entity's last observed in-window frame —
    /// the "where did it end up" triage anchor.
    pub last_pos: [f32; 3],
    /// The entity's last observed in-window frame. 0 until first
    /// observed (frame 0 is a legitimate observation frame).
    pub last_frame: u64,
    /// True once this entity entered the region at an in-window
    /// frame (kept per-record so the satisfied side can report
    /// entry frame/position without a second map, and so an
    /// entity's entry discharges only ITS OWN obligation).
    pub entered: bool,
    /// The frame of the first entry (valid only with `entered`).
    pub entry_frame: u64,
    /// The position at the first entry (valid only with
    /// `entered`) — the satisfied-side evidence anchor.
    pub entry_pos: [f32; 3],
    /// The last frame the entity was observed INSIDE the region
    /// in-window (with `entry_frame` it bounds the first-entry
    /// span — the grazing-vs-committed-crossing distinguisher).
    /// `None` until the first inside observation.
    pub last_inside_frame: Option<u64>,
    /// The frame of the entity's first in-window observation —
    /// the episode-span left edge for satisfied evidence.
    pub first_frame: Option<u64>,
}

/// Bookkeeping for `eventually_enters` invariants (same doctrine
/// as [`ForbiddenRegionBookkeeping`]): per-frame recorder
/// ownership, observability flags for the vacuity audit, and the
/// per-entity record fold the run-end judgment reads.
#[derive(Resource, Default)]
pub struct EventuallyEntersBookkeeping {
    /// Invariant name → the target selector resolved AND at
    /// least one checkable entity (marker + Transform) existed
    /// at an in-window frame. Otherwise vacuous — an obligation
    /// about nothing proves nothing.
    pub matched: std::collections::HashSet<String>,
    /// Invariant name → the optional order_selector resolved at
    /// least one checkable entity at an in-window frame. A
    /// declared order_selector that never matched is its own
    /// vacuity (an order clause about nothing obligates
    /// nothing).
    pub order_matched: std::collections::HashSet<String>,
    /// Invariant name → a resolution/config failure was seen
    /// during the run (already reported as `oracle_error`); the
    /// audit suppresses its vacuity entries (N-B/N-C doctrine).
    pub config_errored: std::collections::HashSet<String>,
    /// (invariant name, error class) pairs already reported as
    /// `oracle_error` this run — the once-per-distinct-error dedup.
    pub oracle_error_seen: std::collections::HashSet<String>,
    /// Invariant name → the EFFECTIVE window bounds (after_s,
    /// before_s) in frame-clock seconds: the authoring values
    /// with the defaults applied (0.0 and the run duration).
    /// Precomputed at driver setup (the scenario's duration is a
    /// driver-local; the recorder reads the resolved bounds
    /// here, so a defaulted window is a printed fact everywhere
    /// it is judged).
    pub windows: std::collections::HashMap<String, (f32, f32)>,
    /// Invariant name → (StagKey → per-entity record) for every
    /// checkable entity observed at an in-window frame — the
    /// miss roster and satisfied-evidence fold, one map so a
    /// key lookup is the whole story.
    pub records: std::collections::HashMap<
        String,
        std::collections::HashMap<crate::episode::StagKey, EeEntityRecord>,
    >,
    /// Invariant name → StagKeys that matched the order_selector
    /// at any in-window frame (the obligation set; only consulted
    /// when the rule declares an order_selector).
    pub obligated_keys:
        std::collections::HashMap<String, std::collections::HashSet<crate::episode::StagKey>>,
    /// Invariant name → frames where the rule had something to
    /// judge inside the window (selector resolved AND ≥1
    /// checkable entity at an in-window frame) — the held
    /// record's `frames_matched` workload figure.
    pub frames_judged: std::collections::HashMap<String, u64>,
    /// Invariant name → run-total entity-judgments over judged
    /// in-window frames (Σ checkable selected entities) — the
    /// held record's workload doctrine.
    pub entity_judgments: std::collections::HashMap<String, u64>,
}

/// One frame's eventually_enters outcome for one invariant
/// (owned-data phase-split doctrine).
struct EeOutcome {
    /// (StagKey, inside?, distance, translation) for every
    /// checkable SELECTED entity this frame — the read phase's
    /// whole evidence. Distance is the region-distance: how far
    /// the translation is from the region, 0.0 when inside (the
    /// inclusive-boundary doctrine).
    selected: Vec<(crate::episode::StagKey, bool, f32, [f32; 3])>,
    /// StagKeys among `selected` that matched the order_selector
    /// this frame (empty when none/no clause — the no-order form
    /// has no per-entity obligations).
    order_matched_now: Vec<crate::episode::StagKey>,
    /// True when this frame is inside the declared window
    /// (after_s <= t < before_s, frame-clock seconds). Frames
    /// outside the window are NOT judged: entries before/after
    /// the window never satisfy (the fly-over class), and no
    /// obligation accrues outside it either.
    in_window: bool,
    /// First config error this frame, if any.
    config_error: Option<String>,
    /// The target selector resolved AND ≥1 checkable entity
    /// exists this frame (window-independent: the vacuity audit
    /// asks about the RUN, not the window).
    checkable: bool,
    /// How many checkable selected entities the enumeration
    /// walked this frame (the workload figure).
    checkable_count: usize,
}

/// Driver-loop recorder for `eventually_enters` invariants: the
/// at-least-once region-membership oracle. Selects every entity
/// carrying the named registered component (same resolution and
/// NaN/missing-Transform filters as `forbidden_region` — the
/// unification doctrine: adopt the existing walker's selector
/// semantics verbatim, do not grow the debt). For each frame the
/// recorder judges whether the frame is INSIDE the declared
/// after_s/before_s window (frame-clock seconds; effective
/// bounds from [`EventuallyEntersBookkeeping::windows`]); inside
/// the window, every checkable selected entity folds a
/// per-entity record (nearest approach, last position), an
/// inside observation marks the record entered (first entry
/// keeps its frame and position — the satisfied-side evidence),
/// and an order_selector match marks the key OBLIGATED — the
/// per-entity obligation form: an entity entering without ever
/// matching the order selector must not discharge another
/// entity's obligation.
///
/// No finding fires from the per-frame path: at-least-once is a
/// RUN-END judgment (the miss is "never entered over the whole
/// window" — only the run's end can prove a negative). The
/// vacuity story folds per frame (`matched`/`order_matched`) so
/// the post-run audit sees the whole run.
pub fn record_eventually_enters(world: &mut World, frame: u64, tps: u64, duration_s: f32) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EventuallyEnters)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    let Some(atr) = world.get_resource::<AppTypeRegistry>().cloned() else {
        world.resource_scope(|world, mut book: Mut<EventuallyEntersBookkeeping>| {
            let mut violations = world.resource_mut::<RunViolations>();
            for inv in &invariants {
                book.config_errored.insert(inv.name.clone());
                let why = &no_atr_message("eventually enters checks");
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

    let mut outcomes: Vec<(Invariant, EeOutcome)> = Vec::with_capacity(invariants.len());
    for inv in &invariants {
        outcomes.push((
            inv.clone(),
            eval_eventually_enters(world, &registry, inv, frame, tps, duration_s),
        ));
    }
    drop(registry);

    world.resource_scope(|world, mut book: Mut<EventuallyEntersBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for (inv, outcome) in outcomes {
            apply_ee_outcome(&inv, &outcome, frame, &mut book, &mut violations.0);
        }
    });
}

/// Enumerate the frame's selected/order-matched entities and the
/// window framing for one invariant (the read phase).
fn eval_eventually_enters(
    world: &World,
    registry: &TypeRegistry,
    inv: &Invariant,
    frame: u64,
    tps: u64,
    duration_s: f32,
) -> EeOutcome {
    let err = |why: String| EeOutcome {
        selected: vec![],
        order_matched_now: vec![],
        in_window: false,
        config_error: Some(why),
        checkable: false,
        checkable_count: 0,
    };
    // Validation guarantees these; the Options are defensive only.
    let Some(selector) = inv.target_selector.as_ref() else {
        return err("eventually_enters requires a with_component selector (validated)".into());
    };
    let names: Vec<String> = match selector.component_names() {
        Some(ns) => ns.to_vec(),
        None => {
            return err("eventually_enters requires a with_component selector (validated)".into())
        }
    };
    let Some(region) = inv.region else {
        return err("eventually_enters requires 'region' (validated)".into());
    };
    // Resolve the optional order_selector ONCE up front: a bad
    // name is a config error regardless of whether anyone
    // matches this frame (the exemption-resolution doctrine from
    // forbidden_region; the lint probe front-loads the same
    // resolution). A union order selector means an entity may
    // satisfy the ordering via ANY named marker (its exemption
    // marker set is the union).
    let mut order_membership: Vec<std::any::TypeId> = Vec::new();
    if let Some(order_names) = inv
        .order_selector
        .as_ref()
        .and_then(|sel| sel.component_names())
    {
        for order_name in order_names {
            let type_reg = match resolve_registration(registry, order_name, "component") {
                Ok(t) => t,
                Err(why) => return err(why),
            };
            order_membership.push(type_reg.type_id());
        }
    }
    // Resolve the target names (union-or-nothing: any unresolvable
    // name rejects the whole invariant) and collect memberships.
    let mut membership: Vec<bevy_ecs::component::ComponentId> = Vec::new();
    for name in &names {
        let type_reg = match resolve_registration(registry, name, "component") {
            Ok(t) => t,
            Err(why) => return err(why),
        };
        if let Some(component_id) = world.components().get_valid_id(type_reg.type_id()) {
            membership.push(component_id);
        }
    }
    // Effective window (authoring values with defaults applied —
    // precomputed at driver setup into the bookkeeping; the
    // manual-App fallback is the full run, the same default the
    // driver precomputes AND the judge falls back to, so all
    // three sites agree).
    let (after_s, before_s) = world
        .get_resource::<EventuallyEntersBookkeeping>()
        .and_then(|b| b.windows.get(&inv.name).copied())
        .unwrap_or((0.0, duration_s));
    let t = frame_clock(frame, tps).unwrap_or(0.0);
    let in_window = t >= after_s as f64 && t < before_s as f64;
    // Collect (entity, translation) for every entity carrying ANY
    // named marker AND a Transform — the forbidden_region doctrine
    // ("carries the marker but no Transform: not checkable").
    // Dual-marker entities are ONE node (a set union).
    let mut nodes: Vec<(Entity, [f32; 3])> = Vec::new();
    let mut seen: std::collections::HashSet<bevy_ecs::entity::Entity> =
        std::collections::HashSet::new();
    for component_id in &membership {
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
    // Registered but never instantiated: nothing to select —
    // vacuity is the audit's call; nothing folds this frame.
    if nodes.is_empty() {
        return EeOutcome {
            selected: vec![],
            order_matched_now: vec![],
            in_window,
            config_error: None,
            checkable: false,
            checkable_count: 0,
        };
    }
    let checkable_count = nodes.len();
    let mut selected: Vec<(crate::episode::StagKey, bool, f32, [f32; 3])> =
        Vec::with_capacity(nodes.len());
    let mut order_matched_now: Vec<crate::episode::StagKey> = Vec::new();
    for (entity, pos) in nodes {
        // Entity is Copy; index/generation come from it directly.
        let key =
            crate::episode::StagKey::new(entity.index().index(), entity.generation().to_bits());
        // NaN translations never enter (NaN comparisons are
        // false) — the finite_transforms oracle owns NaN
        // findings; never double-reported. Distance stays
        // infinite so a NaN frame contributes no nearest sample.
        let inside = region.contains(pos);
        let distance = if pos.iter().any(|c| !c.is_finite()) {
            f32::INFINITY
        } else if inside {
            0.0
        } else {
            // How far outside: the minimum extra travel along one
            // axis to reach the box — 0.0 at the face (the
            // inclusive-boundary doctrine mirrors forbidden's
            // penetration depth).
            let dx = (pos[0] - region.center[0]).abs() - region.half_extents[0];
            let dy = (pos[1] - region.center[1]).abs() - region.half_extents[1];
            let dz = (pos[2] - region.center[2]).abs() - region.half_extents[2];
            dx.max(dy).max(dz).max(0.0)
        };
        if !order_membership.is_empty() {
            if let Ok(entity_ref) = world.get_entity(entity) {
                let obligated = order_membership
                    .iter()
                    .any(|tid| entity_ref.contains_type_id(*tid));
                if obligated {
                    order_matched_now.push(key);
                }
            }
        }
        selected.push((key, inside, distance, pos));
    }
    EeOutcome {
        selected,
        order_matched_now,
        in_window,
        config_error: None,
        checkable: true,
        checkable_count,
    }
}

/// Write-phase fold of one frame's eventually_enters outcome:
/// config errors report-and-suppress (the forbidden_region
/// doctrine); checkable frames stamp `matched` (window-
/// independent: the vacuity audit asks about the RUN); in-window
/// frames fold the per-entity records (nearest approach, last
/// position, first entry) and the obligation set, and tally the
/// held workload. No judgment here — the run-end miss judgment
/// lives in [`judge_eventually_enters`].
fn apply_ee_outcome(
    inv: &Invariant,
    outcome: &EeOutcome,
    frame: u64,
    book: &mut EventuallyEntersBookkeeping,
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
    if outcome.checkable {
        book.matched.insert(inv.name.clone());
    }
    // Obligation bookkeeping is window-independent: an entity
    // matching the order selector OUTSIDE the window still
    // proves the selector matched (the audit's question), though
    // the obligation itself only accrues in-window.
    if !outcome.order_matched_now.is_empty() {
        book.order_matched.insert(inv.name.clone());
    }
    if !outcome.in_window {
        return;
    }
    if outcome.checkable {
        // Held-trace workload fold: judged frames and per-frame
        // selected-entity count (the forbidden_region recorder's
        // entity-count doctrine).
        *book.frames_judged.entry(inv.name.clone()).or_insert(0) += 1;
        *book.entity_judgments.entry(inv.name.clone()).or_insert(0) +=
            outcome.checkable_count as u64;
    }
    let records = book.records.entry(inv.name.clone()).or_default();
    for (key, inside, distance, pos) in &outcome.selected {
        let rec = records.entry(*key).or_default();
        if rec.first_frame.is_none() {
            rec.first_frame = Some(frame);
        }
        rec.last_pos = *pos;
        rec.last_frame = frame;
        // Nearest approach: strictly smaller replaces, ties keep
        // the earlier frame (the extrema doctrine). Infinite
        // (NaN) distances never fold.
        if distance.is_finite() {
            // Strictly smaller replaces; ties keep the earlier
            // frame (the extrema doctrine).
            let improves = match rec.nearest {
                Some((best, _)) => distance.partial_cmp(&best) == Some(std::cmp::Ordering::Less),
                None => true,
            };
            if improves {
                rec.nearest = Some((*distance, frame));
            }
        }
        if *inside && !rec.entered {
            rec.entered = true;
            rec.entry_frame = frame;
            rec.entry_pos = *pos;
        }
        if *inside {
            rec.last_inside_frame = Some(frame);
        }
    }
    if !outcome.order_matched_now.is_empty() {
        book.obligated_keys
            .entry(inv.name.clone())
            .or_default()
            .extend(outcome.order_matched_now.iter().copied());
    }
}

/// One candidate miss-evidence row (internal shape): the entity
/// key with its triage figures, worst- (nearest-) first.
struct EeMissRow {
    key: crate::episode::StagKey,
    nearest: Option<f32>,
    nearest_frame: Option<u64>,
    last_pos: Option<[f32; 3]>,
    last_frame: u64,
}

/// Run-end miss judgment for `eventually_enters` invariants: the
/// fold is closed, the window is over — now the at-least-once
/// question has a final answer. For each invariant:
///
/// - order-scoped form: every OBLIGATED key that never entered is
///   a miss; zero never-entering obligated keys is a pass (the
///   satisfied side's evidence rides the held record).
/// - no-order form: at least one selected entity must have
///   entered inside the window; zero entering keys is a miss
///   whose roster names the nearest-approaching entity.
///
/// The miss fires under the gating name `eventually_enters`, or
/// the advisory name `eventually_enters_advisory` when the
/// invariant declared `warn_only: true` — same evidence, the
/// author's recorded choice. The effective window is echoed in
/// every miss detail (defaults included): a miss judgment is
/// meaningless without the window it judged.
pub fn judge_eventually_enters(world: &mut World, duration_s: f32) {
    let invariants: Vec<Invariant> = world
        .get_resource::<ScenarioInvariants>()
        .map(|invariants| {
            invariants
                .0
                .iter()
                .filter(|i| i.rule == InvariantRule::EventuallyEnters)
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if invariants.is_empty() {
        return;
    }
    world.resource_scope(|world, book: Mut<EventuallyEntersBookkeeping>| {
        let mut violations = world.resource_mut::<RunViolations>();
        for inv in &invariants {
            if book.config_errored.contains(&inv.name) {
                continue; // The oracle_error already failed the run.
            }
            let (after_s, before_s) = book
                .windows
                .get(&inv.name)
                .copied()
                .unwrap_or((0.0, duration_s));
            let Some(records) = book.records.get(&inv.name) else {
                // Nothing folded (vacuous or crashed run) — the
                // audit owns the story; no miss fires on air.
                continue;
            };
            if inv.order_selector.is_some() {
                let obligated = book
                    .obligated_keys
                    .get(&inv.name)
                    .cloned()
                    .unwrap_or_default();
                // Never-entering obligated entities, nearest-first
                // (closest to having satisfied: the triage order).
                let misses: Vec<EeMissRow> = obligated
                    .iter()
                    .filter_map(|key| {
                        let rec = records.get(key)?;
                        (!rec.entered).then(|| EeMissRow {
                            key: *key,
                            nearest: rec.nearest.map(|n| n.0),
                            nearest_frame: rec.nearest.map(|n| n.1),
                            last_pos: ee_finite_pos(rec.last_pos),
                            last_frame: rec.last_frame,
                        })
                    })
                    .collect();
                if misses.is_empty() {
                    continue; // Every obligation discharged — a pass.
                }
                // The canonical nearest-first triage (sample-less
                // records sort last; ties break on the entity key
                // so the wire order is process-independent)
                // happens inside report_ee_miss, so the detail and
                // the roster `_meta` always agree.
                report_ee_miss(
                    inv,
                    (after_s, before_s),
                    Some(obligated.len() as u64),
                    misses,
                    &mut violations.0,
                );
            } else {
                let entered_any = records.values().any(|r| r.entered);
                if entered_any {
                    continue; // Drift-in legitimately satisfies.
                }
                // The triage witness for the collective miss: a
                // SINGLE row — the nearest observed selected
                // entity, preferring a MEASURED approach. A
                // sample-less record (all NaN in the window) is
                // still a witness to the miss (something was
                // judged and never entered), just an
                // approach-less one: it must not silence the
                // miss. report_ee_miss's canonical triage picks
                // the nearest (measured rows first).
                let mut witnesses: Vec<EeMissRow> = records
                    .iter()
                    .map(|(key, rec)| EeMissRow {
                        key: *key,
                        nearest: rec.nearest.map(|(d, _)| d),
                        nearest_frame: rec.nearest.map(|(_, f)| f),
                        last_pos: ee_finite_pos(rec.last_pos),
                        last_frame: rec.last_frame,
                    })
                    .collect();
                // One-place triage: pick the single worst witness
                // here (the no-order wire keeps its single-row
                // shape), then report_ee_miss re-ranks the
                // one-element roster with the SAME comparator —
                // idempotent by construction.
                witnesses.sort_by(ee_triage_cmp);
                if let Some(w) = witnesses.into_iter().next() {
                    report_ee_miss(inv, (after_s, before_s), None, vec![w], &mut violations.0);
                }
                // No records at all: nothing ever folded (the
                // vacuity audit owns that story — no miss on top
                // of air).
            }
        }
    });
}

/// The canonical triage rank for miss rows: nearest approach
/// first (sample-less last — an approach that never happened is
/// farther than any finite distance), ties broken on the entity
/// key so the order is total and process-independent. One
/// definition, used by every sort that orders miss evidence.
fn ee_triage_rank(row: &EeMissRow) -> (f32, u32, u32) {
    (
        row.nearest.unwrap_or(f32::INFINITY),
        row.key.index,
        row.key.generation,
    )
}

fn ee_triage_cmp(a: &EeMissRow, b: &EeMissRow) -> std::cmp::Ordering {
    ee_triage_rank(a)
        .partial_cmp(&ee_triage_rank(b))
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// A position observed at an in-window frame, or `None` when it
/// was non-finite — the wire never carries NaN/Inf floats (JSON
/// renders them `null` and strict consumers reject the report),
/// and `finite_transforms` owns the corruption finding.
fn ee_finite_pos(pos: [f32; 3]) -> Option<[f32; 3]> {
    pos.iter().all(|c| c.is_finite()).then_some(pos)
}

/// Emit one eventually_enters miss finding (gating or advisory
/// per `warn_only`) with the roster evidence and the effective
/// window echoed in the detail. `obligated_entities` is carried
/// only by the order-scoped form.
fn report_ee_miss(
    inv: &Invariant,
    (after_s, before_s): (f32, f32),
    obligated_entities: Option<u64>,
    roster: Vec<EeMissRow>,
    violations: &mut crate::state::Violations,
) {
    let rule = if inv.warn_only.unwrap_or(false) {
        crate::rules::Rule::EventuallyEntersAdvisory
    } else {
        crate::rules::Rule::EventuallyEnters
    };
    let obligation = match obligated_entities {
        Some(n) => format!(
            "{misses} of {n} obligated {} (order_selector) never entered",
            if n == 1 { "entity" } else { "entities" },
            misses = roster.len()
        ),
        None => "no selected entity ever entered".to_string(),
    };
    // Canonical nearest-first triage (ee_triage_cmp — one
    // definition, shared with the no-order witness pick): the
    // closest-to-having-satisfied leads, sample-less records
    // sort last (every in-window observation was NaN —
    // `finite_transforms` owns that finding), and the order is
    // total and process-independent — HashMap iteration order
    // never leaks into the wire.
    let mut roster = roster;
    roster.sort_by(ee_triage_cmp);
    let Some(worst) = roster.first() else {
        return;
    };
    // The triage sentence: a measured approach cites distance
    // and frame; a sample-less record (all NaN in the window)
    // says so plainly rather than printing a phantom distance —
    // the wire stays finite and honest (the detail text still
    // names the raw last observation for the human reader).
    let seen_at = format!(
        "entity #{} last seen at frame {} at {:?}",
        worst.key.index, worst.last_frame, worst.last_pos
    );
    let approach_sentence = match (worst.nearest, worst.nearest_frame) {
        (Some(d), Some(f)) => format!("worst nearest-approach was {d:.3} at frame {f} ({seen_at})"),
        (None, _) => format!(
            "no finite approach to cite — every observed in-window translation of \
             entity #{} was NaN, finite_transforms owns that finding ({seen_at})",
            worst.key.index
        ),
        (Some(d), None) => format!("worst nearest-approach was {d:.3} ({seen_at})"),
    };
    violations.report(
        rule,
        &inv.name,
        format!(
            "invariant '{}' MISSED over the window {after_s:.3}s–{before_s:.3}s: {obligation} \
             the declared region; {approach_sentence}. At-least-once entry is a positive proof \
             an intended traversal happened; a miss here means the run ended without it",
            inv.name,
        ),
        worst.last_frame,
    );
    // Attach the miss evidence (`_meta`) to the just-reported
    // entry — first-write-wins, the pairwise doctrine.
    if let Some(entry) = violations
        .entries
        .get_mut(&(rule.name().to_string(), inv.name.clone()))
    {
        if entry.meta.is_none() {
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
                eventually_enters_miss: Some(ee_miss_meta_of(
                    (after_s, before_s),
                    obligated_entities,
                    &roster,
                )),
                action_effect_miss: None,
                unpromoted_rule: None,
            });
        }
    }
}

/// The `_meta` evidence block for one eventually_enters miss:
/// the effective window, the obligated count (order-scoped
/// only), and the capped roster (nearest-first) with truncation
/// disclosed.
fn ee_miss_meta_of(
    (after_s, before_s): (f32, f32),
    obligated_entities: Option<u64>,
    roster: &[EeMissRow],
) -> crate::discovery::surface::EventuallyEntersMissMeta {
    let cap = crate::episode::DEFAULT_ROSTER_CAP;
    crate::discovery::surface::EventuallyEntersMissMeta {
        after_s,
        before_s,
        obligated_entities,
        roster: roster
            .iter()
            .take(cap)
            .map(
                |r| crate::discovery::surface::EventuallyEntersMissRosterEntry {
                    entity: r.key.index,
                    nearest_distance: r.nearest,
                    nearest_frame: r.nearest_frame,
                    last_position: r.last_pos,
                    last_frame: r.last_frame,
                },
            )
            .collect(),
        roster_truncated: roster.len() > cap,
    }
}

/// Post-run audit for `eventually_enters` invariants: the
/// loud-failure doctrine, inherited from the rule family's
/// founding stance that a rule which proves nothing must say so.
/// Three vacuity questions per invariant:
///
/// 1. Zero-match TARGET selector — the rule never had a
///    checkable selected entity over the whole run. An obligation
///    about nothing proves nothing: `vacuous_invariant`.
/// 2. A declared window that never opened — the target selector
///    matched, but no in-window frame ever held a checkable
///    entity (nothing was judged inside the window). A window
///    that never judged proves nothing: `vacuous_invariant`.
/// 3. A declared order_selector that never matched — an order
///    clause about nothing obligates nothing, and a miss under it
///    would read as a guarded pass (the exact false-confidence
///    class the rule exists to kill): `vacuous_invariant`.
///
/// Config-errored invariants are suppressed (their `oracle_error`
/// already told the story). GATING either way — the advisory
/// downgrade applies to the MISS finding, never to vacuity.
pub fn audit_eventually_enters(
    invariants: &[Invariant],
    book: &EventuallyEntersBookkeeping,
    last_frame: u64,
) -> Vec<crate::state::ViolationEntry> {
    let mut entries = Vec::new();
    for inv in invariants
        .iter()
        .filter(|i| i.rule == InvariantRule::EventuallyEnters)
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
                    "invariant '{}' never had a checkable selected entity over the \
                     whole run; an entry obligation about nothing proves nothing",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' never had a checkable selected entity",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
            continue;
        }
        // A declared window that never opened: the target selector
        // matched, but no in-window frame ever had anything to
        // judge (frames_judged == 0) — the rule read green on a
        // window that never happened. The judged-nothing corner
        // must fail LOUD, not pass silently: same finding, same
        // posture (the advisory downgrade never applies to
        // vacuity).
        if book.frames_judged.get(&inv.name).is_none_or(|&f| f == 0) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' never judged an in-window frame over the whole \
                     run (target selector matched, but the declared window held no \
                     checkable entity); a window that never opened proves nothing",
                    inv.name
                ),
                last_detail: format!("invariant '{}' never judged an in-window frame", inv.name),
                meta: None,
                issue: None,
            });
            continue;
        }
        if inv.order_selector.is_some() && !book.order_matched.contains(&inv.name) {
            entries.push(crate::state::ViolationEntry {
                rule: crate::rules::Rule::VacuousInvariant.into(),
                target: inv.name.clone(),
                first_frame: 0,
                last_frame,
                count: 1,
                detail: format!(
                    "invariant '{}' declared an order_selector that never matched \
                     a single entity over the whole run; an order clause about \
                     nothing obligates nothing — a miss under it would read as a \
                     guarded pass",
                    inv.name
                ),
                last_detail: format!(
                    "invariant '{}' order_selector never matched an entity",
                    inv.name
                ),
                meta: None,
                issue: None,
            });
        }
    }
    entries
}
