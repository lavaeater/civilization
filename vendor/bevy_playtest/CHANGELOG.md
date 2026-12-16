# Changelog

## [Unreleased]

## [0.39.0](https://github.com/mcanevet/bevy_playtest/compare/v0.38.0...v0.39.0) - 2026-12-14

### Fixed

- the unnamed-scenario sweep error also names a stale game binary
- a finished crash report still names the sweep's scenario
- the sweep keys issues on what its members ran
- sweep heals only issues it could sight, loads scenarios like the child, survives a failed recording
- the sweep heals only its own scenario's issues, and prints load problems
- keep ProgressSample nameable from the report

### Other

- [**breaking**] the seed sweep gates on the issues file
- [**breaking**] publish the library only
- [**breaking**] one ScenarioOverrides, one seed field
- [**breaking**] one replay comparator and one divergence finding
- [**breaking**] five Cargo features
- [**breaking**] drop report vocabulary nothing produces
- [**breaking**] remove the unused static input-reader scan
- [**breaking**] remove the unused subprocess probe pool

## [0.38.0](https://github.com/mcanevet/bevy_playtest/compare/v0.37.0...v0.38.0) - 2026-12-14

### Fixed

- *(progress)* a stall gates only when the scenario declares progress

### Other

- clean clippy under default features; current schema stamp
- ci Update taiki-e/install-action action to v2.91.1

## [0.37.0](https://github.com/mcanevet/bevy_playtest/compare/v0.36.0...v0.37.0) - 2026-12-11

### Fixed

- *(battery)* green quick start on stock games
- *(screen-liveness)* sample through a persistent readback, not Screenshot entities
- *(messages)* no stray line breaks in three finding and error texts
- *(oracles)* action_effect installs a fresh bookkeeping, as before

### Other

- *(scenario)* one table of rule-owned invariant fields
- *(driver)* the run-end input and vacuity guards become functions
- *(input)* the input channel setup moves to src/input.rs
- *(oracles)* progress liveness is an oracle
- *(oracles)* oracles install their bookkeeping; held.rs takes it back
- ci Update taiki-e/install-action action to v2.91.0
- retry renderer-using tests on CI's software GPU
- *(oracles)* one Oracle trait and list for the driver-loop checks
- *(verdict)* decide the run's status in one place
- *(findings)* [**breaking**] typed rule on findings
- golden report snapshots as a refactoring safety net
- *(discovery)* deduplicate ENGINE_DRIVER_NAMES into census

## [0.36.0](https://github.com/mcanevet/bevy_playtest/compare/v0.35.0...v0.36.0) - 2026-12-10

### Added

- *(oracles)* unconsumed_messages - report message channels nobody reads
- *(oracles)* dangling_entity_ref - flag references to despawned entities

### Other

- ci Update taiki-e/install-action action to v2.90.19
- *(unconsumed-messages)* RED twins for the unconsumed_messages oracle
- *(dangling-ref)* RED twins for the dangling_entity_ref oracle

## [0.35.0](https://github.com/mcanevet/bevy_playtest/compare/v0.34.0...v0.35.0) - 2026-12-10

### Added

- *(input)* scripted gamepad connect, buttons and axes
- *(discovery)* entities_on_screen - entity-to-pixel projection dump (GREEN)
- *(captures)* attest every report row; byte-comparable run manifest

### Other

