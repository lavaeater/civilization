//! Runtime state resources: violations and metrics.

use crate::choice::Choice;
use crate::rules::Rule;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The type of [`PlaytestReport::progress_samples`], public here
/// because the progress module itself is crate-private.
pub use crate::progress::ProgressSample;

// ---------------------------------------------------------------------------
// Violations — dedup by (rule, target), ordered by first_frame
// ---------------------------------------------------------------------------

/// Canonicalize a violation target for FINGERPRINTING purposes
/// (the sweep's known-bugs DB and the issue DB share this).
/// Relocated from `sweep.rs` (always-compiled home): both the
/// take over-gated sweep and the core `issues` module call it,
/// so it must exist in every feature combination (B1 fold:
/// `cargo check --no-default-features --features in-process`
/// had the issues module reaching into a takeover-gated module).
/// Behavior is byte-for-byte the pre-relocation sweep function.
///
/// Collapses Bevy's per-ENTITY debug targets (`"3v1"` —
/// `{index}v{generation}`) of the two GLOBAL entity oracles
/// (`nodes_in_bounds` / `finite_transforms`) to the literal
/// `"entity"` (indices/generations vary across seeds — the RAW
/// target would fragment one bug into N fingerprints); every
/// other rule keeps its trimmed target verbatim (authored
/// invariants NAME a rule but choose free-form targets).
/// Extend conservatively: a wrong collapse merges two different
/// findings, which breaks every fingerprint gate's core promise.
pub fn canonical_target(rule: &str, target: &str) -> String {
    let trimmed = target.trim();
    // Restrict the collapse to the two GLOBAL oracles that report
    // per-ENTITY targets (`oracles.rs`: `format!("{entity:?}")` for
    // nodes_in_bounds / finite_transforms). Authored invariants
    // NAME a rule but choose free-form targets (the invariant name
    // is the target in `invariant_eval`) — scenario validation
    // REJECTS entity-shaped or `entity`-named nodes_in_bounds
    // invariants precisely so this collapse can never swallow them
    // (see `validate_scenario`): a game-defined target that merely
    // LOOKS entity-like cannot reach this code for those rules.
    if rule != Rule::NodesInBounds.name() && rule != Rule::FiniteTransforms.name() {
        return trimmed.to_string();
    }
    // Bevy's Entity debug format (bevy_ecs 0.20):
    // "{index}v{generation}", e.g. `3v1` (index: u32,
    // generation: u32 — no `#bits` suffix; PLACEHOLDER only in
    // sparse-set debug builds). Both halves must be non-empty
    // ASCII digits. Exact shape match, so near-miss targets never
    // collapse.
    let is_entity_debug = trimmed.split_once('v').is_some_and(|(idx, gen)| {
        !idx.is_empty()
            && !gen.is_empty()
            && idx.bytes().all(|b| b.is_ascii_digit())
            && gen.bytes().all(|b| b.is_ascii_digit())
    });
    if is_entity_debug {
        "entity".to_string()
    } else {
        trimmed.to_string()
    }
}

/// `harness_mode` marker for lint-mode reports. Relocated from
/// `plugin.rs` (always-compiled home): the issues module's mint
/// refuses lint mode by comparing against this constant, and the
/// issues module is core in every feature combination (B1 fold —
/// same seam as [`canonical_target`]). Distinct from
/// `"takeover"` (a real driven run) and `"in_process"` (library
/// API): a lint report is a config-coherence artifact about a
/// scenario — a crash-marked lint report means the GAME crashed
/// at boot, not that the scenario was executed.
pub const HARNESS_MODE_LINT: &str = "lint";

/// A single violation occurrence.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ViolationEntry {
    pub rule: crate::rules::FindingRule,
    pub target: String,
    pub first_frame: u64,
    pub last_frame: u64,
    pub count: u64,
    /// Detail + intent context at FIRST occurrence (reproduction anchor).
    pub detail: String,
    /// Detail at the most recent occurrence (trend/debug).
    pub last_detail: String,
    /// Structured annotation (serialized as `_meta`), present when
    /// the oracle has machine-readable evidence for this finding (e.g.
    /// frozen-world `stepping`). Sits NEXT TO the verbatim
    /// `detail` — never inside it — so consumers parsing details as
    /// raw text are unaffected.
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none", default)]
    pub meta: Option<crate::discovery::surface::ViolationMeta>,
    /// The issue-DB adjudication block (`{id, status}`, additive:
    /// present only when this finding matched a fingerprint in the
    /// run's issues file — open/muted => reported-but-not-gating;
    /// resolved => REOPENED, gating). NEVER suppresses the
    /// finding — annotate-only (memo §2.5). Absent on pre-field
    /// reports and never-matched findings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<crate::issues::IssueMatch>,
}

/// Runtime violation tracker.
#[derive(Clone, Debug, Default)]
pub struct Violations {
    pub entries: BTreeMap<(String, String), ViolationEntry>,
}

impl ViolationEntry {
    /// The issue-DB adjudication block the gate attached to this
    /// violation, if any: `matches("<id>", "<status>")` mirrors
    /// the twins' assertion seam. `None` = no issue matched.
    pub fn issue_matches(&self, id: &str, status: &str) -> bool {
        self.issue
            .as_ref()
            .is_some_and(|m| m.id == id && crate::issues::status_name(&m.status) == status)
    }

    /// Whether this violation's matched issue was a RESOLVED
    /// issue re-sighting (REOPENED — the regression alarm; gates).
    pub fn status_is_reopened(&self) -> bool {
        self.issue
            .as_ref()
            .is_some_and(|m| m.status == crate::issues::IssueStatus::Resolved)
    }
}

