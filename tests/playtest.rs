//! A seeded bot plays the game headless while bevy_playtest's oracles watch: panics, ERROR
//! logs, a frozen world, NaN transforms (`docs/bevy-playtest.md`).
//!
//! Each test launches the game binary (built with the `playtest` feature) on a scenario. The
//! report of each run is kept in `target/playtest/<scenario>.json`. Slow, so ignored by default:
//!
//! `cargo test --features playtest --test playtest -- --ignored --test-threads=1`
#![cfg(feature = "playtest")]

use bevy_playtest::battery;
use bevy_playtest::enums::PlaytestStatus;

const GAME: &str = env!("CARGO_BIN_EXE_adv_civ");

/// Runs `scenario` (a file stem in `tests/playtest/`, or `battery::BUILTIN_BATTERY`), keeps the
/// report and fails with the findings unless the run passed.
fn play(scenario: &str) {
    let path = if scenario == battery::BUILTIN_BATTERY {
        scenario.to_string()
    } else {
        format!(
            "{}/tests/playtest/{scenario}.json",
            env!("CARGO_MANIFEST_DIR")
        )
    };
    let report = match battery::run(GAME, &path) {
        Ok(report) => report,
        Err(e) => panic!("{scenario}: the run did not happen: {e}"),
    };
    keep(scenario, &report);
    assert!(
        report.status == PlaytestStatus::Pass,
        "{}",
        report.findings_summary(&path)
    );
}

/// Saves `report` as `target/playtest/<name>.json`, and as JUnit for CI.
fn keep(name: &str, report: &bevy_playtest::state::PlaytestReport) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/playtest");
    let kept = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| serde_json::to_string_pretty(report).map_err(|e| e.to_string()))
        .and_then(|json| {
            std::fs::write(dir.join(format!("{name}.json")), json).map_err(|e| e.to_string())
        });
    if let Err(e) = kept {
        eprintln!("{name}: report not kept: {e}");
    }
    let junit =
        bevy_playtest::junit::reports_to_junit(&[(name.to_string(), report.clone())], "playtest");
    if let Err(e) = std::fs::write(dir.join(format!("{name}.junit.xml")), junit) {
        eprintln!("{name}: JUnit report not kept: {e}");
    }
}

/// The zero-config battery: no arguments, so the bot starts at the menu and explores, clicking
/// the UI's real widgets.
#[test]
#[ignore = "launches the game headless for a while"]
fn menu_battery() {
    play(battery::BUILTIN_BATTERY);
}
