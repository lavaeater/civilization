//! Report-facing IR shared by the declared tier and the oracles:
//! `SurfaceEntry`, `ContextWitness`, `Evidence`, `DiscoveryFinding`
//! (used by the Leafwing reconcile, reported as `lw_reconciled`),
//! `BuildProfile` (stamped on every report), and `ViolationMeta`
//! (structured `_meta` evidence next to a violation's verbatim
//! detail, never inside it).

use serde::{Deserialize, Serialize};

use super::provenance::ProvenanceGrade;

/// Build profile a surface was learned under. `cfg`-gated keys
/// (e.g. `#[cfg(debug_assertions)]` debug trackers) make dev-profile
/// surfaces LARGER than release ones — a surface recorded without
/// its profile invites misleading cross-profile comparisons, so
/// `surface.json` carries this alongside the entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuildProfile {
    Debug,
    Release,
}

impl BuildProfile {
    /// The profile this library was compiled with — the honest
    /// default a producer stamps when it cannot ask the game
    /// binary. A probe parent runs the GAME's binary, so the D1-c
    /// producer must read the profile from the run, not from this
    /// helper; this is the fallback for in-proces producers and
    /// tests.
    pub fn current() -> Self {
        if cfg!(debug_assertions) {
            BuildProfile::Debug
        } else {
            BuildProfile::Release
        }
    }
}

/// The context an entry was observed (or declared) in, as a
/// POSITIVE-ONLY witness predicate: it records when an entry IS live,
/// and never encodes "dead when not". Only `Boot` has a producer; a
/// method that can characterize context more finely adds its variant
/// with it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ContextWitness {
    /// Entry observed at boot context, WITHOUT a recorded
    /// fingerprint (what the Leafwing reconcile emits). The context is genuinely
    /// uncharacterized beyond "the game's ordinary startup state";
    /// `describe` says so rather than guessing.
    Boot,
}

impl ContextWitness {
    /// Human-facing rendering for reports (refusal-over-silence:
    /// reports say WHICH context an entry was seen in, or say
    /// "uncharacterized" — never blank).
    pub fn describe(&self) -> String {
        match self {
            ContextWitness::Boot => "boot context (unfingerprinted)".to_string(),
        }
    }
}

/// Structured, extensible evidence: how an entry earned its
/// [`ProvenanceGrade`]. An entry's evidence list is the grade's
/// backing; [`SurfaceEntry::grade_is_consistent`] checks the pairing.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Evidence {
    /// Intent-tap observed at `stage` (stage names come from the
    /// `crate::discovery::provenance` constants, starting with
    /// [`TAP_STAGE_MANAGER_PIPELINE`](crate::discovery::provenance::TAP_STAGE_MANAGER_PIPELINE);
    /// more arrive with their producers).
    TapObserved { stage: String },
    /// Declared in a binding source of this kind (e.g.
    /// `"leafwing_input_map"`, `"bespoke_resource:<Name>"`).
    DeclaredIn { source_kind: String },
}

/// The canonical IR unit (roadmap §6): one input, the context it
/// was observed in, the declared intent it maps to (if any), the
/// evidence that earned its grade, and the qualifiers that alarm
/// semantics depend on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SurfaceEntry {
    /// Normalized input name — the scenario schema's key spelling
    /// (e.g. `KeyJ`).
    pub input: String,
    /// Grade this entry earned. Backing evidence lives in
    /// `evidence`; see [`Self::grade_is_consistent`].
    pub grade: ProvenanceGrade,
    /// Declared intent name when known (Leafwing action name,
    /// bespoke field name); `None` for raw discoveries.
    pub action_label: Option<String>,
    /// Context the entry was observed or declared in
    /// (positive-only witness predicate).
    pub context: ContextWitness,
    /// The evidence that earned `grade`.
    pub evidence: Vec<Evidence>,
    /// `true` when the declared source is runtime-mutable (rebind
    /// menus): a mutable binding's probe-vs-snapshot divergence is
    /// PROVENANCE, not necessarily drift. Producers cannot detect
    /// this yet; the field exists because alarm semantics depend
    /// on it. Default `false`.
    pub mutable: bool,
    /// Build profile that produced this entry (`cfg`-gated keys
    /// make dev surfaces larger than release ones).
    pub profile: Option<BuildProfile>,
    /// Scan-caveat style qualifiers.
    pub notes: Vec<String>,
}

impl SurfaceEntry {
    /// Is `grade` backed by the evidence it claims? A grade whose
    /// evidence is missing is a lying report — e.g. `Declared` with
    /// no [`Evidence::DeclaredIn`] source, or `ManagerPipelineOk`
    /// with no [`Evidence::TapObserved`] observation. Pure function,
    /// no I/O.
    ///
    /// Deliberately a MINIMUM-consistency check, not a full proof:
    /// `true` means the grade's REQUIRED evidence shape is present,
    /// never that the evidence is truthful (that is the mutation
    /// harness's job).
    pub fn grade_is_consistent(&self) -> bool {
        match self.grade {
            ProvenanceGrade::Declared => self
                .evidence
                .iter()
                .any(|e| matches!(e, Evidence::DeclaredIn { .. })),
            ProvenanceGrade::ManagerPipelineOk => self
                .evidence
                .iter()
                .any(|e| matches!(e, Evidence::TapObserved { .. })),
        }
    }
}

