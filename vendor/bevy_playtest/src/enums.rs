//! Type-safe enums replacing stringly-typed fields.
//!
//! All enums use `#[serde(rename_all = "...")]` so JSON serialization
//! is stable across releases.

use serde::{Deserialize, Serialize};

/// Bot types (chaos and synthetic_keyboard only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotType {
    Chaos,
    SyntheticKeyboard,
}

impl std::fmt::Display for BotType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::Chaos => "chaos",
            Self::SyntheticKeyboard => "synthetic_keyboard",
        };
        f.write_str(s)
    }
}

/// Invariant rule types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InvariantRule {
    NodesInBounds,
    ComponentCheck,
    ResourceCheck,
    StagnantResource,
    PairwiseSeparation,
    StructureClearance,
    DerivedTransformConsistency,
    ForbiddenRegion,
    SpawnSafety,
    EntityStagnation,
    OccupancyCap,
    EventuallyEnters,
    EntityContainment,
    Tracks,
    GrowingSince,
    Response,
    Stays,
    DeclaredReset,
    ActionEffect,
    DanglingEntityRef,
}

impl InvariantRule {
    /// The finding rule this invariant reports under (same name).
    pub fn as_rule(self) -> crate::rules::Rule {
        crate::rules::Rule::from_name(&self.to_string())
            .expect("every invariant rule has a finding rule of the same name")
    }
}

impl std::fmt::Display for InvariantRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NodesInBounds => f.write_str("nodes_in_bounds"),
            Self::ComponentCheck => f.write_str("component_check"),
            Self::ResourceCheck => f.write_str("resource_check"),
            Self::StagnantResource => f.write_str("stagnant_resource"),
            Self::PairwiseSeparation => f.write_str("pairwise_separation"),
            Self::StructureClearance => f.write_str("structure_clearance"),
            Self::DerivedTransformConsistency => f.write_str("derived_transform_consistency"),
            Self::ForbiddenRegion => f.write_str("forbidden_region"),
            Self::SpawnSafety => f.write_str("spawn_safety"),
            Self::EntityStagnation => f.write_str("entity_stagnation"),
            Self::OccupancyCap => f.write_str("occupancy_cap"),
            Self::EventuallyEnters => f.write_str("eventually_enters"),
            Self::EntityContainment => f.write_str("entity_containment"),
            Self::Tracks => f.write_str("tracks"),
            Self::GrowingSince => f.write_str("growing_since"),
            Self::Response => f.write_str("response"),
            Self::Stays => f.write_str("stays"),
            Self::DeclaredReset => f.write_str("declared_reset"),
            Self::ActionEffect => f.write_str("action_effect"),
            Self::DanglingEntityRef => f.write_str("dangling_entity_ref"),
        }
    }
}

/// Comparison operators with ONE semantics everywhere.
/// Wire format: `lt`, `le`, `gt`, `ge`, `equals`, `ne` (plus the legacy
/// aliases `below` = `le`, `above` = `ge`, `eq` = `equals`; all inclusive
/// boundaries).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckOp {
    Lt,
    #[serde(alias = "below")]
    Le,
    Gt,
    #[serde(alias = "above")]
    Ge,
    #[serde(alias = "eq")]
    Equals,
    Ne,
}

/// Relative+absolute tolerance so integer-valued counters compare
/// exactly and large floats don't need bit-equality (`overall<0 iff
/// fail` must hold at exact boundaries).
fn approx_eq(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

impl CheckOp {
    /// Single source of truth for numeric comparison.
    pub fn holds(self, cur: f64, thr: f64) -> bool {
        match self {
            Self::Lt => cur < thr,
            Self::Le => cur <= thr,
            Self::Gt => cur > thr,
            Self::Ge => cur >= thr,
            Self::Equals => approx_eq(cur, thr),
            Self::Ne => !approx_eq(cur, thr),
        }
    }
    pub fn symbol(self) -> &'static str {
        match self {
            Self::Lt => "<",
            Self::Le => "<=",
            Self::Gt => ">",
            Self::Ge => ">=",
            Self::Equals => "==",
            Self::Ne => "!=",
        }
    }
}

impl std::fmt::Display for CheckOp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.symbol())
    }
}

/// Playtest report status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlaytestStatus {
    Pass,
    Fail,
    Crash,
}

impl std::fmt::Display for PlaytestStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Crash => "crash",
        };
        f.write_str(s)
    }
}

impl From<PlaytestStatus> for String {
    fn from(s: PlaytestStatus) -> Self {
        s.to_string()
    }
}

