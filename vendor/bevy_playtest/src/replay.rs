//! Replay-divergence verification.
//!
//! `verify_replay: true` runs the scenario twice against freshly built
//! Apps and compares per-frame fingerprints of the observable world.
//!
//! Fingerprint per frame: hash of (choice draws recorded that frame,
//! all Transform translations in sorted order). Query iteration order
//! over archetypes is stable for identical construction on the
//! single-threaded executor, but the fingerprint sorts translations
//! anyway so the guarantee is structural, not assumed.
//!

use bevy_app::prelude::*;
use bevy_ecs::prelude::*;
use bevy_transform::prelude::*;

use crate::scenario::{Scenario, ScenarioError};

/// One frame's hash: the replay fingerprint, and the broad state
/// digest ([`crate::digest::StateDigest`] is this type).
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
pub struct FrameFingerprint {
    pub frame: u64,
    pub hash: u64,
}

/// A replay divergence: the first frame where two series disagree.
#[derive(Clone, Debug)]
pub struct Divergence {
    pub frame: u64,
    pub pass_a_hash: u64,
    pub pass_b_hash: u64,
}

/// Compute the fingerprint for the current world state at `frame`,
/// plus the choice draws recorded for that frame.
pub fn fingerprint_frame(frame: u64, choices: &[crate::choice::Choice], world: &mut World) -> u64 {
    let mut hasher = fnv_hasher();
    hasher = hash_u64(hasher, frame);
    let draws: Vec<&crate::choice::Choice> = choices.iter().filter(|c| c.frame == frame).collect();
    hasher = hash_usize(hasher, draws.len());
    for d in draws {
        hasher = hash_u64(hasher, d.value);
        hasher = hash_u64(hasher, d.bound);
    }
    // Canonical order: collect and sort all translations, so Query
    // iteration order never leaks into the fingerprint.
    // Harness-injected probe entities (the screen-liveness rig) are
    // excluded: their fixed pose is harness bookkeeping and would
    // leak probe presence into replay comparisons.
    let mut translations: Vec<[f32; 3]> = world
        .query_filtered::<&Transform, bevy_ecs::query::Without<crate::injected::HarnessInjected>>()
        .iter(world)
        .map(|t| [t.translation.x, t.translation.y, t.translation.z])
        .collect();
    translations.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    hasher = hash_usize(hasher, translations.len());
    for t in translations {
        for v in t {
            hasher = hash_f32_bits(hasher, v);
        }
    }
    hasher
}

fn fnv_hasher() -> u64 {
    0xcbf29ce484222325
}

