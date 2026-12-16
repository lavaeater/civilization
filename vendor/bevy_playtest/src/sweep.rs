//! Seed sweep, gated by the issues file.
//!
//! A single-seed battery verdict is LUCK-DEPENDENT (the flagship
//! `mines` fixture famously passes seed 42 and fails 3 of 5 sampled
//! seeds: its menu escapes only via a phase-precise click). The
//! sweep runs the same scenario across many seeds, deduplicates
//! failures by the issue fingerprint ([`crate::issues`]), and, with
//! an issues file configured, gates only on NEW or REOPENED findings
//! — giving CI memory across runs instead of a stateless per-seed
//! coin flip. The sweep reads the file itself (members never see it)
//! and records new findings into it with `BEVY_PLAYTEST_UPDATE_ISSUES`
//! set, as a single run does.
//!
//! # Reproducing a member
//!
//! The sweep drives each child through
//! [`crate::battery::BatteryConfig::seed_override`], which the takeover
//! honors over `scenario.bot.seed` via `BEVY_PLAYTEST_SEED` and which
//! also seeds the deterministic OS randomness. Exact reproduction is
//! one battery run with the same binary, scenario and
//! `seed_override: Some(43)`: the battery applies the same source-scan
//! key layering and randomness. `BEVY_PLAYTEST_SCENARIO=battery
//! BEVY_PLAYTEST_SEED=43 cargo run --features playtest --bin <game>`
//! is only an approximation: it skips both (the seed var alone is
//! inert — the takeover needs its scenario to take over at all).

use crate::battery::{self, BatteryConfig, BatteryError, DEFAULT_TIMEOUT_SECS};
use crate::driver::is_progress_informational_public;
use crate::enums::PlaytestStatus;
use crate::issues::{self, IssueMatch, IssueStatus, LoadOutcome, MintedIssues};
use crate::state::{canonical_target, PlaytestReport, ViolationEntry};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Default seed set: 42 (the default-seed canonical case) plus four
/// spread samples. Deliberately small — the sweep is a CI-budget
/// feature, and the issues gate (not seed count) is what gives CI
/// memory.
pub const DEFAULT_SWEEP_SEEDS: [u64; 5] = [42, 43, 99, 1234, 2718];

/// Upper bound on parallel members. Each member is a full battery
/// subprocess with its own render context; above this, CI hosts
/// thrash.
pub const MAX_PARALLEL: usize = 8;

// ---------------------------------------------------------------------------
// Sweep configuration and report
// ---------------------------------------------------------------------------

/// Sweep configuration. NOT `Default` — `binary` has no sensible
/// default (same contract as [`BatteryConfig`]). Builder methods
/// consume and return `Self` for `#[test]` ergonomics.
#[derive(Debug, Clone)]
pub struct SweepConfig {
    /// Feature-enabled game binary (`env!("CARGO_BIN_EXE_<game>")`).
    pub binary: String,
    /// Scenario path or [`battery::BUILTIN_BATTERY`].
    pub scenario: String,
    /// Seeds to run; empty uses [`DEFAULT_SWEEP_SEEDS`].
    pub seeds: Vec<u64>,
    /// Worker count for parallel members (clamped to 1..=[MAX_PARALLEL]).
    pub parallel: usize,
    /// Issues file ([`crate::issues`]) the sweep gates against and
    /// records into. `None` = ungated sweep (report-only).
    pub issues_path: Option<PathBuf>,
    /// Record the sweep's findings into the issues file (as
    /// `BEVY_PLAYTEST_UPDATE_ISSUES` does; either one turns it on).
    pub update_issues: bool,
    /// Per-member wall-clock timeout (seconds).
    pub timeout_secs: u64,
}