/// Kind of discovery finding — the disagreement channel between
/// methods. Findings live in a separate list (e.g.
/// `ReconciledLw::findings`); they annotate, they never mutate the
/// entries they discuss.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiscoveryFindingKind {
    /// ALARM GRADE: the input is declared (Leafwing map, bespoke
    /// resource) but no live evidence exists at the characterized
    /// context. The one alarm-grade finding; the mutation harness
    /// negative-controls it (flip a plant binding to dead code,
    /// assert this fires).
    DeclaredButDead,
    /// Declared and tap-ok but never verified OUTSIDE the boot
    /// context: the honest coverage grade for context-gated
    /// actions — a context-gated action cannot false-alarm the
    /// frozen-world oracle, and the report must say which claims
    /// carry this reduced coverage rather than silently calling
    /// them `verified`.
    ContextUnverified,
}

/// One discovery finding: a method disagreement worth reporting.
/// `{ kind, input, detail }`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryFinding {
    /// Which disagreement this is.
    pub kind: DiscoveryFindingKind,
    /// The input the finding is about (same normalized name space
    /// as [`SurfaceEntry::input`]).
    pub input: String,
    /// Human-oriented one-liner (scan-caveat tone; the structured
    /// facts live in the kind + the entry it discusses).
    pub detail: String,
}

/// Machine-readable annotation block attached to a violation
/// (serialized as `_meta`), next to the verbatim human `detail`.
/// `PartialEq` only — the `pairwise_separation` episode block
/// carries `f32` distances, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ViolationMeta {
    /// `frozen_world` only: whether the broadened state digest kept
    /// changing through the silent streak (`Some(true)` — the sim was
    /// demonstrably stepping but nothing visual changed; `Some(false)`
    /// — the digest was flat too, corroborating a true freeze;
    /// `None` — no digest was recorded, so stepping is UNKNOWN and
    /// the detail keeps the legacy "soft-lock?" wording).
    #[serde(default)]
    pub stepping: Option<bool>,
    /// `pairwise_separation` only: the episode's evidence — the
    /// distinct violating pairs (first + worst + frame count per
    /// pair, capped, truncation disclosed via `roster_truncated`)
    /// plus how many pairs the frame enumerator sampled vs. saw.
    /// Populated only by episode findings; the detail text names
    /// the worst pair, the roster holds the full story so a
    /// handoff A–B → A–C cannot hide the persistent offender A.
    #[serde(default)]
    pub pairwise_episode: Option<PairwiseEpisodeMeta>,
    /// `derived_transform_consistency` only: the episode's
    /// evidence — the distinct diverging entities (first/worst
    /// frames and a frame count per entity, capped, truncation
    /// disclosed via `roster_truncated`). Same doctrine as the
    /// pairwise block: the detail text names the worst entity,
    /// the roster holds the full story.
    #[serde(default)]
    pub consistency_episode: Option<ConsistencyEpisodeMeta>,
    /// `forbidden_region` only: the incursion episode's evidence —
    /// the distinct incursive entities (first/worst frames and a
    /// frame count per entity, capped, truncation disclosed via
    /// `roster_truncated`). Same doctrine as the pairwise block:
    /// the detail text names the deepest incursion, the roster
    /// holds the full story.
    #[serde(default)]
    pub forbidden_episode: Option<ForbiddenEpisodeMeta>,
    /// `structure_clearance` only: the episode's evidence — the
    /// distinct interpenetrating PAIRS with first/worst frames,
    /// per-pair worst DEPTH (margin_sum − distance, larger =
    /// deeper), a frame count per pair, capped, truncation
    /// disclosed via `roster_truncated`. Same doctrine as the
    /// pairwise block, with the roster's wire field named
    /// `worst_depth` — NOT pairwise's `worst_distance`: the
    /// observation is a shortfall, not a distance, and reusing
    /// the distance name would silently invert the reader's
    /// arithmetic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure_episode: Option<StructureEpisodeMeta>,
    /// `entity_stagnation` only: the episode's evidence — the
    /// distinct stuck entities (first/worst frames, per-entity
    /// accrued stuck-span, capped, truncation disclosed via
    /// `roster_truncated`). Roster entries carry BOTH the entity
    /// index and its GENERATION (slot recycling must never weld
    /// a successor to its predecessor's stint).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stagnation_episode: Option<StagnationEpisodeMeta>,
    /// `occupancy_cap` only: the crowd episode's evidence — the
    /// distinct WITNESSING entities (those whose self-inclusive
    /// neighborhood count exceeded cap; first/worst frames and a
    /// frame count per entity, index + generation, capped,
    /// truncation disclosed via `roster_truncated`), plus the
    /// episode's radius and cap echoed for self-describing
    /// evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occupancy_episode: Option<OccupancyEpisodeMeta>,
    /// `eventually_enters` only: the miss evidence — the effective
    /// window echoed (a miss judgment is meaningless without the
    /// window it judged), the obligated-entity count for the
    /// order-scoped form, and a nearest-approach roster (the
    /// never-entering obligated entities, or the single nearest
    /// observed entity for the no-order form). Carried identically
    /// by the gating name and the `warn_only` advisory name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eventually_enters_miss: Option<EventuallyEntersMissMeta>,
    /// `entity_containment` only: the excursion episode's
    /// evidence — the distinct escaping (or, inverted,
    /// penetrating) entities (first/worst frames and a count
    /// per entity, capped, truncation disclosed via
    /// `roster_truncated`), plus the anchor entity-count and
    /// polarity echo. Same doctrine as the forbidden_region
    /// block: the detail names the worst excursion, the roster
    /// holds the full story.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub containment_episode: Option<ContainmentEpisodeMeta>,
    /// `tracks` only: the disagreement episode's evidence — the
    /// distinct disagreeing followers (first/worst frames and a
    /// count per entity, capped, truncation disclosed via
    /// `roster_truncated`), the run-wide leader-pool tally, and
    /// both leaf paths + the tolerance echoed. Same doctrine as
    /// the containment block: the detail names the worst
    /// disagreement, the roster holds the full story.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks_episode: Option<TracksEpisodeMeta>,
    /// `action_effect` only: the miss evidence — the action frame
    /// and window echoed (a miss judgment is meaningless without
    /// the obligation it judged), the obligated-entity count, and
    /// the never-satisfied roster (best-achieved in the declared
    /// direction, worst — closest to having satisfied — first).
    /// GATING name only this slice (no advisory companion); the
    /// evidence block carries the ambient-subtraction posture so
    /// the reader knows the delta was drift-corrected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_effect_miss: Option<ActionEffectMissMeta>,
    /// Unpromoted-rule posture mark (generic by design — future
    /// §2 postures reuse it): `Some(true)` marks a finding whose
    /// rule carries no fail-power claim on record (see the
    /// proposal §8 acceptance table). `occupancy_cap` sets it on
    /// every finding; all other rules leave it absent. The mark
    /// is the honesty device: the finding renders as an ordinary
    /// `violations[]` entry on a status:"Pass" report, and the
    /// juxtaposition plus this flag tells the reader the rule is
    /// warn-only pending promotion evidence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpromoted_rule: Option<bool>,
}

