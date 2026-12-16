//! One-line game integration: `PlaytestPlugin`.
//!
//! Add the plugin to your `App` (AFTER any plugin group such as
//! `DefaultPlugins`). When `BEVY_PLAYTEST_SCENARIO=<path>` is set at
//! process start, the plugin replaces the app's runner: the scenario
//! JSON is loaded, `run_scenario` drives the (already-built) app to
//! completion, the report is written to `BEVY_PLAYTEST_REPORT`
//! (default: scenario path + `.report.json`), the path is printed, and
//! the process exits with:
//!
//! - 0: Pass
//! - 1: Fail (gating violations)
//! - 2: Crash
//! - 3: harness/config error (unreadable scenario, invalid env value)
//!
//! When the env var is absent the plugin is inert: no runner swap, no
//! resources, no systems, no env reads past the one `var_os` check.
//!
//! With [`ENV_LINT`] also set, the takeover
//! LINTS the scenario instead of running it: every config error is
//! collected and reported at once (never first-error-only), the
//! report is written, and the process exits 0 (coherent config) or
//! 1 (findings) — see [`ENV_LINT`] for the mode's honest scope.
//!
//! # Headless by construction
//!
//! `set_runner` is last-set-wins: adding `PlaytestPlugin` after
//! `DefaultPlugins` overwrites winit's runner with the takeover runner,
//! and window creation (which happens inside winit's runner) never
//! executes. A stock `DefaultPlugins` game therefore runs headless
//! under takeover with no plugin-group swap and no window.
//!
//! # Ordering responsibility (no runtime guard)
//!
//! Plugin ordering is the user's responsibility, enforced by contract
//! rather than runtime detection: if `PlaytestPlugin` is added BEFORE
//! a group that sets a runner (e.g. `DefaultPlugins`), the group's
//! runner wins and the takeover is silently inert. No cheap reliable
//! runtime detection exists at plugin-build time (the competing runner
//! is not yet installed), so we document the requirement instead of
//! shipping a phantom guard. [`PlaytestDefaultPlugins`] remains as
//! optional sugar for an explicitly headless plugin graph.
//!
//! Unknown `BEVY_PLAYTEST_*` variables are rejected with exit code 3:
//! the scenario schema is strict (`deny_unknown_fields`), and env
//! strictness follows the same doctrine — a typo'd variable must never
//! be mistaken for a configured option.

use bevy_app::prelude::*;

/// Env var holding the scenario path. Absent => plugin inert.
/// Special literals: `"smoke"` (built-in smoke scenario) and
/// `"battery"` (built-in default battery — the zero-config verdict
/// run: single-seed chaos + all oracles).
pub const ENV_SCENARIO: &str = "BEVY_PLAYTEST_SCENARIO";
/// Optional report output path (default: `<scenario>.report.json`).
pub const ENV_REPORT: &str = "BEVY_PLAYTEST_REPORT";
/// Set: assert headlessness even without a scenario. When set, the
/// plugin (added after DefaultPlugins) replaces winit's runner with a
/// schedule loop so no window opens and no display is needed.
pub const ENV_HEADLESS: &str = "BEVY_PLAYTEST_HEADLESS";
/// Optional seed override (takeover runs): when set, overrides the
/// loaded scenario's `bot.seed` — including the built-in literals —
/// AFTER loading, so it composes with scan-layered scenario
/// variants. Set by the battery parent
/// ([`crate::battery::BatteryConfig::seed_override`], driven by the
/// seed sweep) and by hand for a quick single-run approximation:
/// `BEVY_PLAYTEST_SCENARIO=battery BEVY_PLAYTEST_SEED=<seed> cargo
/// run --features playtest --bin <game>` (without the battery's
/// source-scan key layering and deterministic OS randomness; the seed
/// var alone is inert — the takeover needs its scenario).
pub const ENV_SEED: &str = "BEVY_PLAYTEST_SEED";
/// Lint mode (takeover): when set alongside [`ENV_SCENARIO`], the
/// takeover runs the scenario linter INSTEAD of driving the game:
/// every config error is collected and reported at once (aggregate,
/// never first-error-only), followed by a type-registry probe of the
/// booted App (one warm-up frame) that catches definite resolution
/// errors — typo'd resource/component names, paths that cannot reach
/// a numeric leaf — before the process exits without running the
/// frame loop. The probe is silent about what it cannot confirm
/// (a component with no instances yet). A clean lint means "the
/// config is coherent", never "the game will pass": frame-level
/// judgments are out of scope. Alone (no scenario) the variable is
/// inert, like [`ENV_SEED`].
pub const ENV_LINT: &str = "BEVY_PLAYTEST_LINT";
pub use crate::sinks::ENV_ALLOW_MISSING_LOG_CAPTURE;
/// Seed for the deterministic-randomness shim the battery preloads into
/// the game process (Linux). Set by the battery parent; read by the shim
/// (`detrng/shim.rs`), never by the takeover itself.
pub const ENV_DETRNG_SEED: &str = "BEVY_PLAYTEST_DETRNG_SEED";

/// Opt-out for the deterministic-randomness shim, read by the battery
/// parent. Listed as known so an inherited value is never rejected.
pub const ENV_DETRNG_DISABLE: &str = "BEVY_PLAYTEST_DETRNG_DISABLE";

const KNOWN_ENV_VARS: [&str; 14] = [
    ENV_SCENARIO,
    ENV_REPORT,
    ENV_HEADLESS,
    ENV_REPLAY_PASS_B,
    ENV_REPLAY_PASS_B_DIGEST,
    ENV_ALLOW_MISSING_LOG_CAPTURE,
    ENV_DETRNG_SEED,
    // Battery-parent opt-out for the shim; harmless if inherited.
    ENV_DETRNG_DISABLE,
    // Test-selection var (set by the acceptance suite / CI matrix to
    // pick one fixture); inherited by the game process harmlessly.
    "BEVY_PLAYTEST_FIXTURE",
    ENV_SEED,
    // Lint mode; inert without ENV_SCENARIO.
    ENV_LINT,
    // Issue-DB file override + mint opt-in (issues module).
    crate::issues::ENV_ISSUES_FILE,
    crate::issues::ENV_UPDATE_ISSUES,
    // External parameter layer for parameterized scenarios
    // (params/preset/bot_overrides; see the params module).
    crate::params::ENV_PARAMS,
];

/// Exit codes for the takeover process contract.
pub mod exit_code {
    pub const PASS: i32 = 0;
    pub const FAIL: i32 = 1;
    pub const CRASH: i32 = 2;
    pub const CONFIG_ERROR: i32 = 3;
}

/// One-line integration plugin.
///
/// Inert unless [`ENV_SCENARIO`] is set; see the module docs.
#[derive(Default)]
pub struct PlaytestPlugin;

impl Plugin for PlaytestPlugin {
    fn build(&self, app: &mut App) {
        // Log-capture preflight: this plugin is contracted to be added
        // AFTER DefaultPlugins, so if the game uses DefaultPlugins its
        // LogPlugin has already claimed the write-once global tracing
        // default — log_error/log_warn findings would be silently
        // under-reported for the whole process. Detect NOW (plugin
        // presence is reliably queryable at this point) and warn with
        // remediation. Not fatal: headless games never capture
        // logs anyway, and ENV_ALLOW_MISSING_LOG_CAPTURE acknowledges
        // the loss deliberately.
        if std::env::var_os(ENV_SCENARIO).is_some()
            && app.is_plugin_added::<bevy::log::LogPlugin>()
            && std::env::var_os(ENV_ALLOW_MISSING_LOG_CAPTURE).is_none()
        {
            eprintln!(
                "bevy_playtest: LogPlugin was added before PlaytestPlugin — its \
                 tracing subscriber wins the global default and log capture will \
                 be OFF for this process. Use PlaytestDefaultPlugins (drops \
                 LogPlugin under a scenario run) or acknowledge with \
                 {}=1.",
                ENV_ALLOW_MISSING_LOG_CAPTURE
            );
        }

        match read_env_config() {
            Ok(Takeover::Inert) => {}
            Ok(Takeover::HeadlessAssert) => assert_headless(app),
            Ok(Takeover::Run(config)) => take_over(app, config),
            Err(err) => {
                eprintln!("bevy_playtest: {err}");
                // Rejection skeleton: the report-always contract
                // extends to the earliest config failures too. The
                // report path is derived exactly as read_env_config
                // would have derived it (the env-derived default or
                // the explicit BEVY_PLAYTEST_REPORT), so a parent
                // that knows where to look always finds the record.
                // When even ENV_SCENARIO is unusable there may be no
                // derivable path at all — the skeleton write is
                // best-effort and stderr stays authoritative.
                write_rejection_skeleton(&err);
                std::process::exit(exit_code::CONFIG_ERROR);
            }
        }
    }
}

/// Best-effort rejection-skeleton report on a pre-run config error:
/// a minimal `PlaytestReport` carrying one `config_error` violation
/// entry whose detail is the rejection reason, written wherever the
/// takeover would have written its run report. Nothing about the
/// game — the game never ran. Best-effort only: if the report path
/// cannot even be derived (no usable ENV_SCENARIO/ENV_REPORT), the
/// write is skipped and stderr remains the sole record, matching the
/// pre-contract status quo for truly unaddressable invocations.
pub(crate) fn write_rejection_skeleton(reason: &str) {
    let Some(path) = rejection_report_path() else {
        return;
    };
    let _ = write_rejection_report_to(&path, reason);
}

/// Derive the rejection report's path: the explicit ENV_REPORT if
/// set, else the env-derived default convention (beside the scenario
/// for files, the well-known literals' own files otherwise).
/// Returns None when no scenario value can yield a path.
fn rejection_report_path() -> Option<String> {
    if let Some(report) = std::env::var_os(ENV_REPORT) {
        return Some(report.to_string_lossy().into_owned());
    }
    let scenario = std::env::var_os(ENV_SCENARIO)?;
    let scenario = scenario.to_string_lossy().trim().to_string();
    if scenario.is_empty() {
        return None;
    }
    Some(if scenario == SMOKE_LITERAL {
        "bevy_playtest-smoke.report.json".to_string()
    } else if scenario == BATTERY_LITERAL {
        "bevy_playtest-battery.report.json".to_string()
    } else {
        format!("{scenario}.report.json")
    })
}