impl SweepConfig {
    /// Builtin battery, default seeds, default parallelism (4).
    pub fn new(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
            scenario: battery::BUILTIN_BATTERY.to_string(),
            seeds: DEFAULT_SWEEP_SEEDS.to_vec(),
            parallel: 4,
            issues_path: None,
            update_issues: false,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
        }
    }

    pub fn scenario(mut self, scenario: impl Into<String>) -> Self {
        self.scenario = scenario.into();
        self
    }

    pub fn seeds(mut self, seeds: Vec<u64>) -> Self {
        self.seeds = seeds;
        self
    }

    pub fn parallel(mut self, parallel: usize) -> Self {
        self.parallel = parallel;
        self
    }

    /// Gate against (and record into) the issues file at `path`.
    pub fn issues(mut self, path: impl Into<PathBuf>) -> Self {
        self.issues_path = Some(path.into());
        self
    }

    /// Record the sweep's findings into the issues file: new ones as
    /// open issues, known ones refreshed.
    pub fn update_issues(mut self, update: bool) -> Self {
        self.update_issues = update;
        self
    }

    /// Seeds the sweep actually runs: the defaults when none are
    /// authored, else the authored list SORTED ascending — members
    /// (and the serialized report) are seed-ordered regardless of
    /// authored order, and the first contributor of a fingerprint
    /// carries the lowest-seed detail.
    fn effective_seeds(&self) -> Vec<u64> {
        if self.seeds.is_empty() {
            DEFAULT_SWEEP_SEEDS.to_vec()
        } else {
            let mut seeds = self.seeds.clone();
            seeds.sort_unstable();
            seeds.dedup();
            seeds
        }
    }
}

/// One member run's serialized outcome.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SweepMember {
    pub seed: u64,
    /// Final report status on a completed run (`Pass`/`Fail`/`Crash`),
    /// or an infrastructure-error message (spawn/timeout/no-report —
    /// infrastructure failures do NOT fingerprint; they fail the
    /// sweep outright, like they fail a single battery run).
    pub status: Result<String, String>,
    /// Digest of the recorded bot draw stream on a completed run.
    /// Present so callers (and tests) can verify the seed override
    /// actually reached the bot WITHOUT re-running members by hand:
    /// members sweeping different seeds must show different digests
    /// (equal digests would mean the override never traveled and
    /// the sweep degenerated into N copies of one run). Digests are
    /// comparable WITHIN one process only (std hasher; not stable
    /// across Rust versions — never persist them). `None` on
    /// infrastructure failure.
    pub draw_digest: Option<u64>,
}

/// A blocking finding aggregated across seeds.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SweepFinding {
    /// Issue fingerprint ([`issues::fingerprint_of`]).
    pub fingerprint: String,
    pub rule: String,
    /// Canonical target ([`canonical_target`]).
    pub target: String,
    /// Seeds that produced this finding (ascending).
    pub seeds: Vec<u64>,
    /// Lowest-seed member's finding detail (canonical repro anchor).
    pub detail: String,
    /// The issue this finding matched, when an issues file is
    /// configured. `None` = NEW.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<IssueMatch>,
}

/// Gate classification against the issues file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SweepVerdict {
    /// No blocking findings on any seed.
    Clean,
    /// Every blocking finding matches an open or muted issue
    /// (non-blocking). Open issues that did NOT recur are reported
    /// as healed notes.
    Known,
    /// At least one finding is NEW (no issue) or REOPENED (matches
    /// a resolved issue), or a member is red on its own account.
    /// This is the blocking verdict.
    NewOrRegressed,
}

/// Result of a sweep.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SweepReport {
    /// Member outcomes, seed-ascending.
    pub members: Vec<SweepMember>,
    /// Blocking findings aggregated by fingerprint.
    pub findings: Vec<SweepFinding>,
    /// Open issues that did NOT recur on any seed (`id (rule:target)`)
    /// — likely fixed; mark them resolved so a recurrence gates again.
    pub healed: Vec<String>,
    /// Issues-file load problems (unreadable or invalid file, dropped
    /// entries): every affected finding gates NEW.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issue_notes: Vec<String>,
    /// What the sweep recorded into the issues file, present only
    /// when recording was on ([`SweepConfig::update_issues`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minted: Option<MintedIssues>,
    /// Seeds whose run FAILED yet produced no fingerprintable
    /// blocking finding — typically an escalated informational rule
    /// (e.g. `progress_surface_empty` under
    /// `progress.require_surface`, `log_warn` under
    /// `strict_warnings`), a vacuity finding or an infrastructure
    /// rule. The gate blocks on these — with or without an issues
    /// file: an unrecordable gating failure is never a clean verdict.
    /// Such findings cannot become issues; fix the game or the
    /// scenario instead.
    pub unfingerprinted_failures: Vec<u64>,
    /// Seeds whose run CRASHED. Crashes always gate — a crashed run
    /// certifies nothing, regardless of known fingerprints, and
    /// REGARDLESS of whether an issues file is configured.
    pub crashed_seeds: Vec<u64>,
    /// Gate classification. `None` only when no issues file is
    /// configured AND no member crashed or failed with an
    /// unrecordable gating finding (a fully clean report-only
    /// sweep); red members force `Some(NewOrRegressed)` even
    /// without a DB.
    pub verdict: Option<SweepVerdict>,
    /// Whether the `NewOrRegressed` verdict (if any) was driven by
    /// new or reopened findings, as opposed to red members
    /// (crashes / unrecordable failures) gating on their own
    /// account. Private, derived: the summary phrases the gate line
    /// from it so the printed cause matches the machine's decision.
    has_new_findings: bool,
}