/// The `pairwise_separation` episode evidence block (`_meta`).
/// Roster entries are `(low, high)` entity indices, ordered worst
/// pair first (minimum distance, then earliest frame). `PartialEq`
/// only — the roster carries `f32` distances, which have no total
/// `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PairwiseEpisodeMeta {
    /// How many DISTINCT violating pairs the episode saw in total —
    /// `roster.len()` plus the pairs the cap dropped. Disclosed so
    /// `_meta` never lies by omission when a crowd exceeds the cap
    /// (`roster_truncated`). (Enumeration itself is uncapped in
    /// this slice: the author bounds O(n²) by choosing the selector;
    /// a sampling stride stays TBD by the cost model per the design
    /// doc.)
    pub sampled_pairs: u64,
    /// Distinct violating pairs with first/worst/count evidence,
    /// worst-first. Capped at the roster cap; `roster_truncated`
    /// discloses when the episode had more.
    pub roster: Vec<PairwiseRosterEntry>,
    /// True when the episode saw more distinct pairs than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the evidence for one distinct violating pair
/// inside an episode. Serialized field names are wire-stable
/// (`first_frame`, `worst_frame`, `worst_distance`,
/// `violating_frames`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PairwiseRosterEntry {
    /// The ordered pair: lower entity index first.
    pub low: u32,
    pub high: u32,
    /// First violating frame this pair was seen in the episode.
    pub first_frame: u64,
    /// The minimum distance observed for this pair.
    pub worst_distance: f32,
    /// The frame the worst (minimum) distance was seen at.
    pub worst_frame: u64,
    /// How many frames this pair violated within the episode.
    pub violating_frames: u64,
}

/// The `structure_clearance` episode evidence block (`_meta`).
/// Roster entries are ordered pairs, worst first (maximum depth,
/// then earliest frame). `PartialEq` only — the block carries
/// `f32` depths, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StructureEpisodeMeta {
    /// How many DISTINCT violating pairs the episode saw in total
    /// — `roster.len()` plus the pairs the cap dropped. Disclosed
    /// so `_meta` never lies by omission when a crowd exceeds the
    /// cap (`roster_truncated`).
    pub sampled_pairs: u64,
    /// Distinct violating pairs with first/worst/count evidence,
    /// worst-first. Capped at the roster cap; `roster_truncated`
    /// discloses when the episode had more.
    pub roster: Vec<StructureRosterEntry>,
    /// True when the episode saw more distinct pairs than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the evidence for one distinct interpenetrating
