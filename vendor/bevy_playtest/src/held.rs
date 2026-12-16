//! Held-invariant evidence: the per-invariant pass-side companion to
//! the violation list (the "passing-invariant trace").
//!
//! A passing run previously carried ZERO per-invariant evidence: a
//! deadline met at frame 299 of 300 was indistinguishable from one met
//! at frame 3, and a comfortable `ge 0` margin showed nowhere. The
//! violation list only speaks when something broke. This module adds
//! the missing half: one compact object per PASSING invariant in a
//! new `held_invariants` report section, default-on, constant-size.
//!
//! ## Why a separate resource
//!
//! The accumulators live in their own [`HeldBookkeeping`] ECS
//! resource, deliberately SEPARATE from
//! [`crate::invariant_eval::WatchedResources`]/[`crate::invariant_eval::WatchedInvariants`]:
//! the existing watched state encodes verdict logic (episode firing,
//! budget resets, earliest-held doctrine), while this module owns
//! only additive, per-invariant descriptive statistics. Keeping them
//! in a self-contained resource means the two concerns can later be
//! merged or reconciled without disturbing either's invariants.
//!
//! ## Semantics (chosen and documented)
//!
//! - `frames_matched`: RESOLVED frames — the count of frames on which
//!   the resource resolved and the leaf was read (existence
//!   evidence, exactly the documented meaning). For eventually-mode
//!   checks this counts RESOLUTIONS, not predicate-held frames, so a
//!   late-arriving resource shows `frames_matched < frame_count`
//!   honestly. (Amendment note: the semantics is deliberately
//!   "resolved", never conflated with "held".)
//! - `observed_min`/`observed_max`: extrema of the sampled leaf
//!   across matched frames — the "how close did it get" number for
//!   always-mode predicates. For `component_check` the extrema span
//!   every (frame × entity) sample — the selector population's
//!   numeric arc (min/max across frames AND entities), folded on
//!   every judged frame regardless of hold-state, so a passing
//!   eventually_s run can disclose a pre-crossing dip below the
//!   threshold (the resolved-never-conflated-with-held doctrine;
//!   the same honesty the pairwise `closest_approach` field
//!   practices).
//! - `worst_frame`: the frame of the extremum CLOSEST TO VIOLATING
//!   (the margin frame). For `lt`/`le` that is the max sample; for
//!   `gt`/`ge` the min sample; earliest frame wins ties. Omitted for
//!   `equals`/`ne`, where "closest to violating" is not totally
//!   ordered (both sides of the threshold violate in different
//!   ways) — the extrema already carry the distance information.
//!   Applies to `resource_check` AND `component_check` (same
//!   direction rule over that tier's cross-entity extrema).
//! - `driver_advanced`: run-total driver-leaf advance — the sum of
//!   POSITIVE driver deltas across fully-observed frames. Distinct
//!   from the per-episode `driver_elapsed` budget, which resets
//!   every episode: the run-total answers "how much time did the
//!   clock actually spend moving this run". A parallel run-total
//!   accumulator may appear in a future window-semantics rework
//!   inside the watched state; integration will reconcile the two,
//!   which is exactly why this lives in its own module.
//! - `met_at_frame`/`deadline_frame`: eventually-mode only, mirroring
//!   the audited deadline formula `(eventually_s * tps).ceil()`.
//! - `episodes_observed`/`worst_episode_span`: episode-fold rules
//!   only (see [`EpisodeHeldStats`]) — a passing run's episodes are
//!   precisely the sub-soak near-misses the soak judgment discarded.
//!
//! Cost: O(1) per invariant per frame (a few map lookups and float
//! compares), constant report size — one object per invariant, ~10
//! fields, no per-frame arrays. 20 invariants ≈ 3 KB (sized by test).

use bevy_ecs::prelude::*;

use crate::enums::{CheckOp, InvariantRule};
use crate::scenario::Invariant;

/// Report object: evidence that one invariant HELD — the pass-side
/// mirror of a violation entry. Serialized additively
/// (`skip_serializing_if = "Vec::is_empty"` on the section), so the
/// report's `schema_version` stays at 1: additive skipped-when-empty
/// fields never bump the schema (older readers deserialize them as
/// defaults; older writers simply omit them).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct HeldInvariant {
    /// Author's invariant name (same key violations use as target).
    pub name: String,
    /// Rule kind (`resource_check`, `stagnant_resource`, ...) — the
    /// same identifier a violation entry's `rule` field uses.
    pub rule: String,
    /// What was judged, human-readable: the reflect target path
    /// (`Resource.leaf`).
    pub target: String,
    /// Predicate in author syntax, e.g. `ge 0` (operator + threshold).
    /// Absent for rule kinds without a numeric predicate.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub predicate: Option<String>,
    /// Frames on which the resource resolved and the leaf was read
    /// (existence evidence; see module docs for the semantics).
    pub frames_matched: u64,
    /// Extrema of the sampled leaf across matched frames. For
    /// `resource_check`: the single leaf per frame. For
    /// `component_check`: min/max across every (frame × entity)
    /// sample — the selector population's numeric arc. Absent for
    /// rule kinds without a numeric observable leaf.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub observed_min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub observed_max: Option<f64>,
    /// Frame of the extremum closest to violating (earliest wins).
    /// `resource_check` and `component_check`, ordered predicates
    /// only. Omitted for `equals`/`ne` predicates (see module
    /// docs).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub worst_frame: Option<u64>,
    /// Eventually-mode only: first frame the predicate held
    /// (earliest-holding doctrine, from `first_held_frame`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub met_at_frame: Option<u64>,
    /// Eventually-mode only: `eventually_s × tps`, ceil'ed — the
    /// same formula the post-run deadline audit uses.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub deadline_frame: Option<u64>,
    /// Stagnant-mode only: stagnation episodes that fired this run
    /// (0 on a passing run — a fired stagnation episode means the
    /// run FAILED; warn-only rules — see `occupancy_cap` — fire
    /// episodes on passing runs, and their story lives in
    /// `episodes_observed` instead).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub episodes_fired: Option<u64>,
    /// Stagnant-mode only: run-total driver advance — the sum of
    /// positive driver deltas across fully-observed frames.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub driver_advanced: Option<f64>,
    /// Stagnant-mode only: the driver leaf's reflect path
    /// (`DriverResource.driver_path`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub driver: Option<String>,
    /// Eventually-mode parameter, when authored.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub eventually_s: Option<f32>,
    /// Window parameter (`stagnant_resource` and the episode rules'
    /// soak), when authored.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub window_s: Option<f32>,
    /// Component tier (component_check / nodes_in_bounds) and
    /// `derived_transform_consistency`: total entity-judgments — the
    /// sum of per-frame matched-entity counts over observed frames.
    /// A workload figure ("N entity-judgments were made"), not a
    /// census: entities surviving many frames are counted once per
    /// observed frame. Pairwise counts PAIRS in its own
    /// `pair_judgments` field, so it never carries this one.
    /// `spawn_safety` reuses the field for its own workload figure:
    /// run-total ENTRIES judged (once per entry, not per frame —
    /// the transition-frame-only doctrine).
    /// `dangling_entity_ref` reuses it as its sweep-scope witness:
    /// peak reflected component instances judged in a frame.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub entity_judgments: Option<u64>,
    /// Component-tier only: peak per-frame entity count the judge
    /// worked over — the largest scope any single frame presented.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_entities: Option<u64>,
    /// Component-tier only: frame of that peak scope, earliest
    /// frame winning ties.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_entities_frame: Option<u64>,
    /// component_check only: the smallest margin by which any judged
    /// entity's value cleared the threshold on a frame where EVERY
    /// judged entity held — the run's "how close did it get" story.
    /// Absent on runs that never had an all-held frame (those carry
    /// a violation entry, not a held record).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub nearest_margin: Option<f64>,
    /// component_check only: frame of that nearest-margin sample,
    /// earliest frame winning ties. Absent with its margin.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub nearest_margin_frame: Option<u64>,
    /// Episode-fold rules only (pairwise_separation /
    /// derived_transform_consistency): total episodes observed this
    /// run, INCLUDING sub-soak episodes the soak judgment discarded
    /// as transients — a passing run's episodes are precisely those
    /// near-misses, and counting them is the coverage story ("the
    /// rule was exercised; its worst transient got this close to
    /// soaking").
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub episodes_observed: Option<u64>,
    /// Episode-fold rules only: the WORST sub-soak episode's span
    /// (the maximum `driver_span` over every episode observed this
    /// run) and the frame it STARTED at — the "how close did it get
    /// to soaking" witness. The span is in the driver leaf's OWN
    /// unit (unsuffixed on the wire: seconds only for the
    /// frame-clock default, matching the violation detail's unit
    /// doctrine for declared drivers). A run with zero episodes
    /// carries no span. The soak judgment discards strictly-sub-
    /// window spans only (`span < window_s` fails to discard), so
    /// a held record's span is always STRICTLY below the rule's
    /// `window_s` — an at-window episode soaks, fails the run, and
    /// earns no entry.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub worst_episode_span: Option<f64>,
    /// Episode-fold rules only: the first frame of the worst-span
    /// episode (earliest episode wins ties). Absent with its span.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub worst_episode_frame: Option<u64>,
    /// pairwise_separation only: run-total pair-judgments — the sum
    /// of `n·(n−1)/2` over frames where the selector resolved and
    /// ≥2 checkable entities co-existed. The component tier's
    /// `entity_judgments` doctrine verbatim (a workload figure, not a
    /// census: pairs re-enumerated every frame are re-counted; an
    /// exact distinct-pair census would cost O(n²) memory on
    /// pathological crowds, the blowup the episode engine's roster
    /// cap exists to prevent).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub pair_judgments: Option<u64>,
    /// `pairwise_separation` only: the smallest pair distance seen
    /// over the whole run and the frame of that sample — the
    /// HEADROOM story, predicate-independent: how close the
    /// closest pair came to `min_distance`, including distances
    /// below it (transients the episode fold handled as sub-soak
    /// near-misses). Compare against the entry's predicate. A
    /// passing run can legally carry a value below
    /// `min_distance` — that is precisely the disclosed near-miss.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub closest_approach: Option<f64>,
    /// `pairwise_separation` only: the frame of the
    /// closest-approach sample, earliest frame winning ties.
    /// Absent with its distance.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub closest_approach_frame: Option<u64>,
    /// `occupancy_cap` only: the largest self-inclusive
    /// neighborhood count any entity presented over the run — the
    /// CROWD story, predicate-independent (the witness predicate
    /// is `count > cap`): how big the biggest neighborhood got,
    /// including legal counts a hair under the cap. Compare
    /// against the entry's `cap` authoring. A soaked above-cap
    /// crowd earns no held entry — warn-only, the run itself
    /// still passes — and shows in `violations[]` instead;
    /// sub-soak above-cap transients show here alongside
    /// `episodes_observed`.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_witness_count: Option<u32>,
    /// `occupancy_cap` only: the frame of the peak-witness sample,
    /// earliest frame winning ties. Absent with its count.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub peak_witness_frame: Option<u64>,
    /// `spawn_safety` only: run-total entries judged CLEAN (entered
    /// at least `min_distance` from every same-frame anchor) — the
    /// pass-side "matched newborns" count. Together with
    /// `entity_judgments` (ALL entries judged) it tells the
    /// exercised-from-vacuous story: a rule that judged N entries
    /// and cleared every one is a rule that was exercised, unlike a
    /// vacuous twin whose anchors never resolved.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub entries_clean: Option<u64>,
    /// `eventually_enters` only: the frame of the FIRST in-window
    /// region entry the run saw — the pass-side proof anchor
    /// (with its position below, the satisfied-window evidence
    /// the anti-false-confidence doctrine requires: a pass
    /// states WHAT WAS OBSERVED, never just "okay"). Absent when
    /// the rule never fired its satisfied form (a miss has a
    /// violations[] entry instead, carrying the same story as
    /// evidence).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ee_entry_frame: Option<u64>,
    /// `eventually_enters` only: the entering entity's position
    /// at the first in-window entry. Absent with its frame.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ee_entry_position: Option<[f32; 3]>,
    /// `eventually_enters` only: the first-entry episode span in
    /// FRAMES — from the first inside observation to the last —
    /// so a grazing one-frame clip (span 0) is distinguishable
    /// from a committed crossing on the wire. Absent when no
    /// entry was observed.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ee_entry_span_frames: Option<u64>,
    /// `action_effect` only: the authored frame the action's
    /// obligation window opened at — the causal anchor every
    /// held AE record is dated from.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_action_frame: Option<u64>,
    /// `action_effect` only: run-total entity-judgments over
    /// judged in-window frames (Σ sample folds over both the
    /// obligated and ambient populations) — the workload
    /// doctrine verbatim; the counterweight to a vacuous twin
    /// that never bound a scope.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_entity_judgments: Option<u64>,
    /// `action_effect` only: frames the recorder judged this
    /// invariant — frames where the window was open and ≥1
    /// population member produced a sample.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_frames_judged: Option<u64>,
    /// `action_effect` only: the size of the obligated population
    /// bound at the action frame (scoped_to's match, the
    /// once-bound snapshot).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_obligated_count: Option<u64>,
    /// `action_effect` only: the size of the ambient reference
    /// population bound at the action frame (net of the
    /// obligated members). Zero when no subtraction is declared.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_ambient_count: Option<u64>,
    /// `action_effect` only: the satisfied obligation's frame —
    /// the frame the run PROVED the action took effect (the
    /// miss counterpart: a miss carries a violations[] roster
    /// entry instead). The EARLIEST satisfying frame across the
    /// obligated population (N-of-N discharges when every
    /// obligation discharged; the earliest discharger is the
    /// anchor, the latest is the roster's tail and rides
    /// violations[] on a miss, never here).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_satisfied_at_frame: Option<u64>,
    /// `action_effect` only: the best drift-corrected directed
    /// delta any obligated entity achieved in-window and the
    /// frame of that sample — the pass-side headroom story (a
    /// satisfied obligation's margin), strictly larger
    /// replacing, ties keeping the earlier frame (the extrema
    /// doctrine). The BEST ACROSS the population (the roster's
    /// worst-first twin).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_best_delta: Option<f64>,
    /// `action_effect` only: the frame of the best-delta sample,
    /// earliest frame winning ties. Absent with its delta.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ae_best_delta_frame: Option<u64>,
}

