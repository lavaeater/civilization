//! The run's status, decided in one place from its findings.
//!
//! A report's status used to be set in several places as findings were
//! added. It is now a pure function of the run's outcome: whether the game
//! crashed, the findings, how the scenario escalates informational rules,
//! and (when an issues file was consulted) the issue gate's
//! classification.

use crate::enums::PlaytestStatus;
use crate::issues::{GateOutcome, IssueStatus};
use crate::state::ViolationEntry;

/// The scenario knobs that turn informational rules into gating ones.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Escalation {
    /// `strict_warnings`: `log_warn`, `progress_surface_empty` and
    /// `stalled_progress_advisory` gate.
    pub strict_warnings: bool,
    /// `liveness.progress.require_surface`: `progress_surface_empty`
    /// gates.
    pub require_surface: bool,
}

impl Escalation {
    /// The escalation a scenario declares.
    pub fn of(scenario: &crate::scenario::Scenario) -> Self {
        Escalation {
            strict_warnings: scenario.strict_warnings,
            require_surface: scenario.liveness.progress.require_surface,
        }
    }

    /// Whether a finding under `rule` fails the run (unknown rules do).
    pub fn gates(self, finding: &ViolationEntry) -> bool {
        !crate::driver::is_progress_informational_public(
            finding.rule.as_str(),
            self.strict_warnings,
            self.require_surface,
        )
    }
}

/// The status of a run.
///
/// - A crash is terminal: `Crash`, whatever the findings or the gate say.
/// - Otherwise `Fail` when any finding gates (see [`Escalation::gates`]),
///   else `Pass`.
/// - With an issue gate (an issues file was consulted): a NEW or
///   REOPENED finding fails the run; and a failing run passes when every
///   gating finding is a known issue (open or muted), since nothing new
///   or regressed remains.
pub fn verdict(
    crashed: bool,
    findings: &[ViolationEntry],
    escalation: Escalation,
    gate: Option<&GateOutcome>,
) -> PlaytestStatus {
    if crashed {
        return PlaytestStatus::Crash;
    }
    let base = if findings.iter().any(|f| escalation.gates(f)) {
        PlaytestStatus::Fail
    } else {
        PlaytestStatus::Pass
    };
    let Some(gate) = gate else {
        return base;
    };
    if gate
        .counts
        .as_ref()
        .is_some_and(|c| c.new > 0 || c.reopened > 0)
    {
        return PlaytestStatus::Fail;
    }
    let all_known = findings.iter().all(|f| {
        !escalation.gates(f)
            || f.issue
                .as_ref()
                .is_some_and(|m| m.status == IssueStatus::Open || m.status == IssueStatus::Muted)
    });
    if base == PlaytestStatus::Fail && all_known {
        PlaytestStatus::Pass
    } else {
        base
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issues::{IssueGateCounts, IssueMatch};
    use crate::rules::{FindingRule, Rule};

    fn finding(rule: Rule) -> ViolationEntry {
        ViolationEntry {
            rule: rule.into(),
            target: "world".into(),
            ..Default::default()
        }
    }

    fn known(mut f: ViolationEntry, status: IssueStatus) -> ViolationEntry {
        f.issue = Some(IssueMatch {
            id: "i-1".into(),
            status,
            muted_reason: None,
        });
        f
    }

    fn gate(new: u64, reopened: u64) -> GateOutcome {
        GateOutcome {
            counts: Some(IssueGateCounts {
                new,
                reopened,
                known_open: 0,
                known_muted: 0,
            }),
            ..Default::default()
        }
    }

    const PLAIN: Escalation = Escalation {
        strict_warnings: false,
        require_surface: false,
    };

    #[test]
    fn crash_is_terminal() {
        let findings = [finding(Rule::FrozenWorld)];
        assert_eq!(verdict(true, &[], PLAIN, None), PlaytestStatus::Crash);
        assert_eq!(
            verdict(true, &findings, PLAIN, Some(&gate(0, 0))),
            PlaytestStatus::Crash
        );
        assert_eq!(
            verdict(true, &findings, PLAIN, Some(&gate(1, 0))),
            PlaytestStatus::Crash
        );
    }

    #[test]
    fn gating_findings_fail_informational_ones_do_not() {
        assert_eq!(verdict(false, &[], PLAIN, None), PlaytestStatus::Pass);
        let warn = [finding(Rule::LogWarn)];
        assert_eq!(verdict(false, &warn, PLAIN, None), PlaytestStatus::Pass);
        let frozen = [finding(Rule::LogWarn), finding(Rule::FrozenWorld)];
        assert_eq!(verdict(false, &frozen, PLAIN, None), PlaytestStatus::Fail);
        // A rule this build does not know gates.
        let unknown = [ViolationEntry {
            rule: FindingRule::Unknown("rule_from_the_future".into()),
            ..Default::default()
        }];
        assert_eq!(verdict(false, &unknown, PLAIN, None), PlaytestStatus::Fail);
    }

    #[test]
    fn escalation_turns_informational_rules_into_gating_ones() {
        let warn = [finding(Rule::LogWarn)];
        let strict = Escalation {
            strict_warnings: true,
            ..PLAIN
        };
        assert_eq!(verdict(false, &warn, strict, None), PlaytestStatus::Fail);
        let empty_surface = [finding(Rule::ProgressSurfaceEmpty)];
        assert_eq!(
            verdict(false, &empty_surface, PLAIN, None),
            PlaytestStatus::Pass
        );
        let require = Escalation {
            require_surface: true,
            ..PLAIN
        };
        assert_eq!(
            verdict(false, &empty_surface, require, None),
            PlaytestStatus::Fail
        );
    }

    #[test]
    fn issue_gate_fails_new_findings_and_passes_known_ones() {
        let frozen = finding(Rule::FrozenWorld);
        assert_eq!(
            verdict(
                false,
                std::slice::from_ref(&frozen),
                PLAIN,
                Some(&gate(1, 0))
            ),
            PlaytestStatus::Fail
        );
        assert_eq!(
            verdict(false, &[], PLAIN, Some(&gate(0, 1))),
            PlaytestStatus::Fail
        );
        let open = known(frozen.clone(), IssueStatus::Open);
        let muted = known(finding(Rule::Panic), IssueStatus::Muted);
        assert_eq!(
            verdict(false, &[open.clone(), muted], PLAIN, Some(&gate(0, 0))),
            PlaytestStatus::Pass
        );
        // One gating finding that is not a known issue keeps the run red.
        assert_eq!(
            verdict(false, &[open, frozen], PLAIN, Some(&gate(0, 0))),
            PlaytestStatus::Fail
        );
        // A resolved issue is not known: it keeps the run red.
        let resolved = known(finding(Rule::FrozenWorld), IssueStatus::Resolved);
        assert_eq!(
            verdict(false, &[resolved], PLAIN, Some(&gate(0, 0))),
            PlaytestStatus::Fail
        );
    }
}