/// Build and write the rejection-skeleton report: status `Fail`,
/// harness_mode `takeover_config`, one `config_error` violation entry
/// carrying the rejection reason, `scenario_source` when derivable.
/// Returns the write error for the caller to surface on stderr.
fn write_rejection_report_to(path: &str, reason: &str) -> Result<(), String> {
    let mut report = crate::state::PlaytestReport::crashed_empty();
    report.harness_mode = "takeover_config".to_string();
    if let Some(scenario) = std::env::var_os(ENV_SCENARIO) {
        let scenario = scenario.to_string_lossy().trim().to_string();
        let source = if scenario == SMOKE_LITERAL {
            "builtin_smoke"
        } else if scenario == BATTERY_LITERAL {
            "builtin_battery"
        } else if scenario.is_empty() {
            ""
        } else {
            "file"
        };
        if !source.is_empty() {
            report.scenario_source = Some(source.to_string());
        }
    }
    report.error = Some(reason.to_string());
    report.violations = vec![crate::state::ViolationEntry {
        rule: crate::rules::Rule::ConfigError.into(),
        target: "takeover_config".to_string(),
        first_frame: 0,
        last_frame: 0,
        count: 1,
        detail: reason.to_string(),
        last_detail: reason.to_string(),
        meta: None,
        issue: None,
    }];
    // Same status and summary contracts as any run: pure functions of
    // the report's own rows (config_error gates, so the status is Fail).
    report.status = crate::verdict::verdict(
        false,
        &report.violations,
        crate::verdict::Escalation::default(),
        None,
    );
    // Same summary contract as any run: a pure function of the
    // report's own rows. config_error findings gate (a rejected
    // config is a failure, never informational) — and there is no
    // held trace and no near-miss row to add.
    report.compute_finding_summary(false, false);
    write_report(path, &report)
}

/// Env-derived takeover decision.
/// `Eq` dropped: `Takeover::Run` now carries the parsed external
/// parameter layer (serde_json values are ordered-but-not-Eq);
/// PartialEq keeps the test comparisons intact.
#[derive(Debug, Clone, PartialEq)]
pub enum Takeover {
    /// No env vars set: the plugin does nothing.
    Inert,
    /// Only [`ENV_HEADLESS`] set: assert headlessness, then run the app
    /// normally. The assertion must not degrade to a silent windowed
    /// run, and must not hijack the app either.
    HeadlessAssert,
    /// [`ENV_SCENARIO`] set: full takeover.
    Run(TakeoverConfig),
}

/// Env-derived takeover configuration (full takeover only).
#[derive(Debug, Clone, PartialEq)]
pub struct TakeoverConfig {
    pub scenario_path: String,
    pub report_path: String,
    /// Parsed external parameter layer (`BEVY_PLAYTEST_PARAMS`),
    /// default-empty; consulted by the file-scenario loader and
    /// stamped on the report when it contributes anything.
    pub params: crate::params::ScenarioOverrides,
}

/// Per-entity opt-out honored by `derived_transform_consistency` in
/// ANY selection mode: attach it once to an entity that legitimately
/// writes its `GlobalTransform` after transform propagation (camera
/// smoothing ghosts, interpolation layers) and the rule ignores that
/// entity, scoped to that rule alone — no other enumeration or
/// oracle consults it. Reflect-registered under takeover so the
/// selector/exclude grammar can coherently co-name it, but never a
/// requirement: the component is plain ECS, usable whether or not
/// this game reflects its own types.
///
/// Defined in `invariant_eval` (always compiled) because the
/// consistency recorder — built under every feature combination,
/// including in-process builds with no `plugin` module — resolves
/// its component ID to honor the marker. Re-exported here under the
/// original path so consumer code and docs are unchanged.
pub use crate::invariant_eval::SkipDerivedConsistency;

fn read_env_config() -> Result<Takeover, String> {
    for (key, _) in std::env::vars_os() {
        let Some(key) = key.to_str() else { continue };
        if key.starts_with("BEVY_PLAYTEST_") && !KNOWN_ENV_VARS.contains(&key) {
            return Err(format!(
                "unknown environment variable '{key}' (known: {KNOWN_ENV_VARS:?})"
            ));
        }
    }
    let scenario_path = match std::env::var_os(ENV_SCENARIO) {
        Some(path) => path.to_string_lossy().into_owned(),
        None => {
            return Ok(if std::env::var_os(ENV_HEADLESS).is_some() {
                Takeover::HeadlessAssert
            } else {
                Takeover::Inert
            })
        }
    };
    if scenario_path.trim().is_empty() {
        return Err(format!("{ENV_SCENARIO} is empty"));
    }
    let report_path = std::env::var_os(ENV_REPORT)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| {
            if scenario_path == SMOKE_LITERAL {
                "bevy_playtest-smoke.report.json".to_string()
            } else if scenario_path == BATTERY_LITERAL {
                "bevy_playtest-battery.report.json".to_string()
            } else {
                format!("{scenario_path}.report.json")
            }
        });
    // External parameter layer (BEVY_PLAYTEST_PARAMS): parsed here,
    // strictly — a malformed value is a config error before any
    // scenario is touched, matching the seed contract (a typo'd
    // parameter set believed to have run is the worst repro failure
    // mode there is).
    let params = match std::env::var_os(crate::params::ENV_PARAMS) {
        None => crate::params::ScenarioOverrides::default(),
        Some(raw) => crate::params::parse_env_params(&raw.to_string_lossy())?,
    };
    Ok(Takeover::Run(TakeoverConfig {
        scenario_path,
        report_path,
        params,
    }))
}

/// Replace the app's runner with the playtest takeover.
///
/// [`run_scenario`] owns the tick loop, so the takeover replaces
/// `App::run` semantics entirely rather than running as a system
/// inside the app's own schedule: winit's (or any other) runner is
/// swapped out before it can drive a single frame, the scenario drains
/// to completion under `run_scenario`'s loop, then the process exits.
/// Headless-assert contract: with only [`ENV_HEADLESS`] set there is
/// no runner swap, so a `WinitPlugin` present at build time means the
/// app WILL open a window. Refuse loudly instead (the documented
/// correct plugin order — groups before PlaytestPlugin — is exactly
/// when this detection is reliable).
#[cfg(feature = "takeover")]
fn assert_headless(app: &App) {
    if app.is_plugin_added::<bevy_winit::WinitPlugin>() {
        eprintln!(
            "bevy_playtest: {} is set but WinitPlugin is present and no \
             BEVY_PLAYTEST_SCENARIO is set to swap the runner — a window \
             would open. Remove WinitPlugin or set a scenario.",
            ENV_HEADLESS
        );
        std::process::exit(exit_code::CONFIG_ERROR);
    }
}

#[cfg(not(feature = "takeover"))]
fn assert_headless(_app: &App) {}

fn take_over(app: &mut App, config: TakeoverConfig) {
    // Register the derived-consistency opt-out marker: like the other
    // takeover-only mutations below, the game world only pays for
    // harness vocabulary when a harness run is actually happening —
    // the inert plugin adds no registry entries. Registration (not
    // just definition) keeps the type resolvable in the registry the
    // lint probe and the consistency recorder share.
    app.register_type::<SkipDerivedConsistency>();
    // Silence game audio for the run. Audio keeps working (sinks are
    // still created and played, so games that inspect their audio
    // behave as usual); only the output volume is zero. Bevy multiplies
    // every sink's volume by `GlobalVolume` when it creates the sink, and
    // this plugin is added after DefaultPlugins, so this overrides the
    // value AudioPlugin inserted.
    app.insert_resource(bevy::audio::GlobalVolume::new(bevy::audio::Volume::SILENT));
    app.set_runner(move |mut app: App| -> AppExit {
        run_takeover(&mut app, &config);
    });
}

fn run_takeover(app: &mut App, config: &TakeoverConfig) -> ! {
    // Rejection-skeleton helper scoped to THIS takeover: the report
    // path is known (part of the takeover config), so every
    // config-error exit below writes the machine-readable record
    // first — the report-always contract holds on every exit path
    // (B3, roundtable v0.25): a config rejection must be
    // distinguishable from a crash with no report, from the parent
    // alone, without parsing stderr prose.
    fn reject(config: &TakeoverConfig, reason: &str) -> ! {
        eprintln!("bevy_playtest: {reason}");
        if let Err(err) = write_rejection_report_to(&config.report_path, reason) {
            eprintln!("bevy_playtest: {err}");
        }
        std::process::exit(exit_code::CONFIG_ERROR);
    }
    // Parameterization provenance: stamped on the report below when
    // the loaded document (or the external layer) parameterized the
    // run; `None` for builtin literals and plain scenarios —
    // absence means "not parameterized", never "empty params".
    let mut effective_params: Option<crate::params::EffectiveParams> = None;
    let mut scenario = if config.scenario_path == SMOKE_LITERAL {
        match smoke_scenario() {
            Ok(s) => s,
            Err(err) => reject(config, &err),
        }
    } else if config.scenario_path == BATTERY_LITERAL {
        match battery_scenario() {
            Ok(s) => s,
            Err(err) => reject(config, &err),
        }
    } else {
        match load_scenario(&config.scenario_path, &config.params) {
            Ok(LoadedScenario::File {
                mut scenario,
                effective,
            }) => {
                // The external layer's bot_overrides apply AFTER
                // deserialization (typed, arm-level) — an external
                // caller flips the bot passive or changes its seed
                // without the scenario file's cooperation. They
                // stamp the report via the provenance below (verbatim
                // in EffectiveParams) so the run stays reproducible
                // from its own report.
                if let Some(bot_overrides) = &config.params.bot_overrides {
                    // Fleet lever (R1): arm-level overrides apply to
                    // EVERY effective bot — a `bots:` fleet sweeps
                    // passively or explores together.
                    for bot in scenario.bots.iter_mut().chain(scenario.bot.as_mut()) {
                        bot_overrides.apply(bot);
                    }
                }
                effective_params = effective;
                scenario
            }
            Err(err) => reject(config, &err),
        }
    };
    let source = if config.scenario_path == SMOKE_LITERAL {
        "builtin_smoke"
    } else if config.scenario_path == BATTERY_LITERAL {
        "builtin_battery"
    } else {
        "file"
    };
    // Seed override: applied AFTER scenario loading and BEFORE the
    // pass/replay dispatch so it covers every branch the takeover
    // can take — builtin literals, file scenarios and
    // scan-layered variants alike. Pass B (replay) is a fresh child
    // process re-running the same scenario env, so it inherits the
    // override from the environment automatically. A non-u64 value
    // is a config error, not a warning — this is a REPRO knob, and
    // a typo'd seed that silently runs the declared seed instead is
    // the worst possible failure mode (the operator believes they
    // reproduced a member they did not). Matches the strict env
    // contract: a typo'd setting must never be mistaken for a
    // configured option.
    if let Some(value) = std::env::var_os(ENV_SEED) {
        match value.to_string_lossy().parse::<u64>() {
            Ok(seed) => {
                // Fleet lever (R1): the seed stamps every effective
                // bot, matching the battery's override precedence.
                for bot in scenario.bots.iter_mut().chain(scenario.bot.as_mut()) {
                    bot.seed = seed;
                }
            }
            Err(_) => reject(
                config,
                &format!("{ENV_SEED} is not a u64 ('{}')", value.to_string_lossy()),
            ),
        }
    }
    // Lint mode intercept: with BEVY_PLAYTEST_LINT set, aggregate
    // every scenario error and exit — never reaching the frame loop.
    // Intercept BEFORE the verify_replay/run_scenario dispatch so
    // lint covers replay scenarios too.
    if std::env::var_os(ENV_LINT).is_some() {
        run_lint(app, &scenario, &config.report_path, source);
    }
    // Replay verification needs TWO freshly built Apps. The takeover
    // already owns process lifetime and `set_runner` hands us the App
    // after plugin-build; a true rebuild requires re-running the
    // game's construction, which only the game's own entry point can
    // do. Mechanism chosen: pass B re-runs the game executable as a
    // child process with the same scenario env and a marker variable;
    // the child runs one pass and writes its fingerprint series to a
    // file, which the parent compares against pass A. This is a true
    // rebuild — no mutable runtime state is shared between passes.
    let mut report = if scenario.verify_replay {
        match verify_replay_subprocess(app, &scenario, &config.report_path) {
            Ok(report) => report,
            Err(err) => reject(config, &err),
        }
    } else {
        match crate::driver::run_scenario(app, &scenario) {
            Ok(report) => report,
            Err(err) => {
                // Fail-fast is kept, but if the error was a scenario
                // VALIDATION rejection, point the author at lint mode:
                // it collects every rejection in one pass instead of
                // one per run. A validation rejection is exactly a
                // first element of the lint list (same walker), so the
                // identity check can never fire on unrelated errors
                // (run-guard, infra).
                if crate::scenario::lint_scenario(&scenario).first() == Some(&err) {
                    eprintln!(
                        "bevy_playtest: run with {}=1 to see all scenario \
                         errors at once",
                        ENV_LINT
                    );
                }
                reject(config, &err.to_string())
            }
        }
    };
    report.scenario_source = Some(source.to_string());
    // Parameterization stamp: the run's effective merged
    // parameters, preset name, and applied bot overrides —
    // recorded so a parameterized run's report is reproducible
    // from its own contents. Absent when no parameterization was
    // involved (builtin literals, plain scenarios); absence means
    // "not parameterized", never "empty parameters". Lint reports
    // never reach here and never carry it (the author already
    // knows the invocation's provenance; a lint report claiming
    // params it never ran with would be the exact
    // false-provenance risk this stamp exists to prevent).
    report.effective_params = effective_params;
    match write_report(&config.report_path, &report) {
        Ok(()) => {}
        Err(err) => reject(config, &err),
    }
    println!("bevy_playtest: report written to {}", config.report_path);
    let code = match report.status {
        crate::enums::PlaytestStatus::Pass => exit_code::PASS,
        crate::enums::PlaytestStatus::Fail => exit_code::FAIL,
        crate::enums::PlaytestStatus::Crash => exit_code::CRASH,
    };
    std::process::exit(code)
}