/// pair inside an episode. Serialized field names are wire-stable
/// (`first_frame`, `worst_depth`, `worst_frame`, `violating_frames`) —
/// `worst_depth`, NOT pairwise's `worst_distance`: the observation
/// is a shortfall (margin_sum − distance), not a distance, and
/// reusing the distance name would silently invert the reader's
/// arithmetic.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StructureRosterEntry {
    /// The ordered pair: lower entity index first.
    pub low: u32,
    pub high: u32,
    /// First violating frame this pair was seen in the episode.
    pub first_frame: u64,
    /// The maximum penetration depth (margin_sum − distance)
    /// observed for this pair.
    pub worst_depth: f32,
    /// The frame the worst (maximum) depth was seen at.
    pub worst_frame: u64,
    /// How many frames this pair violated within the episode.
    pub violating_frames: u64,
}

/// The `derived_transform_consistency` episode evidence block
/// (`_meta`). Roster entries are single entities, ordered worst
/// first (maximum deviation, then earliest frame). `PartialEq` only
/// — the block carries `f32` deviations, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConsistencyEpisodeMeta {
    /// How many DISTINCT diverging entities the episode saw in
    /// total — `roster.len()` plus the entities the cap dropped.
    /// Disclosed so `_meta` never lies by omission when a crowd
    /// exceeds the cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// Distinct diverging entities with first/worst/count
    /// evidence, worst-first. Capped at the roster cap;
    /// `roster_truncated` discloses when the episode had more.
    pub roster: Vec<ConsistencyRosterEntry>,
    /// True when the episode saw more distinct entities than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the evidence for one distinct diverging
/// entity inside an episode. Serialized field names are
/// wire-stable (`first_frame`, `worst_deviation`, `worst_frame`,
/// `violating_frames`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConsistencyRosterEntry {
    /// The diverging entity's index.
    pub entity: u32,
    /// First violating frame this entity was seen in the episode.
    pub first_frame: u64,
    /// The maximum deviation observed for this entity.
    pub worst_deviation: f32,
    /// The frame the worst (maximum) deviation was seen at.
    pub worst_frame: u64,
    /// How many frames this entity diverged within the episode.
    pub violating_frames: u64,
}

/// The `forbidden_region` episode evidence block (`_meta`). Roster
/// entries are single entities, ordered worst first (maximum
/// penetration depth, then earliest frame). `PartialEq` only — the
/// block carries `f32` depths, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ForbiddenEpisodeMeta {
    /// How many DISTINCT incursive entities the episode saw in
    /// total — `roster.len()` plus the entities the cap dropped.
    /// Disclosed so `_meta` never lies by omission when a crowd
    /// exceeds the cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// Distinct incursive entities with first/worst/count
    /// evidence, worst-first. Capped at the roster cap;
    /// `roster_truncated` discloses when the episode had more.
    pub roster: Vec<ForbiddenRosterEntry>,
    /// True when the episode saw more distinct entities than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// The `entity_stagnation` episode evidence block (`_meta`).
/// Roster entries are per-entity (index + generation), ordered
/// worst first (maximum accrued stuck-span in driver units, then
/// earliest frame). `PartialEq` only — the roster carries `f32`
/// spans, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StagnationEpisodeMeta {
    /// How many DISTINCT stuck entities the episode saw in total —
    /// `roster.len()` plus the entities the cap dropped. Disclosed
    /// so `_meta` never lies by omission when a crowd exceeds the
    /// cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// Distinct stuck entities with first/worst/span evidence,
    /// worst-first (longest stuck). Capped at the roster cap;
    /// `roster_truncated` discloses when the episode had more.
    pub roster: Vec<StagnationRosterEntry>,
    /// True when the episode saw more distinct entities than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the evidence for one distinct incursive
/// entity inside an episode. Serialized field names are
/// wire-stable (`entity`, `first_frame`, `worst_frame`,
/// `worst_depth`, `violating_frames`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForbiddenRosterEntry {
    /// The incursive entity's index.
    pub entity: u32,
    /// First violating frame this entity was seen in the episode.
    pub first_frame: u64,
    /// The maximum penetration depth observed for this entity
    /// (distance to the nearest region face; deeper is worse).
    pub worst_depth: f32,
    /// The frame the worst (maximum) depth was seen at.
    pub worst_frame: u64,
    /// How many frames this entity stayed incursive within the
    /// episode.
    pub violating_frames: u64,
}

/// The `entity_containment` episode evidence block (`_meta`).
/// Roster entries are single entities, ordered worst first
/// (maximum excursion magnitude, then earliest frame). Field
/// names are polarity-neutral (`worst_excursion`) because the
/// value's MEANING flips with `must_stay`: for `inside`, the
/// excursion is ESCAPE distance beyond the box's nearest face
/// (farther is worse); for `outside`, it is PENETRATION depth
/// toward the box's center (deeper is worse). Both are
/// "distance from the required side", larger is worse.
/// `PartialEq` only — the roster carries `f32` magnitudes,
/// which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ContainmentEpisodeMeta {
    /// How many DISTINCT excursive entities the episode saw in
    /// total — `roster.len()` plus the entities the cap dropped.
    /// Disclosed so `_meta` never lies by omission when a crowd
    /// exceeds the cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// Distinct excursive entities with first/worst/count
    /// evidence, worst-first. Capped at the roster cap;
    /// `roster_truncated` discloses when the episode had more.
    pub roster: Vec<ContainmentRosterEntry>,
    /// True when the episode saw more distinct entities than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
    /// The declared polarity, echoed so the evidence is
    /// self-describing: `worst_excursion` means escape distance
    /// for `inside`, penetration depth for `outside`. Optional
    /// only for serde/Default mechanics — every real
    /// containment finding populates it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub must_stay: Option<crate::enums::ContainmentSide>,
    /// How many DISTINCT anchor entities the run observed for
    /// this invariant (the box center's provenance) — typically
    /// a single anchor. Run-wide, not episode-scoped: the
    /// episode engine keys by target entity, so the anchor
    /// tally accumulates over the whole run.
    pub anchors: u64,
}