/// An observed leaf extremum: the value and the FIRST frame it was
/// seen at.
type Extremum = (f64, u64);

/// Per-invariant episode-tier held statistics for the
/// episode-fold rules (`pairwise_separation`,
/// `derived_transform_consistency`). Lives in the RULE'S OWN
/// bookkeeping (`PairwiseBookkeeping` / `ConsistencyBookkeeping`),
/// not here: the fold sites (per-frame `apply_*_outcome` and the
/// run-end drains) already own those books, so routing through
/// [`HeldBookkeeping`] would nest resource scopes without buying
/// anything — and those books survive to the collector as driver
/// locals anyway.
///
/// The pass-side story for an episode rule is the near-miss trace:
/// every episode a passing run saw was sub-soak (a soaked episode
/// fails the run), so the record names how many transient episodes
/// occurred and how close the worst one got to outlasting the
/// window. Plus the workload figures (frames judged, pairs or
/// entities checked). All folds are O(1) per invariant per frame;
/// the record stays constant-size (no rosters, no key sets).
#[derive(Clone, Debug, Default)]
pub struct EpisodeHeldStats {
    /// Frames the recorder actually judged this invariant — frames
    /// where the rule had something to judge (pairwise: the
    /// selector resolved and ≥2 checkable entities co-existed; DTC:
    /// a post-grace frame where ≥1 checkable parented entity was
    /// observed). Mirrors the flat tiers' `frames_matched`/"judged
    /// something" semantics.
    pub frames_judged: u64,
    /// Total episodes observed this run, sub-soak and soaked
    /// alike (a held record only exists when every one proved
    /// sub-soak).
    pub episodes_observed: u64,
    /// The worst (largest) `driver_span` over observed episodes
    /// and the frame that episode STARTED at; the earlier episode
    /// wins ties (the extrema doctrine). No episodes ⇒ `None`.
    pub worst_span: Option<(f64, u64)>,
    /// Run-total pair-judgments (pairwise only):
    /// Σ n·(n−1)/2 over judged frames — the `entity_judgments`
    /// workload doctrine (a workload figure, not a census: pairs
    /// re-enumerated each frame are re-counted).
    pub pair_judgments: u64,
    /// Run-total entity-judgments (DTC only): Σ checkable parented
    /// entities over judged frames — the component tier's
    /// `entity_judgments` doctrine verbatim.
    pub entity_judgments: u64,
    /// Pairwise only: the smallest pair distance seen over every
    /// judged frame, and the frame of that sample — the run's
    /// true "how close did it get" story (headroom), independent
    /// of episode formation: a distance below `min_distance` here
    /// names a sub-soak transient the soak judgment discarded.
    /// Strictly smaller replaces; ties keep the earlier frame
    /// (the extrema doctrine). Finite distances only.
    pub closest_approach: Option<(f64, u64)>,
    /// Occupancy only: the largest self-inclusive neighborhood
    /// count any single entity presented over judged frames, and
    /// the frame of that sample — the crowd-vs-cap story,
    /// predicate-independent (the witness predicate is
    /// `count > cap`, but a passing run can legally carry a
    /// value ABOVE it: sub-soak above-cap transients ride the
    /// episode fold instead of gating). Strictly larger
    /// replaces; ties keep the earlier frame (the extrema
    /// doctrine).
    pub peak_witness_count: Option<(u32, u64)>,
}

impl EpisodeHeldStats {
    /// Fold one judged frame. Pairwise passes `pair_count =
    /// Some(n·(n−1)/2)` for n checkable entities; DTC passes
    /// `entity_count = Some(k)` for k checkable parented entities.
    /// The other rule's slot stays `None` so a misuse cannot fake
    /// evidence for a field that never ships for that rule.
    pub fn observe_frame(&mut self, pair_count: Option<u64>, entity_count: Option<u64>) {
        self.frames_judged += 1;
        if let Some(pairs) = pair_count {
            self.pair_judgments += pairs;
        }
        if let Some(entities) = entity_count {
            self.entity_judgments += entities;
        }
    }

