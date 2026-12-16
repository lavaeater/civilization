# bevy_playtest

A playtesting harness for Bevy games. A deterministic bot plays your
game while oracles watch for NaN propagation, runaway geometry,
soft-locks, panics and error spam — and fail a plain `cargo test` the
moment any of them fires. No test hooks, no contract in game code:
the bot reads your game's own sources and registered types to find
out what to press, and verdicts can be replay-verified with
per-frame fingerprints: a reported failure, re-run with the same
seed, must recur bit-exactly — unless the game itself is
nondeterministic, which the harness exposes.

The integration touches three files, needs no scenario to start, and
compiles to zero bevy_playtest code in normal and release builds.

```mermaid
flowchart LR
    S["Scenario JSON\n(or built-in battery)"] --> B["Seeded bot\nkeys, clicks, motion"]
    B --> G["Your game\nheadless, in-process"]
    G --> O["Oracles\nNaN, bounds, liveness,\npanics, logs, invariants"]
    O --> R["PlaytestReport\nviolations + evidence\n(JSON / JUnit XML)"]
```

## Quick start

**1. `Cargo.toml`** — add the harness as an optional dependency. This
picks the latest release, built for Bevy 0.20; on an older Bevy, pick the
matching release with `cargo add bevy_playtest@<version> --optional`:

```
cargo add bevy_playtest --optional
```

then the self-dev-dependency that activates it only for test builds:

```toml
[dev-dependencies]
# Self-dependency: activates our own `playtest` feature only for
# test builds. Normal & release builds stay clean.
my_game = { path = ".", features = ["playtest"] }

[features]
playtest = ["dep:bevy_playtest", "bevy_playtest/takeover"]
```

**2. `src/main.rs`** — a cfg'd helper pair plus a cfg-guarded call
site around your existing plugin setup (use your own package name
in place of `my_game`):

```rust
#[cfg(feature = "playtest")]
fn default_plugins() -> bevy_playtest::PlaytestDefaultPlugins {
    bevy_playtest::PlaytestDefaultPlugins
}
#[cfg(not(feature = "playtest"))]
fn default_plugins() -> bevy::DefaultPlugins {
    bevy::DefaultPlugins
}
```

Use `.add_plugins(default_plugins().set(...))` where you had
`DefaultPlugins`, and — before `.run()` — a cfg-guarded block for
the takeover plugin:

```rust
    #[cfg(feature = "playtest")]
    app.add_plugins((bevy_playtest::PlaytestPlugin,));
```

The asymmetric helper keeps `cargo clippy` clean (a `-> ()` arm trips
`unused_unit`/`unit_arg`).

**3. `tests/playtest.rs`** — the whole file, no scenario needed:

```rust
#[test]
fn playtest_battery() {
    bevy_playtest::battery::run_and_expect_clean(
        env!("CARGO_BIN_EXE_my_game"),
        bevy_playtest::battery::BUILTIN_BATTERY,
    );
}
```

Run it:

```
$ cargo test
running 1 test
test playtest_battery ... ok

test result: ok. 1 passed; 0 failed
```

That `ok` is a verdict, not a formality: for the battery's duration
(~20 s of game time) a seeded bot explored your game while every
oracle watched — and nothing fired. When something does, the test
prints the findings (rule, tick, entities involved) instead.

Progress is watched too, but the battery doesn't fail on it: without
knowing what progress means for your game, it can't tell a dead game
from a quiet stretch. It reports what it saw as informational notes
(`stalled_progress_advisory`, or `progress_surface_empty` when nothing
reflected is in scope). To make a stall fail the test, pass a scenario
file instead of `BUILTIN_BATTERY` that names the reflected resources
holding your game's progress; the [reference](docs/reference/README.md)
explains how.

Under [Bazel](docs/how-to/under-bazel.md) instead of cargo, the
binary is located through runfiles, not `CARGO_BIN_EXE`.

## What watches a run

The built-in battery runs the chaos bot in explore mode — keys and
mouse clicks at 10 Hz, aimed at your game's real input surface: a
milliseconds source scan replaces the default WASD+arrows keys with
the `KeyCode`s your sources actually mention, the takeover
enumerates clickable widgets as they appear, and the
`input-readers` feature reads Leafwing Input
Manager `InputMap` bindings by reflection. Details in the
[report reference](docs/reference/report.md) and
[declare your actions with Leafwing Input
Manager](docs/how-to/declare-actions-leafwing.md).

The oracles watching every run:

- **NaN transforms** — any non-finite `Transform.translation` fails.
- **Runaway geometry** — an entity outside the default ±1000 box on
  x/y/z that keeps moving away for 0.5 s fails; far-but-static level
  geometry is not flagged (declare bounds for strict per-axis
  checks).
- **Frozen world** — no entity movement across the liveness grace
  window (default 2 s) fails; catches soft-locks.
- **Progress heartbeat** — a world that churns without any
  game-verifiable state evolving for 8 s. It fails as
  `stalled_progress` only when the scenario declares what progress
  means (`markers`, `include_paths` or `require_surface` under
  `liveness.progress`); otherwise it is the informational
  `stalled_progress_advisory`. A game with nothing reflected in scope
  gets an informational `progress_surface_empty` note.