- *(input)* fix stale threshold in T-gb-1 comment per review round-2
- *(input)* RED twins for the scripted gamepad surface
- sync fixtures/Cargo.lock after merge from main (bevy_mesh+bevy_sprite edges from the eos feature set; full-resolution --locked validated)
- *(eos)* tighten T-EOS-11 tie-break pin per review round-2
- *(entities_on_screen)* RED twins T-EOS-10, T-EOS-11 (rotated rect + tie-break)
- *(entities_on_screen)* RED twins T-EOS-1..9
- regenerate fixtures/Cargo.lock (main's lock stale: 0.33->0.34 version line; PR 193 lesson: version bumps regenerate all committed locks)
- *(captures)* RED twins T-ATT-1..7 for capture attestation and deterministic manifest
- ci Update Rust crate libc to 0.2.191

## [0.34.0](https://github.com/mcanevet/bevy_playtest/compare/v0.33.1...v0.34.0) - 2026-12-10

### Added

- *(issue-db)* NewOrRegressed gate + mint - GREEN implementation

### Fixed

- *(issues)* nits fold - drive the next-to-scenario resolution arm, refuse lint+mint loudly
- *(issues)* B4 review round-1 fold - strict schema per the deny_unknown_fields doctrine
- *(issues)* B2+B3 review round-1 fold - crash runs mint nothing, Crash is terminal
- *(issues)* B1 review round-1 fold - relocate canonical_target and HARNESS_MODE_LINT to core

### Other

- sync fixtures/Cargo.lock after merge from main
- *(issues)* twin-integrity fold - hand-derived fingerprint constants, elision sentinels
- *(issue-db)* RED twins T-ISSUE-1..9 for the NewOrRegressed gate

## [0.33.1](https://github.com/mcanevet/bevy_playtest/compare/v0.33.0...v0.33.1) - 2026-12-10

### Fixed

- *(oracles)* runaway bounds oracle honors declared nodes_in_bounds boxes

### Other

- *(bounds-oracle)* RED twins for the declared-bounds runaway false positive
- ci Update taiki-e/install-action action to v2.90.18

## [0.33.0](https://github.com/mcanevet/bevy_playtest/compare/v0.32.0...v0.33.0) - 2026-12-09

### Added

- *(report)* informational a11y tree dump (measured accessibility surface)
- *(input)* scripted scroll-wheel support for the scenario bot

### Other

- *(renovate)* never bump accesskit independently; it must track bevy_a11y's bundled copy
- *(a11y-tree)* RED twins T-A11Y-1..9 for the a11y tree dump
- *(validate)* pin suggest_similar dual-distance cap - BN-m
- *(input)* RED twins for the scripted scroll-wheel surface

## [0.32.0](https://github.com/mcanevet/bevy_playtest/compare/v0.31.0...v0.32.0) - 2026-12-09

### Added

- *(multi-bot)* GREEN grammar, driver, and consumers for bots fleets
- *(captures)* on_event capture trigger (M1-GENERIC poll)
- *(held)* populate component_check numeric extrema (observed_min/max, worst_frame)

### Fixed

- *(captures)* round-3 implementation-review folds for on_event
- *(held)* finite-only fold for component_check extrema - NaN never poisons the arc
- regenerate fixtures/Cargo.lock for the dependency bumps

### Other

- *(multi-bot)* fold round-2 pins (P6-P8) from the SHIP review
- *(multi-bot)* fold round-1 review findings (B1, P1-P3) into the twins
- *(multi-bot)* RED twins for the multi-bot scenario surface
- *(captures)* RED twins T-EVENT-1..5 for the on_event fast-follow
- *(held)* RED twin - NaN leaf must not poison component_check extrema
- Merge pull request #177 from mcanevet/renovate/rust-dependencies
- *(held)* RED twin - component_check extrema arms (observed_min/max, worst_frame)
- ci Update taiki-e/install-action action to v2.90.17
- ci Update rust dependencies

## [0.31.0](https://github.com/mcanevet/bevy_playtest/compare/v0.30.0...v0.31.0) - 2026-12-08

### Added

- *(bei)* bevy_enhanced_input declared-tier reader, intent-tap, and reconcile (bei-reader) ([#184](https://github.com/mcanevet/bevy_playtest/pull/184))

## [0.30.0](https://github.com/mcanevet/bevy_playtest/compare/v0.29.0...v0.30.0) - 2026-12-08

### Added

- *(captures)* scenario-authored walkthrough captures, phase 1 ([#182](https://github.com/mcanevet/bevy_playtest/pull/182))

## [0.29.0](https://github.com/mcanevet/bevy_playtest/compare/v0.28.1...v0.29.0) - 2026-12-07

### Added

- *(entity_stagnation)* Transform-tier fallback for watch_path — watch poses through constant tags
- *(selectors)* mutation-sweep controls for the marker-union litmus - M1-M7 twins
- *(selectors)* marker-union litmus suite + union-aware stage-2 probes - phase 3 of the marker-union build
- *(selectors)* union evaluation across every oracle - phase 2 of the marker-union build
- *(selectors)* with_component_any marker-union form - grammar variant, accessor, and silent-gate reroute

### Fixed

- *(selectors)* review round-1 G1/G2 + NG-1/NG-2 - union leader gate, membership-gated dedup, union render, mask cap

### Other

- *(comments)* refer to the round-1 review by role, not by name
- union selector grammar - with_component_any across rules, cross_population_only, union rendering
- ci Update taiki-e/install-action action to v2.90.16

## [0.28.1](https://github.com/mcanevet/bevy_playtest/compare/v0.28.0...v0.28.1) - 2026-12-06

### Added

- ddmin failure minimizer

### Other

- ci Update taiki-e/install-action action to v2.90.15

## [0.28.0](https://github.com/mcanevet/bevy_playtest/compare/v0.27.0...v0.28.0) - 2026-12-05

### Added

- structure_clearance rule - variable-margin spatial oracle

### Other

- split scenario.rs into src/scenario/ (model / keys / validate)
- *(renovate)* pin Bevy-locked wgpu crates against renovate bumps
- split invariant_eval.rs into src/invariant_eval/ family modules
- ci Update taiki-e/install-action action to v2.90.14

## [0.27.0](https://github.com/mcanevet/bevy_playtest/compare/v0.26.0...v0.27.0) - 2026-12-04

### Added

- *(bot)* turn_to/aim_at_point steering-compile forms for mouse_motion
- *(pairwise)* spatial_frame global tier -- composed-space pairwise_separation

### Fixed

- *(batch-1)* SP-N1/N3 comment + trailer polish, SP-N2 wording accuracy, F4 crash clause back-port

### Other

- ci Update taiki-e/install-action action to v2.90.13
- *(readme)* rewrite against a full claim audit; fix stale pins and one inverted caveat
- ci Update release-plz/action action to v0.5.149
- *(how-to)* round-1 review fixes — frames/judgments consistency, thin-witness vacuity framing, soak-explains-1.127 clause
- *(how-to)* prove-then-fix chapter — the RED -> fix -> flip loop
- *(battery)* two-tier determinism assertion rule for verify_replay scenarios

## [0.26.0](https://github.com/mcanevet/bevy_playtest/compare/v0.25.0...v0.26.0) - 2026-12-01

### Added

- *(action_effect)* S4 runtime + S5 held evidence + driver wiring
- *(action_effect)* O3 schema + lint + probe (RED battery first)

### Fixed

- *(ae-docs)* pre-0.26 string polish — miss-template leaf redundancy, window-fit precision, battery.md contract wording
- *(review)* item-10 review round — takeover-gate the litmus module, document the exemption contract
- *(battery)* golden-verdict pins exempt informational noise under the run's own escalation context
- *(action_effect)* adversarial-review fixes — per-population sampling, five vacuity clauses, action-frame window fit, spelling-normalized actions

### Other

- ci Update taiki-e/install-action action to v2.90.12
- *(battery)* item-10 RED litmus — informational disclosures break golden-verdict pins
- *(action_effect)* S7 reference coverage — scenario grammar, report fields, held causal story
- *(action_effect)* S6 behavior battery — RED litmus, green control, ambient-subtraction, vacuity clauses 1-3

## [0.25.0](https://github.com/mcanevet/bevy_playtest/compare/v0.24.0...v0.25.0) - 2026-11-30

### Added

- *(oracle)* the tracks recorder — disagreement episodes, closest-leader pooling
- *(schema)* the tracks rule — differential leaf agreement (authoring surface)
- *(oracle)* the t4 temporal recorder — four episode machines on the stagnant_resource machinery
- *(schema)* L4 temporal leaf operators — growing_since/response/stays/declared_reset grammar
- entity_containment — the entity-anchored box oracle (judgement layer O1)
- *(trace)* input-delivery trace with informational input_undelivered
- *(battery)* classify the rejection skeleton as ConfigRejected
- *(bot)* click-in-place authoring form + cursor_teleport disclosure
- *(takeover)* write a rejection skeleton report on the exit-3 path

### Fixed

- *(tracks)* third resolution tier — the composed axis reachable through a marker-scoped selector
- *(held)* admit entity_containment to the held trace
- *(validate)* tolerance is authored grammar on growing_since and declared_reset

### Other

- cargo fmt across the cycle's files (the CI lint job gates on fmt --all --check)
- *(review)* scope the third tier to with_component sides; complete the episode-tier held enumeration
- *(reference)* the tracks rule — authoring grammar, vacuity trio, episode meta, held evidence
- *(oracle)* the tracks behavioral battery — pile self-pair RED, gap re-seed, vacuity trio
- the four L4 temporal leaf operators across the three contract files
- *(litmus)* behavioral battery for the four L4 temporal operators — RED + negative + vacuity + schema boundary
- storefront README + crates.io keywords/description ([#151](https://github.com/mcanevet/bevy_playtest/pull/151))
- publish the grammar-extension vote record and amend proposal §7

## [0.24.0](https://github.com/mcanevet/bevy_playtest/compare/v0.23.0...v0.24.0) - 2026-11-28

### Other

- Fix fixtures compile: set params_override in BatteryConfig initializers
- Align the held-anchor docs and deduplicate the miss triage sort
- Harden the eventually_enters miss wire and pin the all-NaN corner
- Pin the eventually_enters behavior battery and document the rule
- Implement the eventually_enters walker, judgment and audit
- Add eventually_enters authoring grammar and load-time validation
- Reference docs: parameterized scenarios (params/preset/bot_overrides)
- Battery/sweep plumb-through for the params axis + end-to-end tests
- Parameterized scenarios: params/preset substitution + bot_overrides

## [0.23.0](https://github.com/mcanevet/bevy_playtest/compare/v0.22.0...v0.23.0) - 2026-11-27

### Other

- ci Update Rust to v1.100.1
- recompute finding_summary after divergence appends in both verify paths
- rewrap instant-fire as-built sentence
- forbidden_region as-built record + clip depth pin
- optional window_s instant-fire form for forbidden_region
- replay_verified edge disclosures from review
- replay_verified attestation on PlaytestReport
- passive backstops in all scripted-input emitters
- correct the prerequisite matrix's resource-type consequences
- with_component prerequisite matrix and scripted-input authoring notes
- scope the shared span bullet's fails-the-run clause to gating rules
- fix warn-only falsehoods in the peak-witness field docs
- review follow-up: pin the passive-hoist polarity and fix the raw_surface doc label
- hoist the passive input-honesty guards to bot-independent validation
- pass-side peak/margin extremums for pairwise and occupancy
- classify gating vs warn_only with the run's escalation context
- review follow-ups — wording truthfulness, suppression pin
- top-level finding_summary — the skim-guard block
- split the vacuity note vocabulary
- ci Update taiki-e/install-action action to v2.90.11

## [0.22.0](https://github.com/mcanevet/bevy_playtest/compare/v0.21.0...v0.22.0) - 2026-11-26

### Other

- review follow-ups — two wording nits
- docs — schema entry, report coverage, proposal AS-BUILT
- held-trace participation
- behavioral battery
- authoring grammar, density recorder, and warn-only wiring

## [0.21.0](https://github.com/mcanevet/bevy_playtest/compare/v0.20.0...v0.21.0) - 2026-11-26

### Added

- *(judgement)* forbidden_region — declarative no-go-zone oracle

### Other

- ci Update taiki-e/install-action action to v2.90.10
- reference docs and the proposal's AS-BUILT record
- held-trace battery and the pass-with-evidence doctrine
- behavioral battery and variant-aware leaf reads
- authoring grammar, probe, and runtime recorder
- ci Update taiki-e/install-action action to v2.90.9

## [0.20.0](https://github.com/mcanevet/bevy_playtest/compare/v0.19.0...v0.20.0) - 2026-11-25

### Added

- *(held)* extend the passing-invariant trace to spawn_safety
- *(spawn_safety)* archetype-entry spatial oracle — grammar, diff/judge recorder, wiring
- *(dtc)* [**breaking**] promote derived_transform_consistency to gating on flip-test evidence
- *(dtc)* pile-up flip-test evidence — RED/GREEN pair and rotation/scale negative

### Fixed

- *(review)* state the true id-reuse mechanism — eager allocation + bumped frees
- *(review)* fold reviewer NITs 1-3 — doc claim, error dedup, corner truth
- *(episode)* dedup recurring keys against the episode-wide seen-set

### Other

- spawn_safety — schema grammar, report fields, proposal cross-check
- *(spawn_safety)* respawn-ring litmus battery

## [0.19.0](https://github.com/mcanevet/bevy_playtest/compare/v0.18.0...v0.19.0) - 2026-11-24

### Added

- *(held)* extend the held-invariants trace to the episode rules
- *(held)* extend the held-invariants trace to the component tier

## [0.18.0](https://github.com/mcanevet/bevy_playtest/compare/v0.17.1...v0.18.0) - 2026-11-24

### Added

- *(judgement)* evaluate derived_transform_consistency at run time
- *(judgement)* add the derived_transform_consistency authoring grammar

### Other

- *(judgement)* generalize the episode-fold engine over keys and worst-direction

## [0.17.1](https://github.com/mcanevet/bevy_playtest/compare/v0.17.0...v0.17.1) - 2026-11-24

### Added

- *(judgement)* add the demon-stack litmus fixture

## [0.17.0](https://github.com/mcanevet/bevy_playtest/compare/v0.16.0...v0.17.0) - 2026-11-23

### Added

- *(judgement)* evaluate pairwise_separation at run time
- *(judgement)* add the pairwise_separation authoring grammar
- *(judgement)* add the shared episode-fold engine

### Fixed

- *(progress)* name the ECS role attributes in remediation texts

### Other

- crate-root the episode intra-doc links
- record the dogfooding roadmap vote for the judgement layer
- add the entity-scoped judgement-layer proposal
- disclose the zero-config battery's counts-only progress surface
- *(readme)* add a Bazel runfiles recipe next to the cargo one
- *(readme)* make the quick-start snippet clippy-clean

## [0.16.0](https://github.com/mcanevet/bevy_playtest/compare/v0.15.0...v0.16.0) - 2026-11-23

### Added

- *(lint)* probe progress-surface names in lint stage 2
- *(lint)* stage-2 type-registry probe of the booted App

### Fixed

- *(invariants)* suggest containers for generic-arg typos; rank own-segment matches first
- *(invariants)* suggest candidates for full-path typos too
- *(invariants)* refine driver rate-consistency keying
- *(lint)* tighten the probe gate; disclose it in the docs
- *(lint)* give crash reports an `error` narrative; pin the crash path e2e
- *(lint)* print findings to stderr once, after both stages
- *(invariants)* window-unit review fixes — rate-key aliasing, frozen-driver wording, boundary pins
- *(invariants)* parameterize resolve_registration nouns, upgrade did-you-mean
- *(lint)* contain warm-up panics, gate the probe, share oracle message builders
- *(invariants)* judge stagnant_resource windows in the driver's unit

### Other

- note the one-unit shortfall of exact budget windows

## [0.15.0](https://github.com/mcanevet/bevy_playtest/compare/v0.14.0...v0.15.0) - 2026-11-22

### Added

- *(scenario)* allow observe-only (passive) scenarios
- *(dx)* BEVY_PLAYTEST_LINT aggregates scenario rejections
- *(battery)* BatteryConfig::new constructor for the common path
- *(report)* trace passing invariants (held_invariants section)

### Fixed

- *(held)* scrub remaining internal spec references
- *(report)* recurrence annotation says recurred-across-frames, not present-every-frame
- *(lint)* describe lint mode honestly
- *(held)* describe the anticipated window rework in user-facing terms
- *(report)* drop deny_unknown_fields from HeldInvariant
- *(docs)* resolve intra-doc link errors caught by CI doc build
- *(invariants)* list similar registered types on unknown-name resolution
- *(invariants)* report oracle_error config failures once per error class

### Other

- *(it)* scrub the last internal spec reference
- *(it)* scrub stale spec reference from lint-mode module doc
- *(reference)* document lint-mode reports
- *(reference)* align Opaque leaves quote with the resource/component noun message
- *(changelog)* leave Unreleased entries to release-plz
- scrub internal working names from comments and test fixtures
- *(reference)* note the rendered operator spelling in report details
- *(it)* lint doc JSON examples against the current grammar
- *(it)* cover the documented engine clock driver rows
- *(reference)* document path and driver authoring for resource invariants

## [0.14.0](https://github.com/mcanevet/bevy_playtest/compare/v0.13.0...v0.14.0) - 2026-11-22

### Added

- *(invariants)* resource_check and stagnant_resource rules

### Other

- ci Update taiki-e/install-action action to v2.90.8
- align documentation with the post-removal code
- ci Update taiki-e/install-action action to v2.90.7

## [0.13.0](https://github.com/mcanevet/bevy_playtest/compare/v0.12.0...v0.13.0) - 2026-11-21

### Added

- *(explorer)* phase 2: prior keys, combos, drags, learned click targets
- *(sweep)* [**breaking**] seed sweep with fingerprint regression gate
- *(eval)* re-measure the baseline after the cursor fix and deterministic RNG
- *(explorer)* explore mode for the chaos bot, on by default in the battery
- *(battery)* deterministic OS randomness per seed (Linux, LD_PRELOAD)
- *(eval)* CI-measured baseline; document determinism findings
- *(eval)* commit the baseline; mark passive targets; measure M2
- *(takeover)* mute game audio during playtest runs
- *(eval)* state trace, exploration targets, and evaluator (phase 0)
- *(discovery)* add informational screen_liveness pHash oracle

### Fixed

- *(ui-surface)* Pickable::IGNORE nodes are not click targets
- *(fixtures)* pin thetawave with the pause menu's sound stand-in
- *(oracles)* default bounds oracle flags runaways, not far geometry
- *(driver)* bot cursor drives bevy_ui Interaction

### Other

- seed sweep findings after the rebase
- evaluation triggers, quick-run budget, baseline provenance
- *(eval)* quick evaluation on relevant PRs, full on demand, no schedule
- drop disk cleanup, pin the toolchain deterministically, pin nextest
- [**breaking**] remove probe-based input-surface discovery (BEVY_PLAYTEST_DISCOVER) ([#107](https://github.com/mcanevet/bevy_playtest/pull/107))
- cut CI from ~42 min — parallel jobs, rust-cache, nextest partitions, single test binary ([#105](https://github.com/mcanevet/bevy_playtest/pull/105))
- ci Update Rust crate wgpu-types to 30.0.2

## [0.12.0](https://github.com/mcanevet/bevy_playtest/compare/v0.11.0...v0.12.0) - 2026-11-18

### Added

- *(oracles)* add informational render-liveness structural rule
- *(battery)* run_and_expect_scoped_findings — scoped, double-sided expected findings
- *(driver)* multi-slot concurrent chaos keyboard with drawn hold durations
- *(liveness)* progress-heartbeat, bounds-selectors, phantom-write oracles
- report log_bridge_available to expose compound log-capture loss
- *(discovery)* focus-walker probe
- *(discovery)* periodic ui-surface re-enumeration

### Fixed

- make battery temp dirs unique across same-tick sibling runs
- detect persistent log-max-level tampering, correct defense docs
- defend log-crate capture against a foreign set_max_level(Off)
- *(oracles)* refine frozen_world detail with digest stepping evidence
- *(discovery)* address adversarial review of periodic ui-surface

### Other

- *(battery)* fix rustdoc splice, deterministic same-tick regression test
- *(discovery)* clarify is_first guard intent in ui-surface observe

## [0.11.0](https://github.com/mcanevet/bevy_playtest/compare/v0.10.0...v0.11.0) - 2026-11-17

### Added

- *(discovery)* demote the WASD/arrows backbone to a fallback tier

### Fixed

- *(discovery)* address adversarial review of the fallback-tier change
- *(log-capture)* bridge the log crate to tracing in takeover mode

### Other

- *(discovery)* pin the backbone-equal scan corner from round-2 review
- ci Update Rust crate log to 0.4.35

## [0.10.0](https://github.com/mcanevet/bevy_playtest/compare/v0.9.0...v0.10.0) - 2026-11-16

### Added

- add ui-surface feature enumerating the declared UI interactable surface
- *(invariants)* component_check authored-intent oracle (#round 1-3 review-hardened)
- *(discovery)* union source-scan extras into the injected surface
- *(discovery)* source-derived chaos surface layering

### Fixed

- *(discovery)* make lw-reader-only test builds compile again
- *(discovery)* close the two gaps from the follow-up review
- *(discovery)* address adversarial review of the inject-union

### Other

- drop unused bevy_sprite dev-dependency
- *(fixtures)* split loading_screen battery into zero-config and injected tests

## [0.9.0](https://github.com/mcanevet/bevy_playtest/compare/v0.8.0...v0.9.0) - 2026-11-14

### Added

- *(takeover)* mouse-motion parity and probing for input-surface discovery
- *(discovery)* mouse-grid probing for input-surface discovery

### Other

- ci Update Rust to v1.100.0
- ci Update dependency rust to 1.100
- single source of truth for toolchain version

## [0.8.0](https://github.com/mcanevet/bevy_playtest/compare/v0.7.0...v0.8.0) - 2026-11-12

### Added

- *(discovery)* load-time capability census and structural contract suggestions
- *(fixtures)* port thetawave to bevy 0.20 as real-world Leafwing fixture
- *(discovery)* Leafwing reader, intent-tap, and declared-vs-measured reconciliation
- *(discovery)* tier-0 discover sweep, draft artifact, and measured surface
- *(fixtures)* known-answer planted-truth fixture and measurement harness
- *(discovery)* SurfaceEntry IR, provenance grades, and finding vocabulary

### Fixed

- [**breaking**] isolate battery child cwd/HOME and name GPU-adapter panics
- *(fixtures)* refresh Cargo.lock for ron 0.12.3 bump
- *(discovery)* isolate probe-pool child cwd and HOME

### Other

- add headless-CI GPU how-to
- *(src)* repair doc-debt trio
- bump stale bevy_playtest version pins 0.4 -> 0.8 in quick-start snippets

## [0.7.0](https://github.com/mcanevet/bevy_playtest/compare/v0.6.0...v0.7.0) - 2026-11-06

### Added

- *(discovery)* feed the discovered surface into the battery chaos bot
- *(discovery)* [**breaking**] orchestrating flow, battery opt-in, and docs
- *(discovery)* [**breaking**] probe scenarios, subprocess pool, and surface cache
- *(discovery)* [**breaking**] static device-reader scan
- *(discovery)* [**breaking**] surface types and wire layer
- add broadened per-frame state digest module

### Other

- ci Update release-plz/action action to v0.5.148
- pin the no-default-features in-process compile check

## [0.6.0](https://github.com/mcanevet/bevy_playtest/compare/v0.5.0...v0.6.0) - 2026-11-01

### Added

- emit wrapped KeyboardInput events with populated logical_key/text
- teach frozen_world oracle about UI activity (ui-liveness)
- [**breaking**] remove external-BRP mode
- emit wrapped WindowEvent messages for pointer-driven games

### Fixed

- deliver just_pressed under DefaultPlugins takeover
- *(ci)* derive Bevy fixture rev from Cargo.lock

### Other

- refresh fixtures Cargo.lock to Bevy 0.20.1
- key target cache on fetch-script hash

## [0.5.0](https://github.com/mcanevet/bevy_playtest/compare/v0.4.0...v0.5.0) - 2026-10-31

### Other

- fix review findings on battery-first restructure
- lead with the zero-config battery in README and tutorial
- ci Update rust dependencies to 0.20.1
- expand runner disk-space cleanup
- [**breaking**] remove reset/cheat hooks, observes, and strict_coverage ([#44](https://github.com/mcanevet/bevy_playtest/pull/44))
- ci Update release-plz/action action to v0.5.147

## [0.4.0](https://github.com/mcanevet/bevy_playtest/compare/v0.3.0...v0.4.0) - 2026-10-26

### Added

- chaos mouse bot + scripted mouse_clicks

### Other

- ci Update release-plz/action action to v0.5.146
- restructure docs/ into diátaxis framework

## [0.3.0](https://github.com/mcanevet/bevy_playtest/compare/v0.2.0...v0.3.0) - 2026-10-23

### Added

- close the log_error oracle gap — cross-thread capture with honest loss reporting

### Fixed

- *(fetch)* fetch fixture runtime assets to silence bevy_asset Path-not-found
- avoid rustdoc private-intra-doc-link warning in try_acquire_run docs
- mock-game source write raced rustc in brp_robustness

### Other

- single-job PR gate + nightly, mirror workaround, build-once-test-many
- ci Update release-plz/action action to v0.5.145
- [**breaking**] remove contract::Gameplay marker — zero-annotation invariants
- drop --locked from fixtures workspace commands

## [0.2.0](https://github.com/mcanevet/bevy_playtest/compare/v0.1.0...v0.2.0) - 2026-10-23

### Added

- [**breaking**] run playtests via plain `cargo test` (self-dev-dependency pattern)

### Other

- ci Update taiki-e/install-action digest to a4d3f3f
- fix unit job — skip acceptance test (needs fixture binaries) ([#21](https://github.com/mcanevet/bevy_playtest/pull/21))
- fix release-plz workflow (add Linux deps + pin toolchain)
- minimize wall-clock via parallel jobs + binary artifacts
- ci Update actions/checkout action to v7
- add release-plz workflow and config

### Added
- In-process playtest takeover: `BEVY_PLAYTEST_SCENARIO` turns the game
  binary into its own headless runner (exit codes 0 Pass / 1 Fail / 2
  Crash / 3 config error).
- `PlaytestDefaultPlugins`: pass-through `DefaultPlugins` that swaps to a
  headless runner under `BEVY_PLAYTEST_*` env vars.
- Deterministic scenario schema with strict validation
  (`deny_unknown_fields`, did-you-mean suggestions, loud rejection of
  unsupported fields).
- Oracles: frozen-world liveness, NaN transforms, bounds invariants,
  panic/log capture, frame-timing anomaly counting.
- Replay-divergence verification (`verify_replay: true`) proves determinism
  via two-pass fingerprint comparison.
- Cheat postcondition contracts (`expects`) catch silently no-op hooks.
- Behavioral coverage (`observes` + `strict_coverage`) reports unobserved
  events and unexercised chaos-surface keys.
- External-BRP tier: drive a game binary over Bevy Remote Protocol with a
  reduced, parity-labeled oracle set; `BRP_PORT` auto-enables it.
- CLI: `init`, `run` (with auto-discovery), `doctor`, JUnit XML output.
- `docs/` (Diátaxis): tutorial, how-to, reference, explanation, roadmap.