    /// Fold one judged frame's pairwise extremum: the smallest
    /// pair distance seen this frame. Pairwise only — a misuse for
    /// another rule cannot fake headroom evidence (the field never
    /// ships for it). Finite distances only (NaN is the
    /// finite_transforms oracle's finding, never folded here).
    /// Strictly smaller replaces; ties keep the earlier frame
    /// (the extrema doctrine).
    pub fn observe_closest_approach(&mut self, distance: f64, frame: u64) {
        if !distance.is_finite() {
            return;
        }
        match self.closest_approach {
            Some((best, _)) if distance >= best => {}
            _ => self.closest_approach = Some((distance, frame)),
        }
    }

    /// Fold one judged frame's occupancy extremum: the largest
    /// self-inclusive neighborhood count presented this frame.
    /// Occupancy only — a misuse cannot fake crowd evidence.
    /// Strictly larger replaces; ties keep the earlier frame
    /// (the extrema doctrine).
    pub fn observe_peak_witness(&mut self, count: u32, frame: u64) {
        match self.peak_witness_count {
            Some((best, _)) if count <= best => {}
            _ => self.peak_witness_count = Some((count, frame)),
        }
    }

    /// Fold one closed episode, BEFORE the soak judgment discards
    /// it as transient — counting the discards is the held trace's
    /// whole point (they are the run's near-misses). Fields only,
    /// not the `ClosedEpisode` itself: the key types differ per
    /// rule and this accumulator is deliberately key-agnostic.
    /// Strictly larger spans replace; ties keep the earlier
    /// episode's frame (the extrema doctrine).
    pub fn observe_episode_span(&mut self, driver_span: f64, start_frame: u64) {
        self.episodes_observed += 1;
        match self.worst_span {
            Some((best, _)) if driver_span <= best => {}
            _ => self.worst_span = Some((driver_span, start_frame)),
        }
    }
}

/// Per-invariant accumulators feeding the `held_invariants` report
/// section. One entry per invariant NAME (scenario validation
/// guarantees uniqueness).
///
/// Kept deliberately flat — this resource owns only descriptive
/// statistics, no verdict logic (that stays in the watched state).
///
/// The component-tier maps hold the "naming what was judged"
/// evidence for `component_check` / `nodes_in_bounds`: entity and
/// frame counts plus a nearest-margin witness, mirroring the
/// resource tier's extrema doctrine (a passing run's "how close did
/// it get" story). Values fold in only for FULLY observed frames —
/// frames where the selector resolved and matched at least one
/// entity — matching the `frames_matched` semantics of the
/// resource tier (existence evidence).
#[derive(Resource, Default)]
pub struct HeldBookkeeping {
    /// Invariant name → count of frames the resource resolved and
    /// the leaf was read.
    pub frames_matched: std::collections::HashMap<String, u64>,
    /// Invariant name → leaf extrema with the frame each extremum
    /// was FIRST seen at: ((min, min_frame), (max, max_frame)).
    pub extrema: std::collections::HashMap<String, (Extremum, Extremum)>,
    /// Invariant name → run-total positive driver advance.
    pub driver_advanced: std::collections::HashMap<String, f64>,
    /// component_check/nodes_in_bounds: invariant name → total
    /// entity-matches summed over observed frames. A per-frame
    /// entity count double-counts spawned/despawned entities across
    /// frames; the run-total is the judge's workload figure ("N
    /// entity-judgments were made").
    pub entity_judgments: std::collections::HashMap<String, u64>,
    /// component_check/nodes_in_bounds: invariant name → peak
    /// per-frame entity count and the frame it was FIRST seen at:
    /// (count, frame).
    pub peak_entities: std::collections::HashMap<String, (u64, u64)>,
    /// component_check/nodes_in_bounds: invariant name → total
    /// frames with ≥1 entity matched (selector resolved AND judged
    /// something).
    pub frames_judged: std::collections::HashMap<String, u64>,
    /// component_check only: invariant name → nearest-margin sample
    /// so far and the frame FIRST seen at: (margin, frame). Lower
    /// margin = closer to violating; strictly better samples
    /// replace, ties keep the earliest frame (the resource tier's
    /// extrema doctrine).
    pub nearest_margin: std::collections::HashMap<String, (f64, u64)>,
}

/// The rule families' bookkeeping, taken out of the world once the
/// run-end audits are done; [`HeldBooks::sources`] lends it to
/// [`HeldBookkeeping::collect`].
#[derive(Default)]
pub(crate) struct HeldBooks {
    pub watched: crate::invariant_eval::WatchedResources,
    pub watched_inv: crate::invariant_eval::WatchedInvariants,
    pw_book: crate::invariant_eval::PairwiseBookkeeping,
    sc_book: crate::invariant_eval::StructureClearanceBookkeeping,
    dtc_book: crate::invariant_eval::ConsistencyBookkeeping,
    fr_book: crate::invariant_eval::ForbiddenRegionBookkeeping,
    ec_book: crate::invariant_eval::EntityContainmentBookkeeping,
    tk_book: crate::invariant_eval::TracksBookkeeping,
    t4_book: crate::invariant_eval::TemporalBookkeeping,
    ss_book: crate::invariant_eval::SpawnSafetyBookkeeping,
    stag_book: crate::invariant_eval::StagnationBookkeeping,
    occ_book: crate::invariant_eval::OccupancyBookkeeping,
    ee_book: crate::invariant_eval::EventuallyEntersBookkeeping,
    ae_book: crate::invariant_eval::ActionEffectBookkeeping,
}

impl HeldBooks {
    /// Remove every family's bookkeeping from `world` (a missing one
    /// is empty).
    pub(crate) fn take(world: &mut bevy_ecs::world::World) -> Self {
        fn take<B: bevy_ecs::resource::Resource + Default>(
            world: &mut bevy_ecs::world::World,
        ) -> B {
            world.remove_resource::<B>().unwrap_or_default()
        }
        Self {
            watched_inv: take(world),
            watched: take(world),
            pw_book: take(world),
            sc_book: take(world),
            dtc_book: take(world),
            fr_book: take(world),
            ec_book: take(world),
            tk_book: take(world),
            t4_book: take(world),
            ss_book: take(world),
            stag_book: take(world),
            occ_book: take(world),
            ee_book: take(world),
            ae_book: take(world),
        }
    }

    /// Lend the bookkeeping, plus the dangling-reference sweep (which
    /// lives outside the world), to the collector.
    pub(crate) fn sources<'a>(
        &'a self,
        dr_sweep: Option<&'a crate::invariant_eval::DanglingRefSweep>,
    ) -> HeldSources<'a> {
        HeldSources {
            watched: &self.watched,
            watched_inv: &self.watched_inv,
            pw_book: &self.pw_book,
            sc_book: &self.sc_book,
            dtc_book: &self.dtc_book,
            fr_book: &self.fr_book,
            ec_book: &self.ec_book,
            tk_book: &self.tk_book,
            ss_book: &self.ss_book,
            stag_book: &self.stag_book,
            occ_book: &self.occ_book,
            ee_book: &self.ee_book,
            ae_book: &self.ae_book,
            t4_book: &self.t4_book,
            dr_sweep,
        }
    }
}

/// The tier bookkeepings `collect` cross-references, bundled so the
/// collector's signature stays inside clippy's argument budget.
pub struct HeldSources<'a> {
    /// Resource-tier bookkeeping (`WatchedResources`).
    pub watched: &'a crate::invariant_eval::WatchedResources,
    /// Component-tier bookkeeping (`WatchedInvariants`).
    pub watched_inv: &'a crate::invariant_eval::WatchedInvariants,
    /// Pairwise episode-fold bookkeeping.
    pub pw_book: &'a crate::invariant_eval::PairwiseBookkeeping,
    /// Structure-clearance episode-fold bookkeeping.
    /// Structure-clearance episode-fold bookkeeping.
    pub sc_book: &'a crate::invariant_eval::StructureClearanceBookkeeping,
    /// Consistency episode-fold bookkeeping.
    pub dtc_book: &'a crate::invariant_eval::ConsistencyBookkeeping,
    /// Forbidden-region episode-fold bookkeeping.
    pub fr_book: &'a crate::invariant_eval::ForbiddenRegionBookkeeping,
    /// Entity-containment episode-fold bookkeeping.
    pub ec_book: &'a crate::invariant_eval::EntityContainmentBookkeeping,
    /// Tracks episode-fold bookkeeping (differential leaf
    /// agreement; the containment doctrine keyed by follower).
    pub tk_book: &'a crate::invariant_eval::TracksBookkeeping,
    /// Spawn-safety bookkeeping.
    pub ss_book: &'a crate::invariant_eval::SpawnSafetyBookkeeping,
    /// Stagnation episode-fold bookkeeping.
    pub stag_book: &'a crate::invariant_eval::StagnationBookkeeping,
    /// Occupancy episode-fold bookkeeping.
    pub occ_book: &'a crate::invariant_eval::OccupancyBookkeeping,
    /// Eventually-enters bookkeeping (flat fold: per-entity
    /// records, judged-frame and workload tallies).
    pub ee_book: &'a crate::invariant_eval::EventuallyEntersBookkeeping,
    /// Action-effect bookkeeping (flat fold: once-bound scopes,
    /// per-entity bases + best/satisfaction records, workload
    /// tallies).
    pub ae_book: &'a crate::invariant_eval::ActionEffectBookkeeping,
    /// The four L4 temporal operators' bookkeeping (episode-fold:
    /// per-invariant machines, run-total soaks and workload).
    pub t4_book: &'a crate::invariant_eval::TemporalBookkeeping,
    /// Dangling-entity-ref sweep ledger (driver-loop-local; None
    /// when the run declared no such rule — the collector then
    /// emits no entry for it).
    pub dr_sweep: Option<&'a crate::invariant_eval::DanglingRefSweep>,
}