impl Violations {
    /// Merge another violation list into this one (post-run
    /// aggregation — e.g. the capture engine's findings joining
    /// the run's list). Takes the donor's entries (draining it);
    /// same-key collisions follow the `report` convention (count
    /// + last-frame/detail extend the existing entry).
    pub fn merge(&mut self, donor: &mut Self) {
        let donor_entries = std::mem::take(&mut donor.entries);
        for ((rule, target), entry) in donor_entries {
            let key = (rule.clone(), target.clone());
            match self.entries.get_mut(&key) {
                Some(existing) => {
                    existing.count += entry.count;
                    existing.last_frame = existing.last_frame.max(entry.last_frame);
                    if existing.last_detail.len() < entry.last_detail.len() {
                        existing.last_detail = entry.last_detail;
                    }
                }
                None => {
                    self.entries.insert(key, entry);
                }
            }
        }
    }

    pub fn report(&mut self, rule: crate::rules::Rule, target: &str, detail: String, frame: u64) {
        let key = (rule.name().to_string(), target.to_string());
        // Details are reported verbatim: consumers (JUnit renderers,
        // dashboards) parse them as raw text.
        let prefixed = detail;
        let entry = self.entries.entry(key).or_insert_with(|| ViolationEntry {
            rule: rule.into(),
            target: target.to_string(),
            first_frame: frame,
            last_frame: frame,
            count: 0,
            detail: prefixed.clone(),
            last_detail: prefixed.clone(),
            meta: None,
            issue: None,
        });
        entry.count += 1;
        entry.last_frame = frame;
        entry.last_detail = prefixed;
    }

    /// Snapshot sorted by first_frame.
    pub fn snapshot(&self) -> Vec<ViolationEntry> {
        let mut v: Vec<ViolationEntry> = self.entries.values().cloned().collect();
        v.sort_by(|a, b| {
            (a.first_frame, &a.rule, &a.target).cmp(&(b.first_frame, &b.rule, &b.target))
        });
        v
    }
}

// ---------------------------------------------------------------------------
// Runtime state resources
// ---------------------------------------------------------------------------

/// Metrics exported in reports.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Metrics {
    pub input_count: u64,
    pub frame_count: u64,
    pub worst_frame_ms: f64,
    pub crash_detected: bool,
}

/// Audit-trail action entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActionEntry {
    pub frame: u64,
    pub source: String,
    pub action: String,
    pub details: Option<String>,
}

/// One per-injected-input DELIVERY trace entry (B1, roundtable
/// v0.25, cheap tier): whether each injected press registered on
/// the engine channel the harness seeds. `Delivered` = the frame
/// after injection, `ButtonInput` showed `just_pressed` or
/// `pressed` for the code. `Undelivered` = neither (the press
/// went blind between harness and ButtonInput-reading game code).
/// `Unresolved` = the run ended before the check frame (a press in
/// the last frame is honestly unresolved, never a false alarm).
/// Statuses about the ENGINE CHANNEL only — a game reading raw
/// messages (a chat console) never appears here as anything but
/// a delivered-to-engine fact; per-reader attribution is the
/// polish tier, deliberately not built.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InputDeliveryStatus {
    /// `ButtonInput` showed the code the frame after injection.
    Delivered,
    /// Neither `just_pressed` nor `pressed` on the check frame.
    Undelivered,
    /// Run ended before the check frame elapsed.
    Unresolved,
}

