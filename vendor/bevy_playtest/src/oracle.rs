//! Oracles: every check the driver runs around the game's frames, behind
//! one interface.
//!
//! An [`Oracle`] sets up its bookkeeping before the run
//! ([`Oracle::install`]), observes the settled world after each frame
//! ([`Oracle::record`]), finishes what is still open once the frames are
//! over ([`Oracle::close`]), and adds its run-end findings
//! ([`Oracle::audit`]). The driver builds the list once ([`oracles`]) and
//! calls each hook for every oracle, in list order: that order is the
//! order the checks used to be called in, so reports are unchanged.
//!
//! Each rule family still keeps its bookkeeping as a world resource
//! (the held-invariant evidence reads it after the audits); moving that
//! behind the interface is a later step. The bounds and NaN checks that
//! run as scheduled systems live in [`crate::oracles`].

use bevy_app::App;
use bevy_ecs::prelude::{Resource, World};

use crate::enums::InvariantRule;
use crate::rules::Rule;
use crate::scenario::{Invariant, Scenario};
use crate::state::ViolationEntry;

/// What a recorder needs to know about the frame it observes.
pub(crate) struct FrameCtx {
    pub frame: u64,
    pub tps: u64,
    pub duration_s: f32,
}

/// What an audit needs to know about the run that ended.
pub(crate) struct RunEnd<'a> {
    pub invariants: &'a [Invariant],
    pub last_frame: u64,
    pub tps: u64,
    pub duration_s: f32,
}

/// One check run around the game's frames.
pub(crate) trait Oracle {
    /// Set up what the oracle needs before the first frame, when the
    /// scenario declares one of its rules.
    fn install(&mut self, _app: &mut App, _scenario: &Scenario) {}

    /// Observe the world after a frame (`app.update()`).
    fn record(&mut self, app: &mut App, ctx: &FrameCtx);

    /// Finish what is still open once the last frame ran (open episodes,
    /// pending judgments); findings go to the run's violations.
    fn close(&mut self, _app: &mut App, _run: &RunEnd) {}

    /// Run-end findings that need the whole run (vacuity, deadlines).
    fn audit(&mut self, _app: &mut App, _run: &RunEnd) -> Vec<ViolationEntry> {
        Vec::new()
    }

    /// Whether an audit finding is dropped when the run already has a
    /// finding with the same rule and target (the run-level vacuity
    /// guard can name an invariant first).
    fn dedupe(&self) -> bool {
        true
    }

    /// Add the oracle's own sections to the finished report.
    fn contribute(&mut self, _report: &mut crate::state::PlaytestReport) {}

    /// The dangling-reference sweep, for the held-invariant evidence.
    fn dangling_sweep(&self) -> Option<&crate::invariant_eval::DanglingRefSweep> {
        None
    }
}

/// A rule family whose bookkeeping is the resource `B`: plain functions
/// for each hook, so every family is one entry in [`oracles`].
struct Family<B> {
    /// The invariant rules the family judges; its bookkeeping is
    /// installed when the scenario declares one of them.
    rules: &'static [InvariantRule],
    /// Replaces the default install (insert `B` when declared) for
    /// families with a wider condition or a prefilled bookkeeping.
    install: Option<fn(&Scenario, &mut World)>,
    record: fn(&mut World, &FrameCtx),
    close: Option<fn(&mut World, &RunEnd)>,
    audit: Option<fn(&RunEnd, &B) -> Vec<ViolationEntry>>,
}

impl<B: Resource + Default> Oracle for Family<B> {
    fn install(&mut self, app: &mut App, scenario: &Scenario) {
        if let Some(install) = self.install {
            install(scenario, app.world_mut());
        } else if declares(scenario, self.rules) {
            app.init_resource::<B>();
        }
    }

    fn record(&mut self, app: &mut App, ctx: &FrameCtx) {
        (self.record)(app.world_mut(), ctx);
    }

    fn close(&mut self, app: &mut App, run: &RunEnd) {
        if let Some(close) = self.close {
            close(app.world_mut(), run);
        }
    }

    fn audit(&mut self, app: &mut App, run: &RunEnd) -> Vec<ViolationEntry> {
        let Some(audit) = self.audit else {
            return Vec::new();
        };
        match app.world().get_resource::<B>() {
            Some(book) => audit(run, book),
            None => audit(run, &B::default()),
        }
    }
}