- **Panics** — captured into the report, status Crash.
- **Logs** — ERROR fails; WARN is informational (escalatable via
  `strict_warnings`).
- **Vacuity guard** — a run where nothing observable ever existed
  (no `Transform`- or UI-bearing entity at any point) fails loudly
  instead of passing green: a Pass
  that proved nothing is the worst outcome, never a convenience.

Authored scenarios can add gameplay-semantic rules — respawns
inside the danger zone, bodies stacked on one point, guests queuing
forever, combos wiped at the buzzer — declared in a small JSON
grammar, read by reflection over the types your game already
registers: `component_check`, `resource_check`,
`stagnant_resource`, `growing_since`, `response`, `stays`,
`declared_reset`, `nodes_in_bounds`, `pairwise_separation`,
`derived_transform_consistency`, `forbidden_region`,
`eventually_enters`, `entity_containment`, `entity_stagnation`,
`spawn_safety`, `tracks`, `action_effect`, and `occupancy_cap`
(warn-only). Any component-selecting side can take a union:
`with_component_any` names several marker components and judges
the combined set — including `cross_population_only` for
pairwise rider-vs-props worlds. Full semantics — and each
rule's honest boundaries — in
[the invariants reference](docs/reference/scenario-schema.md#invariants).
For the union grammar see
[union selectors](docs/reference/scenario-schema.md#union-selectors-with_component_any).

Honesty is enforced in both directions: a rule that watched nothing
fails as `vacuous_invariant` instead of passing green, and passing
runs state what they proved (`held_invariants`, `finding_summary`,
`replay_verified`). Every advertised detection is paired with a CI
test that plants that fault — see [how the harness proves
itself](docs/explanation/how-the-harness-proves-itself.md) — and
every strict JSON example in the reference docs is parsed and
validated against the current grammar in CI, so those examples
cannot rot silently.

## Going further

- **Target a specific situation** with authored scenarios (data
  files referenced from the same helper): the
  [scenario reference](docs/reference/scenario-schema.md) and
  [script keys instead of
  chaos](docs/how-to/how-to-script-keys-instead-of-chaos.md).
- **Prove a failure reproduces**, then fix it without guessing:
  [prove a bug before fixing
  it](docs/how-to/how-to-prove-then-fix-a-real-bug.md) — the
  RED → fix → flip loop.
- **Shrink a reproducer to its essentials** when a fat failure log
  buries the actual inputs: the
  [failure minimizer](docs/how-to/how-to-shrink-a-failure.md)
  delta-debugs the recorded stream down to a minimal, replayable
  key list — or refuses loudly when the failure is not
  input-reproducible.
- **Prove determinism itself** with
  [replay verification](docs/how-to/how-to-prove-a-scenario-is-deterministic.md)
  (the scenario runs twice; per-frame fingerprints must match).
- **Escape single-seed luck** with a
  [seed sweep](docs/how-to/how-to-sweep-seeds.md) gated by an
  issues file of known findings.

## How in-process takeover works

When `BEVY_PLAYTEST_SCENARIO` is set, your binary becomes its own
headless playtest runner (exit codes: 0 Pass, 1 Fail, 2 Crash, 3
config error; a report is written on every exit path, including
config rejections). Without the env var the plugin is inert — in the
recommended integration this mode only exists in playtest-enabled
builds, so normal and release builds contain zero bevy_playtest
code.

One ordering rule, and it is the only silent failure in the setup:
add `PlaytestPlugin` **after** any plugin group that sets a runner
(the runner swap is last-set-wins; added early it is inert without
a word). Similarly, if `bevy::DefaultPlugins`' `LogPlugin` is added
before `PlaytestPlugin`, its tracing subscriber claims the
process-global slot first and log capture is off for the run — the
harness warns and the report says `log_capture_available: false`
rather than pretending it listened — remedies in
[lost log capture](docs/how-to/how-to-handle-lost-log-capture.md).
Using `PlaytestDefaultPlugins`
(as above) avoids both by construction. Known limitation: rendering
is kept alive (headless ≠ GPU-less; see
[GPU-less CI hosts](docs/how-to/headless-ci-gpu.md)), so visual
assertions are not among the oracles.

## Caveats

- **Release purity**: the feature activates for any test build.
  Enforce the clean-bin contract in CI:
  `cargo tree -e normal | grep -q "bevy_playtest v" && echo LEAK`.
  Why the pattern works: [the self-dev-dependency
  pattern](docs/explanation/why-the-self-dev-dependency-pattern.md).
- One `run_scenario` at a time per process; concurrent calls are
  rejected, not queued (see [call `run_scenario`
  directly](docs/how-to/how-to-run-a-scenario-in-process.md)).
- Panics during the run land in the report; panics before the run
  starts propagate to the caller.
- Games with known findings can pin them instead of failing:
  [reproduce a failure](docs/how-to/how-to-reproduce-a-failure.md).

Full documentation: [tutorial](docs/tutorial/) (step by step) ·
[how-to guides](docs/how-to/) · [reference](docs/reference/) ·
[explanation](docs/explanation/) (design rationale).