impl SweepReport {
    /// Human-readable summary for a failing `#[test]` panic.
    pub fn summary(&self, config: &SweepConfig) -> String {
        let mut s = String::from("seed sweep findings:\n");
        for m in &self.members {
            match &m.status {
                Ok(status) => s.push_str(&format!("  seed {}: {status}\n", m.seed)),
                Err(e) => s.push_str(&format!("  seed {}: INFRASTRUCTURE ERROR: {e}\n", m.seed)),
            }
        }
        for f in &self.findings {
            let issue = match &f.issue {
                None => String::new(),
                Some(m) => format!(" (issue {}, {})", m.id, issues::status_name(&m.status)),
            };
            s.push_str(&format!(
                "  finding [{}:{}]{issue} on seeds {:?}\n    {}\n",
                f.rule, f.target, f.seeds, f.detail
            ));
        }
        for h in &self.healed {
            s.push_str(&format!(
                "  healed: issue {h} no longer reproduces — mark it resolved so a recurrence gates again\n"
            ));
        }
        for n in &self.issue_notes {
            s.push_str(&format!("  issues file: {n}\n"));
        }
        if let Some(m) = &self.minted {
            s.push_str(&format!(
                "  recorded: minted {:?}, updated {:?}, refused {:?}\n",
                m.minted, m.updated, m.refused
            ));
        }
        if !self.crashed_seeds.is_empty() {
            s.push_str(&format!(
                "  crashed seeds {:?}: a crashed run certifies nothing and always gates\n",
                self.crashed_seeds
            ));
        }
        if !self.unfingerprinted_failures.is_empty() {
            s.push_str(&format!(
                "  seeds {:?} failed with NO recordable finding — a vacuity or infrastructure finding, or an \
                 escalated informational rule the issues file cannot match; fix the game or the scenario\n",
                self.unfingerprinted_failures
            ));
        }
        match &self.verdict {
            Some(SweepVerdict::NewOrRegressed) => {
                // Name the machine's ACTUAL decision: crashes and
                // unrecordable failures gate the sweep on their own
                // account — "new findings" would misstate the cause
                // when every finding matched an open issue.
                if self.has_new_findings {
                    s.push_str("  gate: NEW OR REOPENED findings\n")
                } else if !self.crashed_seeds.is_empty()
                    && !self.unfingerprinted_failures.is_empty()
                {
                    s.push_str(
                        "  gate: crashed members AND unrecordable failures (all recorded findings known)\n",
                    )
                } else if !self.crashed_seeds.is_empty() {
                    s.push_str("  gate: crashed members (all recorded findings known)\n")
                } else {
                    s.push_str(
                        "  gate: unrecordable failed members (all recorded findings known)\n",
                    )
                }
            }
            Some(SweepVerdict::Known) => s.push_str("  gate: all findings known (non-blocking)\n"),
            Some(SweepVerdict::Clean) => s.push_str("  gate: clean\n"),
            None => s.push_str("  gate: none (ungated sweep)\n"),
        }
        if self.findings.iter().any(|f| f.issue.is_none()) && self.minted.is_none() {
            match &config.issues_path {
                Some(path) => s.push_str(&format!(
                    "  to record new findings as open issues, re-run with {}=1 (writes {})\n",
                    issues::ENV_UPDATE_ISSUES,
                    path.display()
                )),
                None => s.push_str(
                    "  to gate on known findings, configure SweepConfig::issues(<path>)\n",
                ),
            }
        }
        // Exact reproduction goes through the battery (same source-scan
        // layering, same deterministic OS randomness); the env-var
        // command is the quick approximation.
        s.push_str(
            "  reproduce a member exactly: battery::run_with_config with seed_override: Some(<seed>) \
             and the same binary and scenario\n",
        );
        s.push_str(&format!(
            "  approximate by hand (no source-scan key layering, real OS randomness): \
             BEVY_PLAYTEST_SCENARIO={scenario} BEVY_PLAYTEST_SEED=<seed> {bin}\n",
            scenario = config.scenario,
            // Works for both shapes: a bare game binary name
            // ("cargo run --bin <name>") and an absolute path (the
            // test-built CARGO_BIN_EXE_* form — run the path
            // directly; it is already built).
            bin = if std::path::Path::new(&config.binary).exists() {
                config.binary.clone()
            } else {
                format!("cargo run --features playtest --bin {}", config.binary)
            }
        ));
        s
    }
}