/// Per-injected-press delivery trace entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InputTraceEntry {
    /// Frame the press was INJECTED on.
    pub frame: u64,
    /// `key` or `mouse_button`.
    pub kind: String,
    /// Canonical code name as authored/bot-labeled (e.g. `KeyW`,
    /// `left`).
    pub code: String,
    /// Delivery status against the harness-seeded engine channel.
    pub status: InputDeliveryStatus,
    /// Human-facing elaboration; `None` on plain `delivered`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Playtest report.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PlaytestReport {
    pub schema_version: u32,
    pub status: crate::enums::PlaytestStatus,
    pub violations: Vec<ViolationEntry>,
    pub metrics: Metrics,
    pub frame_count: u64,
    pub tps: u64,
    pub simulated_duration_s: f64,
    pub wall_time_s: f64,
    pub error: Option<String>,
    pub action_log: Vec<ActionEntry>,
    /// Per-injected-press delivery trace (B1, roundtable v0.25,
    /// cheap tier): one entry per injected key/mouse-button press,
    /// resolved the frame after injection against the harness-seeded
    /// `ButtonInput` channels. See [`InputTraceEntry`].
    ///
    /// `default`: reports written by pre-0.25 artifacts (an older
    /// installed game binary behind the battery) parse cleanly with
    /// an empty trace — absence means "not traced", never
    /// "all delivered".
    #[serde(default)]
    pub input_trace: Vec<InputTraceEntry>,
    pub choices: Vec<Choice>,
    /// Mode that produced this report.
    pub harness_mode: String,
    /// Provenance of the executed scenario: `"file"`, `"builtin_smoke"`, or
    /// `"builtin_battery"` (the zero-config battery literal). Absent for
    /// report stubs that never executed a sourced scenario.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub scenario_source: Option<String>,
    /// Effective parameterization of a parameterized run (preset
    /// name, merged params with per-key layer provenance, applied
    /// bot overrides). Present ONLY when parameterization was
    /// actually involved — absence means "not parameterized",
    /// never "empty parameters" (the additive-field doctrine:
    /// older readers deserialize it as absent, `schema_version`
    /// stays 1).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub effective_params: Option<crate::params::EffectiveParams>,
    /// Whether log capture was active for the producing process.
    /// `Some(false)` = another tracing subscriber won the write-once
    /// global default (typically DefaultPlugins' LogPlugin), so
    /// log_error/log_warn findings are under-reported. The run also
    /// carries an informational `log_capture_lost` violation.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_capture_available: Option<bool>,
    /// Whether the log→tracing bridge (log crate → global tracing
    /// subscriber) was active for the producing process. `Some(false)`
    /// = another `log` crate logger owned the write-once slot, so
    /// `log`-crate events (bevy's B000x hierarchy validators,
    /// wgpu/naga, any log-crate user) are invisible to
    /// log_error/log_warn even though `log_capture_available` may be
    /// `true`. Distinguishes the compound-lost case from
    /// subscriber-loss alone. Absent on stubs and pre-field reports.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub log_bridge_available: Option<bool>,
    /// Whether the scenario's replay verification (the two-pass
    /// determinism check opt-in via `verify_replay: true`) was
    /// actually PERFORMED by the code path that wrote this report.
    /// `None` = verification was not requested (verify_replay
    /// absent/false) or the report is a stub that never ran one.
    /// `Some(false)` = the scenario REQUESTED verification but the
    /// producing path performed only a single pass — an attestation
    /// gap the reader must not silently trust away (a
    /// single-pass-produced report on a verify_replay scenario means
    /// the determinism claim the author wanted was never checked).
    /// `Some(true)` = the two-pass mechanism executed and the per-
    /// frame fingerprint series (plus the opt-in state-digest series)
    /// were compared. It attests PERFORMANCE, not a clean result: a
    /// divergence finding in the report means verification ran and
    /// FOUND the divergence — check status/violations for the
    /// outcome. Absent on stubs and pre-field reports.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub replay_verified: Option<bool>,
    /// Per-frame broadened state digests (opt-in via `record_digest: true`).
    /// Covers entity/archetype counts, Transform/UiTransform translations,
    /// and reflected game resources. Skipped when empty to keep reports
    /// compact for runs that didn't record.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub state_digest: Vec<crate::digest::StateDigest>,
    /// Per-sample progress-liveness series (frame, whole-surface hash,
    /// churn, channel count) recorded when the scenario's
    /// liveness.progress mode is not `off`. Evidence behind every
    /// progress verdict; comparable across runs.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub progress_samples: Vec<ProgressSample>,
    /// Per-invariant pass-side evidence (passing-invariant trace): one
    /// compact object per PASSING resource_check/stagnant_resource
    /// invariant — observed extrema, the margin frame, frames
    /// matched, and eventually/stagnant timing. The pass-side mirror
    /// of the violations list: a comfortable `ge 0` and a
    /// deadline-met-at-frame-299 previously left NO trace on a
    /// passing report. Constant size (no per-frame arrays), default
    /// one entry per passing invariant. Skipped when empty (runs
    /// without resource-tier invariants); additive field — older
    /// readers deserialize it as empty, so `schema_version` stays 1.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub held_invariants: Vec<crate::held::HeldInvariant>,
    /// Fulfilled authored captures (the walkthrough duty): one entry per
    /// capture that landed, ordered by the REQUESTED (settled)
    /// frame — the sort key the scenario determines; the landed
    /// frame is a per-entry field, never the sort order (a GPU-slow
    /// run may land captures out of request order, and ordering
    /// must not vary with it). Absent (empty) on capture-less
    /// runs — the additive-field doctrine; absence means "no
    /// captures authored or none landed", which the run's
    /// violations (if any) distinguish. Capture digests are
    /// INFORMATIONAL ONLY (never verdict input; see
    /// [`ReportCapture`]). Pre-0.30 reports deserialize with an
    /// empty list, so `schema_version` stays 1.
    ///
    /// Attested rows: each entry carries its honest persistence
    /// outcome (`status`), image dimensions, PNG file name, and
    /// — when the run recorded them — the state digest at the
    /// capture's requested frame; see [`ReportCapture`] for the
    /// full attestation contract.
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub captures: Vec<ReportCapture>,
    /// Build profile of the GAME binary that produced this report.
    /// In-process and takeover runs alike stamp the reporting
    /// process's own `cfg!(debug_assertions)` — the report-writing
    /// code lives in the game's binary in both modes, so this is
    /// the game's profile, not the harness library's (cfg-gated
    /// code makes dev-profile behavior differ from release).
    /// Additive, default `None` (absent on stubs and pre-field
    /// reports).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub game_build_profile: Option<crate::discovery::surface::BuildProfile>,
    /// Source-derived chaos keys the battery parent put into this
    /// run's surface via the source scan (`BEVY_PLAYTEST_SOURCE_ROOT`,
    /// or the game crate's runtime `CARGO_MANIFEST_DIR`): the scan's
    /// poison-filtered unique-key set that REPLACED the WASD/arrows
    /// default. `None` means no replacement happened (no scan, a
    /// failed or empty scan, or a backbone-equal scan), not "the scan
    /// found nothing".
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source_derived_keys: Option<Vec<String>>,
    /// Provenance notes from the parent's source scan (poison
    /// filtering, cap drops, unreadable files, unsupported variants).
    /// Present exactly when [`Self::source_derived_keys`] is.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub source_derived_notes: Option<Vec<String>>,
    /// Leafwing declared bindings read from the game's `InputMap`s
    /// during this run (`input-readers` feature; `None` when the
    /// feature is off or the game spawns no Leafwing state).
    /// Additive honesty field: lets a report consumer distinguish
    /// "nothing declared" from "reader not compiled in".
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub lw_declared: Vec<crate::discovery::lw::LwDeclaration>,
    /// Leafwing intent-tap statistics accumulated across this run
    /// (`input-readers` feature). Same additive contract as
    /// [`Self::lw_declared`].
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub lw_tap_stats: Vec<crate::discovery::lw::LwTapStats>,
    /// Leafwing reconcile of [`Self::lw_declared`] against
    /// [`Self::lw_tap_stats`] (`input-readers` feature): declared entries
    /// graded `Declared` / `ManagerPipelineOk`, plus `declared_but_dead`
    /// alarms for proven-dead wiring and `context_unverified` notes.
    /// `None` when the game has no Leafwing state or the feature is off.
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub lw_reconciled: Option<crate::discovery::lw::ReconciledLw>,
    /// BEI declared bindings (context, action) rows read from the
    /// game's BSN graph during this run (`input-readers` feature;
    /// skipped when the game spawns no BEI state). Same additive
    /// honesty contract as [`Self::lw_declared`].
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub bei_declared: Vec<crate::discovery::bei::BeiDeclaration>,
    /// BEI intent-tap statistics accumulated across this run
    /// (`input-readers` feature). Same additive contract.
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub bei_run_stats: Vec<crate::discovery::bei::BeiRunStat>,
    /// BEI reconcile: `DeclaredButDead` alarms and note grades per
    /// the locked memo (§3.3). `None` when the game has no BEI
    /// state or the feature is off.
    #[cfg(feature = "input-readers")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bei_findings: Option<Vec<crate::discovery::bei::BeiFinding>>,
    /// What the game did during the run, observed generically: state
    /// schedules that ran (and those that never did) and game
    /// resources that changed. `None` on crash stubs and pre-field
    /// reports. See [`crate::discovery::state_trace`].
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state_trace: Option<crate::discovery::state_trace::StateTrace>,
    /// Whether the battery made OS-seeded randomness deterministic for
    /// this run, and how or why not (e.g. "intercepted getrandom()
    /// (LD_PRELOAD), seed 42" / "not intercepted: not Linux"). Stamped
    /// by the battery parent; `None` for in-process runs (the process
    /// already started, so nothing could be intercepted) and old reports.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub randomness: Option<String>,
    /// What the exploring bot reached and left untouched (`bot.explore`
    /// runs only): screens seen, widgets never clicked, keys never
    /// pressed, and a saturation verdict.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub exploration: Option<crate::explorer::ExplorationSummary>,
    /// Load-time capability census rows captured during
    /// `run_scenario` startup, before bot/oracle registration
    /// (present whenever
    /// [`crate::driver::run_scenario`] executed). Additive
    /// default-`None` field: absent on crash stubs and pre-field
    /// reports; older reports without the field deserialize as
    /// `None`, so consumers must treat absence as "no census",
    /// never "empty census".
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub capability_census: Option<crate::discovery::census::CapabilityCensus>,
    /// Declared UI/interactable surface: captured after the first
    /// simulated frame and RE-CAPTURED periodically (fixed tick
    /// interval, ~twice a second) so mid-run surfaces (menus,
    /// dialogs) join it; the field carries the LATEST snapshot plus
    /// bounded delta notes (`takeover` feature; `None` when the
    /// feature is off or the run ended before capture). Same
    /// additive-honesty contract as
    /// [`Self::capability_census`]: absence never means "no UI".
    /// See [`crate::discovery::ui_surface`].
    #[cfg(feature = "takeover")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub ui_surface: Option<crate::discovery::ui_surface::UiSurfaceResult>,
    /// Measured accessibility tree: every accessibility node's
    /// role, labels, hierarchy (immediate a11y parent, bevy's
    /// platform-tree rule) and window-space rect — the tree a
    /// platform screen reader would see (`takeover` feature;
    /// `None` when the feature is off or the run ended before
    /// capture). Informational only: no verdict derives from it.
    /// Absence never means "the game is accessible".
    /// See [`crate::discovery::a11y_tree`].
    #[cfg(feature = "takeover")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub a11y_tree: Option<crate::discovery::a11y_tree::A11yTreeDump>,
    /// Measured entity-to-pixel projection: every interactive-
    /// world entity (Sprite/Text2d/Mesh2d/Mesh3d carrier) with
    /// its screen-space center and AABB rect in PHYSICAL pixels
    /// of the chosen camera (`takeover` feature; `None` when
    /// the feature is off or the run ended before capture).
    /// Informational only: no verdict derives from it; absence
    /// never means "no entities". Entities without a resolvable
    /// camera carry null geometry with a disclosed note.
    /// See [`crate::discovery::entities_on_screen`].
    #[cfg(feature = "takeover")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub entities_on_screen: Option<crate::discovery::entities_on_screen::EntitiesOnScreenDump>,
    /// Structural render-liveness verdict: whether the game had a
    /// camera, whether it was active, whether its output was
    /// written anywhere (`render` feature; `None` when the
    /// feature is off or the game has no render sub-app — "not
    /// evaluated", never "healthy"). Same additive-honesty
    /// contract as
    /// [`Self::capability_census`]: absence never means "fine".
    /// The finding ALSO rides `violations` as an informational
    /// `render_liveness` entry; this field carries the evidence
    /// (tier, camera counts, sample count, notes). See
    /// [`crate::discovery::render_liveness`].
    #[cfg(feature = "render")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub render_liveness: Option<crate::discovery::render_liveness::RenderLivenessResult>,

    /// Pixel-observed screen-health evidence from the harness-owned
    /// capture rig: hashes of what the renderer actually produced,
    /// greatest inter-capture Hamming drift, and the verdict tier
    /// (`screen` feature; `None` when the feature is off,
    /// the game has no render sub-app, or the asset store is
    /// missing — "not evaluated", never "healthy"). Same
    /// additive-honesty contract as
    /// [`Self::render_liveness`]: absence never means "fine". The
    /// finding ALSO rides `violations` as an informational
    /// `screen_liveness` entry; this field carries the evidence
    /// (tier, request/capture counts, Hamming drift, notes). See
    /// [`crate::discovery::screen_liveness`].
    #[cfg(feature = "screen")]
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub screen_liveness: Option<crate::discovery::screen_liveness::ScreenLivenessResult>,

    /// Top-level finding summary (anti-false-confidence): the counts
    /// a report skimmer reads first, joined over the report's own
    /// rows instead of leaving the reader to reconstruct them from
    /// `violations` (gating vs informational vs warn-only) and
    /// `held_invariants` (the near-miss aggregates). Absent on
    /// crash stubs and pre-field reports; additive — older readers
    /// deserialize it as `None`, never as zero, so absence means
    /// "not summarized", not "nothing happened".
    ///
    /// The near-miss row is the skim guard the soak doctrine owes
    /// every passing run: a Pass with `discarded_subsoak_episodes:
    /// 3, span_vs_soak: 0.8` says "three transient episodes came
    /// within 80% of failing this run" — a far cry from "nothing
    /// happened".
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub finding_summary: Option<FindingSummary>,
    /// Escalation context the run's verdict was computed under —
    /// the scenario's `strict_warnings` /
    /// `liveness.progress.require_surface` knobs, stamped at report
    /// assembly (inside [`Self::compute_finding_summary`], the
    /// single choke-point that already receives both flags) so
    /// parent-side consumers — the battery's golden-verdict APIs
    /// — classify entries under EXACTLY the context the child's
    /// verdict used, never a drifted approximation.
    ///
    /// `default` follows the additive-field doctrine
    /// ([`Self::input_trace`]): reports written by pre-field
    /// artifacts (an older installed game binary behind the
    /// battery) parse as non-escalated — the correct semantics,
    /// since those runs' verdicts were computed without
    /// escalation. `schema_version` stays 1.
    #[serde(default)]
    pub escalation_context: EscalationContext,
    /// The scenario's `name` as the run loaded it (after parameter
    /// substitution, game presets included): the scenario key of the
    /// issue fingerprints, so parent-side consumers (the seed sweep)
    /// key findings exactly as the child would.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scenario_name: Option<String>,
    /// Issue-DB adjudication block (memo `.local/design-issue-db.md`
    /// v3.1): per-violation issue matches (`NewOrRegressed` gate),
    /// the issue_gate counts, hygiene notes (orphans, load
    /// drops), the mint witness, and the issues-file path the
    /// gate resolved. Absent when the run had no issues file and
    /// minted nothing — parity with today, byte-for-byte (the
    /// additive-field doctrine; `schema_version` stays 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_gate: Option<crate::issues::GateOutcome>,
    /// Mint witness — present on EVERY run with the mint env var
    /// set (even all-zero: an inherited `BEVY_PLAYTEST_UPDATE_ISSUES`
    /// can never mint invisibly), carrying minted/updated/refused
    /// counts. `None` on non-mint runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minted_issues: Option<crate::issues::MintedIssues>,
}

