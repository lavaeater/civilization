//! Rule-name registry: all oracle rule names as an enum.
//!
//! Every entry must be emitted by an oracle that exists in this crate,
//! or be reserved for the scenario_error path. Kept as a single declarative
//! list (enum + ALL + name()) so registries cannot drift.

/// Single source of truth: declares the `Rule` enum, the `Rule::ALL`
/// registry slice, and the snake_case `name()` mapping from one list.
macro_rules! declare_rules {
    ($( $(#[$attr:meta])* $variant:ident => $name:literal ),* $(,)?) => {
        /// All oracle rule names as an enum. Ordered by report name (the
        /// order findings sort in), serialized as that name.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Rule {
            $($(#[$attr])* $variant),*
        }

        impl Rule {
            /// All registered rules (derived from the same list as the
            /// enum itself — cannot drift).
            pub const ALL: &[Rule] = &[$($(#[$attr])* Rule::$variant),*];

            /// The string name used in reports (snake_case).
            pub fn name(self) -> &'static str {
                match self {
                    $($(#[$attr])* Rule::$variant => $name),*
                }
            }

            /// Look up a rule by its report name (inverse of `name`).
            pub fn from_name(name: &str) -> Option<Rule> {
                $($(#[$attr])* if name == $name { return Some(Rule::$variant); })*
                None
            }
        }

        impl std::fmt::Display for Rule {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.name())
            }
        }
    };
}

impl PartialOrd for Rule {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// By report name, as findings sorted when rules were strings.
impl Ord for Rule {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name().cmp(other.name())
    }
}

impl Rule {
    /// The report name, as `&str` (same as [`Rule::name`]).
    pub fn as_str(self) -> &'static str {
        self.name()
    }
}

impl serde::Serialize for Rule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// The rule of a finding in a report: a [`Rule`] this build knows, or a
/// name it does not. Findings are always reported under a [`Rule`]; the
/// `Unknown` case only comes from reading a report written by another
/// build (a newer bevy_playtest, or one with other cargo features, whose
/// rules this build does not have), so reading never fails on a rule
/// name and the finding is kept. Ordered by name, serialized as the name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FindingRule {
    Known(Rule),
    Unknown(String),
}

impl FindingRule {
    /// The report name.
    pub fn name(&self) -> &str {
        match self {
            FindingRule::Known(rule) => rule.name(),
            FindingRule::Unknown(name) => name,
        }
    }

    /// The report name (same as [`FindingRule::name`]).
    pub fn as_str(&self) -> &str {
        self.name()
    }

    /// The rule, when this build knows it.
    pub fn known(&self) -> Option<Rule> {
        match self {
            FindingRule::Known(rule) => Some(*rule),
            FindingRule::Unknown(_) => None,
        }
    }
}

impl From<Rule> for FindingRule {
    fn from(rule: Rule) -> Self {
        FindingRule::Known(rule)
    }
}

/// `oracle_error`: a placeholder for building test entries with
/// `..Default::default()`, never emitted that way.
impl Default for FindingRule {
    fn default() -> Self {
        FindingRule::Known(Rule::OracleError)
    }
}

impl PartialOrd for FindingRule {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for FindingRule {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.name().cmp(other.name())
    }
}

impl std::fmt::Display for FindingRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl PartialEq<Rule> for FindingRule {
    fn eq(&self, other: &Rule) -> bool {
        self.known() == Some(*other)
    }
}

/// Lets string comparisons (`entry.rule == "frozen_world"`) keep working.
impl PartialEq<str> for FindingRule {
    fn eq(&self, other: &str) -> bool {
        self.name() == other
    }
}

impl PartialEq<&str> for FindingRule {
    fn eq(&self, other: &&str) -> bool {
        self.name() == *other
    }
}

impl PartialEq<String> for FindingRule {
    fn eq(&self, other: &String) -> bool {
        self.name() == other.as_str()
    }
}

impl serde::Serialize for FindingRule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

impl<'de> serde::Deserialize<'de> for FindingRule {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Ok(match Rule::from_name(&name) {
            Some(rule) => FindingRule::Known(rule),
            None => FindingRule::Unknown(name),
        })
    }
}

impl Rule {
    /// One-line meaning (what invariant of a healthy game this rule
    /// protects).
    pub fn meaning(self) -> &'static str {
        match self {
            Self::FrozenWorld => "Entities must keep changing: a world that stops updating while the game is running is a soft-lock.",
            Self::Panic => "A system panicked during the run (caught by the panic hook).",
            Self::LogError => "Game code logged at error level.",
            Self::LogWarn => "Game code logged at warn level; informational by default, escalate with scenario strict_warnings.",
            Self::LogCaptureLost => "Log capture was OFF for this process (another tracing subscriber, typically DefaultPlugins' LogPlugin, installed first): log_error/log_warn findings are under-reported for every run in this process.",
            Self::LogBridgeLost => "The log→tracing bridge could not be installed (another `log` crate logger already set): events emitted through `log` — bevy's B000x hierarchy validators, wgpu/naga, any log-crate user — are invisible to log_error/log_warn for every run in this process.",
            Self::LogLevelTampered => "The `log` crate's max level was lowered mid-run while the harness bridge owned the logger (a foreign `set_max_level`): log_error/log_warn findings are under-reported for the affected ticks. A one-time lowering is repaired within one tick by the harness's re-assert; a persistent one means game code re-blinds every tick.",
            Self::NodesInBounds => "Entity positions stay inside declared play-space bounds.",
            Self::ComponentCheck => "An authored-intent check: a numeric field on a reflected component must satisfy the declared comparison across the selected entities (always, or eventually within a deadline).",
            Self::ResourceCheck => "An authored-intent check: a numeric field on a reflected resource must satisfy the declared comparison (always, or eventually within a deadline) — the resource sibling of component_check: game-wide state like scores, economies and cooldowns.",
            Self::StagnantResource => "Rate-form liveness: a watched numeric leaf on a reflected resource must change at least once per window of game time while a declared driver leaf strictly advances — constant scoreboards on a running clock are livelocks, not gameplay.",
            Self::PairwiseSeparation => "Coincident-bodies spatial oracle: every pair of selected entities (via a with_component selector) must stay at least min_distance apart; violating frames fold into episodes, and only an episode that soaks past window_s (in driver units) becomes a finding — sub-soak overlaps are transient fly-bys, not bugs.",
            Self::ForbiddenRegion => "Declarative no-go zone: a selected entity's Transform translation must not linger inside an author-declared box region; inside-frames fold into incursion episodes, and only an episode that soaks past window_s (in driver units) becomes a finding with entry frame and position — sub-soak incursions are transient fly-bys, not bugs.",
            Self::DerivedTransformConsistency => "Compositional identity over Bevy's derived Transform relationship: every parented entity's GlobalTransform must equal the parent's GlobalTransform composed with its own Transform, both read at the same settled frame — stale or foreign-written globals (sprites frozen at identity under a moving parent) are state bugs, folded into episodes that must persist past a window_s soak. Promoted to gating (fail-power) on flip-test evidence: the multi-child pile-up fixture comes out RED with the defect present and GREEN with it absent, and the rotating/scaling hierarchy stays coherent — the rule earned trust by demonstrating the discrimination, not by optimism (proposal §2).",
            Self::EntityStagnation => "Per-entity rate-form liveness (judgement layer, second vocabulary): each selected entity's watched reflect path must not stay digest-constant while the driver leaf advances — entity-scoped livelocks (a guest queued forever at a demolished ride, `waited` frozen while the park clock runs) are invisible to every flat oracle. Entities leave the stuck set on any scoped change or on despawn (turnover is acquittal, never a refund); the still-stuck set is sampled every sampling_s of driver advance, folded into a shared-timeline episode per invariant, and only an episode soaking past window_s (driver-leaf units) becomes a finding with a capped per-guest _meta roster.",
            Self::HierarchyAbsent => "A derived_transform_consistency rule found no parented entities over the whole run: no hierarchy, no identity to check. Informational, not vacuous — a flat world is a coherent scene the rule simply cannot judge.",
            Self::UnjudgeableParent => "A derived_transform_consistency rule found a parented entity in scope but its parent was unobservable with a GlobalTransform in at least one judged frame: the compositional identity could not be judged for that subtree. Informational disclosure of an unjudgeable hierarchy, never a silent pass — a world that reads `hierarchy_absent` offered no parented entity to check, a world that reads this note has a parent chain the rule could not read.",
            Self::OccupancyCap => "Local-density spatial oracle (unpromoted, warn-only): more than `cap` selected entities within `radius` of a selected entity's position (count self-inclusive), sustained past a window_s soak — crowds are evidence, never yet a verdict. Findings carry the `unpromoted_rule` mark: the rule has no fail-power claim on record (proposal §8 acceptance table); promotion is a future evidence-gated harness event.",
            Self::EventuallyEnters => "At-least-once region membership (judgement layer, spatial family): a selected entity must enter the declared region at least once inside the declared after_s/before_s window — the pass-side proof an intended traversal (menu → gameplay, door → corridor) actually happens, where forbidden_region is the negative form. Gating: a miss with an extant target flips the run (fly-over scenarios reading green is the false-confidence this rule kills); `warn_only: true` downgrades THIS invariant's findings to the informational advisory name.",
            Self::EntityContainment => "Agreement between two things (judgement layer, agreement/relative-frame family, rung 1): a selected entity must stay inside — or, inverted, outside — an axis-aligned box ANCHORED to another entity's live translation with author-declared half_extents. The anchor MOVES: containment is judged per frame against the anchor's current position, so this is the camera-follow/rider relation forbidden_region cannot express (its box is world-fixed). Absorbs solid_overlap in the outside form: 'no Enemy within 1.1 m of the Player anchor'. Containment-violating frames fold into episodes judged against the window_s soak (driver units), same doctrine as forbidden_region; sub-soak excursions are transient fly-bys.",
            Self::Tracks => "Agreement between two things (judgement layer, agreement/relative-frame family, rung 2 — the differential relation): a follower entity's numeric leaf must agree with a leader entity's numeric leaf within `tolerance`, judged per frame; disagreement frames fold into episodes soaked by window_s (driver units), and a catch-up inside the window is a legal fly-by lag, not a bug. The self-pair form — follower and leader the SAME entity, leaves differing — is the pile discriminator's native shape: the composed axis (GlobalTransform) must track the local axis (Transform), so a subtree frozen at identity while its locals advance is an unbounded disagreement. Multi-leader is closest-leader pooling (agreeing with any leader is agreeing); never-resolving either side is gating vacuity.",
            Self::GrowingSince => "Sustained elevation is the soft-lock signature (judgement layer, L4 temporal family): a watched numeric leaf on a reflected resource must not RISE above its pre-growth resting baseline by more than `tolerance` and STAY elevated — growth episodes that persist (or drain only past window_s of driver advance) are backlogs that never drain, the slow monotonic counter a flat threshold pin cannot distinguish from a spike. Fly-by bobbles that return to baseline within the window are transient, discarded. A leaf that never rises is the clean verdict, never vacuous.",
            Self::Response => "Armed demand must be serviced (judgement layer, L4 temporal family): when a watched numeric leaf on a reflected resource rises above `arm_above`, it must fall by at least `drop` within window_s of driver advance — demand without service is the livelock a flat pin calls green (the queue that fills and never drains). One finding per unfulfilled arming, signature the worst shortfall; never-armed is green, and the fixture owns the trigger-proof that arming demonstrably happened.",
            Self::Stays => "Once established, the predicate persists (judgement layer, L4 temporal family): when a watched numeric leaf on a reflected resource first satisfies the declared check/value predicate, it must KEEP satisfying it for window_s of driver advance — one false sample inside the window is a finding AT the escape frame, the instant-form evidence (the aim pitch that snaps out of band across a click). The predicate never becoming true across a whole run is vacuous (gating): a stays-rule whose subject never appears verifies nothing.",
            Self::DeclaredReset => "A declared reset carries a restore obligation (judgement layer, L4 temporal family): when a game's monotonic reset counter (a numeric `signal_path` leaf on the same resource) increments, the watched leaf must reach `restore_to` within `tolerance` inside window_s of driver advance — 'fresh rider' rematch resets that rewind the clock but never restore the state are a lie the reset signal itself exposes. One finding per unrestored increment, worst deviation the signature. A signal that never increments is vacuous (gating): the declared reset never happened and the rule judged nothing.",
            Self::ActionEffect => "An injected scripted input opens an obligation window (judgement layer, agreement/relative-frame family rung 3, the causal-attribution vocabulary): entities matching `scoped_to` AT the injection frame become obligated, and within `window_s` each obligated entity's observable — a numeric reflect-path leaf, a world-displacement vector, or a region approach — must move in the declared direction, optionally net of ambient drift (the mean delta of a non-acted reference population, subtracted before the direction check). Per-obligated N-of-N judgment: one never-satisfied obligated entity flips the run, with best-achieved evidence in the declared direction on the miss roster. All three vacuity clauses (action frame never reached, empty obligation scope at the action frame, empty ambient reference population) gate as vacuous_invariant — never silence.",
            Self::EventuallyEntersAdvisory => "An `eventually_enters` finding from an invariant that declared `warn_only: true` — the same evidence under the advisory name, deliberately non-gating. The author's recorded choice, not a harness judgment: information for dense/cautious scenarios. Not reachable without the explicit clause.",
            Self::SpawnSafety => "Archetype-entry spatial oracle: every entity entering the selected archetype — a newborn or a pre-existing entity first acquiring the target component — must be at least min_distance from every anchor selected by min_distance_from, judged once at the entry frame against same-frame anchors (snapshotted post-update); the respawn-ring shape — bodies appearing inside the danger zone — is a state bug at the transition frame, not a transient.",
            Self::DanglingEntityRef => "Lifecycle oracle (judgement layer): every registered reflected game component's Entity fields must point at live entities — a game-owned reference to a despawned entity (the vanished-projectile arrow class) is a state bug the moment it exists, so the sweep is periodic post-update, not transition-driven: the referrer stands still while the world changes around it. Two detection paths, each pinned by its own twin: the engine's own field enumeration (`#[entities]` via map_entities with a RECORDER mapper) and a recursive reflect walk (opaque Entity leaves — Option<Entity>, Vec<Entity>, HashMap values) that sees UNMARKED fields too. Exempt by definition: Entity::PLACEHOLDER (the documented sentinel), engine-owned `bevy::`/`bevy_` types (ChildOf hierarchy state is the engine's bookkeeping), harness `bevy_playtest::` types. Name-only authoring surface: no knobs, no selector, no soak — a dangling ref is not an episode. Zero-taint: the sweep reads reflect clones under &World and keeps ALL bookkeeping outside the world (a Resource would spawn a world entity in bevy 0.20 and shift count_spawned against the digest). Gating; a run that never swept one reflected component instance is vacuous — never a silent pass.",
            Self::StructureClearance => "Variable-margin spatial oracle: every pair of selected entities must stay at least the SUM of their per-entity margins apart — the margins read live from a reflected numeric leaf on each entity (the stored-hull doctrine: one source of truth), optionally restricted to entities whose live enum variant is in the declared variant_any set. The structure-pair interpenetration a flat min_distance cannot scale (per-kind hull radii: a bastion is not a storehouse), with pairwise_separation's episode/soak doctrine verbatim; sub-soak overlaps are transient fly-bys, and a run that never had two checkable entities is vacuous — never a silent pass.",
            Self::FiniteTransforms => "Every entity's Transform holds finite values (no NaN/inf).",
            #[cfg(feature = "render")]
            Self::RenderLiveness => "A structurally live render path: a sim-active run with something to draw should have at least one camera that is enabled and written out; informational — a structural rule, it sees the main-world camera components, never the rendered pixels (a live camera rendering black passes).",
            #[cfg(feature = "screen")]
            Self::ScreenLiveness => "A screen that reflects its simulation: a sim-active run's captured frames should not be bit-identical forever; informational — pixel-hash evidence from a harness-owned capture rig (2D views only; legitimately static screens like menus are a judgment call, not an oracle).",
            #[cfg(feature = "screen")]
            Self::CaptureUnfulfilled => "An authored capture request that never landed: the scenario asked for walkthrough evidence and the run ended without it — a silently vanished capture is missing evidence, never a quiet pass. Names the capture tag and the reason it never landed (no camera, ambiguous cameras, renderless app, or request still in flight at run end).",
            #[cfg(feature = "screen")]
            Self::CaptureClearTrap => "A landed capture that is near-uniform and matches the capture camera's effective clear color: almost certainly the render-target-not-rendering trap — the black-screenshot class where the image came back but the scene did not render into it. Strict uniformity-to-clear-color comparison (quantization tolerance included), never luma-based; opted out per-capture with expect_clear.",
            Self::VacuousRun => "Nothing was ever observable: no entities to check and no inputs emitted — the run proves nothing about the game.",
            Self::VacuousInvariant => "An invariant matched zero entities; the check proves nothing until there is something to check.",
            Self::WindowUnelapsed => "A stagnant_resource window (in driver-leaf units) never elapsed: the driver never advanced past the window over the whole run, so the stagnation verdict is unjudgeable for THIS run — lengthen the run, shrink the window, or accept the note. Informational: a driver that legitimately rests (frozen world aside) is correct behavior, not a failure.",
            Self::ReplayDivergence => "Same scenario + seed run twice must produce identical per-frame fingerprints; divergence means hidden nondeterminism (wall clock, unseeded RNG, unordered iteration).",
            Self::StalledProgress => "A churning world is not a progressing one: the frame loop keeps ticking with no inputs buffered and no observable game-state surface change over a whole window — the world is spinning without doing anything.",
            Self::StalledProgressAdvisory => "A `stalled_progress` window from a scenario that never declared what progress means (no markers, no include_paths, mode auto, require_surface off): the same evidence under the advisory name, deliberately non-gating. Without a declaration the oracle watches only reflected component-type counts, and a window where none of them changes is as often a quiet stretch (walking, aiming, waiting in a menu) as a dead game. Declare markers/include_paths, or set progress.require_surface, to make it gate as `stalled_progress`; strict_warnings makes the advisory itself gate.",
            Self::ProgressSurfaceEmpty => "No game state was verifiable at all during progress monitoring (no reflected game types and no progress markers/resources in scope); progress cannot be assessed. Informational by default — escalate with strict_warnings or progress.require_surface.",
            Self::OracleError => "An oracle itself errored while evaluating (infrastructure failure, not a game bug).",
            Self::ScenarioError => "The scenario itself failed (rejected config) rather than the game misbehaving.",
            Self::ConfigError => "The takeover was rejected before any run: the scenario could not be loaded or validated, or another config error occurred (exit 3). The rejection skeleton report preserves the report-always contract — this artifact is the machine-readable record of why no run happened, so a config rejection is never mistaken for a crash. Never a statement about the game's behavior.",
            Self::LintFinding => "Lint-mode finding: the scenario config failed static validation, or a definite type-resolution error was caught by the lint registry probe (BEVY_PLAYTEST_LINT). Never a statement about a real run's outcome.",
            Self::CursorTeleport => "A scripted click in the legacy teleport form (x/y present) jumped the harness cursor to its authored position, synthesizing a frame delta (raw MouseMotion + CursorMoved) that motion-reader games consume as a player drag. Preserved for compatibility, disclosed loudly: each entry reports the exact jump so a report reader sees what the scenario did. Informational — never gates. The click-in-place form (x/y absent) moves nothing.",
            Self::InputUndelivered => "An injected input press never registered on the engine channel the harness seeds (ButtonInput<KeyCode>/<MouseButton>): the frame after injection, the key/button was neither just_pressed nor pressed. The input went blind between the harness and ButtonInput-reading game code — the classic causes are a missing InputPlugin (or a double registration wiping just_pressed), or game logic consuming and clearing the channel. Informational — never gates: a game reading only raw messages (a chat console) legitimately ignores ButtonInput, so the trace names the channel fact, not a verdict.",
            Self::UnconsumedMessages => "A game-owned Message channel with writer systems but zero reader systems (structural read of every initialized schedule's access sets): dead wiring between systems — the message is written, nothing ever consumes it. Informational: observer-held and exclusive-held consumption is invisible in bevy 0.20, so every blindness withholds the per-channel findings behind an unconsumed_messages_blind memo instead of risking a false accusation.",
            Self::UnconsumedMessagesBlind => "The unconsumed_messages audit found a blindness (observers, exclusive systems, read-all access, uninitialized schedules, or masked names in the build) and withheld its per-channel findings: an observer or &mut World system may read any channel at runtime and bevy 0.20 does not expose their access. The memo names the candidate channels — informational disclosure, never a verdict.",
        }
    }

    /// Whether this rule is informational — reported but
    /// never gating the run status. Derived from the enum so the
    /// registry cannot drift.
    pub fn is_informational(self) -> bool {
        match self {
            Self::LogWarn
            | Self::LogCaptureLost
            | Self::LogBridgeLost
            | Self::LogLevelTampered
            | Self::ProgressSurfaceEmpty
            | Self::StalledProgressAdvisory
            | Self::WindowUnelapsed
            | Self::HierarchyAbsent
            | Self::UnjudgeableParent
            | Self::OccupancyCap
            | Self::CursorTeleport
            | Self::InputUndelivered
            | Self::UnconsumedMessages
            | Self::UnconsumedMessagesBlind
            | Self::EventuallyEntersAdvisory => true,
            #[cfg(feature = "render")]
            Self::RenderLiveness => true,
            #[cfg(feature = "screen")]
            Self::ScreenLiveness => true,
            _ => false,
        }
    }
}

declare_rules! {
    // Core oracles (producible, tested)
    FrozenWorld => "frozen_world",
    Panic => "panic",
    LogError => "log_error",
    LogWarn => "log_warn",
    LogCaptureLost => "log_capture_lost",
    LogBridgeLost => "log_bridge_lost",
    LogLevelTampered => "log_level_tampered",
    NodesInBounds => "nodes_in_bounds",
    FiniteTransforms => "finite_transforms",
    ComponentCheck => "component_check",
    ResourceCheck => "resource_check",
    StagnantResource => "stagnant_resource",

    // Per-injected-input delivery disclosure (B1, roundtable
    // v0.25, cheap tier per the slice owner's disposition):
    // every injected key/mouse press is checked the frame after
    // injection against the harness-seeded ENGINE channel
    // (ButtonInput<KeyCode> / ButtonInput<MouseButton> just_pressed
    // or pressed). Undelivered presses get one informational
    // finding per CODE so a silently input-blind run — the exact
    // class overmind's two-hour misattribution hunt and its
    // still-standing swallowed-click incident both belong to —
    // says so on the report instead of looking inert.
    InputUndelivered => "input_undelivered",

    // Coincident-bodies spatial oracle (judgement layer, slice 1):
    // pairs selected via with_component, folded into episodes,
    // judged against a window_s soak in driver units.
    PairwiseSeparation => "pairwise_separation",

    // Compositional identity over the derived Transform
    // relationship (judgement layer, slice 2): parented entities'
    // GlobalTransform vs parent∘Transform, both sides read at
    // the same settled frame, episodes persisted past a
    // window_s soak.
    DerivedTransformConsistency => "derived_transform_consistency",

    // A forbidden_region rule finding (judgement layer, spatial
    // family): an incursion episode that soaked past window_s.
    ForbiddenRegion => "forbidden_region",
    // Per-entity rate-form liveness (judgement layer, second
    // vocabulary, slice 3): each selected entity's watched path
    // must not stay digest-constant across a window_s soak of
    // driver advance; scoped digests, leaf_where
    // preconditioning, sampled cadence, despawn = acquittal.
    EntityStagnation => "entity_stagnation",

    // Local-density spatial oracle (judgement layer, spatial
    // family): more than `cap` selected entities within `radius`
    // of a SELECTED ENTITY'S position, folded into a union-timeline
    // episode that must soak past window_s. WARN-ONLY by
    // construction — occupancy_cap is the first informational
    // INVARIANT rule: its findings carry the `unpromoted_rule`
    // mark in `_meta` and never flip run status (promotion is a
    // future §2 evidence-gated event, see the acceptance table).
    OccupancyCap => "occupancy_cap",

    // At-least-once region-membership oracle (judgement layer,
    // spatial family): a selected entity must enter the declared
    // region at least once inside the declared window — the
    // PASS-SIDE counterpart of forbidden_region (the no-entry
    // form of the same region machinery). GATING: the anti-
    // fly-over doctrine holds that a run missing the traversal
    // it was declared to prove must not read green; the window
    // defaults to the full run and is printed in every finding.
    // Anti-vacuity inherited absolutely: a selector that never
    // matches (or an order_selector that never matches, when
    // declared) gates as vacuous_invariant — never a silent
    // vacuous HELD.
    EventuallyEnters => "eventually_enters",
    EntityContainment => "entity_containment",

    // Agreement/relative-frame family, rung 2 (judgement
    // layer): the differential relation — a follower
    // entity's leaf must agree with a leader entity's leaf
    // within tolerance. The self-pair form (follower and
    // leader the same entity, leaves differing — composed
    // axis vs local axis) is the pile discriminator's
    // native shape.
    Tracks => "tracks",

    // L4 temporal family (judgement layer, resource-leaf
    // operators): four siblings on the stagnant_resource
    // recorder machinery — episode folds, driver-unit
    // windows, gap/retreat/freeze semantics verbatim.
    //
    // growing_since: sustained elevation above the
    // pre-growth resting baseline is the soft-lock
    // signature (the counter that climbs and never
    // drains); bobbles returning to baseline inside the
    // window are fly-bys, discarded.
    GrowingSince => "growing_since",
    // response: armed demand must be serviced — a rise
    // above arm_above obliges a fall of at least `drop`
    // within window_s; unfulfilled arming = one finding,
    // never-armed = green (trigger-proof is the fixture's).
    Response => "response",
    // stays: once the declared predicate becomes true, it
    // must hold for window_s of driver advance — the
    // escape frame is the instant-form evidence. Never
    // establishing across a whole run is vacuous (gating).
    Stays => "stays",
    // declared_reset: a reset-signal increment carries a
    // restore obligation — the watched leaf must reach
    // restore_to within tolerance inside window_s. A
    // signal that never increments is vacuous (gating).
    DeclaredReset => "declared_reset",

    // action_effect (judgement layer, the agreement/
    // relative-frame family's rung 3, roundtable v0.25 O3
    // lane): an injected scripted input opens an obligation
    // window; entities matching an order-scoped selector AT
    // THE INJECTION FRAME become obligated; within the
    // window each obligated entity's observable (a numeric
    // reflect-path leaf, a world-displacement vector, or a
    // region approach) must move in the declared direction,
    // optionally net of ambient drift (the mean delta of a
    // non-acted reference population). Per-obligated N-of-N
    // judgment at run end; a miss lists the never-satisfied
    // roster with best-achieved evidence. All three vacuity
    // clauses gate as vacuous_invariant, never silence.
    ActionEffect => "action_effect",

    // Advisory vehicle for `eventually_enters` invariants that
    // declared `warn_only: true`: identical evidence, delivered
    // under an INFORMATIONAL name. Registration keeps the
    // status classifier pure (name-keyed): a downgraded finding
    // is warn-only by construction because its RULE NAME is,
    // with no per-target consultation at any gating site (the
    // same no-drift doctrine as occupancy_cap's promption
    // vehicle, in reverse). Subscribers grep for the gating
    // name; the advisory name never flips status.
    EventuallyEntersAdvisory => "eventually_enters_advisory",

    // A derived_transform_consistency rule with zero parented
    // entities over the whole run (judgement layer, slice 2).
    // INFORMATIONAL — deliberately not vacuous_invariant: a flat
    // world is a coherent scene the rule cannot judge, not a
    // misauthored invariant, and a gating vacuity would punish
    // every legitimately hierarchy-free game that scopes the rule.
    HierarchyAbsent => "hierarchy_absent",

    // Anti-false-confidence companion to `hierarchy_absent`: the
    // world DID contain a parented entity matching the invariant's
    // scope, but its parent was never observable with a
    // GlobalTransform over the whole run — the compositional
    // identity could not be judged for that subtree, and the note
    // says so instead of letting a broken hierarchy read as a
    // coherent flat world. Informational: the unobservability is
    // disclosed, never silently green.
    UnjudgeableParent => "unjudgeable_parent",

    // Archetype-entry spatial oracle (judgement layer): entities
    // judged ONCE at the moment they enter the selected archetype
    // (newborn spawn or first component acquisition), against
    // same-frame anchors. No episode, no soak — the rule sees the
    // transition frame only. Judged events defined generation-
    // tracked (id, generation) diff so id reuse cannot forge or
    // hide an entry.
    SpawnSafety => "spawn_safety",

    // Lifecycle oracle (judgement layer, rider G): the
    // dangling-entity-reference sweep. Post-update, every frame,
    // two detection paths over reflect clones (#[entities]
    // map_entities with a RECORDER mapper + the recursive reflect
    // walk), PLACEHOLDER/engine/harness exemptions, ALL
    // bookkeeping driver-loop-local (zero-taint digest twin),
    // gating; never-swept-a-component is gating vacuity.
    DanglingEntityRef => "dangling_entity_ref",

    // Variable-margin spatial oracle (judgement layer, spatial
    // family — the v0.27 structure_clearance build, overmind's
    // first-build filing): every pair of selected entities must
    // keep distance >= the SUM of their PER-ENTITY margins, read
    // live from a reflected numeric leaf on the entity (the
    // HullRadius-at-spawn doctrine — one source of truth, a
    // retune can never silently invalidate scenarios). The
    // optional variant_any clause restricts enumeration to
    // entities whose live enum variant is in the named set —
    // leaf_where's variant-equality generalized to set
    // membership, probe-verified so a variant typo is a
    // lint finding, never a silent "never matches". Motivating
    // defect (proven reachable, RED twin 2de6471): structures
    // founded under a gate that exempts one founding path
    // (vent-anchored extractors) can complete interpenetrating;
    // a flat min_distance cannot express per-kind hull radii,
    // and pairwise_separation over units misses structure pairs.
    // Episode fold + window_s soak (driver units) verbatim from
    // pairwise_separation; observation value = penetration DEPTH
    // (margin_sum - distance), larger-is-worse. Vacuity: a run
    // that never had TWO checkable entities is vacuous_invariant
    // — never a silent pass.
    StructureClearance => "structure_clearance",

    // Structural render-path health (informational; render-liveness
    // feature). A visual game with no working camera is soft-broken,
    // but "renders correctly" cannot be judged structurally — see
    // Rule::meaning and docs/how-to/headless-ci-gpu.md. Compiled out
    // entirely when the feature is off (Rule::ALL shrinks with it).
    #[cfg(feature = "render")]
    RenderLiveness => "render_liveness",

    // Pixel-observed screen health (informational; screen-liveness
    // feature): the successor probe to render_liveness — a
    // harness-owned capture rig reads back what the renderer
    // actually produced and hashes it; a screen that never changed
    // while the simulation claimed activity is surfaced as evidence,
    // never a failure (legitimately static screens exist). Compiled
    // out entirely when the feature is off.
    #[cfg(feature = "screen")]
    ScreenLiveness => "screen_liveness",

    // Authored-capture evidence contract (gating; scenario-captures
    // feature, src/discovery/captures.rs). A scenario author's capture
    // request that never landed is a GATING finding: the walkthrough build
    // exists precisely so captures cannot silently vanish — a dropped
    // capture means missing walkthrough evidence, never a quiet pass.
    #[cfg(feature = "screen")]
    CaptureUnfulfilled => "capture_unfulfilled",

    // Clear-color tripwire (gating; scenario-captures feature): a
    // landed capture that is near-uniform and matches the capture
    // camera's effective clear color is almost certainly the
    // render-target-not-rendering trap — the "black screenshot"
    // class the design memo (D5) mandates the engine catch. Strict
    // uniformity-to-clear-color comparison, never luma-based;
    // opted out per-capture with expect_clear.
    #[cfg(feature = "screen")]
    CaptureClearTrap => "capture_clear_trap",

    // Structural dead-wiring audit (rider H, always-on):
    // a game-owned `Message` channel the game WRITES (a system
    // holding the access WRITE bit on the `Messages<T>` wrapper)
    // but nothing READS (no system holds read-WITHOUT-write on
    // it) — dead wiring between systems, the internal analogue
    // of declared-but-dead input bindings. INFORMATIONAL: the
    // structural read is sound, but observer-held and exclusive-
    // held consumption is invisible in bevy 0.20, so every
    // blindness withholds per-channel findings behind one
    // fail-open disclosure memo (unconsumed_messages_blind).
    // Promotion to gating is a later owner ruling on real-game
    // evidence.
    UnconsumedMessages => "unconsumed_messages",

    // The fail-open half of the unconsumed_messages audit: the
    // per-channel findings were WITHHELD because a blindness is
    // present (observers, exclusive systems, read-all access,
    // uninitialized schedules, masked names — see
    // src/discovery/unconsumed_messages.rs), and the memo names
    // the candidate channels so the report reader knows what
    // COULD be dead wiring, never a silent gap. Informational.
    UnconsumedMessagesBlind => "unconsumed_messages_blind",

    // Vacuity guard: a run where nothing was ever observable.
    VacuousRun => "vacuous_run",

    // Vacuity guard: a single invariant matched zero entities.
    VacuousInvariant => "vacuous_invariant",

    // Post-run elision audit: a stagnant_resource window that never
    // elapsed under the driver's own advance (informational — the
    // 0.14 doctrine that a present-but-frozen driver legitimately
    // passes silently must NOT flip pass->fail).
    WindowUnelapsed => "window_unelapsed",

    // Verification depth.
    ReplayDivergence => "replay_divergence",

    // Progress-liveness oracle (progress.rs): a churning-but-dead world.
    StalledProgress => "stalled_progress",
    // The same evidence when the scenario never said what progress
    // means: the oracle cannot tell a stall from a quiet stretch.
    StalledProgressAdvisory => "stalled_progress_advisory",
    ProgressSurfaceEmpty => "progress_surface_empty",

    // Lint mode (plugin.rs): a config-coherence finding surfaced by
    // `BEVY_PLAYTEST_LINT` — an aggregated scenario validation
    // error or a definite resolution error caught by the registry
    // probe of the booted App. The config is wrong, not the game:
    // lint never says anything about a real run's outcome.
    LintFinding => "lint_finding",

    // Infrastructure errors
    OracleError => "oracle_error",
    ScenarioError => "scenario_error",

    // Load/config rejection (plugin.rs): the takeover exited 3 after
    // failing to load or validate the scenario (or another config
    // error) — the rejection skeleton report exists so the
    // report-always contract holds on EVERY exit path. Carried by
    // the report artifact written before the exit, never stderr
    // alone: the battery parent (and any CI reader) must be able to
    // distinguish "config rejected" from "crashed with no report"
    // without parsing prose.
    ConfigError => "config_error",

    // Cursor-teleport disclosure (driver, scripted clicks): a
    // mouse_clicks entry in the LEGACY teleport form (x/y present)
    // jumped the harness cursor to its authored position, and the
    // synthesized frame delta (raw MouseMotion + CursorMoved.delta)
    // reached motion-reader games as if the player dragged. The
    // behavior is preserved for compatibility — but the hazard is
    // disclosed loudly, never silent: every synthesized teleport
    // delta is reported as an informational finding so a report
    // reader sees the exact jumps the scenario performed. The
    // click-in-place form (x/y absent) produces no teleport and no
    // disclosure. Informational by design: existing scenarios depend
    // on the teleport message set, and the disclosure exists to
    // EXPLAIN, not to gate — authors migrate at their leisure (the
    // alternative click_in_place keyword arrives with the O5 grammar
    // slice). Anchor: doom's Round-2 banked incident (pitch-camera
    // corrupting its own compass bearing when a scripted click's
    // compensating motion was summed as a player drag), ratified as
    // blocker B2 in roundtable v0.25 (13/13).
    CursorTeleport => "cursor_teleport",
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique() {
        let mut sorted: Vec<&str> = Rule::ALL.iter().map(|r| r.name()).collect();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), Rule::ALL.len(), "Duplicate rule names found");
    }

    #[test]
    fn rule_names_valid_format() {
        for &rule in Rule::ALL {
            let name = rule.name();
            assert!(!name.is_empty(), "Empty rule name");
            assert!(
                name.chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()),
                "Invalid rule name format: {name}"
            );
        }
    }

    #[test]
    fn every_rule_has_meaning() {
        for &rule in Rule::ALL {
            assert!(!rule.meaning().is_empty(), "{rule} lacks meaning");
        }
    }
}