impl HeldBookkeeping {
    /// Fold one resolved frame (resource + leaf read) of a
    /// `resource_check` invariant: bump the resolution count and
    /// track leaf extrema with first-seen frames. O(1) per fold.
    pub fn observe_resource_leaf(&mut self, name: &str, value: f64, frame: u64) {
        *self.frames_matched.entry(name.to_string()).or_insert(0) += 1;
        match self.extrema.entry(name.to_string()) {
            std::collections::hash_map::Entry::Occupied(mut e) => {
                let ((lo, lo_f), (hi, hi_f)) = e.get_mut();
                if value < *lo {
                    *lo = value;
                    *lo_f = frame;
                }
                if value > *hi {
                    *hi = value;
                    *hi_f = frame;
                }
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert(((value, frame), (value, frame)));
            }
        }
    }

    /// Fold one fully-observed frame of a `stagnant_resource`
    /// invariant: bump the resolution count (both leaves read) and
    /// accumulate the run-total driver advance. `driver_delta` is
    /// this frame's signed driver-leaf delta versus the previous
    /// observed frame — `None` on frames with no attributable delta
    /// (first observed frame, gap-resume re-seed: continuity is
    /// broken, so advance across it cannot be credited). Only
    /// POSITIVE deltas advance the total (rewinds are not time
    /// flowing; a zero delta is a paused clock).
    pub fn observe_stagnant_frame(&mut self, name: &str, driver_delta: Option<f64>) {
        *self.frames_matched.entry(name.to_string()).or_insert(0) += 1;
        if let Some(delta) = driver_delta {
            if delta > 0.0 {
                *self.driver_advanced.entry(name.to_string()).or_insert(0.0) += delta;
            }
        }
    }

    /// Fold one observed frame of a `component_check` /
    /// `nodes_in_bounds` invariant: the selector resolved and matched
    /// `matched_entities` entities this frame. Counts the judge's
    /// workload (run-total entity-judgments, peak per-frame scope
    /// with the frame it was FIRST seen at) and bumps the
    /// frames-judged tally. Called only for frames where
    /// `matched_entities > 0` — a zero-match frame is
    /// existence-absence, not a judged frame.
    ///
    /// `margin` (component_check only): this frame's nearest-margin
    /// sample — the smallest |value − threshold| among matched
    /// entities that HELD, i.e. the closest any judged entity came
    /// to violating. Strictly smaller samples replace, earliest
    /// frame wins ties (the extrema doctrine). `None` on frames
    /// where some entity violated (the held record only exists for
    /// passing runs, so a violating frame contributes no
    /// nearest-margin evidence) or where no per-entity numeric
    /// margin is computable.
    pub fn observe_component_frame(
        &mut self,
        name: &str,
        matched_entities: usize,
        frame: u64,
        margin: Option<f64>,
    ) {
        let tallied = matched_entities as u64;
        *self.frames_judged.entry(name.to_string()).or_insert(0) += 1;
        *self.entity_judgments.entry(name.to_string()).or_insert(0) += tallied;
        match self.peak_entities.entry(name.to_string()) {
            std::collections::hash_map::Entry::Occupied(mut e) => {
                let peak = e.get_mut();
                if tallied > peak.0 {
                    *peak = (tallied, frame);
                }
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                e.insert((tallied, frame));
            }
        }
        if let Some(margin) = margin {
            match self.nearest_margin.entry(name.to_string()) {
                std::collections::hash_map::Entry::Occupied(mut e) => {
                    let best = e.get_mut();
                    if margin < best.0 {
                        *best = (margin, frame);
                    }
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert((margin, frame));
                }
            }
        }
    }

    /// Fold one judged frame's cross-entity leaf extrema of a
    /// `component_check` invariant into the SHARED extrema map
    /// (the same map `observe_resource_leaf` folds into — safe
    /// because an invariant is exactly one rule, so the tiers'
    /// keys never collide). The pair becomes the held record's
    /// `observed_min`/`observed_max`, stamped with the frame each
    /// extremum was FIRST seen at; strictly smaller/larger samples
    /// replace, ties keep the earliest frame (the extrema
    /// doctrine). Folds EVERY judged frame, hold-state irrelevant:
    /// the extrema describe the OBSERVED series (the module's
    /// resolved-never-conflated-with-held doctrine), so a passing
    /// eventually_s run can disclose a pre-crossing dip below the
    /// threshold — the same honesty the pairwise
    /// `closest_approach` field practices. Called only when
    /// `sample_min`/`sample_max` are `Some` (the judge resolved
    /// ≥1 entity's numeric leaf this frame).
    ///
    /// Finite samples only (the `EpisodeHeldStats::
    /// observe_closest_approach` doctrine verbatim): a non-finite
    /// leaf is the `finite_transforms` oracle's finding (or a
    /// game-side data defect the violation channel discloses via
    /// the ordered predicates), never held-side evidence — and a
    /// NaN sample must not poison the arc, because NaN comparisons
    /// are false so a poisoned entry can never be replaced again.
    /// On a frame whose cross-entity pair mixes finite and
    /// non-finite samples, only the finite half rides (a `ne`
    /// predicate can hold a NaN value, so a passing run CAN see
    /// this shape — the fold discards the NaN, keeping the finite
    /// population's arc).
    pub fn observe_cc_extrema(&mut self, name: &str, sample_min: f64, sample_max: f64, frame: u64) {
        // Filter each half independently: min/max are folded as
        // separate comparisons, so a NaN at one end must not block
        // the other. On a frame whose extrema are both non-finite
        // nothing folds (the entry stays absent or unchanged).
        let (sample_min, sample_max) = (
            sample_min.is_finite().then_some(sample_min),
            sample_max.is_finite().then_some(sample_max),
        );
        match self.extrema.entry(name.to_string()) {
            std::collections::hash_map::Entry::Occupied(mut e) => {
                let ((lo, lo_f), (hi, hi_f)) = e.get_mut();
                if let Some(sample_min) = sample_min {
                    if sample_min < *lo {
                        *lo = sample_min;
                        *lo_f = frame;
                    }
                }
                if let Some(sample_max) = sample_max {
                    if sample_max > *hi {
                        *hi = sample_max;
                        *hi_f = frame;
                    }
                }
            }
            std::collections::hash_map::Entry::Vacant(e) => {
                if let Some(sample_min) = sample_min {
                    if let Some(sample_max) = sample_max {
                        e.insert(((sample_min, frame), (sample_max, frame)));
                    }
                }
            }
        }
    }

    /// The frame of the extremum closest to violating, for predicates
    /// where that extremum is well-defined (`lt`/`le` → the max
    /// sample, `gt`/`ge` → the min sample; earliest frame wins ties).
    /// `None` for `equals`/`ne` — "closest to violating" is not
    /// totally ordered there (both sides of the threshold violate in
    /// different ways), and the extrema already carry the distance.
    /// Shared by `resource_check` (single leaf per frame) and
    /// `component_check` (min/max across frames × entities): both
    /// tiers fold into the same extrema map, so one formula serves
    /// both directions.
    pub fn worst_frame_for(&self, name: &str, op: CheckOp) -> Option<u64> {
        let ((_lo, lo_f), (_hi, hi_f)) = self.extrema.get(name)?;
        match op {
            CheckOp::Lt | CheckOp::Le => Some(*hi_f),
            CheckOp::Gt | CheckOp::Ge => Some(*lo_f),
            CheckOp::Equals | CheckOp::Ne => None,
        }
    }