/// Near-miss rows cap: worst-first, bounded — a report is a skim
/// surface, not a log (held_invariants keeps the per-invariant
/// detail).
const NEAR_MISS_ROW_CAP: usize = 8;

/// The escalation context a run's verdict was computed under: the
/// scenario's `strict_warnings` (generic "everything you report, I
/// mean it" — escalates `log_warn`, `progress_surface_empty` and
/// `stalled_progress_advisory` from informational to gating) and `liveness.progress.
/// require_surface` (progress-specific — escalates
/// `progress_surface_empty`). Stamped on the report at assembly
/// (inside [`PlaytestReport::compute_finding_summary`], the single
/// choke-point that already receives both flags) so parent-side
/// consumers — the battery's golden-verdict APIs — can classify
/// entries under EXACTLY the context the child's verdict used,
/// never a drifted approximation.
///
/// `default` follows the additive-field doctrine (`input_trace`,
/// state.rs): reports written by pre-field artifacts (an older
/// installed game binary behind the battery) parse as
/// non-escalated — the correct semantics, since those runs'
/// verdicts were computed without escalation. `schema_version`
/// stays 1.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct EscalationContext {
    /// The scenario's `strict_warnings` knob, verbatim.
    pub strict_warnings: bool,
    /// The scenario's `liveness.progress.require_surface` knob,
    /// verbatim.
    pub require_surface: bool,
}