// ---------------------------------------------------------------------------
// Sweep execution
// ---------------------------------------------------------------------------

/// Bounded parallel map: run `f(0..n)` on `workers` scoped threads,
/// returning outcomes in INDEX order (completion order is irrelevant
/// — indices define the report's member order, and the slots write
/// one index each, so the `Mutex` never contends). Workers claim
/// indices via a shared atomic counter.
fn run_pool<T: Send>(n: usize, workers: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let slots: Vec<Mutex<Option<T>>> = (0..n).map(|_| Mutex::new(None)).collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..workers.min(n) {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if i >= n {
                    break;
                }
                *slots[i].lock().unwrap() = Some(f(i));
            });
        }
    });
    slots
        .into_iter()
        .map(|s| {
            s.into_inner()
                .expect("pool slot filled")
                .expect("worker set slot")
        })
        .collect()
}

/// One member's complete outcome: the lean serialized member plus
/// the full report when the run completed (needed for fingerprint
/// aggregation; dropped from the serialized [`SweepReport`]).
struct MemberOutcome {
    member: SweepMember,
    report: Option<PlaytestReport>,
}

/// Run one sweep member (a full battery run with a seed override).
fn run_member(config: &SweepConfig, seed: u64) -> MemberOutcome {
    let result = battery::run_with_config(&BatteryConfig {
        binary: config.binary.clone(),
        scenario: config.scenario.clone(),
        timeout_secs: config.timeout_secs,
        seed_override: Some(seed),
        // Sweep members parameterize via ENV_PARAMS by hand today;
        // a SweepConfig params axis can follow demand.
        params_override: None,
    });
    match result {
        Ok(report) => {
            let status = report.status.to_string();
            let draw_digest = Some(draw_stream_digest(&report.choices));
            MemberOutcome {
                member: SweepMember {
                    seed,
                    status: Ok(status),
                    draw_digest,
                },
                report: Some(report),
            }
        }
        Err(e) => MemberOutcome {
            member: SweepMember {
                seed,
                status: Err(e.to_string()),
                draw_digest: None,
            },
            report: None,
        },
    }
}

/// Within-process digest of a draw stream (see
/// [`SweepMember::draw_digest`]): the round-tripped JSON array
/// hashed as bytes, so it captures every recorded field without
/// requiring `Hash` on [`crate::choice::Choice`]. Std hasher; no
/// stability guarantees across Rust versions — never persist it.
fn draw_stream_digest(choices: &[crate::choice::Choice]) -> u64 {
    use std::hash::{Hash, Hasher};
    let json = serde_json::to_string(choices).expect("choices serialize");
    let mut h = std::hash::DefaultHasher::new();
    json.hash(&mut h);
    h.finish()
}

/// The scenario as the members' children ran it, from the first
/// report the driver finished (see [`ScenarioFlags`]).
fn member_scenario<'a>(reports: impl Iterator<Item = &'a PlaytestReport>) -> ScenarioFlags {
    reports
        .into_iter()
        .find(|r| r.finding_summary.is_some())
        .map(|r| ScenarioFlags {
            strict_warnings: r.escalation_context.strict_warnings,
            require_surface: r.escalation_context.require_surface,
            name: r.scenario_name.clone(),
            ran: true,
        })
        .unwrap_or_default()
}

/// Contextual escalation knobs the child applied when deciding
/// which violations gate (see `driver::is_progress_informational`),
/// and the scenario name the issue fingerprints key on, as a member
/// report recorded them. `ran` = some member's report carries them.
#[derive(Clone, Default)]
struct ScenarioFlags {
    strict_warnings: bool,
    require_surface: bool,
    name: Option<String>,
    ran: bool,
}