/// Run the scenario linter instead of the frame loop:
/// `BEVY_PLAYTEST_LINT=1 BEVY_PLAYTEST_SCENARIO=... <game>` collects
/// every scenario validation error at once (aggregate, never
/// first-error-only) and exits without running a single frame.
///
/// Exit codes: findings → [`exit_code::FAIL`] (rejected config,
/// front-loading the same rejections a normal run would give one at
/// a time), lint infra/config failures (report unwritable, etc.) →
/// [`exit_code::CONFIG_ERROR`]. A CLEAN lint exits
/// [`exit_code::PASS`] with the standard report — meaning "the
/// config is coherent", NEVER "the game will pass": frame-level
/// judgments are out of lint's scope entirely.
///
/// The report is the standard `PlaytestReport` (same schema every
/// other takeover run produces): status `fail`, `harness_mode` set
/// to the lint mode marker, and each finding riding `violations` as
/// a `lint_finding` entry (mirroring `scenario_error`'s channel) —
/// the rule name is lint-specific, so findings never mix with a
/// real run's oracle entries.
fn run_lint(
    app: &mut App,
    scenario: &crate::scenario::Scenario,
    report_path: &str,
    source: &str,
) -> ! {
    let mut findings = crate::scenario::lint_scenario(scenario);
    // Stage 2 — the type-registry probe: when stage 1 found nothing,
    // or when its findings are all NotImplemented gates (a rule whose
    // shape is fully validated but whose EVALUATION is gated off —
    // a gated rule's author still needs selector/exclude feedback).
    // Hard Rejected errors still suppress stage 2, because every
    // stage-2 check presupposes the stage-1 shape (a resource_check
    // with no `resource` field, say, has nothing to probe): findings
    // append to the same aggregate list, and the author fixes stage
    // 1 first when both stages fire, exactly like fixing the first
    // error before seeing the second today. A typo'd selector under
    // a gated rule surfaces at lint time instead of after the
    // recorder ships — the docs' "probe is live while gated" claim
    // is thereby true at every commit of the slice, not just after
    // the gate lifts.
    //
    // The probe runs REAL game schedules (plugin finishing plus one
    // warm-up frame) and shares the run's crash contract exactly: a
    // game that panics at boot must not turn a lint invocation into
    // an uncompilable-looking exit-101 crash with no report. The
    // panic hook, run guard, and catch_unwind mirror run_scenario's
    // doctrine — the game crashed, the config was never linted —
    // and the report says so in lint's schema (exit CRASH).
    let probe_gated_only = findings
        .iter()
        .all(|f| matches!(f, crate::scenario::ScenarioError::NotImplemented(_)));
    let probe_crashed = if (findings.is_empty() || probe_gated_only) && lint_probe_wanted(scenario)
    {
        crate::driver::install_panic_hook();
        let guard = crate::sinks::try_acquire_run().ok();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            lint_registry_probe(app, scenario)
        }));
        drop(guard);
        match result {
            Ok(found) => {
                findings.extend(found);
                false
            }
            Err(_) => true,
        }
    } else {
        false
    };
    // Findings print to stderr ONCE — here, after both stages have
    // contributed (printing per-stage would show stage-1 errors
    // twice: once eagerly, once beside their stage-2 siblings).
    for err in &findings {
        eprintln!("bevy_playtest: {err}");
    }
    if probe_crashed {
        eprintln!(
            "bevy_playtest: the game panicked during the lint warm-up frame — \
             this is a game boot crash, not a lint finding; the scenario was \
             not probed"
        );
    }
    let mut report = crate::state::PlaytestReport::crashed_empty();
    // Lint mode is not a run: its status is the lint verdict (a boot
    // crash, no lint finding, or lint findings), not crate::verdict.
    report.status = if probe_crashed {
        crate::enums::PlaytestStatus::Crash
    } else if findings.is_empty() {
        crate::enums::PlaytestStatus::Pass
    } else {
        crate::enums::PlaytestStatus::Fail
    };
    if probe_crashed {
        // The run's crash path fills `error` ("run loop panicked"); the
        // lint schema must be equally self-describing for machine
        // consumers — a crash report with no reason field leaves the
        // panic narrative stranded on stderr only.
        report.error = Some("game panicked during the lint warm-up frame".to_string());
    }
    report.harness_mode = HARNESS_MODE_LINT.to_string();
    report.scenario_source = Some(source.to_string());
    report.violations = findings
        .iter()
        .map(|err| crate::state::ViolationEntry {
            rule: crate::rules::Rule::LintFinding.into(),
            target: "scenario".to_string(),
            first_frame: 0,
            last_frame: 0,
            count: 1,
            detail: err.to_string(),
            last_detail: err.to_string(),
            meta: None,
            issue: None,
        })
        .collect();
    // Same summary contract as a real run: pure function of the
    // report's own rows plus escalation context (lint findings gate
    // unconditionally — never informational, never escalated — so
    // false/false is the accurate context here; a lint run has no
    // held trace, so no near-miss rows).
    report.compute_finding_summary(false, false);
    // Mint + lint is an incompatible pairing (issues.rs refuses
    // the same combination from the other side): lint findings are
    // authoring errors, never game bugs — minting them would write
    // candidate issues from a report that never ran a frame. Refuse
    // LOUDLY (stderr + the report's minted_issues witness block,
    // never a silent ignore; the twin is lint::
    // lint_e2e_mint_opt_in_is_refused_loudly_in_lint_mode).
    if std::env::var_os(crate::issues::ENV_UPDATE_ISSUES).is_some_and(|v| !v.is_empty()) {
        let refusal = format!(
            "mint refused: {} is incompatible with lint mode — \
             lint findings are authoring errors, never game bugs",
            crate::issues::ENV_UPDATE_ISSUES
        );
        eprintln!("bevy_playtest: {refusal}");
        report.minted_issues = Some(crate::issues::MintedIssues {
            minted: vec![],
            updated: vec![],
            refused: vec![refusal],
        });
    }
    if let Err(err) = write_report(report_path, &report) {
        eprintln!("bevy_playtest: {err}");
        std::process::exit(exit_code::CONFIG_ERROR);
    }
    println!("bevy_playtest: report written to {report_path}");
    let code = match report.status {
        crate::enums::PlaytestStatus::Pass => exit_code::PASS,
        crate::enums::PlaytestStatus::Fail => exit_code::FAIL,
        crate::enums::PlaytestStatus::Crash => exit_code::CRASH,
    };
    std::process::exit(code)
}