/// The top-level finding-summary block: per-verdict-class entry
/// counts plus the near-miss aggregates over passing episode-tier
/// invariants. Constant size. `warn_only` counts entries the run
/// did NOT gate on under the SAME escalation context the verdict
/// used (`strict_warnings` / `require_surface` escalate
/// `log_warn` / `progress_surface_empty` — see
/// [`crate::driver::is_progress_informational_public`]); they are
/// DISTINCT from `gating` because a skim that merges them inflates
/// confidence in exactly the wrong direction.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct FindingSummary {
    /// Entries whose rule gated the run status under the run's
    /// escalation context. Zero on a Pass report by construction
    /// (a gating entry would have flipped the status); on a
    /// Fail/Crash report these are the findings that failed it.
    pub gating: u64,
    /// Entries the run did NOT gate on: informational notes and
    /// warn-only rules' findings (`occupancy_cap` today), plus
    /// `log_warn`/`progress_surface_empty`/`stalled_progress_advisory`
    /// when the scenario did NOT escalate them. Reported, never gating THIS run.
    pub warn_only: u64,
    /// Per-episode-invariant near-miss rows for PASSING invariants
    /// that observed at least one discarded sub-soak episode — the
    /// "how close did this pass come to failing" story. Sorted by
    /// ratio descending (worst first), capped at 8 rows.
    pub near_misses: Vec<NearMissRow>,
}

/// One near-miss row: a passing episode-tier invariant that
/// discarded at least one sub-soak episode, with the worst
/// discarded episode's span against the invariant's authored soak.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct NearMissRow {
    /// The invariant's authored name (joined from the held trace).
    pub invariant: String,
    /// The rule's report name (joined from the held trace).
    pub rule: String,
    /// Sub-soak episodes the soak judgment discarded as transient
    /// for this invariant over the whole run (a passing run by
    /// definition discarded every episode it saw).
    pub discarded_subsoak_episodes: u64,
    /// The worst discarded episode's driver-unit span.
    pub worst_span: f64,
    /// The frame the worst discarded episode started at.
    pub worst_span_frame: u64,
    /// The authored soak (`window_s`) the worst episode fell short
    /// of, in the same driver units as `worst_span` (the authored
    /// f32 widened to the span's f64; seconds only for the
    /// frame-clock driver default).
    pub soak: f64,
    /// `worst_span / soak`, guaranteed < 1 by the pass-side soak
    /// judgment (an at-or-above-window episode soaks and fails the
    /// run, so it can never reach a passing held row). 0.0 when
    /// the soak is 0 or non-finite (defensive only — a non-finite
    /// span soaks and never reaches a held row either).
    pub span_vs_soak: f64,
}