    /// Build the `held_invariants` section: one entry per PASSING
    /// invariant, in scenario order. `failed` is the caller's test
    /// for "this invariant produced a violation entry" (checked
    /// against the post-audit violation snapshot; entry rule varies
    /// — resource_check, stagnant_resource, vacuous_invariant, ... —
    /// so the caller judges by TARGET name, the invariant's unique
    /// key).
    ///
    /// `sources` bundles the tiers' bookkeeping
    /// (`WatchedResources`, `WatchedInvariants`, the episode rules'
    /// `PairwiseBookkeeping` / `ConsistencyBookkeeping`, and
    /// `SpawnSafetyBookkeeping`); each tier's exclusion evidence
    /// lives in its respective bookkeeping.
    ///
    /// Exclusions, each deliberate:
    /// - `failed(name)` — a violated invariant belongs in the
    ///   violations section, not here;
    /// - config-errored invariants — the run already failed with an
    ///   `oracle_error`; a held entry would be evidence for a check
    ///   that never judged anything;
    /// - vacuous invariants (resource tier: `!watched.matched`;
    ///   component tier: `!watched_inv.matched` — except the
    ///   all-selector `nodes_in_bounds`, which no recorder audits
    ///   into `matched`, so zero judged frames is its sole vacuity
    ///   test) — vacuity carries a `vacuous_invariant` finding for
    ///   the audited shapes (which fails the run); an all-selector
    ///   bounds scope that judged nothing simply proves nothing
    ///   and gets no entry;
    /// - episode tier — `!pw_book.matched` (pairwise: never had a
    ///   pair) fails the run as vacuous anyway; DTC's
    ///   `hierarchy_absent`/`unjudgeable_parent` audits are
    ///   informational (a flat or partially-unreadable world can
    ///   still PASS), so the collector adds its own zero-judged-
    ///   frames guard: a rule that judged nothing was never
    ///   exercised, and a held entry would claim evidence it
    ///   does not have.
    ///
    /// Entries are built from the SCENARIO invariants (authoritative
    /// names, rule, authored fields) cross-referenced with the
    /// accumulated statistics and the watched verdict bookkeeping.
    pub fn collect(
        &self,
        invariants: &[Invariant],
        sources: &HeldSources<'_>,
        tps: u64,
        failed: &dyn Fn(&str) -> bool,
    ) -> Vec<HeldInvariant> {
        let HeldSources {
            watched,
            watched_inv,
            pw_book,
            sc_book,
            dtc_book,
            fr_book,
            ec_book,
            tk_book,
            ss_book,
            stag_book,
            occ_book,
            ee_book,
            ae_book,
            t4_book,
            dr_sweep,
        } = sources;
        let mut out = Vec::new();
        for inv in invariants.iter().filter(|i| {
            matches!(
                i.rule,
                InvariantRule::ResourceCheck
                    | InvariantRule::StagnantResource
                    | InvariantRule::ComponentCheck
                    | InvariantRule::NodesInBounds
                    | InvariantRule::PairwiseSeparation
                    | InvariantRule::StructureClearance
                    | InvariantRule::DerivedTransformConsistency
                    | InvariantRule::ForbiddenRegion
                    | InvariantRule::EntityContainment
                    | InvariantRule::Tracks
                    | InvariantRule::SpawnSafety
                    | InvariantRule::EntityStagnation
                    | InvariantRule::OccupancyCap
                    | InvariantRule::EventuallyEnters
                    | InvariantRule::ActionEffect
                    | InvariantRule::GrowingSince
                    | InvariantRule::Response
                    | InvariantRule::Stays
                    | InvariantRule::DeclaredReset
                    | InvariantRule::DanglingEntityRef
            )
        }) {
            if failed(&inv.name) {
                continue;
            }
            let is_component_tier = matches!(
                inv.rule,
                InvariantRule::ComponentCheck | InvariantRule::NodesInBounds
            );
            let is_episode_tier = matches!(
                inv.rule,
                InvariantRule::PairwiseSeparation
                    | InvariantRule::StructureClearance
                    | InvariantRule::DerivedTransformConsistency
                    | InvariantRule::ForbiddenRegion
                    | InvariantRule::EntityContainment
                    | InvariantRule::Tracks
                    | InvariantRule::EntityStagnation
                    | InvariantRule::OccupancyCap
            );
            let is_spawn_safety = inv.rule == InvariantRule::SpawnSafety;
            let is_eventually_enters = inv.rule == InvariantRule::EventuallyEnters;
            let is_action_effect = inv.rule == InvariantRule::ActionEffect;
            let is_dangling_ref = inv.rule == InvariantRule::DanglingEntityRef;
            let is_temporal_l4 = matches!(
                inv.rule,
                InvariantRule::GrowingSince
                    | InvariantRule::Response
                    | InvariantRule::Stays
                    | InvariantRule::DeclaredReset
            );
            // Tier-appropriate exclusion evidence. The component tier
            // additionally treats zero judged frames as vacuous: a
            // held record for a scope that never judged anything
            // would be evidence for nothing.
            //
            // The all-selector `nodes_in_bounds` path never touches
            // `WatchedInvariants` (the scheduled system has no
            // access to it; only the driver-loop recorders insert
            // into `matched`), so for that shape — and ONLY that
            // shape — `frames_judged > 0` is the sole vacuity test:
            // no frames judged ⇒ no run-level audit fires (the
            // run-level guard reports vacuity only when NOTHING
            // was ever observable), so the collector must not emit
            // an entry a passing-but-empty run never earned.
            let all_selector_bounds = inv.rule == InvariantRule::NodesInBounds
                && !inv
                    .target_selector
                    .as_ref()
                    .is_some_and(|sel| sel.component_names().is_some());
            if is_component_tier {
                if watched_inv.config_errored.contains(&inv.name) {
                    continue;
                }
                if all_selector_bounds {
                    if self.frames_judged.get(&inv.name).is_none_or(|f| *f == 0) {
                        continue;
                    }
                } else if !watched_inv.matched.contains(&inv.name)
                    || self.frames_judged.get(&inv.name).is_none_or(|f| *f == 0)
                {
                    continue;
                }
            } else if !is_episode_tier
                && !is_spawn_safety
                && !is_eventually_enters
                && !is_action_effect
                && !is_temporal_l4
                && !is_dangling_ref
                && (watched.config_errored.contains(&inv.name)
                    || !watched.matched.contains(&inv.name))
            {
                continue;
            }
            // Episode-tier exclusions. Both books' `config_errored`
            // suppress (the oracle_error already failed the run).
            // Pairwise vacuity (`!matched` — never a pair to check)
            // already failed the run as `vacuous_invariant`, but
            // the guard stays for the manually-driven-App path
            // where the audit never ran. DTC is the mirror of the
            // all-selector bounds doctrine: `hierarchy_absent` is
            // informational (a flat world can still PASS), so the
            // collector adds its own guard — zero judged frames
            // means the rule was never exercised, and no held
            // entry may claim otherwise.
            if is_episode_tier {
                let (config_errored, matched, stats) =
                    if inv.rule == InvariantRule::PairwiseSeparation {
                        (
                            pw_book.config_errored.contains(&inv.name),
                            pw_book.matched.contains(&inv.name),
                            pw_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::StructureClearance {
                        (
                            sc_book.config_errored.contains(&inv.name),
                            sc_book.matched.contains(&inv.name),
                            sc_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::ForbiddenRegion {
                        (
                            fr_book.config_errored.contains(&inv.name),
                            fr_book.matched.contains(&inv.name),
                            fr_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::EntityContainment {
                        // Target matched AND anchor matched AND at
                        // least one non-self pair judged: a held
                        // containment entry claims a workload that
                        // had both a judged target and a live box
                        // center — and that something was actually
                        // checked against it.
                        (
                            ec_book.config_errored.contains(&inv.name),
                            ec_book.matched.contains(&inv.name)
                                && ec_book.anchor_matched.contains(&inv.name)
                                && ec_book.pair_judged.contains(&inv.name),
                            ec_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::Tracks {
                        // Follower matched AND leader matched AND
                        // at least one pair judged: the same
                        // three-way doctrine transposed — a held
                        // tracks entry claims a workload that had
                        // a selectable follower, a live leader,
                        // and actually compared the two.
                        (
                            tk_book.config_errored.contains(&inv.name),
                            tk_book.follower_matched.contains(&inv.name)
                                && tk_book.leader_matched.contains(&inv.name)
                                && tk_book.pair_judged.contains(&inv.name),
                            tk_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::EntityStagnation {
                        (
                            stag_book.config_errored.contains(&inv.name),
                            // Watchability OR selector resolution: a
                            // resolved selector whose entities never
                            // satisfied leaf_where is a PASS WITH
                            // EVIDENCE (the bookkeeping keeps both
                            // markers for exactly this story), while a
                            // selector that never resolved at all is
                            // vacuity — no held entry may claim a
                            // workload that never happened.
                            stag_book.matched.contains(&inv.name)
                                || stag_book.selector_resolved.contains(&inv.name),
                            stag_book.episode_stats.get(&inv.name),
                        )
                    } else if inv.rule == InvariantRule::OccupancyCap {
                        (
                            occ_book.config_errored.contains(&inv.name),
                            occ_book.matched.contains(&inv.name),
                            occ_book.episode_stats.get(&inv.name),
                        )
                    } else {
                        (
                            dtc_book.config_errored.contains(&inv.name),
                            dtc_book.matched.contains(&inv.name),
                            dtc_book.episode_stats.get(&inv.name),
                        )
                    };
                if config_errored {
                    continue;
                }
                if !matched
                    || stats.is_none_or(|s| s.frames_judged == 0 && s.episodes_observed == 0)
                {
                    continue;
                }
            }
            // spawn_safety exclusions, mirroring the episode tier:
            // config-errored already failed the run with an
            // oracle_error (a held entry would claim evidence for a
            // check that never judged anything), and a never-matched
            // invariant already carries a `vacuous_invariant`
            // finding (the audit ran before the collector; the
            // guard stays for the manually-driven-App path where
            // the audit never ran). A third, rule-specific guard:
            // zero ENTRIES judged means the diff never saw a
            // transition — a world whose selected archetype never
            // gained a member proved nothing about entry safety,
            // and a held entry may not claim otherwise (the
            // zero-judged-frames DTC doctrine, entry-shaped).
            if is_spawn_safety {
                if ss_book.config_errored.contains(&inv.name) {
                    continue;
                }
                if !ss_book.matched.contains(&inv.name)
                    || ss_book
                        .entries_judged
                        .get(&inv.name)
                        .is_none_or(|&n| n == 0)
                {
                    continue;
                }
            }
            // eventually_enters exclusions, mirroring the audit
            // doctrine: config-errored already failed the run
            // (oracle_error), and a never-matched target selector
            // carries a `vacuous_invariant` finding (a held entry
            // would claim evidence for an obligation about
            // nothing). A satisfied or missed rule with real
            // observations gets its entry; zero judged frames is
            // the all-NaN corner and is excluded too.
            if is_eventually_enters {
                if ee_book.config_errored.contains(&inv.name) {
                    continue;
                }
                if !ee_book.matched.contains(&inv.name)
                    || ee_book.frames_judged.get(&inv.name).is_none_or(|&f| f == 0)
                {
                    continue;
                }
            }
            // action_effect exclusions, mirroring the vacuity
            // audit: config-errored already failed the run
            // (oracle_error); a window that never opened (the run
            // ended before the action frame) and a zero-match
            // scoped_to both carry `vacuous_invariant` findings
            // — a held entry must not claim evidence for an
            // obligation that never had a subject. A satisfied or
            // missed rule with a real bound scope gets its entry;
            // zero judged frames means no population member was
            // ever observable and is excluded too (the EE
            // zero-corner doctrine).
            if is_action_effect {
                if ae_book.config_errored.contains(&inv.name) {
                    continue;
                }
                if !ae_book.opened_at.contains_key(&inv.name)
                    || !ae_book.scope_attempted.contains(&inv.name)
                    || ae_book
                        .scopes
                        .get(&inv.name)
                        .is_none_or(|s| s.obligated.is_empty())
                {
                    continue;
                }
                if ae_book.frames_judged.get(&inv.name).is_none_or(|&f| f == 0) {
                    continue;
                }
            }
            // The four L4 temporal operators' exclusions, the
            // same doctrine: config-errored already failed the
            // run (oracle_error), and a never-matched resource
            // carries a `vacuous_invariant` finding (the audit
            // ran before the collector; the guard stays for the
            // manually-driven-App path). Zero observed frames
            // means the machines judged nothing — no held entry
            // may claim evidence they did not earn.
            if is_temporal_l4 {
                if t4_book.config_errored.contains(&inv.name) {
                    continue;
                }
                if !t4_book.matched.contains(&inv.name)
                    || t4_book
                        .frames_matched
                        .get(&inv.name)
                        .is_none_or(|&f| f == 0)
                {
                    continue;
                }
            }
            // dangling_entity_ref exclusions, the same doctrine:
            // config-errored already failed the run (oracle_error),
            // and a sweep that never judged a reflected component
            // instance carries a `vacuous_invariant` finding (the
            // audit ran before the collector) — no held entry may
            // claim evidence for a check that judged nothing.
            // An undeclared sweep (None) also skips: the filter
            // above admits the rule only when the run declared it.
            if is_dangling_ref {
                let Some(dr) = dr_sweep else {
                    continue;
                };
                if dr.config_errored.contains(&inv.name) {
                    continue;
                }
                if dr.frames_judged.get(&inv.name).is_none_or(|&f| f == 0) {
                    continue;
                }
            }
            // `frames_matched`: frames the check resolved and judged
            // something — for the resource tier the resource/leaf
            // resolved; for the component tier the selector matched
            // ≥1 entity (the fold only runs on such frames); for the
            // episode tier the rule had something to judge
            // (pairwise: ≥2 checkable entities co-existed; DTC: ≥1
            // checkable parented entity, post-grace).
            let frames_matched = if is_component_tier {
                self.frames_judged.get(&inv.name).copied().unwrap_or(0)
            } else if is_eventually_enters {
                // Judged IN-WINDOW frames (selector resolved AND ≥1
                // checkable entity): the workload figure behind the
                // obligation story.
                ee_book.frames_judged.get(&inv.name).copied().unwrap_or(0)
            } else if is_action_effect {
                // Judged in-window frames (window open AND ≥1
                // population member sampled) — the same workload
                // figure, AE-shaped.
                ae_book.frames_judged.get(&inv.name).copied().unwrap_or(0)
            } else if is_temporal_l4 {
                // Fully observed frames (resource AND driver both
                // resolved): the frames the machines judged on —
                // the temporal workload figure.
                t4_book.frames_matched.get(&inv.name).copied().unwrap_or(0)
            } else if is_dangling_ref {
                // Swept frames (at least one reflected component
                // instance judged): the sweep's workload figure.
                dr_sweep
                    .and_then(|dr| dr.frames_judged.get(&inv.name).copied())
                    .unwrap_or(0)
            } else if is_episode_tier {
                episode_tier_stats(sources, inv)
                    .map(|s| s.frames_judged)
                    .unwrap_or(0)
            } else if is_spawn_safety {
                // Existence evidence, entry-shaped: frames with ≥1
                // resolvable anchor — the frames an incoming entry
                // WOULD have been judged on had one arrived.
                ss_book.frames_matched.get(&inv.name).copied().unwrap_or(0)
            } else {
                self.frames_matched.get(&inv.name).copied().unwrap_or(0)
            };
            // Extrema and the margin frame, tracked for
            // resource_check (single leaf per frame) and
            // component_check (min/max across frames x entities,
            // frame-stamped — the TRINC dogfood gap: the walk
            // proof's numeric arc). Stagnant invariants judge
            // RATE, not value margins — their watched-leaf extrema
            // carry no margin meaning, so they stay excluded.
            let (observed_min, observed_max, worst_frame) = if inv.rule
                == InvariantRule::ResourceCheck
                || inv.rule == InvariantRule::ComponentCheck
            {
                let extrema = self.extrema.get(&inv.name);
                let worst = inv.check.and_then(|op| self.worst_frame_for(&inv.name, op));
                (extrema.map(|e| (e.0).0), extrema.map(|e| (e.1).0), worst)
            } else {
                (None, None, None)
            };
            let predicate = if is_eventually_enters {
                // The obligation: "inside the region at least once,
                // in-window" — a lower-bound form with the window
                // echoed from the authoring fields.
                match (inv.after_s, inv.before_s) {
                    (Some(a), Some(b)) => Some(format!("inside once within {a}s..{b}s")),
                    (Some(a), None) => Some(format!("inside once after {a}s")),
                    (None, Some(b)) => Some(format!("inside once before {b}s")),
                    (None, None) => Some("inside once within the run".to_string()),
                }
            } else if is_action_effect {
                // The causal obligation: the observable form's
                // grammar sentence, prefixed with the window — the
                // exact sentence the violation detail and the
                // roster `_meta` use (one grammar everywhere).
                inv.window_s.map(|w| {
                    format!(
                        "{} within {w} driver-unit window_s of the action",
                        crate::invariant_eval::ae_observable_desc(inv)
                    )
                })
            } else if is_temporal_l4 {
                // The four L4 temporal operators' predicates echo
                // their authoring thresholds in wire syntax — the
                // same doctrine as the episode tier's field-based
                // predicates: operator + threshold(s).
                match inv.rule {
                    InvariantRule::GrowingSince => Some(match (inv.tolerance, inv.window_s) {
                        (Some(t), Some(w)) => {
                            format!("elevated +{t} or more for at least {w} driver units")
                        }
                        (_, Some(w)) => format!("above baseline for at least {w} driver units"),
                        _ => "elevated within the window".to_string(),
                    }),
                    InvariantRule::Response => inv.drop_amount.map(|d| match inv.window_s {
                        Some(w) => format!("fall ge {d} within {w} driver units of arming"),
                        None => format!("fall ge {d} of arming"),
                    }),
                    InvariantRule::Stays => inv.check.map(|op| {
                        let wire = match op {
                            CheckOp::Lt => "lt",
                            CheckOp::Le => "le",
                            CheckOp::Gt => "gt",
                            CheckOp::Ge => "ge",
                            CheckOp::Equals => "equals",
                            CheckOp::Ne => "ne",
                        };
                        let value = crate::invariant_eval::cc_threshold(inv)
                            .map(|t| t.to_string())
                            .unwrap_or_else(|| "?".to_string());
                        match inv.window_s {
                            Some(w) => {
                                format!("{wire} {value} for at least {w} driver units")
                            }
                            None => format!("{wire} {value} sustained"),
                        }
                    }),
                    InvariantRule::DeclaredReset => {
                        inv.restore_to.map(|r| match (inv.tolerance, inv.window_s) {
                            (Some(t), Some(w)) => {
                                format!("restores to {r} ±{t} within {w} driver units")
                            }
                            (_, Some(w)) => format!("restores to {r} within {w} driver units"),
                            _ => format!("restores to {r}"),
                        })
                    }
                    _ => None,
                }
            } else if is_episode_tier || is_spawn_safety || is_dangling_ref {
                // Episode rules' predicates live in their rule-specific
                // threshold fields, not `check`/`value`: pairwise
                // holds distance ≥ min_distance (a lower bound);
                // DTC holds deviation ≤ tolerance (an upper bound,
                // defaulted when the author omitted it). Wire syntax
                // mirrors the resource tier so the field means one
                // thing everywhere: operator + threshold.
                // spawn_safety is pairwise-shaped: an entry holds
                // at distance ≥ min_distance.
                match inv.rule {
                    InvariantRule::PairwiseSeparation | InvariantRule::SpawnSafety => {
                        inv.min_distance.map(|d| format!("ge {d}"))
                    }
                    InvariantRule::DanglingEntityRef => {
                        // The lifecycle predicate: every Entity leaf
                        // in every swept component resolves in the
                        // live entity table — name-only authoring,
                        // no threshold to echo.
                        Some("references resolve".to_string())
                    }
                    InvariantRule::StructureClearance => {
                        // The clearance predicate is per-entity and
                        // only fully knowable against a live pair:
                        // distance ≥ margin(a) + margin(b). The
                        // authored half (margin_component.path) rides
                        // in the record's leaf target; the threshold
                        // slot states the RELATION, not a number.
                        Some("ge pair-sum of margins".to_string())
                    }
                    InvariantRule::ForbiddenRegion => match inv.window_s {
                        Some(w) => Some(format!("inside at most {w} driver units")),
                        // window_s omitted = the instant-fire form:
                        // ANY closed incursion episode is a finding.
                        None => Some("never inside".to_string()),
                    },
                    InvariantRule::EntityStagnation => {
                        // The stagnation predicate is the WINDOW:
                        // "digest-constant for less than window_s
                        // driver units" (the soak threshold the
                        // episode judge compares against).
                        inv.window_s.map(|w| format!("window {w}"))
                    }
                    InvariantRule::OccupancyCap => {
                        // The occupancy predicate is the CAP:
                        // "at most cap entities (self-inclusive)
                        // within radius" (the neighborhood bound
                        // the episode judge compares against).
                        inv.cap.map(|c| format!("count le {c}"))
                    }
                    _ => inv
                        .tolerance
                        .or(Some(crate::invariant_eval::DEFAULT_CONSISTENCY_TOLERANCE))
                        .map(|t| format!("le {t}")),
                }
            } else {
                inv.check.map(|op| {
                    // Wire-name syntax ("ge 0"), matching scenario
                    // authoring, not the symbol form (">=").
                    let wire = match op {
                        CheckOp::Lt => "lt",
                        CheckOp::Le => "le",
                        CheckOp::Gt => "gt",
                        CheckOp::Ge => "ge",
                        CheckOp::Equals => "equals",
                        CheckOp::Ne => "ne",
                    };
                    let threshold = crate::invariant_eval::cc_threshold(inv)
                        .map(|t| t.to_string())
                        .unwrap_or_else(|| "?".to_string());
                    format!("{wire} {threshold}")
                })
            };
            // Component tiers: `first_held_frame` lives in the
            // component-tier bookkeeping; eventual-mode deadlines use
            // the same formula either way.
            let first_held = if is_component_tier {
                watched_inv.first_held_frame.get(&inv.name).copied()
            } else {
                watched.first_held_frame.get(&inv.name).copied()
            };
            let (met_at_frame, deadline_frame) = match inv.eventually_s {
                Some(secs) => {
                    // Same formula as the post-run deadline audit.
                    let deadline = (secs * tps as f32).ceil() as u64;
                    (first_held, Some(deadline))
                }
                None => (None, None),
            };
            let (episodes_fired, driver_advanced, driver) =
                if inv.rule == InvariantRule::StagnantResource {
                    let fired = watched.fired.contains(&inv.name) as u64;
                    let advanced = self.driver_advanced.get(&inv.name).copied().unwrap_or(0.0);
                    let driver = inv
                        .driver_resource
                        .clone()
                        .unwrap_or_else(|| inv.resource.clone().unwrap_or_default());
                    let driver_path = inv.driver_path.clone().unwrap_or_default();
                    (
                        Some(fired),
                        Some(advanced),
                        Some(format!("{driver}.{driver_path}")),
                    )
                } else if is_temporal_l4 {
                    // The four L4 temporal operators ship the same
                    // driver evidence: run-total positive advance
                    // (the same attribution the machines use) and
                    // the driver leaf's reflect path — the proof
                    // the run COULD elapse obligations.
                    let advanced = t4_book
                        .driver_total_advance
                        .get(&inv.name)
                        .copied()
                        .unwrap_or(0.0);
                    (
                        None,
                        Some(advanced),
                        Some(crate::invariant_eval::t4_driver_label(inv)),
                    )
                } else {
                    (None, None, None)
                };
            // Component-tier workload and margin evidence: the
            // "naming what was judged" story. Margins ride
            // component_check only — bounds judge containment, not a
            // thresholded leaf.
            let (entity_judgments, peak_entities, peak_entities_frame, nearest, nearest_frame) =
                if is_component_tier {
                    let judgments = self.entity_judgments.get(&inv.name).copied().unwrap_or(0);
                    let (peak, peak_frame) = self
                        .peak_entities
                        .get(&inv.name)
                        .map(|(p, f)| (*p, *f))
                        .unwrap_or((0, 0));
                    let (nearest, nearest_frame) = if inv.rule == InvariantRule::ComponentCheck {
                        self.nearest_margin
                            .get(&inv.name)
                            .map(|(m, f)| (*m, *f))
                            .unzip()
                    } else {
                        (None, None)
                    };
                    (
                        Some(judgments),
                        Some(peak),
                        (peak > 0).then_some(peak_frame),
                        nearest,
                        nearest_frame,
                    )
                } else if is_episode_tier {
                    // Episode-tier workload: DTC, forbidden_region,
                    // entity_stagnation, and occupancy_cap all reuse
                    // the entity-judgment field (the same workload
                    // doctrine; the field doc names the rules).
                    // Pairwise counts PAIRS, its own field below.
                    let stats = episode_tier_stats(sources, inv);
                    let entities = matches!(
                        inv.rule,
                        InvariantRule::DerivedTransformConsistency
                            | InvariantRule::ForbiddenRegion
                            | InvariantRule::EntityStagnation
                            | InvariantRule::OccupancyCap
                    )
                    .then(|| stats.map(|s| s.entity_judgments).unwrap_or(0));
                    (entities, None, None, None, None)
                } else if is_eventually_enters {
                    // Run-total entity-judgments over judged
                    // in-window frames — the same workload
                    // doctrine, EE-shaped.
                    (
                        ee_book.entity_judgments.get(&inv.name).copied(),
                        None,
                        None,
                        None,
                        None,
                    )
                } else if is_action_effect {
                    // Run-total sample folds over judged frames
                    // (both populations) — the workload doctrine,
                    // AE-shaped; the `ae_entity_judgments` wire
                    // field below carries it.
                    (
                        ae_book.entity_judgments.get(&inv.name).copied(),
                        None,
                        None,
                        None,
                        None,
                    )
                } else if is_spawn_safety {
                    // Entry-tier workload: run-total entries judged
                    // (the entity_judgments field's spawn_safety
                    // doctrine — once per ENTRY, not per frame).
                    let entries = ss_book.entries_judged.get(&inv.name).copied();
                    (entries, None, None, None, None)
                } else if is_dangling_ref {
                    // Sweep-tier workload: run-total reflected
                    // component instances judged (peak-per-frame
                    // semantics — the sweep enumerates the same
                    // settle population each frame; the max is
                    // the sweep-scope witness).
                    let instances =
                        dr_sweep.and_then(|dr| dr.swept_instances.get(&inv.name).copied());
                    (instances, None, None, None, None)
                } else {
                    (None, None, None, None, None)
                };
            // Episode-tier near-miss evidence: the sub-soak trace.
            // `worst_episode_span`'s unit is the driver leaf's own
            // (seconds only for the frame-clock default) — compare
            // against the shipped `window_s`, whose doc shares the
            // same caveat.
            let (
                episodes_observed,
                worst_episode_span,
                worst_episode_frame,
                pair_judgments,
                entries_clean,
                closest_approach,
                closest_approach_frame,
                peak_witness_count,
                peak_witness_frame,
            ) = if is_episode_tier {
                let stats = episode_tier_stats(sources, inv);
                let episodes = stats.map(|s| s.episodes_observed);
                let (span, span_frame) = stats.and_then(|s| s.worst_span).unzip();
                let pairs = (inv.rule == InvariantRule::PairwiseSeparation
                    || inv.rule == InvariantRule::StructureClearance)
                    .then(|| stats.map(|s| s.pair_judgments).unwrap_or(0));
                // Predicate-independent peak/margin extremums,
                // per-rule slots only — a misuse for another rule
                // cannot fake evidence (the fields never ship for
                // it; see the HeldInvariant field docs).
                let (ca, ca_frame) = (inv.rule == InvariantRule::PairwiseSeparation
                    || inv.rule == InvariantRule::StructureClearance)
                    .then(|| stats.and_then(|s| s.closest_approach))
                    .flatten()
                    .unzip();
                let (pwc, pwc_frame) = (inv.rule == InvariantRule::OccupancyCap)
                    .then(|| stats.and_then(|s| s.peak_witness_count))
                    .flatten()
                    .unzip();
                (
                    episodes, span, span_frame, pairs, None, ca, ca_frame, pwc, pwc_frame,
                )
            } else if is_spawn_safety {
                // The pass-side story: how many of the judged
                // entries cleared every anchor (clean entries
                // are why the run PASSED).
                let clean = ss_book.entries_clean.get(&inv.name).copied();
                (None, None, None, None, clean, None, None, None, None)
            } else {
                (None, None, None, None, None, None, None, None, None)
            };
            // eventually_enters satisfied evidence: the first
            // in-window entry (frame, position, first-entry span
            // in frames — the grazing-vs-committed distinguisher).
            // Order-scoped form reports the EARLIEST entering
            // OBLIGATED entity's entry — the anchor names the
            // entity the obligation was actually about, never an
            // untasked bystander's earlier drift-in; no-order
            // form the earliest entering selected entity (any
            // entry satisfies the collective obligation, so any
            // entering entity is a legitimate witness). Absent
            // when nothing entered (the miss side's story lives
            // in violations[], not here).
            let (ee_entry_frame, ee_entry_position, ee_entry_span_frames) = if is_eventually_enters
            {
                let book = &ee_book;
                let records = book.records.get(&inv.name);
                let obligated = book.obligated_keys.get(&inv.name);
                let entry = records.and_then(|records| match obligated {
                    Some(keys) => records
                        .iter()
                        .filter(|(key, r)| r.entered && keys.contains(*key))
                        .min_by(|(ka, a), (kb, b)| {
                            a.entry_frame.cmp(&b.entry_frame).then_with(|| ka.cmp(kb))
                        })
                        .map(|(_, r)| r),
                    None => records
                        .iter()
                        .filter(|(_, r)| r.entered)
                        .min_by(|(ka, a), (kb, b)| {
                            a.entry_frame.cmp(&b.entry_frame).then_with(|| ka.cmp(kb))
                        })
                        .map(|(_, r)| r),
                });
                entry
                    .map(|r| {
                        (
                            Some(r.entry_frame),
                            Some(r.entry_pos),
                            r.last_inside_frame
                                .map(|li| li.saturating_sub(r.entry_frame)),
                        )
                    })
                    .unwrap_or((None, None, None))
            } else {
                (None, None, None)
            };
            // action_effect evidence: the causal story — the
            // action frame the window opened at, the bound scope
            // sizes, the earliest satisfying frame (the
            // obligation-discharge anchor) and the best
            // drift-corrected delta the obligated population
            // achieved (the pass-side headroom, the roster
            // worst-first twin's best-across-population mirror).
            // The miss side lives in violations[] with its own
            // roster `_meta` — never here.
            let (
                ae_action_frame,
                ae_obligated_count,
                ae_ambient_count,
                ae_satisfied_at_frame,
                ae_best_delta,
                ae_best_delta_frame,
            ) = if is_action_effect {
                let opened_at = ae_book.opened_at.get(&inv.name).copied();
                let scope = ae_book.scopes.get(&inv.name);
                let records = ae_book.records.get(&inv.name);
                let (obligated, ambient) = scope
                    .map(|s| {
                        (
                            Some(s.obligated.len() as u64),
                            Some(s.ambient_reference.len() as u64),
                        )
                    })
                    .unwrap_or((None, None));
                // Earliest satisfaction across the obligated
                // population (ties on the frame impossible by
                // construction — first-write-wins), latest never
                // relevant on the pass side.
                let satisfied = records
                    .and_then(|records| records.values().filter_map(|r| r.satisfied_at).min());
                // Best drift-corrected delta across the
                // population, earliest frame winning ties (the
                // extrema doctrine).
                let best = records.and_then(|records| {
                    records.values().filter_map(|r| r.best).fold(
                        None,
                        |acc: Option<(f64, u64)>, cur| match acc {
                            Some((b, bf)) if b > cur.0 || (b == cur.0 && bf <= cur.1) => {
                                Some((b, bf))
                            }
                            _ => Some(cur),
                        },
                    )
                });
                (
                    opened_at,
                    obligated,
                    ambient,
                    satisfied,
                    best.map(|(v, _)| v),
                    best.map(|(_, f)| f),
                )
            } else {
                (None, None, None, None, None, None)
            };
            out.push(HeldInvariant {
                name: inv.name.clone(),
                rule: inv.rule.to_string(),
                target: leaf_target(inv),
                predicate,
                frames_matched,
                observed_min,
                observed_max,
                worst_frame,
                met_at_frame,
                deadline_frame,
                episodes_fired,
                driver_advanced,
                driver,
                eventually_s: inv.eventually_s,
                window_s: inv.window_s,
                entity_judgments,
                peak_entities,
                peak_entities_frame,
                nearest_margin: nearest,
                nearest_margin_frame: nearest_frame,
                episodes_observed,
                worst_episode_span,
                worst_episode_frame,
                pair_judgments,
                closest_approach,
                closest_approach_frame,
                peak_witness_count,
                peak_witness_frame,
                entries_clean,
                ee_entry_frame,
                ee_entry_position,
                ee_entry_span_frames,
                ae_action_frame,
                ae_entity_judgments: entity_judgments.filter(|_| is_action_effect),
                ae_frames_judged: is_action_effect.then_some(frames_matched),
                ae_obligated_count,
                ae_ambient_count,
                ae_satisfied_at_frame,
                ae_best_delta,
                ae_best_delta_frame,
            });
        }
        out
    }
}

/// The episode-tier held statistics for `inv`, from whichever
/// book owns its rule. `None` when the rule never folded anything
/// (the record's absence is itself the exclusion evidence).
fn episode_tier_stats<'a>(
    sources: &'a HeldSources<'a>,
    inv: &Invariant,
) -> Option<&'a EpisodeHeldStats> {
    let HeldSources {
        pw_book,
        sc_book,
        dtc_book,
        fr_book,
        ec_book,
        tk_book,
        stag_book,
        occ_book,
        ..
    } = sources;
    if inv.rule == InvariantRule::StructureClearance {
        sc_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::PairwiseSeparation {
        pw_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::ForbiddenRegion {
        fr_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::EntityContainment {
        ec_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::Tracks {
        tk_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::EntityStagnation {
        stag_book.episode_stats.get(&inv.name)
    } else if inv.rule == InvariantRule::OccupancyCap {
        occ_book.episode_stats.get(&inv.name)
    } else {
        dtc_book.episode_stats.get(&inv.name)
    }
}

/// Human-readable "what was judged" for the entry. Resource tier:
/// `Resource.path`. Component tier: `Component.path` for
/// `component_check` (the selector names the entity, the path the
/// judged leaf); for `nodes_in_bounds` the selector component or
/// `all` (containment in the authored box, no leaf). Episode tier:
/// the selector component for pairwise (the `all` selector is
/// rejected at load for it); the selector component, or `all` for
/// the whole hierarchy, for DTC.
fn leaf_target(inv: &Invariant) -> String {
    if inv.rule == InvariantRule::Tracks {
        // The follower side names the judged WHO (the wide form's
        // `all` reads as the whole-Transform world); the leaf
        // paths ride in the finding detail and the episode meta.
        return inv
            .follower_selector
            .as_ref()
            .map(|sel| sel.render())
            .unwrap_or_else(|| "all".to_string());
    }
    if inv.rule == InvariantRule::NodesInBounds {
        return inv
            .target_selector
            .as_ref()
            .map(|sel| sel.render())
            .unwrap_or_else(|| "all".to_string());
    }
    if inv.rule == InvariantRule::ComponentCheck {
        let name = inv
            .target_selector
            .as_ref()
            .map(|sel| sel.render())
            .unwrap_or_else(|| "?".to_string());
        return match &inv.path {
            Some(path) => format!("{name}.{path}"),
            None => name,
        };
    }
    if inv.rule == InvariantRule::PairwiseSeparation
        || inv.rule == InvariantRule::StructureClearance
        || inv.rule == InvariantRule::DerivedTransformConsistency
        || inv.rule == InvariantRule::ForbiddenRegion
        || inv.rule == InvariantRule::EntityContainment
        || inv.rule == InvariantRule::SpawnSafety
        || inv.rule == InvariantRule::EntityStagnation
        || inv.rule == InvariantRule::OccupancyCap
        || inv.rule == InvariantRule::EventuallyEnters
        || inv.rule == InvariantRule::ActionEffect
        || inv.rule == InvariantRule::DanglingEntityRef
    {
        if inv.rule == InvariantRule::ActionEffect {
            // The obligated WHO: the scoped_to match (never
            // `all` — the lint rejects that authoring).
            return inv
                .scoped_to
                .as_ref()
                .map(|sel| sel.render())
                .unwrap_or_else(|| "?".to_string());
        }
        if inv.rule == InvariantRule::DanglingEntityRef {
            // The swept WHAT: the registry is the selection —
            // every registered game component with reflect data
            // is in scope; there is no authored selector to
            // render.
            return "all registered reflected components".to_string();
        }
        return inv
            .target_selector
            .as_ref()
            .map(|sel| sel.render())
            .unwrap_or_else(|| "all".to_string());
    }
    match (&inv.resource, &inv.path) {
        (Some(res), Some(path)) => format!("{res}.{path}"),
        (Some(res), None) => res.clone(),
        (None, Some(path)) => path.clone(),
        (None, None) => "?".to_string(),
    }
}