/// The `tracks` episode evidence block (`_meta`), the
/// containment doctrine transposed to differential leaf
/// agreement: the distinct disagreeing FOLLOWERS with
/// first/worst/count evidence (worst-first, capped,
/// truncation disclosed), the run-wide leader-pool tally, and
/// both leaf paths + the tolerance echoed so the evidence is
/// self-describing. `PartialEq` only — the roster carries
/// `f32` disagreements, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TracksEpisodeMeta {
    /// How many DISTINCT disagreeing followers the episode saw
    /// in total — `roster.len()` plus the entities the cap
    /// dropped. Disclosed so `_meta` never lies by omission
    /// when a crowd exceeds the cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// Distinct disagreeing followers with first/worst/count
    /// evidence, worst-first. Capped at the roster cap;
    /// `roster_truncated` discloses when the episode had more.
    pub roster: Vec<TracksRosterEntry>,
    /// True when the episode saw more distinct entities than
    /// the roster cap admits — disclosed truncation, never
    /// silent subsampling.
    pub roster_truncated: bool,
    /// How many DISTINCT leader entities the run observed for
    /// this invariant (the agreement reference's provenance) —
    /// the closest-leader pool. Run-wide, not episode-scoped:
    /// the episode engine keys by follower entity, so the
    /// leader tally accumulates over the whole run.
    pub leaders: u64,
    /// The follower side's leaf, echoed (selector-marker /
    /// `all` + reflect path) so the evidence is
    /// self-describing.
    pub follower_leaf: String,
    /// The leader side's leaf, echoed.
    pub leader_leaf: String,
    /// The declared agreement band, echoed.
    pub tolerance: f32,
}

/// One roster entry: the evidence for one distinct disagreeing
/// follower inside an episode. Serialized field names are
/// wire-stable (the containment roster's, with
/// `worst_disagreement` naming the measured quantity).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TracksRosterEntry {
    /// The disagreeing follower's index.
    pub entity: u32,
    /// First violating frame this follower was seen in the
    /// episode.
    pub first_frame: u64,
    /// The maximum disagreement beyond the band observed for
    /// this follower (farther from the closest leader is
    /// worse).
    pub worst_disagreement: f32,
    /// The frame the worst (maximum) disagreement was seen at.
    pub worst_frame: u64,
    /// How many frames this follower stayed disagreeing within
    /// the episode.
    pub violating_frames: u64,
}

/// One roster entry: the evidence for one distinct excursive
/// entity inside an episode. Serialized field names are
/// wire-stable (`entity`, `first_frame`, `worst_frame`,
/// `worst_excursion`, `violating_frames`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ContainmentRosterEntry {
    /// The excursive entity's index.
    pub entity: u32,
    /// First violating frame this entity was seen in the episode.
    pub first_frame: u64,
    /// The maximum excursion magnitude observed for this entity
    /// (escape distance for `inside`, penetration depth for
    /// `outside`; farther from the required side is worse).
    pub worst_excursion: f32,
    /// The frame the worst (maximum) excursion was seen at.
    pub worst_frame: u64,
    /// How many frames this entity stayed excursive within the
    /// episode.
    pub violating_frames: u64,
}

/// One roster entry: the evidence for one distinct stuck entity
/// inside an episode. `stuck_span` is the entity's accrued
/// stuck-span in DRIVER-LEAF UNITS (its personal soak measure,
/// frozen when its stint ended by change or despawn). Serialized
/// field names are wire-stable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StagnationRosterEntry {
    /// The stuck entity's index.
    pub entity: u32,
    /// The entity's generation — slot recycling must never weld
    /// a successor to its predecessor's stint.
    pub generation: u32,
    /// First sampled frame this entity was stuck in the episode.
    pub first_frame: u64,
    /// Last sampled frame this entity remained stuck in the
    /// episode (its stint's end: change, despawn, or run end).
    pub last_frame: u64,
    /// The entity's accrued stuck-span in driver-leaf units.
    pub stuck_span: f32,
    /// How many sampled frames this entity was stuck.
    pub stuck_frames: u64,
}