/// One authored capture as it appears in the report: the tag, the
/// requested (authored trigger) frame, the frame the capture
/// actually LANDED (async readback settles late — the manifest
/// records both, and the difference is evidence), and the
/// informational pixel digest (phash_4b). Digests NEVER join the
/// pass/fail verdict (verdict-isolation doctrine): they exist so
/// reruns can compare artifacts structurally, and their absence
/// never means a capture did not happen.
///
/// ATTESTATION fields (additive, `schema_version` stays 1):
/// `status`, `width`, `height`, `png_file_name`,
/// `digest_absent_reason`, `state_digest_at_frame` — a capture
/// row is now self-describing evidence: what happened
/// (`status`), where the PNG is (`outdir` + `png_file_name`),
/// what the pixels hashed to (`digest`, with `width`/`height` to
/// interpret it), and — when the run recorded per-frame state
/// digests — the state hash AT the capture's requested frame
/// (`state_digest_at_frame`, welding visual and state evidence
/// to the same frame). A `digest: null` is honest only WITH a
/// named reason: `capture_failed` (no PNG persisted — the
/// run-allocated `status` says so) or
/// `digest_absent_reason: "unreadable_pixel_data"` on a
/// captured row whose readback bytes could not hash.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ReportCapture {
    /// Scenario-unique tag (also the PNG filename stem).
    pub tag: String,
    /// Authored trigger frame (frame triggers: the authored
    /// `frame` + `settle_frames`; event/transition triggers: the
    /// frame the trigger fired plus any settle).
    pub requested_frame: u64,
    /// Frame the capture actually landed (readback completed).
    pub landed_frame: u64,
    /// Informational pixel digest (phash_4b) — never verdict
    /// input.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub digest: Option<u64>,
    /// The authored caption, carried verbatim to the manifest.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub caption: Option<String>,
    /// The run-indexed directory this run's captures were
    /// persisted to (`<root>/<scenario>/<n>/`; run-exclusive
    /// allocation at run start — reruns never touch each
    /// other's files). `None` until the engine persists, or
    /// when a report predates persistence entirely.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub outdir: Option<String>,
    /// Honest outcome of this capture's persistence attempt:
    /// `"captured"` (the PNG persisted) or `"capture_failed"`
    /// (the capture LANDED but its evidence could not persist —
    /// PNG write failure or outdir allocation failure; the
    /// finding rides `violations` as `capture_unfulfilled`, the
    /// row stays as the attested record). Absent on pre-
    /// attestation reports: the only status those rows could
    /// have had is `"captured"` (a failure emitted no row at
    /// all), so absence reads as captured per the established
    /// additive-field convention — never a guess about a
    /// different outcome.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub status: Option<String>,
    /// Captured image width in pixels (needed to interpret the
    /// digest — phash_4b's 8x8 cells scale with the resolution —
    /// and to sanity-check manifests). Present on every
    /// post-attestation row of a LANDED capture, persisted or
    /// not (the pixels existed even when the PNG could not be
    /// written).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub width: Option<u32>,
    /// Captured image height in pixels (see `width`).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub height: Option<u32>,
    /// The persisted PNG's file name (`<tag>_<requested_frame>`
    /// ".png") — with `outdir` this locates the evidence file
    /// UNAMBIGUOUSLY (multi-fire occurrences disambiguate by
    /// requested frame in the name; deriving the name from
    /// `tag`+`requested_frame` would silently drift if the
    /// naming rule ever changes). Absent when no PNG persisted.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub png_file_name: Option<String>,
    /// Why a `"captured"` row still carries `digest: null`:
    /// `"unreadable_pixel_data"` (the readback's pixel bytes
    /// were empty or short — phash_4b refuses degenerate input
    /// rather than guessing). A `digest: null` NEVER appears
    /// without a named reason somewhere on the row.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub digest_absent_reason: Option<String>,
    /// The run's broadened state digest
    /// (`record_digest: true`) AT this capture's requested
    /// frame — welding the VISUAL evidence (the PNG and its
    /// phash) to the STATE evidence at the same frame. Absent
    /// when the run did not record digests, or no digest was
    /// recorded at exactly the requested frame.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub state_digest_at_frame: Option<u64>,
}

impl PlaytestReport {
    pub fn crashed_empty() -> Self {
        Self {
            schema_version: 1,
            status: crate::enums::PlaytestStatus::Crash,
            violations: vec![],
            metrics: Default::default(),
            frame_count: 0,
            wall_time_s: 0.0,
            tps: 0,
            simulated_duration_s: 0.0,
            error: None,
            action_log: vec![],
            input_trace: vec![],
            choices: vec![],
            harness_mode: "in_process".to_string(),
            scenario_source: None,
            effective_params: None,
            log_capture_available: None,
            log_bridge_available: None,
            // Crashed-before-reporting stub: no game run ever
            // completed, so no replay verification either.
            replay_verified: None,
            // Crashed-before-reporting stub: no game run ever
            // completed, so no profile is claimable.
            game_build_profile: None,
            state_digest: vec![],
            progress_samples: vec![],
            held_invariants: vec![],
            captures: vec![],
            source_derived_keys: None,
            source_derived_notes: None,
            #[cfg(feature = "input-readers")]
            lw_declared: vec![],
            #[cfg(feature = "input-readers")]
            lw_tap_stats: vec![],
            #[cfg(feature = "input-readers")]
            lw_reconciled: None,
            #[cfg(feature = "input-readers")]
            bei_declared: vec![],
            #[cfg(feature = "input-readers")]
            bei_run_stats: vec![],
            #[cfg(feature = "input-readers")]
            bei_findings: None,
            state_trace: None,
            randomness: None,
            exploration: None,
            // Crash stub: the run never reached the census attach
            // point, so no census exists.
            capability_census: None,
            // Crash stub: the run never reached the capture-after-
            // first-frame point, so no UI surface exists.
            #[cfg(feature = "takeover")]
            ui_surface: None,
            // Crash stub: same boundary — no a11y tree was captured,
            // and absence never means "accessible".
            #[cfg(feature = "takeover")]
            a11y_tree: None,
            // Crash stub: same boundary — no entity-pixel dump was
            // captured, and absence never means "empty world".
            #[cfg(feature = "takeover")]
            entities_on_screen: None,
            // Crash stub: same reasoning — no render-liveness
            // verdict exists, and absence never means "healthy".
            #[cfg(feature = "render")]
            render_liveness: None,
            #[cfg(feature = "screen")]
            screen_liveness: None,
            // Crash stub: the run never produced a summarizable
            // finding set; absence never means "clean".
            finding_summary: None,
            escalation_context: EscalationContext::default(),
            scenario_name: None,
            // Crash stub: no issues file was consulted, nothing
            // was minted (a crash run mints nothing, by design).
            issue_gate: None,
            minted_issues: None,
        }
    }