fn hash_u64(mut h: u64, v: u64) -> u64 {
    for b in v.to_le_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn hash_usize(h: u64, v: usize) -> u64 {
    hash_u64(h, v as u64)
}

fn hash_f32_bits(h: u64, v: f32) -> u64 {
    hash_u64(h, v.to_bits() as u64)
}

/// Compare two per-frame series (fingerprints or state digests);
/// returns the first divergence. Frames out of step, or one series
/// longer than the other, also diverge.
pub fn compare(a: &[FrameFingerprint], b: &[FrameFingerprint]) -> Result<(), Divergence> {
    for (fa, fb) in a.iter().zip(b.iter()) {
        if fa.frame != fb.frame || fa.hash != fb.hash {
            return Err(Divergence {
                frame: fa.frame.min(fb.frame),
                pass_a_hash: fa.hash,
                pass_b_hash: fb.hash,
            });
        }
    }
    if a.len() != b.len() {
        let frame = a.len().min(b.len()) as u64;
        return Err(Divergence {
            frame,
            pass_a_hash: a.get(frame as usize).map(|f| f.hash).unwrap_or(0),
            pass_b_hash: b.get(frame as usize).map(|f| f.hash).unwrap_or(0),
        });
    }
    Ok(())
}

/// The one `replay_divergence` finding for a two-pass run, from the
/// fingerprint and (opt-in) state-digest comparisons; `None` when
/// neither diverged. Both merge into one violation so aggregated
/// reports and JUnit keep one (rule, target) pair.
pub(crate) fn divergence_violation(
    fingerprint: Option<Divergence>,
    digest: Option<Divergence>,
) -> Option<crate::state::ViolationEntry> {
    let first_frame = fingerprint
        .iter()
        .chain(digest.iter())
        .map(|d| d.frame)
        .min()?;
    let parts: Vec<String> = [("fingerprint", &fingerprint), ("state-digest", &digest)]
        .into_iter()
        .filter_map(|(what, div)| {
            div.as_ref().map(|d| {
                format!(
                    "{what} frame {}: pass A {:#018x} vs pass B {:#018x}",
                    d.frame, d.pass_a_hash, d.pass_b_hash
                )
            })
        })
        .collect();
    let cause = if fingerprint.is_none() {
        "hidden nondeterminism in a signal the narrow fingerprint does not \
         cover (resource values, entity/archetype counts, or UI state)"
    } else {
        "hidden nondeterminism (wall clock, unseeded RNG, or unordered iteration)"
    };
    Some(crate::state::ViolationEntry {
        rule: crate::rules::Rule::ReplayDivergence.into(),
        target: "run".to_string(),
        first_frame,
        last_frame: first_frame,
        count: 1,
        detail: format!("{} — {cause}", parts.join("; ")),
        last_detail: parts.join("; "),
        meta: None,
        issue: None,
    })
}

/// Run the scenario twice against freshly built Apps and verify the
/// per-frame fingerprints match.
///
/// # Footgun
///
/// Pass A MUTATES its App (driver resources, message registrations,
/// runner state are inserted into `app_a`). The `build` closure must
/// therefore construct a fresh, reconstruction-safe App each call —
/// if it captures or reuses partially-driven state, the two passes
/// compare unequal worlds and divergence noise results. The takeover
/// path avoids this entirely by re-running the game executable as a
/// subprocess per pass; prefer that mechanism (`"verify_replay": true`
/// in a scenario) when the game binary is available.
///
/// The returned report is that of the SECOND pass (both passes'
/// statuses must agree for the run to Pass; disagreement is itself a
/// divergence and reported as such).
pub fn run_scenario_verified(
    build: impl Fn() -> App,
    scenario: &Scenario,
) -> Result<crate::state::PlaytestReport, ScenarioError> {
    crate::scenario::validate_scenario(scenario)?;

    let mut app_a = build();
    let report_a = crate::driver::run_scenario(&mut app_a, scenario)?;
    let series_a = app_a
        .world_mut()
        .remove_resource::<ReplaySeries>()
        .map(|s| s.0)
        .unwrap_or_default();

    let mut app_b = build();
    let report_b = crate::driver::run_scenario(&mut app_b, scenario)?;
    let series_b = app_b
        .world_mut()
        .remove_resource::<ReplaySeries>()
        .map(|s| s.0)
        .unwrap_or_default();

    let status_b = report_b.status;
    let mut report = report_b;

    // A crash exempts the divergence check — it applies only to
    // completed runs. Compare fingerprint and digest (opt-in) together;
    // if either diverges, append ONE combined `replay_divergence`
    // violation so aggregated reports and JUnit don't have duplicate
    // (rule, target) pairs.
    let crashes_exempt = report_a.status == crate::enums::PlaytestStatus::Crash
        || status_b == crate::enums::PlaytestStatus::Crash;
    if !crashes_exempt {
        let fingerprint = compare(&series_a, &series_b).err();
        let digest = if scenario.record_digest {
            compare(&report_a.state_digest, &report.state_digest).err()
        } else {
            None
        };
        report
            .violations
            .extend(divergence_violation(fingerprint, digest));
    }

    // Both runs must agree on status; a Pass/Fail split is itself a
    // divergence signal the fingerprints may have missed (e.g. timing
    // oracle differences).
    if report_a.status != status_b {
        report.violations.push(crate::state::ViolationEntry {
            rule: crate::rules::Rule::ReplayDivergence.into(),
            target: "run".to_string(),
            first_frame: 0,
            last_frame: report.frame_count,
            count: 1,
            detail: format!(
                "passes report different statuses ({:?} vs {:?}) — \
                 determinism cannot be certified",
                report_a.status, status_b
            ),
            last_detail: "pass statuses differ".to_string(),
            meta: None,
            issue: None,
        });
    }

    // The status follows from the findings, as for any run. The report
    // is pass B's: a crash in pass B stays a Crash (it used to be
    // overwritten with Fail by the status-split finding).
    report.status = crate::verdict::verdict(
        status_b == crate::enums::PlaytestStatus::Crash,
        &report.violations,
        crate::verdict::Escalation::of(scenario),
        report.issue_gate.as_ref(),
    );

    // Attestation: the two-pass mechanism executed and both series
    // were compared (crash-exempt skips included — those still
    // COMPARED what could be compared, and the outcome is visible
    // in status/violations). This stamp asserts performance, not a
    // clean result: a divergence finding means verification ran
    // and found it.
    report.replay_verified = Some(true);

    // Recompute the finding summary LAST: the appends above
    // (divergence and/or status-split findings) landed AFTER the
    // driver computed it inside run_scenario, so a divergence-only
    // report would otherwise ship status: Fail with
    // finding_summary.gating: 0 — exactly the summary/status
    // disagreement the block exists to prevent. Same escalation
    // context the driver used, so the counts cannot disagree
    // with the status line.
    report.compute_finding_summary(
        scenario.strict_warnings,
        scenario.liveness.progress.require_surface,
    );

    Ok(report)
}

/// Resource carrying the recorded fingerprint series out of a run.
#[derive(bevy_ecs::prelude::Resource, Default)]
pub struct ReplaySeries(pub Vec<FrameFingerprint>);

/// System run each frame by the driver when verify_replay is set:
/// records the fingerprint of the current world + this frame's draws.
pub fn fingerprint_system(world: &mut World) {
    let frame = world
        .get_resource::<crate::driver::RunState>()
        .map(|s| s.frame)
        .unwrap_or(0);
    let recorded: Vec<crate::choice::Choice> = world
        .get_resource::<crate::driver::RunChoices>()
        .map(|c| c.0.recorded.clone())
        .unwrap_or_default();
    let draws: Vec<crate::choice::Choice> = recorded
        .iter()
        .filter(|c| c.frame == frame)
        .cloned()
        .collect();
    let hash = fingerprint_frame(frame, &draws, world);
    if let Some(mut series) = world.get_resource_mut::<ReplaySeries>() {
        series.0.push(FrameFingerprint { frame, hash });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(pairs: &[(u64, u64)]) -> Vec<FrameFingerprint> {
        pairs
            .iter()
            .map(|&(frame, hash)| FrameFingerprint { frame, hash })
            .collect()
    }

    #[test]
    fn frames_out_of_step_diverge_at_the_earlier_frame() {
        let div = compare(&series(&[(0, 1), (2, 5)]), &series(&[(0, 1), (1, 5)])).unwrap_err();
        assert_eq!(div.frame, 1);
    }

    #[test]
    fn no_divergence_no_violation() {
        assert!(divergence_violation(None, None).is_none());
    }

    #[test]
    fn one_violation_at_the_earliest_frame() {
        let div = |frame| Divergence {
            frame,
            pass_a_hash: 1,
            pass_b_hash: 2,
        };
        let v = divergence_violation(Some(div(7)), Some(div(3))).unwrap();
        assert_eq!((v.first_frame, v.last_frame), (3, 3));
        assert!(v.detail.contains("fingerprint frame 7"), "{}", v.detail);
        assert!(v.detail.contains("state-digest frame 3"), "{}", v.detail);
        assert!(!v.detail.contains("does not cover"), "{}", v.detail);

        let v = divergence_violation(None, Some(div(3))).unwrap();
        assert!(v.detail.contains("does not cover"), "{}", v.detail);
    }
}
