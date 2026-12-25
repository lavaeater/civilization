# Repository Guidelines

## Project Structure & Module Organization

The root Rust crate, `adv_civ`, runs the Bevy game. `src/main.rs` starts the app and `src/lib.rs` defines `GamePlugin`. Keep phase-specific systems and plugins in `src/civilization/concepts/`, alongside related rules such as `trade/` or `movement/`. Shared components and player moves live in `src/civilization/components/` and `src/civilization/game_moves/`. AI logic lives in `src/stupid_ai/`.

The multiplayer crates are `adv_civ_protocol/`, `adv_civ_server/`, and `civ_lobby/`. See `docs/running-multiplayer.md` for local setup. The `mobile/` crate builds separately from the workspace. Keep game data in `assets/definitions/` and `assets/maps/`, and media in `assets/audio/`, `assets/fonts/`, and `assets/textures/`.

## Build, Test, and Development Commands

After cloning, run `git submodule update --init --recursive` to populate the `lava_ui_builder/` dependency. Run these commands from the repository root.

- `cargo build` builds the native game.
- `cargo run` builds and launches the desktop client.
- `trunk serve` serves the web client and rebuilds on changes. Install Trunk and the `wasm32-unknown-unknown` Rust target first.
- `cargo test --workspace --no-fail-fast` runs tests across workspace members and continues after a test target fails.

## Coding Style & Naming Conventions

Follow Rust 2024 conventions in `adv_civ`. Use four-space indentation, `snake_case` for modules and systems, `UpperCamelCase` for components and plugins, and `SCREAMING_SNAKE_CASE` for constants. Check formatting with `cargo fmt --check` and lint with `cargo clippy --all-targets`. The root manifest enables pedantic warnings with exceptions for Bevy idioms.

## Testing Guidelines

Add Rust `#[test]` cases for changed rules and regressions. Name tests after the behavior they verify. Place phase tests in `tests/concepts/<phase>_tests.rs` and register new modules in `tests/concepts/mod.rs`. Reuse `setup_bevy_app` and `setup_player` from `tests/mod.rs`. Run `cargo test trade_tests` to focus on trading. No numeric coverage threshold is configured.

## Commits & Pull Requests

Recent commits often pair an area with a short behavior summary, as in “Trade rounds wait for a human who is only watching.” Keep each commit focused. In pull requests, describe the gameplay impact, link related issues, and list checks run. Include before-and-after screenshots for visible UI changes.