    /// The issue-DB adjudication block the gate attached to the
    /// run's violations (machine-readable report face of the
    /// NewOrRegressed gate). Counts: (new, reopened, known_open,
    /// known_muted); `None` when the run never consulted an issue
    /// file (parity with pre-gate reports).
    pub fn issue_gate_counts(&self) -> Option<(u64, u64, u64, u64)> {
        self.issue_gate.as_ref().and_then(|g| {
            g.counts
                .as_ref()
                .map(|c| (c.new, c.reopened, c.known_open, c.known_muted))
        })
    }

    /// Whether the run surfaced issue-DB hygiene notes (orphan
    /// entries, load drops) — the twins' assertion seam.
    pub fn hygiene_notes_orphans(&self) -> bool {
        self.issue_gate
            .as_ref()
            .is_some_and(|g| !g.notes.is_empty())
    }

    /// Whether an issues file was present but DROPPED loudly
    /// (unreadable/invalid) — the safe failure direction:
    /// everything gates NEW, the report says why.
    pub fn issues_file_dropped_loudly(&self) -> bool {
        self.issue_gate
            .as_ref()
            .is_some_and(|g| g.notes.iter().any(|n| n.to_lowercase().contains("dropped")))
    }

    /// The mint witness block, serialized on the report of every
    /// mint run (present even when nothing was minted — an
    /// inherited env var can never mint invisibly). `None` on
    /// non-mint runs.
    pub fn minted_issues_block(&self) -> Option<serde_json::Value> {
        self.minted_issues
            .as_ref()
            .and_then(|m| serde_json::to_value(m).ok())
    }

    /// Sorted, deduplicated list of violation rule names — for
    /// `assert_eq!(report.violation_rules(), &["frozen_world"])` style
    /// assertions in fixture tests.
    pub fn violation_rules(&self) -> Vec<&str> {
        let mut rules: Vec<&str> = self.violations.iter().map(|v| v.rule.as_str()).collect();
        rules.sort_unstable();
        rules.dedup();
        rules
    }