/// Whether the scenario has anything the type-registry probe could
/// ever find a DEFINITE error for. When it does not, the probe's
/// cost and risk (plugin finishing, one real warm-up frame — asset
/// loads, saves, anything a game does at Startup) would buy
/// nothing: the probe cannot produce a finding. Skipping the boot
/// keeps linting a probe-free scenario side-effect-free.
fn lint_probe_wanted(scenario: &crate::scenario::Scenario) -> bool {
    use crate::enums::InvariantRule;
    let invariant_probe = scenario.invariants.iter().any(|inv| {
        match inv.rule {
            InvariantRule::ComponentCheck
            | InvariantRule::ResourceCheck
            | InvariantRule::StagnantResource => true,
            // The probe arm for nodes_in_bounds resolves a
            // `with_component` selector against the registry; a
            // selector-less (all-entities) declaration gives it
            // nothing to resolve, so the boot would be paid for a
            // guaranteed-empty probe.
            InvariantRule::NodesInBounds => inv.target_selector.is_some(),
            // pairwise_separation resolves its selector via the
            // same registry machinery, at both probe and run time
            // (the driver-loop episode recorder uses the same
            // resolution).
            InvariantRule::PairwiseSeparation => true,
            // derived_transform_consistency resolves its optional
            // selector and exclude_components prefixes via the
            // same registry machinery at probe time (its
            // run-time recorder ships with the consistency
            // slice; until then the rule rejects at stage 1 with
            // NotImplemented).
            InvariantRule::DerivedTransformConsistency => true,
            // forbidden_region resolves its selector (and the
            // optional allow_if exemption component) via the same
            // registry machinery at probe time — the driver-loop
            // episode recorder uses the same resolution.
            InvariantRule::ForbiddenRegion => true,
            // spawn_safety resolves BOTH selectors via the same
            // registry machinery at probe time.
            InvariantRule::SpawnSafety => true,
            // entity_stagnation resolves its selector, its
            // variant-qualified watch_path, and leaf_where (path
            // + variant existence) via the registry at probe
            // time — the typos there are the probe's whole
            // purpose (a variant typo would otherwise
            // masquerade as "never true" for the entire run).
            InvariantRule::EntityStagnation => true,
            // structure_clearance resolves its selector, its
            // variant_any names (against the selector enum's
            // variant list), and its margin half (margin_component
            // + margin_path) via the registry at probe time — the
            // typos there are the probe's whole purpose (a variant
            // or margin typo would otherwise masquerade as
            // "never matches" / "never checkable" for the entire
            // run).
            InvariantRule::StructureClearance => true,
            // occupancy_cap resolves its selector via the same
            // registry machinery at probe time (radius/cap are
            // literals — no reflect paths to confirm).
            InvariantRule::OccupancyCap => true,
            // eventually_enters resolves its selector (and the
            // optional order_selector) via the same registry
            // machinery at probe time — same resolution the
            // driver-loop episode recorder uses.
            InvariantRule::EventuallyEnters => true,
            // entity_containment resolves BOTH selectors (target
            // and anchor) via the same registry machinery at
            // probe time — the driver-loop episode recorder uses
            // the same resolution; a typo in the anchor name
            // would otherwise masquerade as "anchor never
            // observed" for the entire run.
            InvariantRule::EntityContainment => true,
            // tracks resolves BOTH selectors (leader and
            // follower) via the same registry machinery at probe
            // time, and the two leaf paths via the entity-path
            // probe — a typo in the leader name or either leaf
            // would otherwise masquerade as "never observed" /
            // "never agreed" for the entire run.
            InvariantRule::Tracks => true,
            // The L4 temporal operators resolve their resource,
            // watched path, optional driver leaf (and
            // declared_reset's signal leaf) via the same
            // registry machinery at probe time — the typos there
            // would otherwise masquerade as "never observed" /
            // "never established" for the entire run.
            InvariantRule::GrowingSince
            | InvariantRule::Response
            | InvariantRule::Stays
            | InvariantRule::DeclaredReset => true,
            // action_effect resolves its scoped_to selector,
            // the ambient_reference selector (when declared),
            // and the leaf-form observable path via the
            // registry at probe time — the typos there are the
            // probe's whole purpose (a wrong scoped_to would
            // otherwise masquerade as an empty obligation set
            // for the entire run).
            InvariantRule::ActionEffect => true,
            // dangling_entity_ref resolves NOTHING by name — the
            // registry is the selection (every registered game
            // component is in scope), so there is no typo to
            // front-load: a boot would buy nothing.
            InvariantRule::DanglingEntityRef => false,
        }
    });
    invariant_probe || progress_surface_probe_wanted(scenario)
}

/// Whether the progress configuration names any surface entry the
/// probe could flag: markers (every non-off mode) and exact
/// `include_paths` entries (auto mode). The recorder resolves these
/// against registered-and-currently-inserted pairs at the run's
/// first sample, so a typo in them is a DEFINITE run error — the
/// class lint exists to front-load. Prefix entries (`foo::`) and
/// mode-off need no boot.
fn progress_surface_probe_wanted(scenario: &crate::scenario::Scenario) -> bool {
    let progress = &scenario.liveness.progress;
    if progress.mode == crate::scenario::ProgressMode::Off {
        return false;
    }
    let has_markers = progress.markers.iter().any(|m| !m.trim().is_empty());
    let has_exact_include = progress.mode == crate::scenario::ProgressMode::Auto
        && progress
            .include_paths
            .iter()
            .any(|p| !p.trim().is_empty() && !p.ends_with("::"));
    has_markers || has_exact_include
}