/// Target selector for invariants: which entities the rule applies to.
/// Kept as an enum for wire-format forward compatibility.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetSelector {
    /// Apply to all entities with a Transform component (zero-annotation
    /// path: no bevy_playtest-specific code in the game needed).
    #[default]
    All,
    /// Apply to every entity that has the component named by `name`,
    /// resolved against the GAME's own `TypeRegistry` at run time
    /// (engine components included — e.g. `Camera3d` selects the player
    /// camera without any game-side annotation). The name may be a
    /// registered type path (e.g. `bevy_camera::camera::Camera3d`) or
    /// a short path (final segment, e.g. `Camera3d`) when it is
    /// unambiguous; an ambiguous short name rejects at load because a
    /// silent pick would check a different component than the author
    /// intended.
    WithComponent {
        /// Registered component type name.
        name: String,
    },
    /// Apply to every entity that has ANY of the components named
    /// in `names` — the marker-UNION form (dogfood poll, four seats'
    /// demand): each name resolves through the same full-path /
    /// unambiguous-short-path walk as `with_component`, and the
    /// selected set is the UNION of the resolved archetype sets.
    /// Loud-failure doctrine (union-or-nothing): an empty list
    /// rejects at validation; any name that fails to resolve —
    /// unknown, or an ambiguous short name — rejects the WHOLE
    /// scenario at load naming the offender, because silently
    /// dropping it would check a different population than the
    /// author intended. Rule features that resolve a path or
    /// variant against the selector's component (watch_path,
    /// leaf_where, variant_any) demand it resolve on EVERY named
    /// component, same union-or-nothing rejection.
    WithComponentAny {
        /// Registered component type names (len >= 1, validated).
        names: Vec<String>,
    },
}

impl TargetSelector {
    /// The component names this selector scopes by, in authored
    /// order — `Some(&[name])` for `WithComponent`, `Some(names)`
    /// for `WithComponentAny`, `None` for `All`. THE single
    /// semantic point for name-based handling: every `matches!`/
    /// `if let` gate that branches on "is this selector
    /// component-scoped?" routes through here, so a future variant
    /// cannot silently fork the bookkeeping lifecycle the way a
    /// `matches!` on one variant would (the four nodes_in_bounds
    /// lifecycle gates — driver WatchedInvariants init, the
    /// recorder filter, the audit tier test, held's routing — are
    /// the house case study: each was invisible to exhaustiveness
    /// checking until routed through this accessor).
    pub fn component_names(&self) -> Option<&[String]> {
        match self {
            Self::All => None,
            Self::WithComponent { name } => Some(std::slice::from_ref(name)),
            Self::WithComponentAny { names } => Some(names),
        }
    }

    /// Deterministic rendering for reports and error strings:
    /// the authored name(s), joined with `|` for unions — never
    /// the "?"/"all" fallback (a `?` leaf on a component-scoped
    /// rule is disclosure degradation).
    pub fn render(&self) -> String {
        match self.component_names() {
            None => "all".to_string(),
            Some([one]) => one.clone(),
            Some(many) => many.join("|"),
        }
    }
}

/// Containment polarity for `entity_containment` invariants
/// (judgement layer, agreement/relative-frame family): which side
/// of the anchored box the selected entities must stay on. The
/// polarity is REQUIRED and explicit — the two anchor use-cases
/// are opposite obligations (a camera-followed sprite must stay
/// INSIDE the anchor's box; an enemy must stay OUTSIDE the player
/// anchor's box), and a default would silently pick one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ContainmentSide {
    /// Selected entities must stay INSIDE the anchored box (the
    /// follower relation: camera follow, riding, escort zones).
    Inside,
    /// Selected entities must stay OUTSIDE the anchored box (the
    /// exclusion relation: personal-space/solid-overlap, "no
    /// Enemy within 1.1 m of the Player anchor"). Absorbs the
    /// folded solid_overlap scope.
    Outside,
}

impl std::fmt::Display for ContainmentSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Inside => f.write_str("inside"),
            Self::Outside => f.write_str("outside"),
        }
    }
}

/// Spatial read-frame qualifier for `pairwise_separation`
/// (judgement layer, composed-space family): which transform the
/// enumeration reads per selected entity. The polarity-like
/// default question answers itself: `local` preserves every
/// existing pin byte-for-byte (the additive-safety guarantee the
/// v0.27 roundtable banked: root-scoped selectors migrate not at
/// all), while `global` reads the composed `GlobalTransform` —
/// the tier parented games need, because two bodies riding
/// different parents into the same WORLD spot are invisible to a
/// local read (their locals differ), and the reciprocal hole
/// flags coincident locals under differently-posed parents whose
/// worlds are 10 units apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SpatialFrame {
    /// Judge pairs in each entity's LOCAL frame (the historical
    /// behavior): read `Transform.translation()`. Correct for
    /// root-level bodies; meaningless-for-parented ones.
    Local,
    /// Judge pairs in WORLD space: read
    /// `GlobalTransform.translation()` — the composed position
    /// after parent-chain propagation. Bodies lacking a
    /// `GlobalTransform` are "not checkable" (the bounds-recorder
    /// doctrine: carrying the marker but no transform of the
    /// declared frame is an authoring gap, not a game defect).
    Global,
}

impl std::fmt::Display for SpatialFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local => f.write_str("local"),
            Self::Global => f.write_str("global"),
        }
    }
}