    /// Build the top-level [`Self::finding_summary`] from the
    /// report's own rows and the scenario's escalation context —
    /// run once at report assembly. The counts join `violations`
    /// against the SAME contextual classifier the run verdict used
    /// (`strict_warnings` escalates `log_warn` and
    /// `progress_surface_empty`; `require_surface` escalates
    /// `progress_surface_empty` — see
    /// [`crate::driver::is_progress_informational_public`]), so the
    /// summary's verdict-class split can never disagree with the
    /// status line. The near-miss rows join `held_invariants` for
    /// passing episode-tier invariants that saw at least one
    /// discarded sub-soak episode. Pure function of the report's
    /// own rows plus the escalation flags — no other data, so the
    /// summary can never drift from the rows it summarizes.
    pub fn compute_finding_summary(&mut self, strict_warnings: bool, require_surface: bool) {
        let mut gating = 0u64;
        let mut warn_only = 0u64;
        for v in &self.violations {
            if crate::driver::is_progress_informational_public(
                v.rule.as_str(),
                strict_warnings,
                require_surface,
            ) {
                warn_only += 1;
            } else {
                gating += 1;
            }
        }
        let mut near_misses: Vec<NearMissRow> = Vec::new();
        for h in &self.held_invariants {
            // Episode-tier held entries carry the near-miss fields;
            // anything else (flat tiers, spawn_safety) has nothing
            // to summarize here.
            let (Some(episodes), Some((worst_span, worst_span_frame)), Some(soak)) = (
                h.episodes_observed,
                h.worst_episode_span.zip(h.worst_episode_frame),
                h.window_s,
            ) else {
                continue;
            };
            if episodes == 0 {
                continue;
            }
            let ratio = if soak.is_finite() && soak > 0.0 {
                worst_span / (soak as f64)
            } else {
                0.0
            };
            near_misses.push(NearMissRow {
                invariant: h.name.clone(),
                rule: h.rule.clone(),
                discarded_subsoak_episodes: episodes,
                worst_span,
                worst_span_frame,
                soak: soak as f64,
                span_vs_soak: ratio,
            });
        }
        // Worst first: the invariant that came closest to failing
        // leads the list; ties keep insertion order (stable sort).
        near_misses.sort_by(|a, b| {
            b.span_vs_soak
                .partial_cmp(&a.span_vs_soak)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        near_misses.truncate(NEAR_MISS_ROW_CAP);
        // Stamp the escalation context THE SUMMARY CLASSIFIED UNDER,
        // at the same single choke-point, so parent-side consumers
        // (the battery's golden-verdict APIs) replicate the child's
        // verdict classification exactly — never a drifted
        // approximation (the stamp and the warn_only/gating split
        // come from the same two flags in the same call).
        self.escalation_context = EscalationContext {
            strict_warnings,
            require_surface,
        };
        self.finding_summary = Some(FindingSummary {
            gating,
            warn_only,
            near_misses,
        });
    }

    /// Sorted, deduplicated list of `(rule, target)` pairs — for
    /// assertions like `assert!(report.has_violation("frozen_world", "world"))`.
    pub fn violation_pairs(&self) -> Vec<(&str, &str)> {
        let mut pairs: Vec<(&str, &str)> = self
            .violations
            .iter()
            .map(|v| (v.rule.as_str(), v.target.as_str()))
            .collect();
        pairs.sort_unstable();
        pairs.dedup();
        pairs
    }

    /// True if the report contains at least one violation with this
    /// exact `(rule, target)` pair.
    pub fn has_violation(&self, rule: &str, target: &str) -> bool {
        self.violations
            .iter()
            .any(|v| v.rule == rule && v.target == target)
    }

    pub fn scenario_error(msg: &str) -> Self {
        let mut rep = Self::crashed_empty();
        rep.error = Some(msg.to_string());
        rep.violations = vec![ViolationEntry {
            rule: crate::rules::Rule::ScenarioError.into(),
            target: "scenario".to_string(),
            first_frame: 0,
            last_frame: 0,
            count: 1,
            detail: msg.to_string(),
            last_detail: msg.to_string(),
            meta: None,
            // The gate never consulted an issue file here (this is
            // the pre-run rejection path — there is no finding to
            // adjudicate yet).
            issue: None,
        }];
        // A scenario_error IS the gating finding of its report; the
        // escalation flags never apply to it, so the honest summary
        // is computable here without further context.
        rep.compute_finding_summary(false, false);
        rep
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entity_debug_targets_collapse_to_stable_fingerprints() {
        // The global nodes_in_bounds/finite_transforms oracles report
        // targets in Bevy's Entity debug format "{index}v{generation}"
        // (e.g. `3v1`). Indices and generations vary across seeds, so
        // the RAW target would fragment one bug into N fingerprints.
        let t = |target: &str| canonical_target("nodes_in_bounds", target);
        assert_eq!(t("3v1"), "entity", "entity debug target must collapse");
        assert_eq!(
            t("0v0"),
            t("123v2"),
            "one escaped-entity bug is ONE finding"
        );
        assert_eq!(t("4294967295v1"), "entity", "u32-sized index collapses");
        assert_eq!(t(" 3v1 "), "entity", "trim precedes the shape check");
        assert_eq!(t(" physics_joint "), "physics_joint");
        // Near-miss shapes never collapse.
        assert_eq!(t("v1"), "v1");
        assert_eq!(t("3v"), "3v");
        assert_eq!(t("3vX"), "3vX");
    }

    #[test]
    fn canonical_target_collapses_only_the_global_entity_oracles() {
        // Authored invariants may use free-form targets: one literally
        // NAMED like an entity debug string keeps its identity.
        assert_eq!(canonical_target("component_check", "3v1"), "3v1");
        assert_eq!(canonical_target("finite_transforms", "17v3"), "entity");
    }

    #[test]
    fn same_frame_findings_sort_by_rule_name() {
        let mut v = Violations::default();
        v.report(crate::rules::Rule::Panic, "world", "boom".into(), 5);
        v.report(crate::rules::Rule::LogError, "world", "err".into(), 5);
        let snapshot = v.snapshot();
        let names: Vec<&str> = snapshot.iter().map(|e| e.rule.name()).collect();
        // Alphabetical, as when rules were strings.
        assert_eq!(names, ["log_error", "panic"]);
    }

    #[test]
    fn unknown_rule_names_round_trip_instead_of_failing() {
        // A report from a newer build, or one with other cargo features.
        let json = r#"{"rule":"rule_from_the_future","target":"world","first_frame":1,
            "last_frame":2,"count":1,"detail":"d","last_detail":"d"}"#;
        let entry: ViolationEntry = serde_json::from_str(json).expect("still parses");
        assert_eq!(
            entry.rule,
            crate::rules::FindingRule::Unknown("rule_from_the_future".into())
        );
        assert_eq!(entry.rule.known(), None);
        let back = serde_json::to_value(&entry).expect("serializes");
        assert_eq!(back["rule"], "rule_from_the_future");
    }

    fn report_with(entries: &[(&str, &str)]) -> PlaytestReport {
        let mut rep = PlaytestReport::crashed_empty();
        rep.violations = entries
            .iter()
            .map(|&(rule, target)| ViolationEntry {
                rule: crate::rules::Rule::from_name(rule)
                    .expect("tests use real rule names")
                    .into(),
                target: target.to_string(),
                first_frame: 0,
                last_frame: 0,
                count: 1,
                detail: String::new(),
                last_detail: String::new(),
                meta: None,
                issue: None,
            })
            .collect();
        rep
    }

    #[test]
    fn violation_pairs_is_exact_no_silent_extras() {
        // A test asserting [("frozen_world", "world")] on a report that
        // ALSO contains another violation must FAIL — extras never pass
        // silently. Prove it by building both sides of the comparison.
        let rep = report_with(&[("frozen_world", "world"), ("log_error", "server")]);
        assert_ne!(rep.violation_pairs(), vec![("frozen_world", "world")]);
        assert_eq!(
            rep.violation_pairs(),
            vec![("frozen_world", "world"), ("log_error", "server")]
        );
    }

    #[test]
    fn violation_pairs_sorted_and_deduped() {
        let rep = report_with(&[
            ("frozen_world", "world"),
            ("panic", "game_system"),
            ("frozen_world", "world"),
        ]);
        assert_eq!(
            rep.violation_pairs(),
            vec![("frozen_world", "world"), ("panic", "game_system")]
        );
    }

    #[test]
    fn has_violation_matches_rule_and_target() {
        let rep = report_with(&[("frozen_world", "world")]);
        assert!(rep.has_violation("frozen_world", "world"));
        assert!(!rep.has_violation("frozen_world", "other_target"));
        assert!(!rep.has_violation("other_rule", "world"));
    }
}