/// `dangling_entity_ref`: its sweep stays outside the world (a resource
/// is an entity in Bevy 0.20 and would shift entity counts and digests),
/// so the oracle owns it.
struct Dangling {
    sweep: Option<crate::invariant_eval::DanglingRefSweep>,
}

impl Oracle for Dangling {
    fn record(&mut self, app: &mut App, ctx: &FrameCtx) {
        if let Some(sweep) = self.sweep.as_mut() {
            crate::invariant_eval::record_dangling_entity_ref(app.world_mut(), ctx.frame, sweep);
        }
    }

    fn audit(&mut self, _app: &mut App, run: &RunEnd) -> Vec<ViolationEntry> {
        match self.sweep.as_ref() {
            Some(sweep) => crate::invariant_eval::audit_dangling_entity_ref(
                run.invariants,
                sweep,
                run.last_frame,
            ),
            None => Vec::new(),
        }
    }

    fn dangling_sweep(&self) -> Option<&crate::invariant_eval::DanglingRefSweep> {
        self.sweep.as_ref()
    }
}

/// `unconsumed_messages`: a whole-run structural read at the end, no
/// per-frame recording.
struct UnconsumedMessages;

impl Oracle for UnconsumedMessages {
    fn record(&mut self, _app: &mut App, _ctx: &FrameCtx) {}

    fn audit(&mut self, app: &mut App, run: &RunEnd) -> Vec<ViolationEntry> {
        unconsumed_messages(app, run.last_frame)
    }

    fn dedupe(&self) -> bool {
        false
    }
}

/// Every registered game-owned `Messages<T>` channel with writer systems
/// and no reader system is dead wiring. INFORMATIONAL: observer and
/// exclusive-system consumption is invisible in Bevy 0.20, so when the
/// read is blind the per-channel findings are withheld behind one
/// `unconsumed_messages_blind` memo. Reads schedules and component
/// metadata only; registers and spawns nothing.
fn unconsumed_messages(app: &App, frame: u64) -> Vec<ViolationEntry> {
    use crate::discovery::unconsumed_messages::{audit, blindness_reasons};
    let (verdicts, blindness) = audit(app);
    let mut out = Vec::new();
    if blindness.any() {
        let candidates: Vec<&str> = verdicts
            .iter()
            .filter(|v| v.written && !v.consumed)
            .map(|v| v.inner_type.as_str())
            .collect();
        if !candidates.is_empty() {
            let reasons = blindness_reasons(&blindness);
            out.push(ViolationEntry {
                rule: Rule::UnconsumedMessagesBlind.into(),
                target: "message_channels".to_string(),
                first_frame: frame,
                last_frame: frame,
                count: 1,
                detail: format!(
                    "the unconsumed_messages audit withheld its findings: \
                     {} — candidate channels that may be dead wiring: [{}]",
                    reasons.join("; "),
                    candidates.join(", ")
                ),
                last_detail: "audit blind; candidates listed".to_string(),
                meta: None,
                issue: None,
            });
        }
    } else {
        for v in verdicts.iter().filter(|v| v.written && !v.consumed) {
            out.push(ViolationEntry {
                rule: Rule::UnconsumedMessages.into(),
                target: v.inner_type.clone(),
                first_frame: frame,
                last_frame: frame,
                count: 1,
                detail: format!(
                    "the message channel {} is written but nothing reads it (no system \
                     holds read-without-write access on the channel): dead wiring \
                     between systems",
                    v.inner_type
                ),
                last_detail: format!("channel {} dead wiring", v.inner_type),
                meta: None,
                issue: None,
            });
        }
    }
    out
}

/// Whether `scenario` declares an invariant with one of `rules`.
fn declares(scenario: &Scenario, rules: &[InvariantRule]) -> bool {
    scenario.invariants.iter().any(|i| rules.contains(&i.rule))
}

/// Progress liveness: samples the declared progress surface after each
/// frame; at the end, every complete window is judged (`stalled_progress`,
/// `progress_surface_empty`, unresolved entries as `oracle_error`) and the
/// samples go to the report. Off when the scenario's progress mode is off.
#[derive(Default)]
struct Progress {
    samples: Vec<crate::progress::ProgressSample>,
}