/// The `occupancy_cap` episode evidence block (`_meta`). Roster
/// entries are the WITNESSING entities only (those whose
/// self-inclusive neighborhood count exceeded cap), per-entity
/// with index + generation, ordered worst first (maximum
/// witnessed count, then earliest frame). `PartialEq` only —
/// the block carries `f32` radii, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OccupancyEpisodeMeta {
    /// How many DISTINCT witnessing entities the episode saw in
    /// total — `roster.len()` plus the witnesses the cap
    /// dropped. Disclosed so `_meta` never lies by omission when
    /// a crowd exceeds the roster cap (`roster_truncated`).
    pub sampled_entities: u64,
    /// The crowd radius the episode was judged within (echoed so
    /// the evidence is self-describing without the scenario at
    /// hand).
    pub radius: f32,
    /// The cap the witnessed counts were compared against
    /// (self-inclusive counting).
    pub cap: u32,
    /// Distinct witnessing entities with first/worst/count
    /// evidence, worst-first (highest witnessed crowd count).
    /// Capped at the roster cap; `roster_truncated` discloses
    /// when the episode had more.
    pub roster: Vec<OccupancyRosterEntry>,
    /// True when the episode saw more distinct witnesses than the
    /// roster cap admits — disclosed truncation, never silent
    /// subsampling.
    pub roster_truncated: bool,
}

/// The `eventually_enters` miss evidence block (`_meta`). Carried
/// by a fired miss finding — under the gating name, or the
/// warn-only advisory name (`eventually_enters_advisory`) when the
/// invariant declared `warn_only: true` (same evidence, different
/// name; the block is identical either way). The effective window
/// is echoed in every finding: a miss judgment is meaningless
/// without the window it judged, and a defaulted window is a
/// printed fact, never an assumption. `PartialEq` only — the block
/// carries `f32` distances, which have no total `Eq`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EventuallyEntersMissMeta {
    /// Effective window bounds in frame-clock seconds — the
    /// authoring `after_s`/`before_s` resolved (defaults: 0.0 and
    /// the run duration). Echoed verbatim in the finding detail
    /// too.
    pub after_s: f32,
    pub before_s: f32,
    /// Distinct entities that accrued an obligation within the
    /// window (order-scoped form only — one entry per entity
    /// matching `order_selector` at an in-window frame). `None`
    /// for the no-order form, whose obligation is collective:
    /// SOME selected entity must enter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub obligated_entities: Option<u64>,
    /// The entities the miss is about, nearest-first (smallest
    /// region-distance first — closest to having satisfied): the
    /// NEVER-ENTERING obligated entities for the order-scoped
    /// form, or the single nearest-approaching observed entity
    /// for the no-order form (an approach-less record — all NaN
    /// in the window — is still a witness, sorted after every
    /// measured one). Capped at the roster cap;
    /// `roster_truncated` discloses when the miss crowd exceeded
    /// it.
    pub roster: Vec<EventuallyEntersMissRosterEntry>,
    /// True when the order-scoped miss had more never-entering
    /// obligated entities than the roster cap admits — disclosed
    /// truncation, never silent subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the triage evidence for one entity a miss is
/// about. Serialized field names are wire-stable (`entity`,
/// `nearest_distance`, `nearest_frame`, `last_position`,
/// `last_frame`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EventuallyEntersMissRosterEntry {
    /// The entity's index.
    pub entity: u32,
    /// The smallest region-distance this entity reached over
    /// judged in-window frames (0.0 would BE an entry, so a
    /// value-bearing roster entry carries a positive number).
    /// `None` when the record folded NO finite sample — every
    /// observed translation was NaN in the judgment window, so
    /// there is no approach distance to cite (`finite_transforms`
    /// owns that finding; this field refuses to invent one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_distance: Option<f32>,
    /// The frame the nearest approach was seen at. `None` on the
    /// same all-NaN story as `nearest_distance`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub nearest_frame: Option<u64>,
    /// The entity's position at its last observed in-window
    /// frame — the "where did it end up" triage anchor.
    /// `None` when the last observation was non-finite (the
    /// same NaN honesty as `nearest_distance`; `finite_transforms`
    /// owns the corruption finding).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_position: Option<[f32; 3]>,
    /// The last in-window frame the entity was observed at.
    pub last_frame: u64,
}

/// The `action_effect` miss evidence block (`_meta`). Carried by a
/// fired miss finding (gating name only this slice — no advisory
/// companion per the grammar lock). The action frame, the effective
/// window, and the scope/ambient posture are echoed because a miss
/// judgment is meaningless without the obligation it judged.
/// `PartialEq` only — the roster carries `f32` magnitudes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionEffectMissMeta {
    /// The authored injection frame that opened the obligation
    /// window (the action's `frame` verbatim).
    pub action_frame: u64,
    /// The window width in driver-leaf units, verbatim from
    /// authoring (`window_s`).
    pub window_s: f32,
    /// Distinct entities obligated at the action frame (the
    /// scoped_to match, bound once at window-open).
    pub obligated_entities: u64,
    /// Which observable form the obligation judged — the tag
    /// string ("leaf" / "vector" / "region") plus the form's
    /// direction posture in one sentence ("increasing",
    /// "decreasing", the vector echoed, or
    /// "toward"/"away" the region center).
    pub observable: String,
    /// True when ambient subtraction was applied (the drift
    /// estimate was divided out before the direction check).
    pub ambient_subtracted: bool,
    /// The never-satisfied roster, worst-first (closest to having
    /// satisfied: the entity that came nearest its obligation
    /// leads). Capped; `roster_truncated` discloses.
    pub roster: Vec<ActionEffectMissRosterEntry>,
    /// True when the miss crowd exceeded the roster cap —
    /// disclosed truncation, never silent subsampling.
    pub roster_truncated: bool,
}