/// Stage 2: the type-registry probe. Booted-App checks stage 1 cannot
/// do — names and reflect paths resolve against the game's ACTUAL
/// TypeRegistry, not just the config's internal coherence.
///
/// Zero-frame contract (relaxed from a strict no-frames doctrine
/// to the warm-up doctrine): exactly ONE warm-up `app.update()` runs
/// before probing, so plugin building finishes, Startup schedules
/// run, and Startup-spawned entities exist for instance-level path
/// confirmation. One frame is not a playtest: no bot input, no
/// oracle evaluation, no frame-level judgments — the probe still
/// cannot say ANYTHING about how the game behaves across a run.
///
/// Doctrine — definite errors only:
/// - Resolution failures (unknown name, ambiguous short name, wrong
///   reflection data) are findings: these errors are certain to
///   resurface as `oracle_error` config errors at run time, so lint
///   front-loads them.
/// - Absence is NEVER a finding (the `reflect_resource` Absent
///   doctrine): a registered-but-never-inserted resource may arrive
///   later; entities may spawn after the single warm-up frame.
/// - Instance-level path failures are findings ONLY when an instance
///   exists to check against (present at the warm-up frame). When no
///   instance exists, the path stays UNCONFIRMED — stage 2 is silent
///   about it rather than guessing (a "cannot confirm" line for every
///   unprovable thing would bury the definite errors in noise).
///
/// Every stage-2 finding mirrors the run's resolution machinery —
/// the probe reuses `invariant_eval`'s builders
/// (`resolve_registration`, `resolve_entity_numeric_path`,
/// `reflect_resource`, `reflect_numeric_path`) so the wording
/// cannot drift between lint and run.
fn lint_registry_probe(
    app: &mut App,
    scenario: &crate::scenario::Scenario,
) -> Vec<crate::scenario::ScenarioError> {
    use crate::enums::InvariantRule;
    use crate::scenario::ScenarioError;

    // Finish plugin building exactly like the frame loop would, then
    // run exactly ONE warm-up update: Startup schedules execute and
    // their entities exist for the instance-level checks below.
    while matches!(app.plugins_state(), bevy_app::PluginsState::Adding) {
        bevy_tasks::tick_global_task_pools_on_main_thread();
    }
    if matches!(app.plugins_state(), bevy_app::PluginsState::Ready) {
        app.finish();
        app.cleanup();
    }
    app.update();

    let mut findings = Vec::new();
    let world = app.world_mut();
    let Some(atr) = world
        .get_resource::<bevy_ecs::reflect::AppTypeRegistry>()
        .cloned()
    else {
        // No registry at all: the same definite infra error the run's
        // oracle raises at frame 0 — front-load it. One finding per
        // probeable invariant, each naming its own tier, mirroring
        // the run's per-invariant oracle_error wording exactly (the
        // shared builder guarantees the match).
        for inv in &scenario.invariants {
            use crate::enums::InvariantRule;
            let tier = match inv.rule {
                InvariantRule::NodesInBounds => "with_component bounds checks",
                InvariantRule::ComponentCheck => "reflected component checks",
                InvariantRule::ResourceCheck | InvariantRule::StagnantResource => {
                    "reflected resource checks"
                }
                InvariantRule::PairwiseSeparation => "pairwise separation selector probes",
                InvariantRule::DerivedTransformConsistency => {
                    "derived-transform consistency selector probes"
                }
                InvariantRule::ForbiddenRegion => "forbidden region selector probes",
                InvariantRule::SpawnSafety => "spawn safety selector probes",
                InvariantRule::EntityStagnation => "entity stagnation selector probes",
                InvariantRule::StructureClearance => "structure clearance selector probes",
                InvariantRule::OccupancyCap => "occupancy cap selector probes",
                InvariantRule::EventuallyEnters => "eventually enters selector probes",
                InvariantRule::EntityContainment => "entity containment selector probes",
                InvariantRule::Tracks => "tracks selector probes",
                InvariantRule::GrowingSince
                | InvariantRule::Response
                | InvariantRule::Stays
                | InvariantRule::DeclaredReset => "L4 temporal leaf probes",
                InvariantRule::ActionEffect => "action effect selector probes",
                InvariantRule::DanglingEntityRef => "dangling entity ref sweeps",
            };
            findings.push(ScenarioError::Rejected(format!(
                "invariant '{}': {}",
                inv.name,
                crate::invariant_eval::no_atr_message(tier)
            )));
        }
        return findings;
    };
    let registry = atr.read();

    /// Every component name a selector names — the single form yields
    /// one name, the union form yields its members (authored order),
    /// and `all` yields none. Stage-2 probe arms iterate this so a
    /// union target gets the SAME definite-resolution probes a single
    /// name gets (union-or-nothing, the failing name in the error).
    fn probe_selector_names(selector: Option<&crate::enums::TargetSelector>) -> Vec<&str> {
        match selector {
            Some(crate::enums::TargetSelector::WithComponent { name }) => vec![name.as_str()],
            Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                names.iter().map(|n| n.as_str()).collect()
            }
            _ => Vec::new(),
        }
    }
    for inv in &scenario.invariants {
        let inv_name = |finding: &str| format!("invariant '{}': {finding}", inv.name);
        match inv.rule {
            InvariantRule::ComponentCheck => {
                // Stage 1 already guaranteed the shape (the probe runs
                // only on a stage-1-clean scenario). Union-or-nothing:
                // EVERY named component gets the full path probe
                // (decision 10) — the union walk dedups entities at
                // eval, so the probe is per name.
                let Some(path) = inv.path.as_deref() else {
                    continue;
                };
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    probe_component_check(world, &registry, inv_name, name, path)
                        .into_iter()
                        .for_each(|f| findings.push(f));
                }
            }
            InvariantRule::NodesInBounds => {
                // Selector names resolve dynamically at run time via
                // the same machinery the component_check probe below
                // uses; nothing extra to probe here beyond it.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    // Only the TYPE needs to resolve for bounds
                    // recording; there is no numeric path to confirm.
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
            }
            InvariantRule::PairwiseSeparation => {
                // Same probe doctrine as nodes_in_bounds: the
                // selector names a component TYPE that must resolve
                // at run time; there is no numeric path to confirm.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
            }
            InvariantRule::StructureClearance => {
                // Probe doctrine: the selector and the margin
                // component must resolve with component reflection
                // data; the margin PATH must statically resolve on
                // the margin component (index descent included — the
                // newtype `HullRadius(f32)` form's native leaf is
                // `0`); each variant_any entry must name a variant
                // that exists on the selector enum — a typo in any
                // of these would otherwise masquerade as "never
                // matches" / "never checkable" for the entire run.
                // Probe doctrine: the selector and the margin
                // component must resolve with component reflection
                // data; the margin PATH must statically resolve on
                // the margin component (index descent included — the
                // newtype `HullRadius(f32)` form's native leaf is
                // `0`); each variant_any entry must name a variant
                // that exists on the selector enum — a typo in any
                // of these would otherwise masquerade as "never
                // matches" / "never checkable" for the entire run.
                // Decision 10(b): under a union EVERY named
                // component must carry the variant — one name
                // lacking it rejects loudly naming it.
                let names = probe_selector_names(inv.target_selector.as_ref());
                for name in &names {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                        continue;
                    }
                    for variant in inv.variant_any.iter().flatten() {
                        // An enum ROOT probed with the bare variant name
                        // resolves iff the variant exists — the
                        // leaf_where definite-resolution hinge reused
                        // for set membership.
                        if let Err(why) =
                            crate::invariant_eval::probe_entity_watch_path(&registry, name, variant)
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                if let Some(margin_component) = inv.margin_component.as_deref() {
                    if let Err(why) = crate::invariant_eval::resolve_registration(
                        &registry,
                        margin_component,
                        "component",
                    ) {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    } else if let Some(margin_path) = inv.margin_path.as_deref() {
                        // Index descent is REQUIRED here, not a
                        // tracks-only nicety: the canonical margin
                        // form is a newtype `HullRadius(f32)` whose
                        // only reflect leaf is `0`.
                        if let Err(why) = crate::invariant_eval::probe_tracks_leaf_path(
                            &registry,
                            margin_component,
                            margin_path,
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::ForbiddenRegion => {
                // Same probe doctrine as pairwise: the selector
                // names a component TYPE that must resolve at run
                // time. allow_if is probed too — the exemption is a
                // definite component resolution (exact name, not a
                // prefix), so a typo in it is a DEFINITE run error
                // the lint front-loads.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
                if let Some(allow_if) = inv.allow_if.as_deref() {
                    if let Err(why) = crate::invariant_eval::resolve_registration(
                        &registry,
                        allow_if,
                        "component",
                    ) {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
            }
            InvariantRule::DerivedTransformConsistency => {
                // Same probe doctrine: an optional selector names a
                // component TYPE that must resolve at run time
                // (absent = the `*` default, the whole hierarchy).
                // exclude_components entries are deliberately NOT
                // probed — they are type-path PREFIXES
                // (progress-surface exclude grammar), so exact
                // resolution is the wrong question, and the
                // progress surface sets the precedent of leaving
                // excludes unprobed.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
            }
            InvariantRule::SpawnSafety => {
                // Same probe doctrine, applied to BOTH selectors:
                // the target selector names the judged archetype
                // and min_distance_from names the anchors — both
                // are component TYPES that must resolve.
                for selector in [inv.target_selector.as_ref(), inv.min_distance_from.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    for name in probe_selector_names(Some(selector)) {
                        if let Err(why) = crate::invariant_eval::resolve_registration(
                            &registry,
                            name,
                            "component",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::ResourceCheck | InvariantRule::StagnantResource => {
                let Some(resource) = inv.resource.as_deref() else {
                    continue;
                };
                // The watched leaf lives on the primary resource.
                let primary = crate::invariant_eval::reflect_resource(world, &registry, resource);
                if let Err(why) = &primary {
                    findings.push(ScenarioError::Rejected(inv_name(why)));
                } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &primary {
                    if let Err(why) = crate::invariant_eval::reflect_numeric_path(
                        *value,
                        inv.path.as_deref().expect("stage-1 guaranteed"),
                        "resource",
                    ) {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
                // stagnant_resource: the driver leaf lives on
                // `driver_resource`, or the primary resource when the
                // field is omitted (the documented default).
                if inv.rule == InvariantRule::StagnantResource {
                    let driver_root = inv.driver_resource.as_deref().unwrap_or(resource);
                    let driver =
                        crate::invariant_eval::reflect_resource(world, &registry, driver_root);
                    if let Err(why) = &driver {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &driver {
                        if let Err(why) = crate::invariant_eval::reflect_numeric_path(
                            *value,
                            inv.driver_path.as_deref().expect("stage-1 guaranteed"),
                            "resource",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::EntityStagnation => {
                // The probe resolves everything the recorder will:
                // the selector component, the variant-qualified
                // watch_path, leaf_where (path + variant), and
                // the resource driver when declared. All
                // definite-error — a typo in any would
                // masquerade as "never true" for the whole run.
                // Decision 10(a): under a union the watch_path
                // must resolve on EVERY named component; any
                // name that fails rejects with the FAILING NAME
                // in the error — never a silently narrowed set.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    // Selector type must resolve with component
                    // reflection data. Instance-level watch-path
                    // resolution is NOT probed per-entity: an entity
                    // whose enum is in a different variant fails
                    // path resolution legitimately (the leaf_where
                    // precondition, not an error) — only
                    // definite-type-level failures count, and the
                    // registry holds those.
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                        continue;
                    }
                    // The variant-bearing portion of watch_path:
                    // every segment must exist on the component's
                    // reflect data — fields resolve via the registry
                    // without needing a live instance, and an enum
                    // VARIANT name is checkable against the enum's
                    // variant list. This is the leaf_where "definite
                    // resolution" hinge (Q2): a variant typo can
                    // never masquerade as "never true."
                    if let Some(watch_path) = inv.watch_path.as_deref() {
                        if let Err(why) = crate::invariant_eval::probe_entity_watch_path(
                            &registry, name, watch_path,
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                    if let Some(leaf_where) = inv.leaf_where.as_deref() {
                        // Stage-1 guaranteed the `path == Variant`
                        // shape.
                        let (lw_path, variant) = leaf_where
                            .split_once("==")
                            .expect("stage-1 guaranteed shape");
                        if let Err(why) = crate::invariant_eval::probe_entity_watch_path(
                            &registry,
                            name,
                            format!("{}.{}", lw_path.trim(), variant.trim()).as_str(),
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                // A declared resource driver: resolve the leaf
                // on the resource, mirroring the
                // stagnant_resource probe above.
                if inv.driver.as_deref() == Some("resource") {
                    let Some(resource) = inv.driver_resource.as_deref() else {
                        continue;
                    };
                    let view = crate::invariant_eval::reflect_resource(world, &registry, resource);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) = crate::invariant_eval::reflect_numeric_path(
                            *value,
                            inv.driver_path.as_deref().expect("stage-1 guaranteed"),
                            "resource",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::OccupancyCap => {
                // Same probe doctrine as pairwise: the selector
                // names a component TYPE that must resolve at run
                // time. radius/cap are literals — no reflect
                // paths to confirm. A declared driver leaf
                // (pairwise's grammar) resolves like
                // pairwise's would; the probe front-loads the
                // definite resolution error.
                for name in probe_selector_names(inv.target_selector.as_ref()) {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
                if let (Some(res_name), Some(path)) =
                    (inv.driver_resource.as_deref(), inv.driver_path.as_deref())
                {
                    let view = crate::invariant_eval::reflect_resource(world, &registry, res_name);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, path, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::EventuallyEnters => {
                // Same probe doctrine as spawn_safety, applied
                // to BOTH selectors: the target selector names
                // the entities the obligation watches, the
                // optional order_selector names the per-entity
                // obligation set — both are component TYPES
                // that must resolve, and a typo in either is a
                // definite run error (a never-resolving
                // order_selector would otherwise masquerade as
                // a satisfied no-order rule for a whole run).
                for selector in [inv.target_selector.as_ref(), inv.order_selector.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    for name in probe_selector_names(Some(selector)) {
                        if let Err(why) = crate::invariant_eval::resolve_registration(
                            &registry,
                            name,
                            "component",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::EntityContainment => {
                // Same probe doctrine as spawn_safety, applied
                // to BOTH selectors: the target selector names
                // the judged entities, the anchor_selector
                // names the entities whose live translation
                // centers the box — both are component TYPES
                // that must resolve, and a typo in the ANCHOR
                // would otherwise masquerade as "anchor never
                // observed" (a config-error blur, not a crisp
                // stage-1 rejection) for a whole run.
                for selector in [inv.target_selector.as_ref(), inv.anchor_selector.as_ref()]
                    .into_iter()
                    .flatten()
                {
                    for name in probe_selector_names(Some(selector)) {
                        if let Err(why) = crate::invariant_eval::resolve_registration(
                            &registry,
                            name,
                            "component",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                // A declared driver leaf (forbidden_region's
                // grammar) resolves like FR's would; the probe
                // front-loads the definite resolution error.
                if let (Some(res_name), Some(path)) =
                    (inv.driver_resource.as_deref(), inv.driver_path.as_deref())
                {
                    let view = crate::invariant_eval::reflect_resource(world, &registry, res_name);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, path, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::Tracks => {
                // The probe resolves everything the episode
                // recorder will: both selector components (the
                // leader and follower sets) and both leaf paths,
                // via the fallback-aware entity-path probe
                // (selector component first, Transform fallback —
                // the run-time doctrine mirrored at probe time).
                // A typo in any would masquerade as "never
                // observed" / "never agreed" for the whole run.
                for (selector, path) in [
                    (inv.leader_selector.as_ref(), inv.leader_path.as_deref()),
                    (inv.follower_selector.as_ref(), inv.follower_path.as_deref()),
                ] {
                    // Union-or-nothing (decision 10): every named
                    // component resolves, and a declared leaf path
                    // probes against EVERY name — the tracks
                    // fallback-aware probe per name. `all`
                    // followers have no selector component to
                    // resolve; the leaf still walks below when a
                    // component IS at hand.
                    for name in probe_selector_names(selector) {
                        if let Err(why) = crate::invariant_eval::resolve_registration(
                            &registry,
                            name,
                            "component",
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                            continue;
                        }
                        if let Some(p) = path {
                            if let Err(why) = crate::invariant_eval::probe_tracks_leaf_with_fallback(
                                &registry, name, p,
                            ) {
                                findings.push(ScenarioError::Rejected(inv_name(&why)));
                            }
                        }
                    }
                }
                // A declared driver leaf (the shared soak grammar)
                // resolves like containment's would; the probe
                // front-loads the definite resolution error.
                if let (Some(res_name), Some(path)) =
                    (inv.driver_resource.as_deref(), inv.driver_path.as_deref())
                {
                    let view = crate::invariant_eval::reflect_resource(world, &registry, res_name);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, path, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::ActionEffect => {
                // The probe resolves what the obligation
                // machinery will read at the action frame:
                // the scoped_to component, the
                // ambient_reference component (when ambient
                // subtraction is declared), and — for the
                // leaf observable form — the leaf path via
                // the fallback-aware entity-path probe
                // (selector component first, Transform
                // fallback, GlobalTransform third tier: the
                // tracks doctrine mirrored at probe time).
                // Absence is NEVER a finding — definite
                // resolution errors only. Union-or-nothing
                // (decision 10): the leaf observable probes
                // against EVERY scoped_to name and EVERY
                // ambient_reference name.
                let scoped_names = probe_selector_names(inv.scoped_to.as_ref());
                for name in &scoped_names {
                    if let Err(why) =
                        crate::invariant_eval::resolve_registration(&registry, name, "component")
                    {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                        continue;
                    }
                    if let Some(crate::scenario::ActionObservable::Leaf { leaf, .. }) =
                        inv.observable.as_ref()
                    {
                        if let Err(why) = crate::invariant_eval::probe_tracks_leaf_with_fallback(
                            &registry, name, leaf,
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                for ref_name in probe_selector_names(inv.ambient_reference.as_ref()) {
                    if let Err(why) = crate::invariant_eval::resolve_registration(
                        &registry,
                        ref_name,
                        "component",
                    ) {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                    // The reference population resolves through ITS
                    // OWN chain (the runtime's per-population fix,
                    // HIGH-1): when the observable is a leaf, probe it
                    // against the reference component too — a drift
                    // reference whose leaf is only reachable through
                    // the OBLIGATED marker's component is a
                    // guaranteed-never-measured subtraction.
                    if let Some(crate::scenario::ActionObservable::Leaf { leaf, .. }) =
                        inv.observable.as_ref()
                    {
                        if let Err(why) = crate::invariant_eval::probe_tracks_leaf_with_fallback(
                            &registry, ref_name, leaf,
                        ) {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                // A declared driver leaf (the shared soak
                // grammar) resolves like tracks' would; the
                // probe front-loads the definite resolution
                // error.
                if let (Some(res_name), Some(path)) =
                    (inv.driver_resource.as_deref(), inv.driver_path.as_deref())
                {
                    let view = crate::invariant_eval::reflect_resource(world, &registry, res_name);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, path, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::GrowingSince
            | InvariantRule::Response
            | InvariantRule::Stays
            | InvariantRule::DeclaredReset => {
                // The L4 temporal probe mirrors the
                // stagnant_resource one: resolve the resource and
                // the watched leaf; resolve the declared driver
                // leaf when present; resolve declared_reset's
                // signal leaf. Absence is NEVER a finding (the
                // Absent doctrine: a late-arriving resource may
                // still resolve later) — definite resolution
                // errors only.
                let Some(resource) = inv.resource.as_deref() else {
                    continue;
                };
                let primary = crate::invariant_eval::reflect_resource(world, &registry, resource);
                if let Err(why) = &primary {
                    findings.push(ScenarioError::Rejected(inv_name(why)));
                } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &primary {
                    if let Err(why) = crate::invariant_eval::reflect_numeric_path(
                        *value,
                        inv.path.as_deref().expect("stage-1 guaranteed"),
                        "resource",
                    ) {
                        findings.push(ScenarioError::Rejected(inv_name(&why)));
                    }
                }
                // declared_reset: the signal leaf lives on the
                // SAME resource — resolve it against the primary.
                if inv.rule == InvariantRule::DeclaredReset {
                    if let (Ok(crate::invariant_eval::ResourceView::Value(value)), Some(sig)) =
                        (&primary, inv.signal_path.as_deref())
                    {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, sig, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
                // A declared driver leaf (the FR/stagnant grammar)
                // resolves like stagnant's would.
                if let (Some(res_name), Some(path)) =
                    (inv.driver_resource.as_deref(), inv.driver_path.as_deref())
                {
                    let view = crate::invariant_eval::reflect_resource(world, &registry, res_name);
                    if let Err(why) = &view {
                        findings.push(ScenarioError::Rejected(inv_name(why)));
                    } else if let Ok(crate::invariant_eval::ResourceView::Value(value)) = &view {
                        if let Err(why) =
                            crate::invariant_eval::reflect_numeric_path(*value, path, "resource")
                        {
                            findings.push(ScenarioError::Rejected(inv_name(&why)));
                        }
                    }
                }
            }
            InvariantRule::DanglingEntityRef => {
                // The sweep resolves NOTHING by name: the registry
                // is the selection. Nothing to probe here — the
                // arm exists because the match is exhaustive; the
                // run's own no-ATR oracle_error covers the only
                // infra failure this rule can hit.
            }
        }
    }
    // Progress-surface probe: markers and exact include_paths
    // entries resolve at the run's FIRST sampled frame, so a typo in
    // them is a definite run error (`oracle_error` at frame 0 plus
    // whatever second-order finding the missing channel causes) —
    // the exact class lint front-loads. Shared resolution with the
    // recorder (lint_probe_surface reuses initialize's flow), so the
    // message cannot drift between lint and run.
    for problem in crate::progress::lint_probe_surface(world, &scenario.liveness.progress) {
        findings.push(ScenarioError::Rejected(format!(
            "progress surface entry failed to resolve — {problem}"
        )));
    }
    findings
}

/// Probe one `component_check` invariant: the selector type must
/// resolve with component reflection data (definite errors — the run
/// would emit them as `oracle_error` at its first matched frame), and
/// the numeric `path` must resolve on every entity bearing the
/// selector at the warm-up frame (selector first, Transform
/// fallback — `eval_one`'s doctrine, mirrored word-for-word). Zero
/// matched entities: unconfirmed, no finding (the component may
/// spawn later).
fn probe_component_check(
    world: &bevy_ecs::prelude::World,
    registry: &bevy_reflect::TypeRegistry,
    inv_name: impl Fn(&str) -> String,
    name: &str,
    path: &str,
) -> Vec<crate::scenario::ScenarioError> {
    use crate::scenario::ScenarioError;
    let mut findings = Vec::new();
    let registration =
        match crate::invariant_eval::resolve_registration(registry, name, "component") {
            Err(why) => {
                findings.push(ScenarioError::Rejected(inv_name(&why)));
                return findings;
            }
            Ok(r) => r,
        };
    let Some(reflect_component) = registration.data::<bevy_ecs::reflect::ReflectComponent>() else {
        findings.push(ScenarioError::Rejected(inv_name(
            &crate::invariant_eval::not_a_reflected_component_message(name),
        )));
        return findings;
    };
    for entity_ref in world.iter_entities() {
        let Some(reflect) = reflect_component.reflect(entity_ref) else {
            continue;
        };
        // Selector first, Transform fallback — the shared resolver
        // guarantees the message matches eval_one's word-for-word,
        // including the entity annotation.
        let value = crate::invariant_eval::resolve_entity_numeric_path(reflect, &entity_ref, path);
        if let Err(why) = value {
            // One definite instance-level failure is enough: the run
            // hits it on the first matched frame.
            findings.push(ScenarioError::Rejected(inv_name(&why)));
            break;
        }
    }
    findings
}

/// Case-sensitive magic literal for the built-in smoke scenario.
pub const SMOKE_LITERAL: &str = "smoke";

/// `harness_mode` marker for lint-mode reports. Relocated to the
/// always-compiled `state` module as
/// [`crate::state::HARNESS_MODE_LINT`] (one definition — the core
/// `issues` module compares against it in every feature
/// combination); re-exported here so existing importers are
/// unchanged.
pub use crate::state::HARNESS_MODE_LINT;

/// Case-sensitive magic literal for the built-in default battery:
/// the zero-config battery run. Accepted as a `BEVY_PLAYTEST_SCENARIO`
/// value.
pub const BATTERY_LITERAL: &str = "battery";

/// The built-in smoke scenario: chaos bot, no authored invariants (the
/// global oracles still run), ~5s at default tps. Constructed in code
/// through the same `validate_scenario` path as a parsed file so it can
/// never drift from the schema contract.
pub fn smoke_scenario() -> Result<crate::scenario::Scenario, String> {
    let scenario: crate::scenario::Scenario = serde_json::from_str(
        r#"{"name":"smoke","bot":{"type":"chaos","seed":42},"duration_s":5.0,"liveness":{"progress":{"mode":"off"}}}"#,
    )
    .map_err(|err| format!("built-in smoke scenario failed to parse: {err}"))?;
    crate::scenario::validate_scenario(&scenario)
        .map_err(|err| format!("built-in smoke scenario failed validation: {err}"))?;
    Ok(scenario)
}

/// The built-in default battery: the zero-config battery run. Single
/// seeded chaos pass with all oracles (20s run, 15s frozen-world
/// grace — shorter than the run so the liveness oracle CAN fire;
/// static-screen games are covered by the grace, not by an unreachable
/// oracle). Progress-liveness runs in auto mode; a game with no
/// reflected game-state types gets an informational
/// `progress_surface_empty` finding (the blind spot is stated in the
/// report) instead of failing, so the quick start is green on a stock
/// game. The battery declares no progress either, so a stall is the
/// informational `stalled_progress_advisory`. A scenario file with
/// `"liveness": {"progress": {"require_surface": true}}` makes both
/// gate.
/// Multi-seed aggregation lands with the runner-side battery
/// API; the takeover runs one pass per process by design (replay
/// verification needs process-clean state).
pub fn battery_scenario() -> Result<crate::scenario::Scenario, String> {
    let scenario: crate::scenario::Scenario = serde_json::from_str(
        r#"{"name":"battery","bot":{"type":"chaos","seed":42,"explore":true},"duration_s":20.0,"liveness":{"timeout_s":15.0}}"#,
    )
    .map_err(|err| format!("built-in battery scenario failed to parse: {err}"))?;
    crate::scenario::validate_scenario(&scenario)
        .map_err(|err| format!("built-in battery scenario failed validation: {err}"))?;
    Ok(scenario)
}

/// Env var marking a replay-verification PASS-B child process: the
/// takeover skips verification (avoiding recursion), runs one pass,
/// writes the fingerprint series to the path in the value, and exits.
const ENV_REPLAY_PASS_B: &str = "BEVY_PLAYTEST_REPLAY_PASS_B_SERIES";
const ENV_REPLAY_PASS_B_DIGEST: &str = "BEVY_PLAYTEST_REPLAY_PASS_B_DIGEST";

/// Replay verification on the takeover path: pass A runs in this
/// process, writing its fingerprint series to a file; a child process
/// re-runs the game binary + scenario for pass B; the series are
/// compared and divergence becomes a ReplayDivergence violation.
fn verify_replay_subprocess(
    app: &mut App,
    scenario: &crate::scenario::Scenario,
    report_path: &str,
) -> Result<crate::state::PlaytestReport, String> {
    if !scenario.single_threaded {
        return Err(
            "verify_replay requires single_threaded: true (multi-threaded \
             schedules have nondeterministic system ordering)"
                .to_string(),
        );
    }

    // Pass A: this process.
    let mut report = crate::driver::run_scenario(app, scenario)
        .map_err(|err| format!("replay pass A failed: {err}"))?;
    let series_a = app
        .world_mut()
        .remove_resource::<crate::replay::ReplaySeries>()
        .map(|s| s.0)
        .unwrap_or_default();

    if std::env::var_os(ENV_REPLAY_PASS_B).is_some() {
        // We ARE the child: write the series, exit 0 (parent compares).
        let series_path = std::env::var(ENV_REPLAY_PASS_B).unwrap();
        let bytes = serde_json::to_vec(&series_a)
            .map_err(|err| format!("cannot serialize replay series: {err}"))?;
        std::fs::write(&series_path, bytes)
            .map_err(|err| format!("cannot write replay series '{series_path}': {err}"))?;
        // Opt-in broad digest series travels alongside the fingerprint
        // series so takeover replay verification covers the same widened
        // state surface as the in-process path.
        if let Some(digest_path) = std::env::var_os(ENV_REPLAY_PASS_B_DIGEST) {
            let digest_bytes = serde_json::to_vec(&report.state_digest)
                .map_err(|err| format!("cannot serialize digest series: {err}"))?;
            let digest_path = digest_path.to_string_lossy();
            std::fs::write(&*digest_path, digest_bytes).map_err(|err| {
                format!("cannot write replay digest series '{digest_path}': {err}")
            })?;
        }
        std::process::exit(0);
    }

    // Pass B: re-run the game binary as a child with the same env.
    let exe = std::env::current_exe()
        .map_err(|err| format!("cannot locate current executable for replay pass B: {err}"))?;
    let series_path = format!("{report_path}.replay-series-b.json");
    let digest_path = format!("{report_path}.digest-series-b.json");
    let output = std::process::Command::new(&exe)
        // Pass-B child must behave identically to a fresh run: strip
        // OUR report target (set explicitly below) and never inherit
        // takeover-adjacent env from the parent's environment.
        .env_remove("BEVY_PLAYTEST_REPORT")
        .env_remove("BEVY_PLAYTEST_HEADLESS")
        .env(ENV_REPLAY_PASS_B, &series_path)
        .env(ENV_REPLAY_PASS_B_DIGEST, &digest_path)
        .output()
        .map_err(|err| format!("cannot spawn replay pass B ({exe:?}): {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "replay pass B exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    let bytes = std::fs::read(&series_path)
        .map_err(|err| format!("cannot read replay pass B series: {err}"))?;
    let frames_b: Vec<crate::replay::FrameFingerprint> = serde_json::from_slice(&bytes)
        .map_err(|err| format!("corrupt replay pass B series: {err}"))?;
    let _ = std::fs::remove_file(&series_path);

    // Compare the fingerprint series, then (opt-in) the digest series.
    let mut fingerprint = None;
    let mut digest = None;
    if report.status != crate::enums::PlaytestStatus::Crash {
        fingerprint = crate::replay::compare(&series_a, &frames_b).err();
        if scenario.record_digest {
            let bytes = std::fs::read(&digest_path)
                .map_err(|err| format!("cannot read replay pass B digest series: {err}"))?;
            let digests_b: Vec<crate::digest::StateDigest> = serde_json::from_slice(&bytes)
                .map_err(|err| format!("corrupt replay pass B digest series: {err}"))?;
            digest = crate::replay::compare(&report.state_digest, &digests_b).err();
        }
    }
    let _ = std::fs::remove_file(&digest_path);
    if let Some(violation) = crate::replay::divergence_violation(fingerprint, digest) {
        report.violations.push(violation);
        // The status follows from the findings, as for any run (the
        // comparison above only runs when pass A did not crash).
        report.status = crate::verdict::verdict(
            report.status == crate::enums::PlaytestStatus::Crash,
            &report.violations,
            crate::verdict::Escalation::of(scenario),
            report.issue_gate.as_ref(),
        );
    }
    // Attestation: the two-pass mechanism executed (this parent ran
    // pass A in-process, re-ran the game as a subprocess for pass B,
    // and compared the series — crash-exempt skips still compared
    // what could be compared, outcome visible in status/violations).
    // Asserts performance, not a clean result: a divergence finding
    // means verification ran and found it.
    report.replay_verified = Some(true);

    // Recompute the finding summary LAST: the divergence append
    // above (and the status flip it carries) landed AFTER the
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

enum LoadedScenario {
    File {
        scenario: crate::scenario::Scenario,
        /// Parameterization provenance stamped on the report when
        /// the document (or the external layer) parameterized the
        /// run; `None` for a plain scenario — absence on the report
        /// means "not parameterized", never "empty params".
        effective: Option<crate::params::EffectiveParams>,
    },
}

/// Load a FILE scenario through the parameterization seam: parse
/// the raw JSON, strip + merge + substitute the parameter layers
/// (document `preset`/`params`, then the external
/// [`crate::params::ENV_PARAMS`] layer), and only THEN hand the
/// post-substitution tree to the strict schema. Substitution
/// therefore cannot widen the accepted-document boundary: every
/// strict rejection (deny_unknown_fields, validation, lint) sees
/// exactly what the author would have written by hand. Builtin
/// literals (smoke/battery) are typed Rust, not documents, and
/// bypass the seam — no parameterization axis there until asked.
fn load_scenario(
    path: &str,
    external: &crate::params::ScenarioOverrides,
) -> Result<LoadedScenario, String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("cannot read scenario '{path}': {err}"))?;
    let doc = serde_json::from_slice::<serde_json::Value>(&bytes)
        .map_err(|err| format!("invalid scenario '{path}' (not valid JSON): {err}"))?;
    let prepared = crate::params::prepare(doc, external)
        .map_err(|err| format!("invalid scenario '{path}': {err}"))?;
    let scenario = serde_json::from_value::<crate::scenario::Scenario>(prepared.document)
        .map_err(|err| format!("invalid scenario '{path}': {err}"))?;
    Ok(LoadedScenario::File {
        scenario,
        effective: prepared.effective,
    })
}

fn write_report(path: &str, report: &crate::state::PlaytestReport) -> Result<(), String> {
    let json = serde_json::to_string_pretty(report)
        .map_err(|err| format!("cannot serialize report: {err}"))?;
    std::fs::write(path, json).map_err(|err| format!("cannot write report '{path}': {err}"))
}

/// `DefaultPlugins` equivalent that plays well with [`PlaytestPlugin`].
///
/// Optional sugar: with plain `DefaultPlugins` + [`PlaytestPlugin`]
/// (plugin added after the group) the takeover runner already replaces
/// winit's event loop, so no window appears. This group exists for games
/// that prefer an explicit headless plugin graph.
///
/// - No env vars set: identical to `bevy::DefaultPlugins` (pure pass-through).
/// - [`ENV_SCENARIO`] or [`ENV_HEADLESS`] set: drops
///   `WinitPlugin` and adds `ScheduleRunnerPlugin::run_loop` so the app
///   ticks headless. (bevy_winit 0.20 builds its event loop eagerly in
///   `WinitPlugin::build` — a display-less host panics before any
///   runner swap could intervene, so removing the plugin is the only
///   reliable headless path.)
/// - [`ENV_SCENARIO`] only (a playtest run will drive this app via
///   `run_scenario`): additionally drops `LogPlugin` so the harness's
///   capture subscriber can install as the global tracing default —
///   `LogPlugin` would install its own at plugin-build time and the
///   global default is write-once per process, permanently blinding
///   log capture. The harness's fmt layer replaces LogPlugin's
///   console output (RUST_LOG honored, default INFO). Deliberately
///   NOT applied under [`ENV_HEADLESS`]: those run
///   the game normally and keep the game's own logging.
///
/// Requires the `takeover` feature (adds the `bevy_winit` and
/// `bevy` (DefaultPlugins) dependencies).
#[cfg(feature = "takeover")]
pub struct PlaytestDefaultPlugins;

#[cfg(feature = "takeover")]
impl bevy_app::prelude::PluginGroup for PlaytestDefaultPlugins {
    fn build(self) -> bevy_app::PluginGroupBuilder {
        let builder = bevy::DefaultPlugins.build();
        if std::env::var_os(ENV_SCENARIO).is_some() || std::env::var_os(ENV_HEADLESS).is_some() {
            let builder = builder.disable::<bevy_winit::WinitPlugin>().add(
                bevy_app::ScheduleRunnerPlugin::run_loop(std::time::Duration::from_secs_f64(
                    1.0 / 60.0,
                )),
            );
            // Only a scenario run installs the harness's capture
            // subscriber (run_scenario); headless-assert
            // children never do, so dropping LogPlugin there would
            // leave them with NO logging at all. Note: unconditional
            // `bevy::log::LogPlugin` reference relies on bevy's
            // default features including `bevy_log`.
            if std::env::var_os(ENV_SCENARIO).is_some() {
                builder.disable::<bevy::log::LogPlugin>()
            } else {
                builder
            }
        } else {
            builder
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_env<F: FnOnce() -> T, T>(vars: &[(&str, &str)], f: F) -> T {
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap_or_else(|poison| poison.into_inner());
        struct Guard(Vec<std::ffi::OsString>);
        impl Drop for Guard {
            fn drop(&mut self) {
                for key in &self.0 {
                    std::env::remove_var(key);
                }
            }
        }
        let mut removed = Vec::new();
        for (key, value) in vars {
            if std::env::var_os(key).is_some() {
                std::env::remove_var(key);
                removed.push(std::ffi::OsString::from(key));
            }
            std::env::set_var(key, value);
        }
        let guard = Guard(removed);
        let result = f();
        for (key, _) in vars {
            std::env::remove_var(key);
        }
        drop(guard);
        result
    }

    #[test]
    fn no_scenario_env_means_no_config() {
        with_env(&[], || {
            // No BEVY_PLAYTEST_* vars at all (parallel tests may set none).
            if std::env::var_os(ENV_SCENARIO).is_some() {
                return;
            }
            let cfg = read_env_config().unwrap();
            assert_eq!(cfg, Takeover::Inert);
        });
    }

    #[test]
    fn battery_scenario_literal_accepted() {
        // BEVY_PLAYTEST_SCENARIO=battery routes to the builtin battery.
        with_env(&[(ENV_SCENARIO, BATTERY_LITERAL)], || {
            let cfg = read_env_config().unwrap();
            assert_eq!(
                cfg,
                Takeover::Run(TakeoverConfig {
                    scenario_path: BATTERY_LITERAL.to_string(),
                    report_path: "bevy_playtest-battery.report.json".to_string(),
                    params: Default::default(),
                })
            );
        });
    }

    #[test]
    fn battery_scenario_validates() {
        battery_scenario().expect("built-in battery validates");
    }

    #[test]
    fn scenario_env_sets_paths() {
        with_env(
            &[(ENV_SCENARIO, "/tmp/s.json"), (ENV_REPORT, "/tmp/r.json")],
            || {
                let Takeover::Run(cfg) = read_env_config().unwrap() else {
                    panic!("expected Run")
                };
                assert_eq!(cfg.scenario_path, "/tmp/s.json");
                assert_eq!(cfg.report_path, "/tmp/r.json");
            },
        );
    }

    #[test]
    fn report_defaults_to_scenario_sibling() {
        with_env(&[(ENV_SCENARIO, "/tmp/s.json")], || {
            let Takeover::Run(cfg) = read_env_config().unwrap() else {
                panic!("expected Run")
            };
            assert_eq!(cfg.report_path, "/tmp/s.json.report.json");
        });
    }

    #[test]
    fn headless_only_env_yields_assert_branch() {
        with_env(&[(ENV_HEADLESS, "1")], || {
            let cfg = read_env_config().unwrap();
            assert_eq!(cfg, Takeover::HeadlessAssert);
        });
    }

    #[test]
    fn empty_scenario_env_rejects() {
        with_env(&[(ENV_SCENARIO, "  ")], || {
            let err = read_env_config().unwrap_err();
            assert!(err.contains("empty"), "{err}");
        });
    }

    #[test]
    fn unknown_env_var_rejects() {
        with_env(
            &[(ENV_SCENARIO, "/tmp/s.json"), ("BEVY_PLAYTEST_TURBO", "1")],
            || {
                let err = read_env_config().unwrap_err();
                assert!(err.contains("BEVY_PLAYTEST_TURBO"), "{err}");
            },
        );
    }

    #[test]
    fn plugin_is_inert_without_scenario() {
        if std::env::var_os(ENV_SCENARIO).is_some() {
            return;
        }
        let mut app = App::new();
        app.add_plugins(PlaytestPlugin);
        // Inert: no runner swap. Prove it by running to a normal exit.
        let exit = app.run();
        assert_eq!(exit, AppExit::Success);
    }

    #[test]
    fn smoke_literal_resolves_to_valid_scenario() {
        let scenario = smoke_scenario().expect("smoke validates");
        assert_eq!(scenario.single_bot().bot_type, crate::enums::BotType::Chaos);
        assert_eq!(scenario.duration_s, 5.0);
        assert_eq!(scenario.name.as_deref(), Some("smoke"));
    }

    #[test]
    fn smoke_literal_gets_cwd_report_default() {
        with_env(&[(ENV_SCENARIO, SMOKE_LITERAL)], || {
            let Takeover::Run(cfg) = read_env_config().unwrap() else {
                panic!("expected Run")
            };
            assert_eq!(cfg.report_path, "bevy_playtest-smoke.report.json");
        });
    }

    #[test]
    fn scenario_json_round_trips_into_config() {
        let dir = std::env::temp_dir();
        let path = dir.join("bevy_playtest_takeover_unit.json");
        let scenario: crate::scenario::Scenario =
            serde_json::from_str(r#"{"bot":{"type":"chaos","seed":3},"duration_s":0.1,"tps":60}"#)
                .unwrap();
        std::fs::write(&path, serde_json::to_vec(&scenario).unwrap()).unwrap();
        let loaded = match load_scenario(
            path.to_str().unwrap(),
            &crate::params::ScenarioOverrides::default(),
        )
        .unwrap()
        {
            LoadedScenario::File {
                scenario,
                effective,
            } => {
                // Plain scenario: no parameterization involved.
                assert!(effective.is_none());
                scenario
            }
        };
        assert_eq!(
            serde_json::to_value(&loaded).unwrap(),
            serde_json::to_value(&scenario).unwrap()
        );
        let _ = std::fs::remove_file(&path);
    }

    // -----------------------------------------------------------------------
    // Stage-2 registry probe (lint_registry_probe)
    // -----------------------------------------------------------------------

    /// Test game: a registered reflected resource, INSERTED; a
    /// registered-but-never-inserted resource (the Absent doctrine);
    /// a registered component with an instance spawned in Startup.
    mod probe_game {
        use bevy_app::prelude::*;
        use bevy_ecs::prelude::*;
        use bevy_transform::prelude::*;

        #[derive(Resource, Debug, bevy_reflect::Reflect)]
        #[reflect(bevy_ecs::reflect::ReflectResource)]
        pub struct Score {
            pub home: f32,
        }

        /// Registered, never inserted — legit for lint (late
        /// arrival), would be vacuity at run time, never a lint
        /// finding.
        #[derive(Resource, Debug, bevy_reflect::Reflect)]
        #[reflect(bevy_ecs::reflect::ReflectResource)]
        pub struct LateArriving {
            pub value: f32,
        }

        #[derive(Component, Debug, bevy_reflect::Reflect)]
        #[reflect(bevy_ecs::reflect::ReflectComponent)]
        pub struct Health {
            pub hp: f32,
        }

        pub fn app() -> App {
            let mut app = App::new();
            app.register_type::<Score>();
            app.register_type::<LateArriving>();
            app.register_type::<Health>();
            app.insert_resource(Score { home: 1.0 });
            // Spawned in the Startup schedule, exactly like a real
            // game: the probe's ONE warm-up update must bring this
            // entity into existence for the instance-level checks.
            app.add_systems(Startup, |mut commands: Commands| {
                commands.spawn((Health { hp: 3.0 }, Transform::default()));
            });
            app
        }
    }

    fn probe_json(invariants: serde_json::Value) -> crate::scenario::Scenario {
        let json = serde_json::json!({
            "bot": { "type": "chaos", "seed": 1 },
            "duration_s": 1.0,
            "invariants": invariants,
        });
        serde_json::from_value(json).expect("parse probe scenario")
    }

    /// A typo'd resource name is a definite error: unknown to the
    /// registry, the run would raise oracle_error at frame 0. Lint
    /// front-loads it.
    #[test]
    fn probe_flags_unknown_resource_name() {
        let scenario = probe_json(serde_json::json!([
            { "name": "score_watch", "rule": "resource_check",
              "resource": "Scroe", "path": "home", "check": "gt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings
                .iter()
                .any(|f| f.to_string().contains("unknown") && f.to_string().contains("Scroe")),
            "typo'd resource name must be a finding: {findings:?}"
        );
    }

    /// A registered-but-never-inserted resource (Absent doctrine) is
    /// NEVER a finding: late arrival is legitimate gameplay.
    #[test]
    fn probe_absent_resource_is_not_a_finding() {
        let scenario = probe_json(serde_json::json!([
            { "name": "late_watch", "rule": "resource_check",
              "resource": "LateArriving", "path": "value", "check": "gt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "Absent resource must not be a lint finding: {findings:?}"
        );
    }

    /// A bogus path on an INSERTED resource is a definite error —
    /// the instance exists, the leaf does not.
    #[test]
    fn probe_flags_bogus_path_on_present_resource() {
        let scenario = probe_json(serde_json::json!([
            { "name": "score_watch", "rule": "resource_check",
              "resource": "Score", "path": "hoem", "check": "gt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.iter().any(|f| f.to_string().contains("hoem")),
            "bogus path on present resource must be a finding: {findings:?}"
        );
    }

    /// A valid path on an inserted resource is clean — the happy
    /// path stays silent.
    #[test]
    fn probe_accepts_valid_resource_path() {
        let scenario = probe_json(serde_json::json!([
            { "name": "score_watch", "rule": "resource_check",
              "resource": "Score", "path": "home", "check": "gt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "valid resource check must lint clean: {findings:?}"
        );
    }

    /// A typo'd selector component name is a definite error.
    #[test]
    fn probe_flags_unknown_component_name() {
        let scenario = probe_json(serde_json::json!([
            { "name": "hp_watch", "rule": "component_check",
              "target_selector": { "with_component": { "name": "Heatlh" } },
              "path": "hp", "check": "lt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings
                .iter()
                .any(|f| f.to_string().contains("unknown") && f.to_string().contains("Heatlh")),
            "typo'd component name must be a finding: {findings:?}"
        );
    }

    /// A bogus path on an EXISTING entity (spawned in Startup, alive
    /// at the warm-up frame) is a definite error; a valid path
    /// resolving through the selector component is clean. Also the
    /// Transform fallback: `translation.x` resolves on the entity's
    /// Transform even though Health has no such field.
    #[test]
    fn probe_instance_level_component_paths() {
        // Bogus leaf on the selector component, entity exists.
        let scenario = probe_json(serde_json::json!([
            { "name": "hp_watch", "rule": "component_check",
              "target_selector": { "with_component": { "name": "Health" } },
              "path": "ph", "check": "lt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.iter().any(|f| f.to_string().contains("ph")),
            "bogus path on existing entity must be a finding: {findings:?}"
        );

        // Valid leaf on the selector component.
        let scenario = probe_json(serde_json::json!([
            { "name": "hp_watch", "rule": "component_check",
              "target_selector": { "with_component": { "name": "Health" } },
              "path": "hp", "check": "lt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "valid selector path must lint clean: {findings:?}"
        );

        // Transform fallback path: selector has no such field, the
        // entity's Transform does. eval_one's doctrine, mirrored.
        let scenario = probe_json(serde_json::json!([
            { "name": "hp_watch", "rule": "component_check",
              "target_selector": { "with_component": { "name": "Health" } },
              "path": "translation.x", "check": "lt", "value": 10.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "Transform-fallback path must lint clean: {findings:?}"
        );
    }

    /// An inserted REFLECTED-as-component-only type named as a
    /// resource: definite data-shape error (the run would raise
    /// oracle_error at frame 0).
    #[test]
    fn probe_flags_component_named_as_resource() {
        let scenario = probe_json(serde_json::json!([
            { "name": "hp_watch", "rule": "resource_check",
              "resource": "Health", "path": "hp", "check": "gt", "value": 0.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings
                .iter()
                .any(|f| f.to_string().contains("not a reflected Resource")),
            "a component named as a resource must be a finding: {findings:?}"
        );
    }

    /// stale stagnant_resource driver paths (the leaf the windows
    /// budget watches) probe exactly like watched leaves — on the
    /// driver_resource, or the primary resource by default.
    #[test]
    fn probe_stagnant_driver_paths() {
        // Driver on the primary resource, valid leaf: clean.
        let scenario = probe_json(serde_json::json!([
            { "name": "stag", "rule": "stagnant_resource",
              "resource": "Score", "path": "home", "driver_path": "home", "window_s": 0.5 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "valid stagnant_resource must lint clean: {findings:?}"
        );
        // Driver on the primary resource, BOGUS leaf: finding.
        let scenario = probe_json(serde_json::json!([
            { "name": "stag", "rule": "stagnant_resource",
              "resource": "Score", "path": "home", "driver_path": "hoem", "window_s": 0.5 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.iter().any(|f| f.to_string().contains("hoem")),
            "bogus driver_path on primary resource must be a finding: {findings:?}"
        );
    }

    /// entity_stagnation probe tier pin (G1, round-1 review): the
    /// watch_path probe falls back to the ENTITY'S Transform when
    /// the selector component lacks the path - the same doctrine
    /// the runtime recorder follows. Dropping the probe's second
    /// tier (the .or_else in resource_check.rs probe_entity_
    /// watch_path) leaves every other suite green, because the
    /// statue twins (tests/it/entity_stagnation.rs) run stage-1
    /// validation only and never exercise the lint path. These
    /// two forms are the only tests whose verdicts flip under that
    /// mutation.
    #[test]
    fn probe_entity_stagnation_transform_tier() {
        // POSITIVE: a Transform-resolving watch_path (Health has no
        // rotation field; the spawned entity's Transform does) must
        // lint CLEAN - the tier accepts pose watches under a
        // component-only marker.
        let scenario = probe_json(serde_json::json!([
            { "name": "stagnation_tf_fallback", "rule": "entity_stagnation",
              "target_selector": { "with_component": { "name": "Health" } },
              "watch_path": "rotation.z", "window_s": 2.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        assert!(
            findings.is_empty(),
            "Transform-tier watch under a selector-component-only marker must lint clean: {findings:?}"
        );

        // NEGATIVE: a path resolving on NEITHER root rejects naming
        // BOTH the component failure and the Transform failure -
        // the message-content twin of the runtime rejection; both
        // roots named is the load-time honesty contract.
        let scenario = probe_json(serde_json::json!([
            { "name": "stagnation_tf_fallback", "rule": "entity_stagnation",
              "target_selector": { "with_component": { "name": "Health" } },
              "watch_path": "rotatio.x", "window_s": 2.0 }
        ]));
        let mut app = probe_game::app();
        let findings = lint_registry_probe(&mut app, &scenario);
        let text = findings
            .iter()
            .map(|f| f.to_string())
            .find(|t| t.contains("rotatio.x"))
            .unwrap_or_else(|| panic!("bogus watch_path must be a finding: {findings:?}"));
        assert!(
            text.contains("resolves on neither the selector component")
                && text.contains("nor the entity's Transform"),
            "rejection must name BOTH roots (component and Transform): {text}"
        );
    }
}