impl Oracle for Progress {
    fn install(&mut self, app: &mut App, scenario: &Scenario) {
        if scenario.liveness.progress.mode != crate::scenario::ProgressMode::Off {
            app.insert_resource(crate::progress::ProgressRecorder::new(
                scenario.liveness.progress.clone(),
                scenario.tps as u64,
            ));
        }
    }

    fn record(&mut self, app: &mut App, ctx: &FrameCtx) {
        crate::progress::record_progress_sample(app.world_mut(), ctx.frame);
    }

    fn audit(&mut self, app: &mut App, _run: &RunEnd) -> Vec<ViolationEntry> {
        let Some(recorder) = app
            .world_mut()
            .remove_resource::<crate::progress::ProgressRecorder>()
        else {
            return Vec::new();
        };
        let audit = crate::progress::audit_progress(recorder);
        self.samples = audit.samples;
        audit.entries
    }

    fn contribute(&mut self, report: &mut crate::state::PlaytestReport) {
        report.progress_samples = std::mem::take(&mut self.samples);
    }
}

/// The oracles for `scenario`, in the order their hooks run.
pub(crate) fn oracles(scenario: &Scenario) -> Vec<Box<dyn Oracle>> {
    use crate::invariant_eval as ie;
    let mut list: Vec<Box<dyn Oracle>> = vec![
        Box::new(Family::<ie::WatchedInvariants> {
            rules: &[],
            install: Some(|s, w| {
                // Also a nodes_in_bounds with a component selector: its
                // recorder shares this bookkeeping.
                if declares(s, &[InvariantRule::ComponentCheck])
                    || s.invariants.iter().any(|i| {
                        i.rule == InvariantRule::NodesInBounds
                            && i.target_selector
                                .as_ref()
                                .is_some_and(|sel| sel.component_names().is_some())
                    })
                {
                    w.init_resource::<ie::WatchedInvariants>();
                }
            }),
            record: |w, c| ie::record_component_checks(w, c.frame),
            close: None,
            audit: Some(|r, b| ie::audit_component_checks(r.invariants, b, r.tps, r.last_frame)),
        }),
        Box::new(Family::<ie::WatchedInvariants> {
            rules: &[],
            install: Some(|_, _| {}),
            record: |w, c| ie::record_bounds_with_component(w, c.frame),
            close: None,
            audit: None,
        }),
        Box::new(Family::<ie::WatchedResources> {
            rules: &[],
            install: Some(|s, w| {
                if declares(
                    s,
                    &[
                        InvariantRule::ResourceCheck,
                        InvariantRule::StagnantResource,
                        InvariantRule::ComponentCheck,
                        InvariantRule::NodesInBounds,
                    ],
                ) {
                    w.init_resource::<ie::WatchedResources>();
                    // The held-invariant evidence accumulators: the
                    // resource and component-tier recorders fold into
                    // them on every observed frame.
                    w.init_resource::<crate::held::HeldBookkeeping>();
                }
            }),
            record: |w, c| {
                ie::record_resource_checks(w, c.frame);
                ie::record_stagnant_resources(w, c.frame);
            },
            close: None,
            audit: Some(|r, b| ie::audit_resource_checks(r.invariants, b, r.tps, r.last_frame)),
        }),
        Box::new(Family::<ie::PairwiseBookkeeping> {
            rules: &[InvariantRule::PairwiseSeparation],
            install: None,
            record: |w, c| ie::record_pairwise_separation(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_pairwise_episodes(w)),
            audit: Some(|r, b| ie::audit_pairwise_separation(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::StructureClearanceBookkeeping> {
            rules: &[InvariantRule::StructureClearance],
            install: None,
            record: |w, c| ie::record_structure_clearance(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_structure_clearance_episodes(w)),
            audit: Some(|r, b| ie::audit_structure_clearance(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::ConsistencyBookkeeping> {
            rules: &[InvariantRule::DerivedTransformConsistency],
            install: None,
            record: |w, c| ie::record_derived_transform_consistency(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_consistency_episodes(w)),
            audit: Some(|r, b| {
                ie::audit_derived_transform_consistency(r.invariants, b, r.last_frame)
            }),
        }),
        Box::new(Family::<ie::ForbiddenRegionBookkeeping> {
            rules: &[InvariantRule::ForbiddenRegion],
            install: None,
            record: |w, c| ie::record_forbidden_region(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_forbidden_region_episodes(w)),
            audit: Some(|r, b| ie::audit_forbidden_region(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::EntityContainmentBookkeeping> {
            rules: &[InvariantRule::EntityContainment],
            install: None,
            record: |w, c| ie::record_entity_containment(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_entity_containment_episodes(w)),
            audit: Some(|r, b| ie::audit_entity_containment(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::TracksBookkeeping> {
            rules: &[InvariantRule::Tracks],
            install: None,
            record: |w, c| ie::record_tracks(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_tracks_episodes(w)),
            audit: Some(|r, b| ie::audit_tracks(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::TemporalBookkeeping> {
            rules: &[
                InvariantRule::GrowingSince,
                InvariantRule::Response,
                InvariantRule::Stays,
                InvariantRule::DeclaredReset,
            ],
            install: None,
            record: |w, c| ie::record_temporal_operators(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_temporal_episodes(w)),
            audit: Some(|r, b| ie::audit_temporal_operators(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::SpawnSafetyBookkeeping> {
            rules: &[InvariantRule::SpawnSafety],
            install: None,
            record: |w, c| ie::record_spawn_safety(w, c.frame),
            close: None,
            audit: Some(|r, b| ie::audit_spawn_safety(r.invariants, b, r.last_frame)),
        }),
    ];
    list.push(Box::new(Dangling {
        sweep: ie::DanglingRefSweep::wanted(scenario).then(ie::DanglingRefSweep::default),
    }));
    list.push(Box::new(UnconsumedMessages));
    list.extend([
        Box::new(Family::<ie::StagnationBookkeeping> {
            rules: &[InvariantRule::EntityStagnation],
            install: None,
            record: |w, c| ie::record_entity_stagnation(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_stagnation_episodes(w)),
            audit: Some(|r, b| ie::audit_entity_stagnation(r.invariants, b, r.last_frame)),
        }) as Box<dyn Oracle>,
        Box::new(Family::<ie::OccupancyBookkeeping> {
            rules: &[InvariantRule::OccupancyCap],
            install: None,
            record: |w, c| ie::record_occupancy_cap(w, c.frame, c.tps),
            close: Some(|w, _| ie::close_occupancy_episodes(w)),
            audit: Some(|r, b| ie::audit_occupancy_cap(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::EventuallyEntersBookkeeping> {
            rules: &[],
            install: Some(|s, w| {
                // Windows are precomputed here, with the defaults
                // applied (0 .. duration_s): a defaulted window is a
                // printed fact in every finding.
                if !declares(s, &[InvariantRule::EventuallyEnters]) {
                    return;
                }
                let mut book = ie::EventuallyEntersBookkeeping::default();
                for i in s
                    .invariants
                    .iter()
                    .filter(|i| i.rule == InvariantRule::EventuallyEnters)
                {
                    book.windows.insert(
                        i.name.clone(),
                        (i.after_s.unwrap_or(0.0), i.before_s.unwrap_or(s.duration_s)),
                    );
                }
                w.insert_resource(book);
            }),
            record: |w, c| ie::record_eventually_enters(w, c.frame, c.tps, c.duration_s),
            close: Some(|w, r| ie::judge_eventually_enters(w, r.duration_s)),
            audit: Some(|r, b| ie::audit_eventually_enters(r.invariants, b, r.last_frame)),
        }),
        Box::new(Family::<ie::ActionEffectBookkeeping> {
            rules: &[InvariantRule::ActionEffect],
            install: Some(|s, w| {
                // Always a fresh bookkeeping (insert, not init): a copy
                // left in a reused App must not leak scopes into this run.
                if declares(s, &[InvariantRule::ActionEffect]) {
                    w.insert_resource(ie::ActionEffectBookkeeping::default());
                }
            }),
            record: |w, c| ie::record_action_effect(w, c.frame, c.tps),
            close: Some(|w, r| ie::judge_action_effect(w, r.last_frame)),
            audit: Some(|r, b| ie::audit_action_effect(r.invariants, b, r.last_frame)),
        }),
    ]);
    list.push(Box::new(Progress::default()));
    list
}