/// One roster entry: the best-achieved evidence for one
/// never-satisfied obligated entity, in the DECLARED direction.
/// "Best in the declared direction" means the value the judgment
/// wanted maximized: the advancing dot product (vector form), the
/// extreme net leaf delta (leaf form), or the extreme net
/// distance change (region form — smallest distance reduction for
/// "toward", smallest distance growth for "away"). Serialized
/// field names are wire-stable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionEffectMissRosterEntry {
    /// The entity's index.
    pub entity: u32,
    /// The entity's generation — slot recycling must never weld
    /// a successor to its predecessor's obligation.
    pub generation: u32,
    /// The best value achieved in the declared direction over
    /// in-window frames. `None` when NO finite in-window
    /// observation existed (leaf unresolvable every frame, or
    /// every translation NaN — the owning oracle reports the
    /// underlying condition; this field refuses to invent one).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_value: Option<f32>,
    /// The in-window frame the best value was achieved at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_frame: Option<u64>,
    /// The last in-window frame the entity was observed at.
    /// `None` when the entity never folded a record — a roster
    /// row for a never-sampled obligation must not fabricate a
    /// sighting (LOW-2: the old `unwrap_or(0)` could only lie).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_frame: Option<u64>,
}

/// One roster entry: the evidence for one distinct WITNESSING
/// entity inside an episode — an entity whose self-inclusive
/// neighborhood count exceeded cap. Serialized field names are
/// wire-stable (`entity`, `generation`, `first_frame`,
/// `worst_frame`, `worst_count`, `violating_frames`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OccupancyRosterEntry {
    /// The witnessing entity's index.
    pub entity: u32,
    /// The entity's generation — slot recycling must never weld
    /// a successor to its predecessor's stint.
    pub generation: u32,
    /// First violating frame this entity witnessed a crowd.
    pub first_frame: u64,
    /// The maximum self-inclusive neighborhood count observed
    /// for this entity within the episode (the worst crowd it
    /// witnessed; larger is worse).
    pub worst_count: u32,
    /// The frame the worst (maximum) count was seen at.
    pub worst_frame: u64,
    /// How many frames this entity witnessed an over-cap crowd
    /// within the episode.
    pub violating_frames: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn violation_meta_serializes_as_underscore_meta() {
        // The design doc pins the JSON key as `_meta`; the field name
        // in Rust is `meta`. Verify the wire format.
        let entry = crate::state::ViolationEntry {
            rule: crate::rules::Rule::FrozenWorld.into(),
            target: "world".to_string(),
            first_frame: 12,
            last_frame: 180,
            count: 1,
            detail: "no Transform change for 180 frames — soft-lock?".to_string(),
            last_detail: "no Transform change".to_string(),
            meta: Some(ViolationMeta {
                stepping: Some(true),
                pairwise_episode: None,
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
            }),
            issue: None,
        };
        let json = serde_json::to_string(&entry).unwrap();
        assert!(json.contains("\"_meta\""), "wire key must be _meta: {json}");
        let back: crate::state::ViolationEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, entry);
    }

    #[test]
    fn violation_without_meta_stays_verbatim_and_back_compatible() {
        // Old reports carry no `meta`: deserializing them must keep working
        // (serde `default`), and serialization must not add keys.
        let old_json = r#"{
            "rule": "frozen_world",
            "target": "world",
            "first_frame": 12,
            "last_frame": 180,
            "count": 1,
            "detail": "no Transform change for 180 frames",
            "last_detail": "no Transform change"
        }"#;
        let entry: crate::state::ViolationEntry = serde_json::from_str(old_json).unwrap();
        assert!(entry.meta.is_none());
        let reserialized = serde_json::to_string(&entry).unwrap();
        assert!(!reserialized.contains("_meta"));
    }

    // ------------------------------------------------------------------
    // IR layer (SurfaceEntry / ContextWitness / Evidence / grades /
    // findings). Types + serialization; the Leafwing reconcile is the
    // producer.
    // ------------------------------------------------------------------

    fn entry(grade: ProvenanceGrade, evidence: Vec<Evidence>) -> SurfaceEntry {
        SurfaceEntry {
            input: "KeyW".to_string(),
            grade,
            action_label: None,
            context: ContextWitness::Boot,
            evidence,
            mutable: false,
            profile: Some(BuildProfile::Debug),
            notes: vec![],
        }
    }

    #[test]
    fn surface_entry_round_trips_through_json() {
        let e = SurfaceEntry {
            input: "KeyW".to_string(),
            grade: ProvenanceGrade::ManagerPipelineOk,
            action_label: Some("MoveUp".to_string()),
            context: ContextWitness::Boot,
            evidence: vec![
                Evidence::DeclaredIn {
                    source_kind: "leafwing_input_map".to_string(),
                },
                Evidence::TapObserved {
                    stage: crate::discovery::provenance::TAP_STAGE_MANAGER_PIPELINE.to_string(),
                },
            ],
            mutable: false,
            profile: Some(BuildProfile::Debug),
            notes: vec!["probed at one point only".to_string()],
        };
        let json = serde_json::to_string(&e).unwrap();
        let back: SurfaceEntry = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn context_witness_round_trips_with_its_wire_tag() {
        let json = serde_json::to_string(&ContextWitness::Boot).unwrap();
        assert_eq!(json, "{\"kind\":\"boot\"}");
        let back: ContextWitness = serde_json::from_str(&json).unwrap();
        assert_eq!(back, ContextWitness::Boot);
    }

    #[test]
    fn evidence_round_trips_every_variant() {
        let evidences = vec![
            Evidence::TapObserved {
                stage: crate::discovery::provenance::TAP_STAGE_MANAGER_PIPELINE.to_string(),
            },
            Evidence::DeclaredIn {
                source_kind: "leafwing_input_map".to_string(),
            },
        ];
        for e in evidences {
            let json = serde_json::to_string(&e).unwrap();
            let back: Evidence = serde_json::from_str(&json).unwrap();
            assert_eq!(back, e);
        }
    }

    #[test]
    fn build_profile_records_current_and_round_trips() {
        // `current()` is cfg-derived: whatever this test binary runs
        // as, the value must round-trip and both wire names are
        // pinned.
        assert_eq!(
            serde_json::to_string(&BuildProfile::Debug).unwrap(),
            "\"debug\""
        );
        assert_eq!(
            serde_json::to_string(&BuildProfile::Release).unwrap(),
            "\"release\""
        );
        let cur = BuildProfile::current();
        let back: BuildProfile =
            serde_json::from_str(&serde_json::to_string(&cur).unwrap()).unwrap();
        assert_eq!(back, cur);
    }

    #[test]
    fn grade_is_consistent_requires_matching_evidence_shape() {
        let declared = || Evidence::DeclaredIn {
            source_kind: "leafwing_input_map".to_string(),
        };
        let tapped = || Evidence::TapObserved {
            stage: crate::discovery::provenance::TAP_STAGE_MANAGER_PIPELINE.to_string(),
        };
        // FALSE table: each grade with evidence of the WRONG shape
        // (or none at all) is inconsistent — the grade is lying
        // about how it was earned.
        let wrong_shape = vec![
            (ProvenanceGrade::Declared, Vec::new()),
            // An intent-tap is not a declaration.
            (ProvenanceGrade::Declared, vec![tapped()]),
            (ProvenanceGrade::ManagerPipelineOk, Vec::new()),
            // A declaration is not an intent-tap.
            (ProvenanceGrade::ManagerPipelineOk, vec![declared()]),
        ];
        for (grade, evidence) in wrong_shape {
            let e = entry(grade, evidence);
            assert!(
                !e.grade_is_consistent(),
                "{grade:?} with mismatched evidence must be inconsistent"
            );
        }
        // TRUE table: each grade WITH its required evidence shape;
        // extra evidence never breaks consistency.
        let right_shape = vec![
            (ProvenanceGrade::Declared, vec![declared()]),
            (ProvenanceGrade::ManagerPipelineOk, vec![tapped()]),
            (
                ProvenanceGrade::ManagerPipelineOk,
                vec![declared(), tapped()],
            ),
        ];
        for (grade, evidence) in right_shape {
            let e = entry(grade, evidence);
            assert!(
                e.grade_is_consistent(),
                "{grade:?} with its required evidence must be consistent"
            );
        }
    }

    #[test]
    fn context_witness_describe_never_empty() {
        // Refusal-over-silence: a report always says which context.
        assert!(!ContextWitness::Boot.describe().trim().is_empty());
    }

    #[test]
    fn discovery_finding_round_trips_and_kinds_are_snake_case() {
        let finding = DiscoveryFinding {
            kind: DiscoveryFindingKind::DeclaredButDead,
            input: "KeyF".to_string(),
            detail: "declared in InputMap but no probe or tap evidence at boot".to_string(),
        };
        let json = serde_json::to_string(&finding).unwrap();
        assert!(json.contains("\"declared_but_dead\""), "{json}");
        let back: DiscoveryFinding = serde_json::from_str(&json).unwrap();
        assert_eq!(back, finding);
        // Every kind pins its wire name (the disagreement channel's
        // vocabulary is contract).
        for (kind, wire) in [
            (DiscoveryFindingKind::DeclaredButDead, "declared_but_dead"),
            (
                DiscoveryFindingKind::ContextUnverified,
                "context_unverified",
            ),
        ] {
            let kj = serde_json::to_string(&kind).unwrap();
            assert_eq!(kj, format!("\"{wire}\""));
            let back: DiscoveryFindingKind = serde_json::from_str(&kj).unwrap();
            assert_eq!(back, kind);
        }
    }
}