/// Recover the typed [`PlaytestStatus`] from the member's stringified
/// status (children report lowercase `pass`/`fail`/`crash`; unknown
/// strings are treated as failures, never passes).
fn typed_status(status: &Result<String, String>) -> Option<PlaytestStatus> {
    status.as_ref().ok().and_then(|s| match s.as_str() {
        "pass" => Some(PlaytestStatus::Pass),
        "fail" => Some(PlaytestStatus::Fail),
        "crash" => Some(PlaytestStatus::Crash),
        _ => None,
    })
}

/// Run the sweep: bounded worker pool over seeds (completion order
/// never defines member order — `seeds` order does), each member a
/// full battery subprocess inheriting temp-dir isolation, env
/// stripping and RAII cleanup from [`battery::run_with_config`].
/// Blocks until every member settles (member timeouts enforce the
/// bound; workers cannot hang past them).
pub fn run_sweep(config: &SweepConfig) -> Result<SweepReport, BatteryError> {
    let seeds = config.effective_seeds();
    let parallel = config.parallel.clamp(1, MAX_PARALLEL);
    let outcomes: Vec<MemberOutcome> =
        run_pool(seeds.len(), parallel, |i| run_member(config, seeds[i]));

    // Infrastructure failures fail the sweep outright: a member that
    // could not run says nothing about the game — same contract as a
    // single battery run. Findings aggregate only from completed
    // members.
    let mut infra: Vec<String> = Vec::new();
    for o in &outcomes {
        if let Err(e) = &o.member.status {
            infra.push(format!("seed {}: {e}", o.member.seed));
        }
    }
    if !infra.is_empty() {
        return Err(BatteryError::Sweep(format!(
            "sweep member infrastructure failure(s): [{}]",
            infra.join("; ")
        )));
    }

    // The child's gating is CONTEXTUAL — `is_progress_informational`
    // escalates `log_warn` under `strict_warnings` and
    // `progress_surface_empty` under `progress.require_surface` — and
    // the issue fingerprints key on the scenario's name. Both come
    // from what a member's child actually ran (its report), never
    // from re-loading the scenario here: game-registered presets and
    // parameter substitution only exist in the child. Any report the
    // driver finished carries them (a mid-run crash included; the
    // finding summary is stamped in the same call as the flags); only
    // an empty crash stub does not.
    let flags = member_scenario(outcomes.iter().filter_map(|o| o.report.as_ref()));
    let key = issues::scenario_key(flags.name.as_deref());
    // No member got as far as a finished report: the verdict is red
    // whatever the key.
    if config.issues_path.is_some() && flags.ran && flags.name.is_none() {
        return Err(BatteryError::Sweep(
            "the members' reports name no scenario, and an issues file needs \
             one: issue fingerprints key on it. Add \"name\": \"...\" to the \
             scenario, or, if it has one, rebuild the game binary: one built \
             against an older bevy_playtest does not report the name."
                .to_string(),
        ));
    }
    // A recordable finding: one the issues file can match (gating under
    // the scenario's context, not panic, vacuity or infrastructure).
    let recordable = |v: &ViolationEntry| {
        issues::fingerprint_of(v, &key).filter(|_| {
            issues::is_matchable(
                v.rule.as_str(),
                flags.strict_warnings,
                flags.require_surface,
            )
        })
    };

    // Aggregate recordable findings by fingerprint. Members iterate
    // seed-ascending (`effective_seeds` sorts), so the FIRST report
    // contributing a fingerprint carries the lowest-seed detail.
    let mut by_fp: BTreeMap<String, (SweepFinding, ViolationEntry)> = BTreeMap::new();
    for o in &outcomes {
        let report = o.report.as_ref().expect("infra handled above");
        for v in &report.violations {
            let Some(fp) = recordable(v) else {
                continue;
            };
            by_fp
                .entry(fp.clone())
                .and_modify(|(f, _)| {
                    if !f.seeds.contains(&o.member.seed) {
                        f.seeds.push(o.member.seed);
                    }
                })
                .or_insert_with(|| {
                    (
                        SweepFinding {
                            fingerprint: fp,
                            rule: v.rule.name().to_string(),
                            target: canonical_target(v.rule.as_str(), &v.target),
                            seeds: vec![o.member.seed],
                            detail: v.detail.clone(),
                            issue: None,
                        },
                        v.clone(),
                    )
                });
        }
    }
    let (mut findings, firsts): (Vec<SweepFinding>, Vec<ViolationEntry>) = by_fp
        .into_values()
        .map(|(mut f, v)| {
            f.seeds.sort_unstable();
            (f, v)
        })
        .unzip();

    // A member is "covered" only when EVERY violation the child
    // treated as gating is recordable — an `any()`-style check would
    // let a known `frozen_world` silently mask an unrecordable
    // escalated `log_warn` on the same member (composite member).
    let mut unfingerprinted_failures: Vec<u64> = Vec::new();
    let mut crashed: Vec<u64> = Vec::new();
    for o in &outcomes {
        let status = typed_status(&o.member.status).expect("infra handled above");
        if status == PlaytestStatus::Crash {
            // A crashed run certifies nothing, however the violation
            // bookkeeping shook out (same doctrine as
            // `run_and_expect_scoped_findings`): always gates.
            // Counted ONLY here — a crash with no recordable finding
            // would otherwise be double-listed under unrecordable
            // failures too.
            crashed.push(o.member.seed);
        } else if status != PlaytestStatus::Pass {
            let gating_uncovered = o.report.as_ref().is_some_and(|r| {
                r.violations.iter().any(|v| {
                    !is_progress_informational_public(
                        v.rule.as_str(),
                        flags.strict_warnings,
                        flags.require_surface,
                    ) && recordable(v).is_none()
                })
            });
            if gating_uncovered {
                unfingerprinted_failures.push(o.member.seed);
            }
        }
    }
    // Verdict. Crashed members and failed members with unrecordable
    // gating findings force RED regardless of whether an issues file
    // is configured: neither is a question the file could answer, and
    // a report-only sweep passing silently while every member is red
    // would contradict "a crashed run certifies nothing". With a file,
    // red members coexist with its classification (NewOrRegressed
    // wins).
    let red_members = !crashed.is_empty() || !unfingerprinted_failures.is_empty();
    let mut healed = Vec::new();
    let mut issue_notes = Vec::new();
    let mut minted = None;
    let (verdict, has_new_findings) = match &config.issues_path {
        None => (red_members.then_some(SweepVerdict::NewOrRegressed), false),
        Some(path) => {
            let mut load = LoadOutcome::load_path(path);
            issue_notes.append(&mut load.dropped_notes);
            issue_notes.append(&mut load.entry_drop_notes);
            let gate = issues::adjudicate(
                &firsts,
                &mut load,
                &key,
                flags.strict_warnings,
                flags.require_surface,
            );
            for (f, m) in findings.iter_mut().zip(gate.matches) {
                f.issue = m;
            }
            let new = findings.iter().any(|f| {
                f.issue
                    .as_ref()
                    .is_none_or(|m| m.status == IssueStatus::Resolved)
            });
            // A crashed or unrecordable member proves nothing about the
            // findings it never reached: no "mark it resolved" advice then.
            if !red_members {
                healed = load
                    .by_fingerprint
                    .values()
                    // Only this scenario's issues: the file may be shared.
                    .filter(|e| {
                        e.scenario_key == key
                            && e.status == IssueStatus::Open
                            // An issue this sweep's settings can never
                            // match was not tested, so it did not heal.
                            && issues::is_matchable(
                                &e.rule,
                                flags.strict_warnings,
                                flags.require_surface,
                            )
                            && !load.sighted.contains(&e.fingerprint)
                    })
                    .map(|e| format!("{} ({}:{})", e.id, e.rule, e.target))
                    .collect();
            }
            let update = config.update_issues
                || std::env::var_os(issues::ENV_UPDATE_ISSUES).is_some_and(|v| !v.is_empty());
            if update {
                minted = Some(if crashed.is_empty() {
                    // A failed write (a concurrent mint holding the
                    // lock, an invalid file) is reported, not fatal: the
                    // sweep's findings are still the report's content.
                    issues::mint(
                        path,
                        &firsts,
                        &key,
                        flags.strict_warnings,
                        flags.require_surface,
                        "battery",
                    )
                    .unwrap_or_else(|err| MintedIssues {
                        minted: Vec::new(),
                        updated: Vec::new(),
                        refused: vec![format!("nothing recorded: {err}")],
                    })
                } else {
                    // Same rule as a single run: a crashed run mints nothing.
                    MintedIssues {
                        minted: Vec::new(),
                        updated: Vec::new(),
                        refused: vec![format!("seeds {crashed:?} crashed: nothing recorded")],
                    }
                });
            }
            let verdict = if red_members || new {
                SweepVerdict::NewOrRegressed
            } else if findings.is_empty() {
                SweepVerdict::Clean
            } else {
                SweepVerdict::Known
            };
            (Some(verdict), new)
        }
    };

    Ok(SweepReport {
        members: outcomes.into_iter().map(|o| o.member).collect(),
        findings,
        healed,
        issue_notes,
        minted,
        unfingerprinted_failures,
        crashed_seeds: crashed,
        verdict,
        has_new_findings,
    })
}

/// Gate entry point for `#[test]` bodies: run the sweep, consult the
/// issues file (when configured), and panic only on NEW or REOPENED
/// findings — including members that failed with no recordable
/// finding or crashed outright (crashes gate even without an issues
/// file). Known findings pass with a printed note; open issues that
/// did not recur pass with a suggestion to mark them resolved (so a
/// future regression of the SAME bug gates again).
///
/// Composes with — never replaces — the other battery entry points:
/// a game with adjudicated per-scenario expectations keeps
/// `run_and_expect_scoped_findings`; this is the fleet-level memory
/// layer on top.
pub fn run_sweep_and_gate(config: &SweepConfig) -> SweepReport {
    let report = match run_sweep(config) {
        Ok(r) => r,
        Err(e) => panic!("{e}"),
    };
    match &report.verdict {
        Some(SweepVerdict::NewOrRegressed) => panic!("{}", report.summary(config)),
        _ => {
            // Silent only when there is nothing to say: known (or,
            // without an issues file, ungated) findings, healed issues,
            // issues-file load problems and what a recording run wrote
            // warrant a print even on a passing gate. Unrecordable failures never get here: they
            // force NewOrRegressed.
            if !report.findings.is_empty()
                || !report.healed.is_empty()
                || !report.issue_notes.is_empty()
                || report.minted.is_some()
            {
                println!("{}", report.summary(config));
            }
            report
        }
    }
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_crash_report_names_the_scenario_and_a_stub_does_not() {
        let stub = PlaytestReport::crashed_empty();
        let mut crashed = PlaytestReport::crashed_empty();
        crashed.finding_summary = Some(crate::state::FindingSummary {
            gating: 0,
            warn_only: 0,
            near_misses: Vec::new(),
        });
        crashed.scenario_name = Some("sweep-short".into());
        crashed.escalation_context.strict_warnings = true;
        let flags = member_scenario([&stub, &crashed].into_iter());
        assert!(flags.ran);
        assert_eq!(flags.name.as_deref(), Some("sweep-short"));
        assert!(flags.strict_warnings);
        assert!(!member_scenario([&stub].into_iter()).ran);
    }

    #[test]
    fn effective_seeds_defaults_when_empty() {
        let cfg = SweepConfig::new("unused-binary").seeds(Vec::new());
        assert_eq!(cfg.effective_seeds(), DEFAULT_SWEEP_SEEDS.to_vec());
        let cfg = SweepConfig::new("unused-binary").seeds(vec![7]);
        assert_eq!(cfg.effective_seeds(), vec![7]);
        // Authored order is normalized: members are seed-ascending
        // (serialized report order and lowest-seed detail carrier)
        // regardless of how the author listed them. Duplicates are
        // collapsed — the same seed twice is one member, not a
        // doubled finding seed-list.
        let cfg = SweepConfig::new("unused-binary").seeds(vec![99, 43, 7, 43]);
        assert_eq!(cfg.effective_seeds(), vec![7, 43, 99]);
    }

    #[test]
    fn run_pool_preserves_index_order() {
        // Completion order != index order: simulate staggered work and
        // check outcomes land at their own indices.
        let out = run_pool(8, 4, |i| {
            // Reverse-stagger: later indices finish first.
            std::thread::sleep(std::time::Duration::from_millis((8 - i) as u64));
            i * 10
        });
        assert_eq!(out, vec![0, 10, 20, 30, 40, 50, 60, 70]);
    }
}
