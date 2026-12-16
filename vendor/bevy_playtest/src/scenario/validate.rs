use super::*;

// Load-time validation (reject, never run)
// ---------------------------------------------------------------------------

/// "Did you mean" suggestions for typos. Levenshtein distance capped at 2.
pub fn suggest_similar(input: &str, candidates: &[String]) -> Option<String> {
    let lower = input.to_ascii_lowercase();
    let mut best: Option<(usize, &String)> = None;
    for cand in candidates {
        let d = levenshtein(&lower, &cand.to_ascii_lowercase());
        if d <= 2 && best.map(|(bd, _)| d < bd).unwrap_or(true) {
            best = Some((d, cand));
        }
    }
    best.map(|(_, c)| c.clone())
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    let mut cur = vec![0usize; b.len() + 1];
    for (i, ca) in a.iter().enumerate() {
        cur[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            cur[j + 1] = (prev[j + 1] + 1)
                .min(cur[j] + 1)
                .min(prev[j] + if ca == cb { 0 } else { 1 });
        }
        std::mem::swap(&mut prev, &mut cur);
    }
    prev[b.len()]
}

fn key_format_help() -> String {
    "accepted key formats: 'Space'/'space', 'Enter'/'enter', 'Escape', 'Tab', 'Backspace', \
     'ArrowUp'/'up', 'ArrowDown'/'down', 'ArrowLeft'/'left', 'ArrowRight'/'right', 'Shift', \
     'Ctrl', 'Alt', single letters ('w') or 'KeyW' style, digits 0-9"
        .to_string()
}

/// Normalize a mouse-button name to its canonical spelling
/// (e.g. "left" -> "Left"). Returns `None` for unknown names.
pub fn normalize_mouse_button_name(name: &str) -> Option<&'static str> {
    let canonical = match name.to_ascii_lowercase().as_str() {
        "left" => "Left",
        "right" => "Right",
        "middle" => "Middle",
        "back" => "Back",
        "forward" => "Forward",
        _ => return None,
    };
    Some(canonical)
}

/// Normalize a mouse-scroll unit name ("line"/"pixel", case-insensitive)
/// to the `MouseScrollUnit` the driver writes. Returns `None` for
/// unknown names — a typo must reject loudly, not silently default to
/// lines (the unknown-button-name doctrine).
pub fn scroll_unit_from_authored(name: &str) -> Option<bevy_input::mouse::MouseScrollUnit> {
    match name.to_ascii_lowercase().as_str() {
        "line" => Some(bevy_input::mouse::MouseScrollUnit::Line),
        "pixel" => Some(bevy_input::mouse::MouseScrollUnit::Pixel),
        _ => None,
    }
}

/// Known mouse-button names, for did-you-mean suggestions.
pub const KNOWN_MOUSE_BUTTONS: &[&str] = &["left", "right", "middle", "back", "forward"];

/// Standard gamepad button names (snake_case aliases of bevy 0.20.1's
/// `GamepadButton` variants, `gamepad.rs` enum list — 19 standard
/// variants; `Other(u32)` has no stable name across backends and is
/// deliberately unscriptable). Used for normalization and
/// did-you-mean suggestions.
pub const KNOWN_GAMEPAD_BUTTONS: &[&str] = &[
    "south",
    "east",
    "north",
    "west",
    "c",
    "z",
    "left_trigger",
    "left_trigger2",
    "right_trigger",
    "right_trigger2",
    "select",
    "start",
    "mode",
    "left_thumb",
    "right_thumb",
    "dpad_up",
    "dpad_down",
    "dpad_left",
    "dpad_right",
];

/// Standard gamepad axis names (snake_case aliases of bevy 0.20.1's
/// `GamepadAxis` variants, `gamepad.rs` enum list — 6 standard axes;
/// `Other(u32)` is excluded like the button counterpart).
pub const KNOWN_GAMEPAD_AXES: &[&str] = &[
    "left_stick_x",
    "left_stick_y",
    "left_z",
    "right_stick_x",
    "right_stick_y",
    "right_z",
];

/// Normalize a gamepad-button name to its canonical snake_case
/// spelling. Case-insensitive on input ("South", "SOUTH" accepted)
/// — the alias list is already lowercase.
pub fn normalize_gamepad_button_name(name: &str) -> Option<&'static str> {
    KNOWN_GAMEPAD_BUTTONS
        .iter()
        .find(|b| b.eq_ignore_ascii_case(name))
        .copied()
}

/// See [`normalize_gamepad_button_name`].
pub fn normalize_gamepad_axis_name(name: &str) -> Option<&'static str> {
    KNOWN_GAMEPAD_AXES
        .iter()
        .find(|a| a.eq_ignore_ascii_case(name))
        .copied()
}

/// Unknown-gamepad-button error with a did-you-mean suggestion.
pub fn unknown_gamepad_button_error(button: &str, at: Option<u64>) -> String {
    let mut msg = format!(
        "unknown gamepad button '{}'{}",
        button,
        at.map(|f| format!(" at frame {f}")).unwrap_or_default()
    );
    let cands: Vec<String> = KNOWN_GAMEPAD_BUTTONS
        .iter()
        .map(|s| s.to_string())
        .collect();
    if let Some(sug) = suggest_similar(button, &cands) {
        msg.push_str(&format!(
            " — did you mean '{sug}'? Known buttons: south, east, north, west, c, z, \
             left_trigger, left_trigger2, right_trigger, right_trigger2, select, start, \
             mode, left_thumb, right_thumb, dpad_up, dpad_down, dpad_left, dpad_right"
        ));
    } else {
        msg.push_str(
            " — known buttons: south, east, north, west, c, z, left_trigger, left_trigger2, \
             right_trigger, right_trigger2, select, start, mode, left_thumb, right_thumb, \
             dpad_up, dpad_down, dpad_left, dpad_right",
        );
    }
    msg
}

/// Unknown-gamepad-axis error with a did-you-mean suggestion.
pub fn unknown_gamepad_axis_error(axis: &str, at: Option<u64>) -> String {
    let mut msg = format!(
        "unknown gamepad axis '{}'{}",
        axis,
        at.map(|f| format!(" at frame {f}")).unwrap_or_default()
    );
    let cands: Vec<String> = KNOWN_GAMEPAD_AXES.iter().map(|s| s.to_string()).collect();
    if let Some(sug) = suggest_similar(axis, &cands) {
        msg.push_str(&format!(
            " — did you mean '{sug}'? Known axes: left_stick_x, left_stick_y, left_z, \
             right_stick_x, right_stick_y, right_z"
        ));
    } else {
        msg.push_str(
            " — known axes: left_stick_x, left_stick_y, left_z, right_stick_x, \
             right_stick_y, right_z",
        );
    }
    msg
}

/// Unknown-mouse-button error with a did-you-mean suggestion.
pub fn unknown_mouse_button_error(button: &str, at: Option<u64>) -> String {
    let mut msg = format!(
        "unknown mouse button '{}'{}",
        button,
        at.map(|f| format!(" at frame {f}")).unwrap_or_default()
    );
    let cands: Vec<String> = KNOWN_MOUSE_BUTTONS.iter().map(|s| s.to_string()).collect();
    if let Some(sug) = suggest_similar(button, &cands) {
        msg.push_str(&format!(" — did you mean '{sug}'?"));
    }
    msg.push_str(" (valid: left, right, middle, back, forward)");
    msg
}

/// Unknown-key error with a did-you-mean suggestion.
pub fn unknown_key_error(key: &str, at: Option<u64>) -> String {
    let mut msg = format!(
        "unknown key name '{}'{}",
        key,
        at.map(|f| format!(" at frame {f}")).unwrap_or_default()
    );
    let cands: Vec<String> = KNOWN_KEY_NAMES.iter().map(|s| s.to_string()).collect();
    if let Some(sug) = suggest_similar(key, &cands) {
        msg.push_str(&format!(" — did you mean '{sug}'?"));
    }
    msg.push_str(&format!(" ({})", key_format_help()));
    msg
}

/// Errors rejecting a scenario before/at run start. Structured so callers
/// can match on the category instead of parsing strings.
#[derive(Debug, Clone, PartialEq)]
pub enum ScenarioError {
    /// The scenario JSON is structurally invalid (bad field combos).
    Rejected(String),
    /// The scenario references a bot type not implemented in this version.
    NotImplemented(String),
}

impl std::fmt::Display for ScenarioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Rejected(msg) => write!(f, "scenario rejected: {msg}"),
            Self::NotImplemented(msg) => write!(f, "not implemented: {msg}"),
        }
    }
}

impl std::error::Error for ScenarioError {}

/// Collect every liveness.progress configuration error, in check
/// order (the aggregate-all form the lint walker needs). Same checks,
/// same order as the previous first-error form — only the
/// aggregation differs, and the default-config / mode-off exemptions
/// behave identically (early `return`).
fn validate_progress_config(
    progress: &ProgressConfig,
    scenario: &Scenario,
    errors: &mut Vec<ScenarioError>,
) {
    if progress.mode == ProgressMode::Off {
        return; // Oracle disabled: nothing further to check.
    }
    if progress.mode == ProgressMode::Markers && progress.markers.is_empty() {
        errors.push(ScenarioError::Rejected(
            "liveness.progress.mode 'markers' requires a non-empty markers \
             list — without markers the oracle would watch nothing and \
             silently pass everything"
                .into(),
        ));
    }
    if !progress.window_s.is_finite() || progress.window_s <= 0.0 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.window_s must be finite and > 0, got {}",
            progress.window_s
        )));
    }
    if !progress.sample_s.is_finite() || progress.sample_s <= 0.0 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.sample_s must be finite and > 0, got {}",
            progress.sample_s
        )));
    }
    // Blank entries are typos in intent — indistinguishable from a
    // mistyped name, which fails loudly at resolution. Dropping them
    // silently would hide a broken config behind partial coverage.
    for entry in progress.markers.iter().chain(progress.exclude.iter()) {
        if entry.trim().is_empty() {
            errors.push(ScenarioError::Rejected(
                "liveness.progress.markers/exclude entries must not be \
                 blank — a blank entry is indistinguishable from a \
                 typo, and silently dropping it hides a broken config"
                    .into(),
            ));
        }
    }
    // Timing-coupled validation applies only to AUTHORED timings.
    // Like the whole-config exemption it replaces, this protects the
    // DEFAULT config that rides along every scenario — including short
    // smoke runs where progress is not the point — but keyed on the
    // timing fields alone, so toggling a NON-timing field (e.g.
    // `require_surface`) does not suddenly drag grid validation onto
    // timings the author never wrote. Structural equality is the
    // doctrine: a config whose window_s/sample_s equal the defaults
    // behaves exactly like an untouched one.
    if progress.window_s == default_progress_window()
        && progress.sample_s == default_progress_sample()
    {
        return;
    }
    if progress.window_s >= scenario.duration_s {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.window_s {} must be shorter than the \
             scenario duration_s {} — otherwise fewer than one window \
             ever completes and the oracle can never fire",
            progress.window_s, scenario.duration_s
        )));
    }
    let frame_s = 1.0 / scenario.tps as f32;
    if progress.sample_s < frame_s {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.sample_s {} is shorter than one frame at \
             tps {} ({:.6}s) — sub-frame sampling collapses to repeated \
             identical samples; raise sample_s to at least one frame",
            progress.sample_s, scenario.tps, frame_s
        )));
    }
    if progress.sample_s >= progress.window_s {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.sample_s {} must be shorter than \
             window_s {} — otherwise fewer than two samples fall in a \
             window and the change-detection degenerates",
            progress.sample_s, progress.window_s
        )));
    }
    // Sampling-grid coherence (authored configs only; the default
    // config early-returns above and is re-quantized coherently by the
    // recorder instead). The oracle samples every
    // round(sample_s·tps) frames and tiles windows of a WHOLE number
    // of those intervals; periods off that grid leave windows no
    // sample lands on the boundary of, and verdicts miscover the
    // observed time. Reject at authoring time, with the derived frame
    // numbers named, rather than silently re-rounding.
    let sample_product = progress.sample_s * scenario.tps as f32;
    let sample_frames = sample_product.round();
    if (sample_product - sample_frames).abs() > 1e-3 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.sample_s {} must be exactly a whole \
             number of frames at tps {}: sample_s·tps = {} — pick a \
             sample_s that is a whole frame count ({} frames, i.e. \
             sample_s {} at this tps)",
            progress.sample_s,
            scenario.tps,
            sample_product,
            sample_frames as u64,
            sample_frames as u64 as f32 / scenario.tps as f32
        )));
    }
    let sample_frames = sample_frames.max(1.0) as u64;
    let window_product = progress.window_s * scenario.tps as f32;
    let window_frames = (window_product / sample_frames as f32).round();
    if (window_product / sample_frames as f32 - window_frames).abs() > 1e-3 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.progress.window_s {} must be a whole number of \
             sample intervals at tps {}: got sample_frames {}, authored \
             window_s·tps = {} frames — the nearest coherent window is \
             {} frames ({} intervals), not the authored value — pick a \
             window_s equal to a whole multiple of sample_s",
            progress.window_s,
            scenario.tps,
            sample_frames,
            window_product,
            window_frames as u64 * sample_frames,
            window_frames as u64
        )));
    }
}

/// Validate the authored `captures` list (the walkthrough grammar).
/// Every rejection is a load-time honesty finding — the doctrine
/// throughout the harness: a malformed capture must never
/// silently never-fire and leave a missing PNG the author
/// discovers only in the output directory.
///
/// Checks (ballot-ratified shapes):
/// 1. EXACTLY ONE trigger form per capture (frame, on_event,
///    on_transition) — missing or multiple both reject, naming the
///    tag.
/// 2. Tag discipline: non-blank, path-safe (filename stem), and
///    globally unique within the scenario (PNGs are tag-named —
///    duplicates would clobber each other).
/// 3. Frame-budget discipline (frame triggers only, since event/
///    transition triggers fire whenever the game does the thing):
///    frame + settle_frames must land inside the total tick budget
///    (duration_s * tps, same computation as the run-length caps),
///    or the capture can never fire.
/// 4. Same-frame collision: two frame-triggered captures settling
///    on the SAME effective frame serialize on the one-dispatch-
///    per-frame wire (the upstream duplicate-target drop, quirk A);
///    reject the collision at load, not as a mid-run warning.
fn validate_captures(scenario: &Scenario, errors: &mut Vec<ScenarioError>) {
    if scenario.captures.is_empty() {
        return; // Opt-in grammar: nothing authored, nothing to check.
    }
    // D6a load-rejection: a build without the `screen`
    // feature has no capture engine — authored captures could only
    // parse and never fire, surfacing as missing PNGs long after the
    // fact. Reject LOUDLY at load instead (never silence).
    // The return skips the feature-gated block below; clippy sees it
    // as the last statement only when that block is compiled out.
    #[cfg(not(feature = "screen"))]
    #[allow(clippy::needless_return)]
    {
        errors.push(ScenarioError::Rejected(format!(
            "scenario authors {} capture(s), but this bevy_playtest \
                 build lacks the `screen` feature: the \
                 capture engine is compiled out and the captures \
                 could never fire (they would silently vanish; add \
                 the feature or remove the captures)",
            scenario.captures.len()
        )));
        return;
    }
    #[cfg(feature = "screen")]
    {
        // Total tick budget, mirroring the run-length cap's arithmetic.
        let total_ticks = (scenario.duration_s * scenario.tps as f32).ceil() as u64;
        let mut seen_tags: std::collections::HashSet<&str> = std::collections::HashSet::new();
        // Effective (settled) frame per capture, for collision checks
        // (frame triggers only — event/transition captures fire when
        // they fire; colliding with a frame capture is runtime
        // serialization's business, handled by the one-in-flight
        // discipline, and does not lose a capture).
        let mut settled_frames: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for cap in &scenario.captures {
            // on_event grammar: this layer checks SHAPE only (the
            // exactly-one-trigger rule below). The short-name
            // RESOLUTION runs at run START (the driver, before the
            // first tick): it needs the World (registered channels),
            // and run-start is still "load time" from the author's
            // perspective — the run never ticks, they get the
            // structured rejection naming the typo'd name or the
            // masked-build condition.
            if cap.on_event.is_some() {
                let name = cap.on_event.as_deref().unwrap_or("").trim();
                if name.is_empty() {
                    errors.push(ScenarioError::Rejected(format!(
                        "capture '{}' uses on_event with a blank name — \
                         name the message type by its final path segment",
                        cap.tag
                    )));
                }
            }
            // 1. Exactly-one trigger form.
            let forms = [
                cap.frame.is_some(),
                cap.on_event.is_some(),
                cap.on_transition.is_some(),
            ]
            .iter()
            .filter(|b| **b)
            .count();
            if forms == 0 {
                errors.push(ScenarioError::Rejected(format!(
                    "capture '{}' declares no trigger — exactly one of frame, \
                 on_event, or on_transition is required",
                    cap.tag
                )));
            } else if forms > 1 {
                errors.push(ScenarioError::Rejected(format!(
                    "capture '{}' declares multiple triggers — exactly one of \
                 frame, on_event, or on_transition is required",
                    cap.tag
                )));
            }
            // 2. Tag discipline.
            let tag = cap.tag.trim();
            if tag.is_empty() {
                errors.push(ScenarioError::Rejected(
                    "capture tags must not be blank — a blank tag is a \
                 filename collision waiting to happen and a typo in \
                 intent, indistinguishable from a mistake"
                        .into(),
                ));
            } else if tag.chars().any(|c| {
                c.is_whitespace()
                    || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
            }) {
                errors.push(ScenarioError::Rejected(format!(
                    "capture tag '{}' contains filename-unsafe characters \
                 (whitespace, separators, or reserved punctuation) — tags \
                 are PNG filename stems",
                    cap.tag
                )));
            }
            if !seen_tags.insert(cap.tag.as_str()) {
                errors.push(ScenarioError::Rejected(format!(
                    "duplicate capture tag '{}' — tags must be unique within a \
                 scenario; tag-named PNG files would overwrite each other",
                    cap.tag
                )));
            }
            // 3. Frame-budget discipline (frame triggers).
            if let Some(frame) = cap.frame {
                let settle = cap.settle_frames.unwrap_or(0);
                let effective = frame.saturating_add(settle);
                if effective >= total_ticks {
                    errors.push(ScenarioError::Rejected(format!(
                        "capture '{}' settles at frame {} (frame {frame} + \
                     settle {settle}), past the run's total tick budget \
                     {total_ticks} (duration_s {} x tps {}) — it can never \
                     fire; author it earlier or extend duration_s",
                        cap.tag, effective, scenario.duration_s, scenario.tps
                    )));
                } else if !settled_frames.insert(effective) {
                    // 4. Same-frame collision.
                    errors.push(ScenarioError::Rejected(format!(
                        "capture '{}' collides on settled frame {effective} with an \
                     earlier capture — two frame captures landing on the same \
                     frame cannot both dispatch (one screenshot request per \
                     render frame — the upstream duplicate-target drop); use \
                     distinct frames or tags",
                        cap.tag
                    )));
                }
            }
        }
    } // cfg(scenario-captures)
}
/// the aggregate-all-errors form the lint mode (`BEVY_PLAYTEST_LINT`)
/// needs: one pass shows the author every rejection at once instead of
/// one error per full run.
///
/// Adds NOTHING to the accepted/rejected boundary: it walks exactly
/// the checks of [`validate_scenario`], in the same order — a scenario
/// is accepted by `validate_scenario` iff this list is empty. Lint
/// only front-loads identical findings. Errors are `ScenarioError`s
/// (structured, same taxonomy as a normal run's rejection), each
/// already naming its invariant where the underlying check does.
pub fn lint_scenario(scenario: &Scenario) -> Vec<ScenarioError> {
    let mut errors = Vec::new();
    if scenario.tps < 1 {
        errors.push(ScenarioError::Rejected("tps must be >= 1".into()));
    }
    if !scenario.duration_s.is_finite() || scenario.duration_s <= 0.0 {
        errors.push(ScenarioError::Rejected(
            "duration_s must be finite and > 0".into(),
        ));
    }
    // Compute-DoS caps: a hostile scenario with huge tps/duration could
    // otherwise hang the harness or exhaust memory.
    const MAX_TPS: u32 = 1_000;
    const MAX_DURATION_S: f32 = 3_600.0;
    const MAX_TOTAL_TICKS: u64 = 10_000_000;
    if scenario.tps > MAX_TPS {
        errors.push(ScenarioError::Rejected(format!(
            "tps {} exceeds the maximum of {MAX_TPS}",
            scenario.tps
        )));
    }
    // Time<Virtual> clamps incoming deltas to max_delta (250ms default) —
    // a manual frame duration above that silently distorts dt. Reject.
    if scenario.simulated_time && 1.0 / scenario.tps as f64 > 0.250 {
        errors.push(ScenarioError::Rejected(format!(
            "simulated_time frame duration {:.3}s (tps {}) exceeds the \
             Time<Virtual> max_delta clamp (0.250s) — dt would be silently \
             distorted; raise tps above 4",
            1.0 / scenario.tps as f64,
            scenario.tps
        )));
    }
    if scenario.duration_s > MAX_DURATION_S {
        errors.push(ScenarioError::Rejected(format!(
            "duration_s {} exceeds the maximum of {MAX_DURATION_S}",
            scenario.duration_s
        )));
    }
    // Reject NaN/negative liveness timeouts — they silently disable
    // frozen_world detection (timeout_frames 0).
    if !scenario.liveness.timeout_s.is_finite() || scenario.liveness.timeout_s <= 0.0 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.timeout_s must be finite and > 0, got {}",
            scenario.liveness.timeout_s
        )));
    }
    // A timeout SMALLER than one frame gives timeout_frames 0 (cast
    // truncates) — frozen_world silently disabled. Reject up front.
    if (scenario.liveness.timeout_s * scenario.tps as f32) as u64 == 0 {
        errors.push(ScenarioError::Rejected(format!(
            "liveness.timeout_s {} is shorter than one frame at tps {} \
             (frozen-world detection would be silently disabled)",
            scenario.liveness.timeout_s, scenario.tps
        )));
    }
    // The liveness mode knob is not implemented: "off" must reject
    // loudly instead of silently behaving like real_time.
    if scenario.liveness.mode == LivenessMode::Off {
        errors.push(ScenarioError::NotImplemented(
            "liveness.mode 'off' is not implemented — the liveness oracle \
             always runs; widen timeout_s to accommodate quiet phases"
                .into(),
        ));
    }
    validate_progress_config(&scenario.liveness.progress, scenario, &mut errors);
    validate_captures(scenario, &mut errors);
    // Typed-oracle selection is not implemented. `Some(vec![])` is as
    // much a selection as a populated list (and reads as "none" to a
    // human author) — any non-None value must reject loudly.
    if scenario.oracles.is_some() {
        errors.push(ScenarioError::NotImplemented(
            "oracles selection is not implemented — all registered \
             oracles always run; omit the oracles field"
                .into(),
        ));
    }
    let total_ticks = (scenario.duration_s * scenario.tps as f32).ceil() as u64;
    if total_ticks > MAX_TOTAL_TICKS {
        errors.push(ScenarioError::Rejected(format!(
            "total ticks ({total_ticks}) exceed the maximum of {MAX_TOTAL_TICKS} \
             (duration_s {} x tps {})",
            scenario.duration_s, scenario.tps
        )));
    }
    // Path safety: scenario.name may be embedded into report file names.
    // Reject anything outside [A-Za-z0-9_-] so path traversal cannot
    // write outside the report directory.
    if let Some(name) = &scenario.name {
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            errors.push(ScenarioError::Rejected(format!(
                "scenario.name '{name}' is invalid: names may only contain \
                 [A-Za-z0-9_-] and must be non-empty",
            )));
        }
    }
    // Bot-set grammar (the multi-bot surface, memo §3.1 rules
    // 1-7). Hoisted BEFORE every per-bot lint: the structural
    // rules are bot-count-independent, and the per-bot loop
    // below must run on the VALIDATED effective set (a both-present
    // scenario would otherwise lint the singular bot while the
    // multi-bot half rode along silently).
    // Rule 2: `bot` XOR `bots`, never both. (Rule 1 — `bot` alone
    // — is the existing battery, byte-identical.)
    if scenario.bot.is_some() && !scenario.bots.is_empty() {
        errors.push(ScenarioError::Rejected(
            "scenario declares both 'bot' and a non-empty 'bots' — \
             they are mutually exclusive; move the bots into 'bots' \
             and drop 'bot' (the singular field is deprecated)"
                .into(),
        ));
    }
    // Rules 4+5: neither present (an EMPTY `bots` counts as
    // absent — OQ-2, generator-friendliness). The typo case (a
    // `bots:` array with nothing in it and no `bot`) lands here
    // with a message naming both fields.
    if scenario.bot.is_none() && scenario.bots.is_empty() {
        errors.push(ScenarioError::Rejected(
            "scenario must declare a bot or a non-empty bots list — \
             neither 'bot' nor 'bots' carries a player"
                .into(),
        ));
    }
    // Rules 6+7: v1 multi-bot restrictions, per-entry and LOUD.
    // A non-synthetic_keyboard entry or a mouse-armed entry would
    // otherwise be a silent single-owner artifact — the scripted
    // mouse systems read ONE owner's list today. Names the entry
    // INDEX so fleet logs and lint mode point at the offender.
    if !scenario.bots.is_empty() {
        for (i, bot) in scenario.bots.iter().enumerate() {
            if bot.bot_type != BotType::SyntheticKeyboard {
                errors.push(ScenarioError::Rejected(format!(
                    "bots entry {i} is a {} bot — multi-bot scenarios \
                     accept synthetic_keyboard entries only in v1 \
                     (one scripted keyboard per player)",
                    bot.bot_type
                )));
            }
            if !bot.mouse_clicks.is_empty()
                || !bot.mouse_motion.is_empty()
                || !bot.mouse_scrolls.is_empty()
                || !bot.gamepad_connects.is_empty()
                || !bot.gamepad_buttons.is_empty()
                || !bot.gamepad_axes.is_empty()
            {
                errors.push(ScenarioError::Rejected(format!(
                    "bots entry {i} declares mouse_clicks, mouse_motion, \
                     mouse_scrolls or gamepad inputs — multi-bot scenarios \
                     drive keyboards only in v1 (remove the mouse/gamepad \
                     inputs or move them to a single-bot scenario)",
                )));
            }
        }
    }
    // Passive runs promise no inputs — the OBSERVE-ONLY contract.
    // Both honesty guards are HOISTED out of the per-bot-type
    // blocks below: the promise is bot-independent, and the
    // per-bot split left silent holes in the matrix (a passive
    // chaos scenario declaring scripted mouse inputs loaded
    // fine — and the unconditional scripted mouse system fired
    // those clicks while the report claimed observation-only).
    // Whether the declared inputs would FIRE (scheduled
    // unconditionally) or be DISCARDED (per-bot scheduling) is
    // an implementation detail; declaring them at all contradicts
    // the flag, so the loader must reject either way. Either
    // side can give: remove the inputs or drop "passive".
    //
    // Multi-bot (memo §3.2): the same honesty guards run PER
    // EFFECTIVE BOT — a passive entry is a legal SPECTATOR while
    // its siblings play; a passive bot declaring inputs is an
    // authoring contradiction whoever makes it. Rule 9: explore
    // and seed on a bots entry are parsed-and-inert in v1
    // (keyboard-only multi-bot never draws chaos choices),
    // documented in the schema page, NOT rejected (silent-parse
    // hazard rejected elsewhere refers to knobs no behavior
    // reads; these two have defined semantics: none).
    let effective_bots: Vec<&BotConfig> = if scenario.bots.is_empty() {
        scenario.bot.as_ref().into_iter().collect()
    } else {
        scenario.bots.iter().collect()
    };
    let multi = scenario.is_multi_bot();
    for (idx, bot) in effective_bots.iter().enumerate() {
        if bot.passive
            && (!bot.key_presses.is_empty()
                || !bot.mouse_clicks.is_empty()
                || !bot.mouse_motion.is_empty()
                || !bot.mouse_scrolls.is_empty()
                || !bot.gamepad_connects.is_empty()
                || !bot.gamepad_buttons.is_empty()
                || !bot.gamepad_axes.is_empty())
        {
            errors.push(ScenarioError::Rejected(
                "passive bot declares scripted inputs (key_presses, \
                 mouse_clicks, mouse_motion, mouse_scrolls or gamepad \
                 inputs) — passive runs emit no inputs; remove the inputs \
                 or drop \"passive\""
                    .into(),
            ));
        }
        if let Some(surface) = &bot.raw_surface {
            if bot.passive && (!surface.keys.is_empty() || !surface.mouse_buttons.is_empty()) {
                errors.push(ScenarioError::Rejected(
                    "passive bot declares an input surface (raw_surface with \
                     keys or mouse_buttons) — passive runs emit no inputs; \
                     remove the surface or drop \"passive\""
                        .into(),
                ));
            }
        }
        // Bot-specific requirements.
        if bot.bot_type == BotType::SyntheticKeyboard {
            // `key_presses` OR `mouse_clicks` must be non-empty: a
            // mouse-only scripted scenario is valid (the docs advertise
            // `mouse_clicks` as orthogonal to the bot's keyboard half).
            // `passive: true` opts OUT: an intentional observe-only run
            // (empty lists, no inputs emitted) — the accidental-typo
            // guard applies only without the explicit opt-in.
            if !bot.passive
                && bot.key_presses.is_empty()
                && bot.mouse_clicks.is_empty()
                && bot.mouse_motion.is_empty()
                && bot.mouse_scrolls.is_empty()
                && bot.gamepad_connects.is_empty()
                && bot.gamepad_buttons.is_empty()
                && bot.gamepad_axes.is_empty()
            {
                errors.push(ScenarioError::Rejected(
                    "synthetic_keyboard bot requires a non-empty key_presses, \
                     mouse_clicks, mouse_motion, mouse_scrolls or gamepad list \
                     (or \"passive\": true for an intentional observe-only run)"
                        .into(),
                ));
            }
            for kp in &bot.key_presses {
                if normalize_key_name(&kp.key).is_none() {
                    // Fleet entries NAME THEIR INDEX (T-multi-5): a
                    // bots-list error must point at the offending
                    // entry, not just the key. The singular bot keeps
                    // today's message byte-identically (rule 1).
                    let err = unknown_key_error(&kp.key, Some(kp.frame));
                    if multi {
                        errors.push(ScenarioError::Rejected(format!("bots entry {idx}: {err}")));
                    } else {
                        errors.push(ScenarioError::Rejected(err));
                    }
                }
            }
        }
    }
    // The single-owner fields below (scripted mouse clicks/motion
    // validation, chaos surface validation) run on the SINGULAR
    // bot only: rule 7 already rejected any bots entry carrying
    // mouse inputs, and rule 6 rejected non-keyboard entries, so
    // a validated multi-bot scenario has nothing for these loops
    // to find. The singular bot keeps every existing lint
    // byte-identically (rule 1).
    //
    // NO early return here: the run-level checks AFTER this block
    // (invariant-name/duplicate validation and friends) apply to
    // multi-bot scenarios exactly as to single-bot ones — a
    // `bots:`-authored scenario with a duplicate invariant name
    // must reject identically.
    if let Some(single_bot) = scenario.bot.as_ref() {
        // Scripted mouse clicks: every button must be a real button the
        // harness can inject (an unknown name would silently no-op).
        for click in &single_bot.mouse_clicks {
            if normalize_mouse_button_name(&click.button).is_none() {
                errors.push(ScenarioError::Rejected(unknown_mouse_button_error(
                    &click.button,
                    Some(click.frame),
                )));
            }
            if click.hold_frames == 0 {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_clicks at frame {}: hold_frames must be >= 1 (a \
                     zero-frame hold is a same-frame press+release, which \
                     ButtonInput cancels)",
                    click.frame
                )));
            }
            // Cursor-teleport slice: position coordinates come as a PAIR
            // — both present (legacy teleport form) or both absent
            // (click-in-place). A half-specified position is an authoring
            // slip that must reject loudly, not default one axis to 0.
            match (&click.x, &click.y) {
                (Some(_), None) | (None, Some(_)) => {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_clicks at frame {}: specify BOTH x and y \
                         (teleport form) or NEITHER (click-in-place) — a \
                         half-specified position is ambiguous",
                        click.frame
                    )));
                }
                _ => {}
            }
        }
        // Scripted mouse motion: a zero-repeat entry writes nothing (a
        // silent no-op the author probably meant as "repeat forever"),
        // and NaN/infinite deltas would poison cursor arithmetic
        // silently.
        let mut steering_seen = false;
        let mut raw_seen = false;
        for motion in &single_bot.mouse_motion {
            if motion.repeat_frames == 0 {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_motion at frame {}: repeat_frames must be >= 1 (a \
                     zero-repeat motion writes nothing — a silent no-op)",
                    motion.frame
                )));
            }
            // Exactly one of the three programs: raw (dx+dy), turn_to,
            // aim_at_point. More than one is an authoring collision;
            // NONE at all (no fields) is an empty entry (nothing to
            // write). Half-raw (one of dx/dy) mirrors the clicks'
            // pair-form doctrine: a half-specified delta is ambiguous.
            let programs = [
                motion.dx.is_some() && motion.dy.is_some(),
                motion.turn_to.is_some(),
                motion.aim_at_point.is_some(),
            ]
            .iter()
            .filter(|&&p| p)
            .count();
            if motion.dx.is_some() != motion.dy.is_some() {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_motion at frame {}: specify BOTH dx and dy (raw \
                     form) or NEITHER (steering form) — a half-specified \
                     delta is ambiguous",
                    motion.frame
                )));
            } else if programs == 0 && motion.dx.is_none() {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_motion at frame {}: entry carries no program \
                     (declare dx+dy, turn_to, or aim_at_point) — it would \
                     write nothing (a silent no-op)",
                    motion.frame
                )));
            } else if programs > 1 {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_motion at frame {}: entries are mutually \
                     exclusive — declare exactly ONE of dx/dy, turn_to, \
                     aim_at_point (got {} programs)",
                    motion.frame, programs
                )));
            }
            if motion.turn_to.is_some() || motion.aim_at_point.is_some() {
                steering_seen = true;
            }
            if motion.dx.is_some() {
                raw_seen = true;
            }
            if let (Some(dx), Some(dy)) = (motion.dx, motion.dy) {
                if !dx.is_finite() || !dy.is_finite() {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: dx/dy must be finite \
                         (got ({}, {})) — NaN/infinite deltas poison \
                         cursor arithmetic",
                        motion.frame, dx, dy
                    )));
                }
            }
            // Steering-form field sanity: the sweep math divides by
            // radians_per_pixel and by repeat_frames, and atan2 needs
            // a defined heading (from != to).
            let (rpp, yaw, from, to) = match (&motion.turn_to, &motion.aim_at_point) {
                (Some(turn), _) => (
                    Some(turn.radians_per_pixel),
                    Some(turn.yaw_radians),
                    None,
                    None,
                ),
                (None, Some(aim)) => (
                    Some(aim.radians_per_pixel),
                    None,
                    Some(aim.from),
                    Some(aim.to),
                ),
                (None, None) => (None, None, None, None),
            };
            if let Some(rpp) = rpp {
                if !rpp.is_finite() || rpp == 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: radians_per_pixel must \
                         be finite and nonzero (got {}) — the sweep divides \
                         by it; zero/NaN silently writes garbage",
                        motion.frame, rpp
                    )));
                }
            }
            if let (Some([fx, fz]), Some([tx, tz])) = (from, to) {
                if !fx.is_finite() || !fz.is_finite() || !tx.is_finite() || !tz.is_finite() {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: aim_at_point from/to \
                         must be finite — NaN/infinite geometry poisons \
                         the heading computation",
                        motion.frame
                    )));
                } else if fx == tx && fz == tz {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: aim_at_point to == from \
                         — a coincident aim has no defined heading",
                        motion.frame
                    )));
                }
            }
            if let Some(yaw) = yaw {
                if !yaw.is_finite() {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: turn_to yaw_radians must \
                         be finite (got {}) — NaN target poisons the sweep",
                        motion.frame, yaw
                    )));
                }
            }
            if let Some(aim) = &motion.aim_at_point {
                if !aim.yaw_zero_radians.is_finite() {
                    errors.push(ScenarioError::Rejected(format!(
                        "mouse_motion at frame {}: aim_at_point \
                         yaw_zero_radians must be finite (got {}) — NaN \
                         heading poisons the target computation",
                        motion.frame, aim.yaw_zero_radians
                    )));
                }
            }
            // An entry starting at/past the run end writes nothing across
            // the whole run — the same silent no-op zero-repeat guards
            // against, and the driver's window bound would otherwise add
            // two author-controlled u64s unchecked.
            if motion.frame >= total_ticks {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_motion at frame {}: entry starts at/past the run \
                     end ({} ticks) — it would apply on no frame (a silent \
                     no-op)",
                    motion.frame, total_ticks
                )));
            }
        }
        // Mix rule: raw entries have NO declared yaw scale, so their yaw
        // contribution is unknowable at compile time; mixing them with
        // steering entries would force the compiler to guess a scale
        // (a silent-wrong-turn hazard — the exact class the steering
        // forms exist to remove). Reject the mix; convert by hand if
        // truly needed (or add a turn_to for the raw segment).
        if steering_seen && raw_seen {
            errors.push(ScenarioError::Rejected(
                "mouse_motion: raw dx/dy entries and steering entries \
                 (turn_to/aim_at_point) cannot mix — a raw entry's yaw \
                 contribution is unknowable at compile time, so the \
                 accumulated-yaw accounting would have to guess (a \
                 silent-wrong-turn hazard). Express the raw segment as a \
                 turn_to, or drop the steering entries"
                    .into(),
            ));
        }
        // Scripted scroll wheel: a zero-delta entry writes a message
        // nothing reacts to (the same silent-no-op doctrine as
        // `repeat_frames: 0`); NaN/infinite deltas poison zoom
        // arithmetic silently; an unknown unit name would be
        // indistinguishable from an author meaning "line" and getting
        // a default — rejected loudly instead, mirroring the unknown
        // button-name doctrine.
        for scroll in &single_bot.mouse_scrolls {
            if scroll.dx == 0.0 && scroll.dy == 0.0 {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_scrolls at frame {}: dx and dy are both zero — a \
                     zero-delta scroll writes a message nothing reacts to \
                     (a silent no-op)",
                    scroll.frame
                )));
            }
            if !scroll.dx.is_finite() || !scroll.dy.is_finite() {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_scrolls at frame {}: dx/dy must be finite \
                     (got ({}, {})) — NaN/infinite deltas poison zoom \
                     arithmetic",
                    scroll.frame, scroll.dx, scroll.dy
                )));
            }
            if scroll_unit_from_authored(&scroll.unit).is_none() {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_scrolls at frame {}: unknown unit '{}' — use \
                     \"line\" (mouse-wheel notches) or \"pixel\" \
                     (trackpad smooth scroll)",
                    scroll.frame, scroll.unit
                )));
            }
            if scroll.frame >= total_ticks {
                errors.push(ScenarioError::Rejected(format!(
                    "mouse_scrolls at frame {}: entry starts at/past the run \
                     end ({} ticks) — it would fire on no frame (a silent \
                     no-op)",
                    scroll.frame, total_ticks
                )));
            }
        }
        // Scripted gamepad: three lists with shared frame doctrine.
        // The connect list is REQUIRED if either input list is
        // non-empty (writing events for an unconnected pad is a
        // silent hole bevy itself tolerates — the processing
        // system skips entities missing the Gamepad component —
        // so the LOADER must demand the connect and enforce the
        // ordering: the pad is materialized by PreUpdate of
        // connect_frame+1, so an input at connect_frame or earlier
        // races the insert; reject unless input.frame >
        // connect.frame (strictly). Monotonicity is NOT enforced
        // within lists (multiple entries may share a frame, real
        // backends batch), but the RUN-END bound mirrors the mouse
        // lists. NaN/non-finite axis values poison the analog
        // state silently (the same doctrine as motion/scroll
        // deltas). Button and axis names resolve against bevy's
        // standard enums via the normalization layer, with
        // did-you-mean suggestions on unknowns.
        // The NaN arm below has NO negative twin BY DESIGN, the
        // scroll precedent: scenario JSON cannot carry NaN/inf
        // (serde_json rejects them at the number layer before
        // validation runs), so the arm is defended by construction
        // — defense-in-depth for programmatic Rust API authors only.
        // No connect list is only legal when no inputs exist — the
        // emptiness guard below rejects the combination; None here
        // simply disables the ordering check.
        let first_connect_frame = single_bot.gamepad_connects.first().map(|c| c.frame);
        for connect in &single_bot.gamepad_connects {
            if connect.frame >= total_ticks {
                errors.push(ScenarioError::Rejected(format!(
                    "gamepad_connects at frame {}: entry starts at/past the run \
                     end ({} ticks) — it would fire on no frame (a silent \
                     no-op)",
                    connect.frame, total_ticks
                )));
            }
        }
        if !single_bot.gamepad_buttons.is_empty() || !single_bot.gamepad_axes.is_empty() {
            if first_connect_frame.is_none() {
                errors.push(ScenarioError::Rejected(
                    "gamepad_buttons/gamepad_axes declared without a \
                     gamepad_connects entry — events for an unconnected pad \
                     are silently dropped by the engine; connect a pad first"
                        .into(),
                ));
                // Names/frames below still validated; without a connect
                // frame the ordering check cannot run.
            }
            for button in &single_bot.gamepad_buttons {
                if normalize_gamepad_button_name(&button.button).is_none() {
                    errors.push(ScenarioError::Rejected(format!(
                        "gamepad_buttons at frame {}: {}",
                        button.frame,
                        unknown_gamepad_button_error(&button.button, None)
                    )));
                }
                if button.frame >= total_ticks {
                    errors.push(ScenarioError::Rejected(format!(
                        "gamepad_buttons at frame {}: entry starts at/past the \
                         run end ({} ticks) — it would fire on no frame (a \
                         silent no-op)",
                        button.frame, total_ticks
                    )));
                }
                if let Some(cf) = first_connect_frame {
                    if button.frame <= cf {
                        errors.push(ScenarioError::Rejected(format!(
                            "gamepad_buttons at frame {}: references the pad \
                             BEFORE it exists — connect at frame {} is \
                             processed by the engine in PreUpdate of frame {}, \
                             so button frames must be > {}",
                            button.frame,
                            cf,
                            cf + 1,
                            cf
                        )));
                    }
                }
            }
            for axis in &single_bot.gamepad_axes {
                if normalize_gamepad_axis_name(&axis.axis).is_none() {
                    errors.push(ScenarioError::Rejected(format!(
                        "gamepad_axes at frame {}: {}",
                        axis.frame,
                        unknown_gamepad_axis_error(&axis.axis, None)
                    )));
                }
                if !axis.value.is_finite() {
                    errors.push(ScenarioError::Rejected(format!(
                        "gamepad_axes at frame {}: value must be finite (got {}) \
                         — NaN/infinite values poison the analog state",
                        axis.frame, axis.value
                    )));
                }
                if axis.frame >= total_ticks {
                    errors.push(ScenarioError::Rejected(format!(
                        "gamepad_axes at frame {}: entry starts at/past the \
                         run end ({} ticks) — it would fire on no frame (a \
                         silent no-op)",
                        axis.frame, total_ticks
                    )));
                }
                if let Some(cf) = first_connect_frame {
                    if axis.frame <= cf {
                        errors.push(ScenarioError::Rejected(format!(
                            "gamepad_axes at frame {}: references the pad \
                             BEFORE it exists — connect at frame {} is \
                             processed by the engine in PreUpdate of frame {}, \
                             so axis frames must be > {}",
                            axis.frame,
                            cf,
                            cf + 1,
                            cf
                        )));
                    }
                }
            }
        }
        // Chaos-bot input surface: every declared key must be a real,
        // recognized key the bot can actually press; an empty or bogus
        // surface yields a bot that silently does nothing.
        if single_bot.bot_type == BotType::Chaos {
            if let Some(surface) = &single_bot.raw_surface {
                for key in &surface.keys {
                    if normalize_key_name(key).is_none() {
                        errors.push(ScenarioError::Rejected(unknown_key_error(key, None)));
                    }
                }
                // An explicitly empty `keys` list opts out of chaos keys
                // (mouse-only chaos) — valid only if the mouse surface is
                // non-empty; a fully-empty surface can do nothing.
                // `passive: true` opts into exactly that: an intentional
                // observe-only run.
                if surface.keys.is_empty()
                    && surface.mouse_buttons.is_empty()
                    && !single_bot.passive
                {
                    errors.push(ScenarioError::Rejected(
                        "raw_surface is empty — a chaos bot with no keys and no \
                         mouse buttons can do nothing (vacuous run; declare \
                         \"passive\": true for an intentional observe-only run)"
                            .into(),
                    ));
                }
                for button in &surface.mouse_buttons {
                    if normalize_mouse_button_name(button).is_none() {
                        errors.push(ScenarioError::Rejected(unknown_mouse_button_error(
                            button, None,
                        )));
                    }
                }
            }
        }
    } // end: if let Some(single_bot)

    // Invariant names key the eventual-state and dedup tables —
    // duplicates would silently shadow each other.
    let mut seen = HashSet::new();
    for rule in &scenario.invariants {
        // The name is the finding's target, and the target is half of
        // a seed-sweep fingerprint line: `#` starts a comment there and
        // a line break splits the line, so such a finding could never
        // be recorded (or would silently match another invariant).
        if rule.name.contains(['#', '\n', '\r']) {
            errors.push(ScenarioError::Rejected(format!(
                "invariant name {:?} may not contain '#' or a line break \
                 (it is the finding target in seed-sweep regression files)",
                rule.name
            )));
        }
        if !seen.insert(rule.name.as_str()) {
            errors.push(ScenarioError::Rejected(format!(
                "duplicate invariant name '{}' — names must be unique",
                rule.name
            )));
        }
    }
    // Cross-invariant rate consistency: one driver leaf has ONE
    // advance rate — two invariants watching the same
    // (driver_resource, driver_path) pair may not declare different
    // `driver_units_per_second` values (a lie about the game's clock
    // either way; the pair with the wrong rate gets silently
    // mis-fit validation). Full paths are compared as full paths —
    // two genuinely different types that merely share a final
    // segment (`a::clock::TickCount` vs `b::TickCount`) are distinct
    // drivers, exactly as runtime resolution treats them; a SHORT
    // name on either side collapses by final segment, since a short
    // name is an unambiguous alias of exactly one registered full
    // path. `my_game::clock::TickCount` and `TickCount` are one
    // driver, not two; two full paths differing anywhere are two. Two FULL paths
    // with the same final segment but different crates/modules are
    // DISTINCT types, however — runtime resolution matches them by
    // full path — so they keep separate keys; final-segment
    // collapsing applies only when a short name is involved on
    // either side.
    let final_segment = |path: &str| path.rsplit("::").next().unwrap_or(path).to_string();
    // Entry (name, path, rate). Full paths must match by full string
    // (distinct modules with the same final segment are distinct
    // types at runtime resolution); a short name on either side
    // makes final-segment comparison the join — mirroring
    // reflect_resource, where a short name IS an unambiguous alias
    // of exactly one full path. The driver PATH keeps every leaf
    // distinct: one resource can drive several leaves.
    let mut declared: Vec<(String, String, f32)> = Vec::new();
    let same_leaf = |a: &str, b: &str| -> bool {
        if a.contains("::") && b.contains("::") {
            a == b
        } else {
            final_segment(a) == final_segment(b)
        }
    };
    // Fields owned by other rules (see `fields`): accepted by the flat
    // struct, they would otherwise be silently ignored.
    for rule in &scenario.invariants {
        errors.extend(
            super::fields::foreign_field_errors(rule)
                .into_iter()
                .map(ScenarioError::Rejected),
        );
    }
    for rule in &scenario.invariants {
        if let Some(rate) = rule.driver_units_per_second {
            let driver_resource = rule
                .driver_resource
                .clone()
                .or_else(|| rule.resource.clone())
                .unwrap_or_default();
            let driver_path = rule.driver_path.clone().unwrap_or_default();
            let prior = declared
                .iter()
                .find(|(name, path, _)| *path == driver_path && same_leaf(name, &driver_resource));
            match prior {
                Some((_, _, existing)) if *existing != rate => {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second is {rate} but the same \
                         driver leaf ({driver_resource}.{driver_path}) was already \
                         declared at {existing} units/s — one driver leaf has one rate; \
                         fix the declarations",
                        rule.name
                    )));
                }
                Some(_) => {}
                None => declared.push((driver_resource, driver_path, rate)),
            }
        }
    }
    for rule in &scenario.invariants {
        if rule.eventually_s.is_some()
            && !matches!(
                rule.rule,
                InvariantRule::ComponentCheck | InvariantRule::ResourceCheck
            )
        {
            errors.push(ScenarioError::NotImplemented(format!(
                "invariant '{}': eventually mode is only supported for component_check \
                 and resource_check",
                rule.name
            )));
        }
        if (rule.after_s.is_some() || rule.before_s.is_some())
            && rule.rule != InvariantRule::EventuallyEnters
        {
            errors.push(ScenarioError::NotImplemented(format!(
                "invariant '{}': time windows (after_s/before_s) are not \
                 supported",
                rule.name
            )));
        }
        // Per-rule field requirements: keep the reserved `value`/
        // `path`/`check` surface honest — accepted for component_check
        // (required there), rejected for nodes_in_bounds (they belong
        // to an unimplemented rule and would silently pass otherwise).
        match rule.rule {
            InvariantRule::ComponentCheck => {
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': component_check requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}'",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                if rule.path.is_none() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check requires 'path' \
                         (a reflect path into the component, e.g. \"translation.z\")",
                        rule.name
                    )));
                }
                if rule.check.is_none() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check requires 'check' \
                         (one of lt/le/gt/ge/equals/ne)",
                        rule.name
                    )));
                }
                match rule.value.as_ref() {
                    Some(serde_json::Value::Number(n)) => {
                        if n.as_f64().is_none() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': 'value' must be a finite number",
                                rule.name
                            )));
                        }
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': component_check requires a numeric \
                             'value' to compare against",
                            rule.name
                        )));
                    }
                }
                // Bounds fields belong to nodes_in_bounds only:
                // silently ignoring them here would recreate the
                // accepted-and-ignored reserved-field hole.
                if rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check does not use bounds \
                         fields (min_x/max_x/min_y/max_y/min_z/max_z) — those \
                         belong to nodes_in_bounds; use 'path'/'check'/'value'",
                        rule.name
                    )));
                }
                // The eventually deadline must be a judgeable temporal
                // bound: positive, finite, and inside the run. A
                // deadline past the run's end can never elapse, so the
                // check would be unjudgeable, not failed; a
                // non-positive deadline degenerates to "hold at the
                // very first matched frame or never". Same doctrine
                // as liveness.timeout_s and mouse_motion.frame vs
                // total_ticks.
                if let Some(eventually_s) = rule.eventually_s {
                    if !eventually_s.is_finite() || eventually_s <= 0.0 {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': eventually_s must be a finite \
                             number > 0 (got {eventually_s})",
                            rule.name
                        )));
                    }
                    if eventually_s > scenario.duration_s {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': eventually_s ({eventually_s}s) exceeds \
                             the run duration ({duration}s) — the deadline can never \
                             elapse within the run, so the check would be \
                             unjudgeable; keep the deadline at or inside the run \
                             window",
                            rule.name,
                            duration = scenario.duration_s
                        )));
                    }
                }
                // The resource-rule vocabulary (resource, window_s,
                // driver_resource/driver_path) extends the reserved
                // surface: accepted here, an author would believe a
                // component_check predicates a game-wide resource or
                // expires after window_s — it silently does neither.
                if rule.resource.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check selects entities via \
                         target_selector — 'resource' belongs to resource_check / \
                         stagnant_resource",
                        rule.name
                    )));
                }
                if rule.window_s.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check has no window — its \
                         predicate must hold every matched frame (or eventually \
                         within 'eventually_s'); 'window_s' belongs to \
                         stagnant_resource, pairwise_separation, or \
                         derived_transform_consistency",
                        rule.name
                    )));
                }
                if rule.driver_resource.is_some() || rule.driver_path.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': component_check does not use \
                         driver_resource/driver_path — those belong to \
                         stagnant_resource",
                        rule.name
                    )));
                }
            }
            InvariantRule::NodesInBounds => {
                if rule.value.is_some() || rule.path.is_some() || rule.check.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': nodes_in_bounds does not use value/path/check",
                        rule.name
                    )));
                }
                // Same reserved-surface honesty as above: the
                // resource-rule fields would be silently ignored.
                if rule.resource.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': nodes_in_bounds checks per-entity bounds — \
                         'resource' belongs to resource_check / stagnant_resource",
                        rule.name
                    )));
                }
                if rule.window_s.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': nodes_in_bounds does not use window_s — \
                         that belongs to stagnant_resource",
                        rule.name
                    )));
                }
                if rule.driver_resource.is_some() || rule.driver_path.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': nodes_in_bounds does not use \
                         driver_resource/driver_path — those belong to \
                         stagnant_resource",
                        rule.name
                    )));
                }
                // The invariant NAME is the finding's TARGET
                // (`invariant_eval` reports `rule=nodes_in_bounds`,
                // `target=inv.name`), while the GLOBAL oracle reports
                // per-entity debug targets that the sweep's
                // fingerprint layer canonicalizes to
                // `nodes_in_bounds:entity`. A name shaped like a bevy
                // entity debug string ("3v1") — or the literal
                // "entity" — would collapse to (or collide with)
                // that canonical key: one regression-file line would
                // then silence two DIFFERENT findings. Reject such
                // names for this rule; component_check names never
                // collapse (different rule string), and
                // finite_transforms has no authored counterpart.
                let name = rule.name.trim();
                let entity_shaped = name == "entity"
                    || name.split_once('v').is_some_and(|(idx, gen)| {
                        !idx.is_empty()
                            && !gen.is_empty()
                            && idx.bytes().all(|b| b.is_ascii_digit())
                            && gen.bytes().all(|b| b.is_ascii_digit())
                    });
                if entity_shaped {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': a nodes_in_bounds name may not look like a bevy \
                         entity — '{name}' would collide with the global oracle's \
                         canonicalized `nodes_in_bounds:entity` fingerprint; pick a \
                         descriptive name",
                        rule.name
                    )));
                }
                // with_component selectors are supported (resolved
                // dynamically against the game's registry by the
                // driver-loop recorder; unknown or ambiguous type
                // names fail loudly as oracle_error at run time).
            }
            InvariantRule::ResourceCheck | InvariantRule::StagnantResource => {
                // Shared shape: a named reflected RESOURCE (never a
                // target_selector — the resource universe is keyed by
                // type path, and reusing the component-selector
                // vocabulary here would invite silent misuse).
                if let Some(_selector) = rule.target_selector.as_ref() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} does not use target_selector — name the \
                         resource via the 'resource' field instead (components would \
                         be matched per entity; resources are game-wide singletons)",
                        rule.name, rule.rule
                    )));
                }
                let Some(resource) = rule.resource.as_deref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} requires 'resource' — the registered \
                         resource type name (full path, or an unambiguous short path)",
                        rule.name, rule.rule
                    )));
                    continue;
                };
                if resource.trim().is_empty() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': 'resource' must be non-empty",
                        rule.name
                    )));
                }
                if let Some(path) = rule.path.as_deref() {
                    if path.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'path' must be non-empty — a blank \
                             reflect path resolves the resource root, never a \
                             numeric leaf",
                            rule.name
                        )));
                    }
                } else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} requires 'path' — the reflect path to the \
                         numeric leaf on the resource (e.g. \"score.home\")",
                        rule.name, rule.rule
                    )));
                }
                if rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} does not use bounds fields — those belong \
                         to nodes_in_bounds",
                        rule.name, rule.rule
                    )));
                }
                // window_s: required for stagnant_resource (the
                // stagnation budget), forbidden elsewhere (it is the
                // rule's only temporal knob). The budget is consumed
                // in DRIVER-LEAF units, so the window is judgeable
                // whenever the driver can advance past it — the old
                // `window_s > duration_s` rejection silently assumed
                // drivers advance at >= 1 unit/second, wrongly
                // rejecting tick counters sized in the author's
                // mental unit.
                let expect_window = rule.rule == InvariantRule::StagnantResource;
                match rule.window_s {
                    Some(_window_s) if !expect_window => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': window_s belongs to \
                             stagnant_resource/pairwise_separation/\
                             derived_transform_consistency only",
                            rule.name
                        )));
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite number > 0 \
                                 (got {window_s})",
                                rule.name
                            )));
                        }
                        // Declared-rate fit check: only when the
                        // author states the driver's unit is the
                        // load-time arithmetic honest. Omitted → the
                        // post-run elision audit judges instead; no
                        // duration-coupled rejection at all.
                        if let Some(rate) = rule.driver_units_per_second {
                            if !rate.is_finite() || rate <= 0.0 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': driver_units_per_second must be a \
                                     finite number > 0 (got {rate})",
                                    rule.name
                                )));
                                // Unusable rate: skip the fit
                                // arithmetic rather than emitting a
                                // second, spurious "= inf" error for
                                // the same defect in this lint pass.
                            } else {
                                let effective_wall_s = (window_s / rate) as f64;
                                if effective_wall_s > scenario.duration_s as f64 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': window ({window_s} driver units at \
                                         declared {rate} units/s = {effective_wall_s:.1}s) \
                                         exceeds the run duration ({duration}s) — either \
                                         the window or the declared rate makes it \
                                         unjudgeable; check driver_units_per_second",
                                        rule.name,
                                        duration = scenario.duration_s
                                    )));
                                }
                            }
                        }
                    }
                    None if expect_window => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': stagnant_resource requires 'window_s' — the \
                             maximum number of driver-leaf units the watched leaf may \
                             stay constant before the invariant fires",
                            rule.name
                        )));
                    }
                    None => {}
                }
                // driver_units_per_second: stagnant_resource-only
                // surface (the rate declaration is meaningful only
                // for the rule whose budget is consumed in driver
                // units).
                if rule.driver_units_per_second.is_some() && !expect_window {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second belongs to \
                         stagnant_resource only",
                        rule.name
                    )));
                }
                // resource_check-only: the predicate triple
                // (path/check/value), same requirements as
                // component_check. stagnant_resource uses `path` as
                // the WATCHED leaf and rejects the predicate fields:
                // its verdict is "changed within window_s?", never a
                // threshold comparison.
                match rule.rule {
                    InvariantRule::ResourceCheck => {
                        if rule.check.is_none() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': resource_check requires 'check' \
                                 (one of lt/le/gt/ge/equals/ne)",
                                rule.name
                            )));
                        }
                        match rule.value.as_ref() {
                            Some(serde_json::Value::Number(n)) => {
                                if n.as_f64().is_none() {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': 'value' must be a finite number",
                                        rule.name
                                    )));
                                }
                            }
                            _ => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': resource_check requires a numeric \
                                     'value' to compare against",
                                    rule.name
                                )));
                            }
                        }
                        if rule.driver_resource.is_some() || rule.driver_path.is_some() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': resource_check does not use \
                                 driver_resource/driver_path — those belong to \
                                 stagnant_resource",
                                rule.name
                            )));
                        }
                        // Resource-check deadline judgeability: same
                        // doctrine as component_check's eventually_s.
                        if let Some(eventually_s) = rule.eventually_s {
                            if !eventually_s.is_finite() || eventually_s <= 0.0 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': eventually_s must be a finite \
                                     number > 0 (got {eventually_s})",
                                    rule.name
                                )));
                            }
                            if eventually_s > scenario.duration_s {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': eventually_s ({eventually_s}s) \
                                     exceeds the run duration ({duration}s) — the \
                                     deadline can never elapse within the run, so the \
                                     check would be unjudgeable; keep the deadline at \
                                     or inside the run window",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                    InvariantRule::StagnantResource => {
                        if rule.check.is_some()
                            || rule.value.is_some()
                            || rule.eventually_s.is_some()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': stagnant_resource does not use \
                                 check/value/eventually_s — it watches whether the \
                                 leaf changes within window_s, never a threshold",
                                rule.name
                            )));
                        }
                        match rule.driver_path.as_deref() {
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': stagnant_resource requires \
                                 'driver_path' — the reflect path to the numeric \
                                 driver leaf (on 'resource' by default, or on \
                                 'driver_resource') that must strictly advance for \
                                 the stagnation window to accumulate",
                                    rule.name
                                )));
                            }
                            Some(dp) if dp.trim().is_empty() => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': 'driver_path' must be non-empty — \
                                     a blank reflect path resolves the resource root, \
                                     never a numeric leaf",
                                    rule.name
                                )));
                            }
                            _ => {}
                        }
                        if let Some(dr) = rule.driver_resource.as_deref() {
                            if dr.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': 'driver_resource' must be non-empty \
                                     — omit it to default the driver to 'resource'",
                                    rule.name
                                )));
                            }
                        }
                        if rule.driver_resource.is_some() && rule.driver_resource == rule.resource {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': driver_resource is redundant when it \
                                 names the same resource as 'resource' — omit it \
                                 (the driver leaf defaults to the same resource)",
                                rule.name
                            )));
                        }
                    }
                    _ => unreachable!("arm constrained by the match above"),
                }
            }
            InvariantRule::PairwiseSeparation => {
                // Spatial rule: selector-required (the rule is
                // meaningless over an unbounded entity set),
                // min_distance required and positive, window_s
                // REQUIRED as the fly-by soak (rejecting the
                // instant-fire form at load is cheaper than a
                // finding explaining ε semantics post-run),
                // driver fields allowed (the driver-unit soak
                // grammar carries over from stagnant_resource
                // — when no driver is declared, the frame
                // clock in seconds is the default).
                //
                // Evaluation (the driver-loop episode recorder)
                // ships alongside this grammar: the recorder
                // selects via the same registration machinery,
                // enumerates pairs among the selector's
                // Transform-carrying entities, folds violating
                // frames into episodes, and judges each closed
                // episode against window_s in driver units.
                let selector_ok = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        if name.trim().is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component name must be non-empty",
                                rule.name
                            )));
                        }
                        true
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        // Union-or-nothing at load: no names, no rule.
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        // The pairwise membership mask is a u32 bit per
                        // named population (the cross_population_only
                        // discriminator): a longer union would shift
                        // overflow - loud at load, never a silently
                        // aliased mask (review round-1 NG-2).
                        if names.len() > 32 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any lists at most \
                                 32 members on pairwise_separation - the \
                                 population mask is one u32 bit per member",
                                rule.name
                            )));
                        }
                        for name in names {
                            if name.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': with_component_any names must \
                                     be non-empty",
                                    rule.name
                                )));
                            }
                        }
                        true
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': pairwise_separation requires \
                             a with_component or with_component_any \
                             target_selector — the rule judges pairs among \
                             named components' entities, and 'all' would \
                             pairwise every Transform in the world (walls, \
                             camera, UI) at O(n²)",
                            rule.name
                        )));
                        false
                    }
                };
                if selector_ok
                    && rule.cross_population_only.unwrap_or(false)
                    && !matches!(
                        rule.target_selector,
                        Some(crate::enums::TargetSelector::WithComponentAny { .. })
                    )
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': cross_population_only is valid only \
                         with a with_component_any target_selector — a \
                         single population has no other population to cross \
                         with, and every pair would be silently skipped",
                        rule.name
                    )));
                }
                match rule.min_distance {
                    Some(d) if !d.is_finite() || d <= 0.0 => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': min_distance must be a finite \
                             number > 0 (got {d}) — ε semantics: this is \
                             \"coincident bodies\", so a zero-or-negative \
                             threshold fires only on exact overlap",
                            rule.name
                        )));
                    }
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': pairwise_separation requires \
                             'min_distance' — the ε below which two selected \
                             entities count as coincident",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // The soak: required (a rule with no soak
                // fires on any single contact frame), must be
                // finite and positive, and — unlike
                // stagnant_resource — the DECLARED-RATE fit
                // check shares the same arithmetic because
                // the window is consumed in the same driver
                // units (default: seconds).
                match rule.window_s {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': pairwise_separation requires \
                             'window_s' — the soak in driver-leaf units \
                             (default driver: the frame clock, so seconds); \
                             episodes shorter than the soak are discarded \
                             as transient fly-bys",
                            rule.name
                        )));
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        // Declared-rate fit check: same doctrine and
                        // arithmetic as stagnant_resource — a soak
                        // the run can never elapse is unjudgeable,
                        // rejected at load rather than discovered
                        // post-run. With no driver declared the soak
                        // is consumed in frame-clock seconds, so the
                        // fit check applies at 1 unit/s: the window
                        // compares straight against duration_s
                        // (mirrors liveness.progress's unelapsed-
                        // window rejection). Without it, an over-long
                        // window silently discards every episode as
                        // a sub-soak fly-by — a run that proves
                        // nothing.
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second must be a \
                                         finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some((window_s / rate) as f64)
                                }
                            }
                            None => Some(window_s as f64),
                        };
                        if let Some(effective_wall_s) = effective_wall_s {
                            if effective_wall_s > scenario.duration_s as f64 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s} driver units, \
                                     {effective_wall_s:.1}s effective) exceeds the run \
                                     duration ({duration}s) — a soak the run can never \
                                     elapse is unjudgeable; shorten window_s, or adjust \
                                     driver_units_per_second",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Driver fields carry stagnant_resource's grammar
                // when declared — with one structural difference:
                // pairwise has no `resource` to default the driver
                // host to, so a driver declaration must name BOTH
                // halves (host resource + numeric leaf) or neither.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': pairwise_separation's driver needs \
                         both 'driver_resource' and 'driver_path' — unlike \
                         stagnant_resource there is no 'resource' to default \
                         the host to; omit both to soak against the frame \
                         clock in seconds",
                        rule.name
                    )));
                }
                // A declared rate with no driver declared at all is a
                // contradiction: the implicit driver is the FRAME
                // CLOCK at 1 unit/s by definition, so accepting a
                // rate would mis-validate the soak fit below (the
                // window judged in the author's fake units, not the
                // real seconds). The rejection also keeps the rate
                // out of the run: a driverless rate would otherwise
                // enter the one-leaf-one-rate join (which runs
                // before this arm) keyed on an empty ("","") leaf.
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                if let Some(dp) = rule.driver_path.as_deref() {
                    if dp.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_path' must be non-empty — \
                             a blank reflect path resolves the resource root, \
                             never a numeric leaf",
                            rule.name
                        )));
                    }
                }
                if let Some(dr) = rule.driver_resource.as_deref() {
                    if dr.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_resource' must be non-empty",
                            rule.name
                        )));
                    }
                }
                // Predicate/threshold fields belong to other
                // rules; silently accepting them would
                // recreate the accepted-and-ignored
                // reserved-field hole. (eventually_s is NOT
                // gated here: the generic eventually-mode check
                // above already rejects it with its own
                // message — one defect, one error.)
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': pairwise_separation does not use \
                         check/value/eventually_s/path/resource/bounds — it judges \
                         pair DISTANCE against min_distance and folds \
                         consecutive violating frames into episodes within \
                         window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::StructureClearance => {
                // Variable-margin spatial oracle (the v0.27
                // structure_clearance build): selector required,
                // margin half REQUIRED (component + numeric path),
                // variant_any optional but non-empty and non-blank
                // (variant EXISTENCE is probe-time — the registry
                // is not available at load; here only the SHAPE is
                // checkable, but a malformed list is an authoring
                // error caught once), window_s required with the
                // same soak-fit arithmetic as pairwise_separation,
                // driver triple carried verbatim.
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': structure_clearance requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule judges pairs among a named component's \
                         entities, and 'all' would pairwise every Transform \
                         in the world (walls, camera, UI) at O(n²)",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                // margin_component: required, non-empty.
                match rule.margin_component.as_deref() {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': structure_clearance requires \
                             'margin_component' — the registered component \
                             carrying each entity's per-entity clearance \
                             margin (the one-source-of-truth doctrine: the \
                             game stores its hull size where the game owns \
                             retunes)",
                            rule.name
                        )));
                    }
                    Some(mc) if mc.trim().is_empty() => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'margin_component' must be non-empty",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // margin_path: required, non-empty.
                match rule.margin_path.as_deref() {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': structure_clearance requires \
                             'margin_path' — the numeric reflect path on \
                             margin_component holding the entity's margin \
                             (e.g. \"0\" for a newtype HullRadius(f32))",
                            rule.name
                        )));
                    }
                    Some(mp) if mp.trim().is_empty() => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'margin_path' must be non-empty \
                             — a blank reflect path resolves the component \
                             root, never a numeric leaf",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // variant_any: optional but never empty, and every
                // entry non-blank. EXISTENCE against the enum's
                // variant list is probe-time (the leaf_where
                // doctrine: a typo must never masquerade as
                // "never matches" for a whole run).
                if let Some(variants) = rule.variant_any.as_deref() {
                    if variants.is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'variant_any' must name at least \
                             one variant — an empty list restricts to nothing \
                             and would silently vacuous the whole rule; \
                             omit the field to enumerate every selected \
                             entity",
                            rule.name
                        )));
                    }
                    if variants.iter().any(|v| v.trim().is_empty()) {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': every 'variant_any' entry must be \
                             a non-empty variant name",
                            rule.name
                        )));
                    }
                }
                // The soak: required, same arithmetic as
                // pairwise_separation (a run that can never elapse
                // its window judges nothing).
                match rule.window_s {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': structure_clearance requires \
                             'window_s' — the soak in driver-leaf units \
                             (default driver: the frame clock, so seconds); \
                             episodes shorter than the soak are discarded \
                             as transient fly-bys",
                            rule.name
                        )));
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second must be a \
                                         finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some((window_s / rate) as f64)
                                }
                            }
                            None => Some(window_s as f64),
                        };
                        if let Some(effective_wall_s) = effective_wall_s {
                            if effective_wall_s > scenario.duration_s as f64 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s} driver units, \
                                     {effective_wall_s:.1}s effective) exceeds the run \
                                     duration ({duration}s) — a soak the run can never \
                                     elapse is unjudgeable; shorten window_s, or adjust \
                                     driver_units_per_second",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Driver triple: pairwise's grammar verbatim — both
                // halves or neither (there is no `resource` to
                // default the host to), rate requires the driver.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': structure_clearance's driver needs \
                         both 'driver_resource' and 'driver_path' — omit both \
                         to soak against the frame clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                if let Some(dp) = rule.driver_path.as_deref() {
                    if dp.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_path' must be non-empty — \
                             a blank reflect path resolves the resource root, \
                             never a numeric leaf",
                            rule.name
                        )));
                    }
                }
                if let Some(dr) = rule.driver_resource.as_deref() {
                    if dr.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_resource' must be non-empty",
                            rule.name
                        )));
                    }
                }
                // Foreign predicate/threshold fields: the reserved-
                // field doctrine. A flat min_distance CANNOT
                // express this rule (the whole point — per-entity
                // margins), so accepting one would be a parsed-
                // but-never-read knob.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_distance.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': structure_clearance does not use \
                         check/value/eventually_s/path/resource/min_distance/bounds \
                         — it judges pair DISTANCE against the SUM of the \
                         entities' per-entity margins and folds consecutive \
                         violating frames into episodes within window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::ForbiddenRegion => {
                // Declarative no-go zone: selector-required ('all'
                // would forbid every Transform in the world —
                // walls, camera, UI — from a region, never what an
                // author means; same O(cost) rationale as
                // pairwise's rejection), region required and
                // validated finite, window_s OPTIONAL (present =
                // the fly-by soak: an incursion must LINGER to
                // count, the episode/window doctrine; absent = the
                // instant-fire form: every closed incursion
                // episode is a finding, the one-frame clip counts),
                // driver fields follow window_s (all-or-none: they
                // measure the soak; with none there is nothing to
                // measure) with the same both-halves-or-neither
                // grammar as pairwise (no `resource` to default
                // the host to), allow_if optional (a single
                // registered component name — the
                // legitimate-presence exemption, flip-test
                // discipline mandatory per the proposal).
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': forbidden_region requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule judges a named component's entities against \
                         the declared region, and 'all' would forbid every \
                         Transform in the world (walls, camera, UI) from it",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                let Some(region) = rule.region.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': forbidden_region requires 'region' — \
                         an author-declared no-go zone, e.g. \
                         {{\"center\": [0.0, 0.5, 0.0], \"half_extents\": [0.4, 1.0, 12.0]}}",
                        rule.name
                    )));
                    continue;
                };
                if region.center.iter().any(|c| !c.is_finite()) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': region center must be finite in \
                         every axis (got {:?})",
                        rule.name, region.center
                    )));
                }
                if region
                    .half_extents
                    .iter()
                    .any(|h| !h.is_finite() || *h <= 0.0)
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': region half_extents must be finite \
                         and > 0 in every axis (got {:?}) — a zero-thickness \
                         wall is a plane, not a volume; use positive extents",
                        rule.name, region.half_extents
                    )));
                }
                if let Some(allow_if) = rule.allow_if.as_deref() {
                    if allow_if.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'allow_if' must be a non-empty \
                             registered component name — an exemption naming \
                             nothing exempts nothing",
                            rule.name
                        )));
                    }
                }
                // The soak: OPTIONAL. Present = the fly-by soak
                // (incursion episodes shorter than the soak are
                // discarded as transient fly-bys), finite and
                // positive, with the same declared-rate fit
                // arithmetic as pairwise (the window is consumed
                // in driver units; default driver: the frame clock
                // in seconds). ABSENT = the instant-fire form:
                // every closed incursion episode is a finding,
                // with no minimum dwell — the one-frame clip counts
                // exactly as much as a full soak. The driver fields
                // measure a soak, so they require window_s
                // (all-or-none below).
                match rule.window_s {
                    None => {
                        if rule.driver_resource.is_some()
                            || rule.driver_path.is_some()
                            || rule.driver_units_per_second.is_some()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': forbidden_region driver fields \
                                 need 'window_s' — they measure the soak, and \
                                 without a window there is nothing to measure; \
                                 omit them for the instant-fire form",
                                rule.name
                            )));
                        }
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second must be a \
                                         finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some((window_s / rate) as f64)
                                }
                            }
                            None => Some(window_s as f64),
                        };
                        if let Some(effective_wall_s) = effective_wall_s {
                            if effective_wall_s > scenario.duration_s as f64 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s} driver units, \
                                     {effective_wall_s:.1}s effective) exceeds the run \
                                     duration ({duration}s) — a soak the run can never \
                                     elapse is unjudgeable; shorten window_s, or adjust \
                                     driver_units_per_second",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Driver fields: pairwise's both-halves-or-neither
                // doctrine verbatim — no `resource` to default the
                // host to; omit both to soak against the frame
                // clock in seconds.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': forbidden_region's driver needs \
                         both 'driver_resource' and 'driver_path' — unlike \
                         stagnant_resource there is no 'resource' to default \
                         the host to; omit both to soak against the frame \
                         clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                if let Some(dp) = rule.driver_path.as_deref() {
                    if dp.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_path' must be non-empty — \
                             a blank reflect path resolves the resource root, \
                             never a numeric leaf",
                            rule.name
                        )));
                    }
                }
                if let Some(dr) = rule.driver_resource.as_deref() {
                    if dr.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_resource' must be non-empty",
                            rule.name
                        )));
                    }
                }
                // Foreign fields (eventually_s excluded: the
                // generic eventually-mode check above already
                // rejects it — one defect, one error). allow_if and
                // region belong HERE only; other rules reject them
                // via deny_unknown_fields... no — they are fields
                // on Invariant, so each foreign arm must reject
                // them explicitly (the accepted-and-ignored
                // reserved-field hole).
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                    || rule.min_distance.is_some()
                    || rule.tolerance.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': forbidden_region does not use \
                         check/value/eventually_s/path/resource/bounds/min_distance/\
                         tolerance/grace_frames/exclude_components — it judges \
                         entity POSITIONS against the declared region and folds \
                         consecutive incursion frames into episodes within \
                         window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::EntityContainment => {
                // Agreement/relative-frame family, rung 1: the
                // entity-anchored box. Judged entities must stay
                // inside (or, inverted, outside) a box CENTERED on
                // an anchor entity's LIVE translation — the moving
                // anchor is what forbidden_region cannot express
                // (its box is world-fixed). The two anchor
                // use-cases are opposite obligations, so
                // `must_stay` is REQUIRED and explicit: a default
                // would silently pick a side.
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': entity_containment requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule judges a named component's entities against \
                         the anchored box; 'all' would judge every Transform in \
                         the world (walls, camera, UI) against it",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                let anchor_name_names: Vec<String> = match rule.anchor_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': entity_containment requires \
                         'anchor_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the box is centered on the anchor's live translation; \
                         a world-fixed box is forbidden_region's job",
                            rule.name
                        )));
                        continue;
                    }
                };
                for anchor_name in &anchor_name_names {
                    if anchor_name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': anchor_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                let Some(half) = rule.anchor_half_extents else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_containment requires \
                         'anchor_half_extents' — the per-axis half-size of the \
                         anchored box, e.g. [1.1, 1.1, 1.1]",
                        rule.name
                    )));
                    continue;
                };
                if half.iter().any(|h| !h.is_finite() || *h <= 0.0) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': anchor_half_extents must be finite \
                         and > 0 in every axis (got {half:?}) — a zero-thickness \
                         box is a plane, not a volume",
                        rule.name
                    )));
                }
                let Some(_side) = rule.must_stay else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_containment requires \
                         'must_stay: \"inside\" | \"outside\"' — the polarity is \
                         the author's core declaration (inside = the follower \
                         relation: camera follow, riders; outside = the exclusion \
                         relation: personal space, solid overlap) and has no \
                         safe default",
                        rule.name
                    )));
                    continue;
                };
                // The soak grammar is forbidden_region's verbatim:
                // window_s OPTIONAL (absent = the instant-fire form
                // — every excursion episode is a finding, no
                // minimum dwell), driver fields require window_s
                // all-or-none and measure the soak in the declared
                // driver's own units.
                match rule.window_s {
                    None => {
                        if rule.driver_resource.is_some()
                            || rule.driver_path.is_some()
                            || rule.driver_units_per_second.is_some()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': entity_containment driver fields \
                                 need 'window_s' — they measure the soak, and \
                                 without a window there is nothing to measure; \
                                 omit them for the instant-fire form",
                                rule.name
                            )));
                        }
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second must be a \
                                         finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some((window_s / rate) as f64)
                                }
                            }
                            None => Some(window_s as f64),
                        };
                        if let Some(effective_wall_s) = effective_wall_s {
                            if effective_wall_s > scenario.duration_s as f64 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s} driver units, \
                                     {effective_wall_s:.1}s effective) exceeds the run \
                                     duration ({duration}s) — a soak the run can never \
                                     elapse is unjudgeable; shorten window_s, or adjust \
                                     driver_units_per_second",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Driver fields: both-halves-or-neither, the
                // pairwise/forbidden_region doctrine verbatim.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_containment's driver needs \
                         both 'driver_resource' and 'driver_path' — omit both \
                         to soak against the frame clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                // Foreign fields: the reserved surface of other
                // rules must not ride along silently.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_distance.is_some()
                    || rule.tolerance.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_containment does not use \
                         check/value/path/resource/min_distance/tolerance/\
                         grace_frames/exclude_components — it judges entity \
                         POSITIONS against the anchored box and folds \
                         excursion frames into episodes within window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::Tracks => {
                // Agreement/relative-frame family, rung 2 — the
                // differential relation. A follower entity's
                // numeric leaf must agree with a leader entity's
                // numeric leaf within `tolerance`, judged per
                // frame; disagreement frames fold into episodes
                // soaked by window_s (the legal-lag budget). The
                // self-pair form (follower and leader the same
                // entity, leaves differing) is first-class: it
                // is the pile discriminator's native shape
                // (composed axis tracks local axis).
                let leader_name_names: Vec<String> = match rule.leader_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': tracks requires \
                         'leader_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the reference entities whose leaf the followers must \
                         agree with; 'all' is not offered (an unbounded leader \
                         set is a cost hole and a vacuity trap: closest-leader \
                         pooling would have to judge every follower against \
                         every Transform in the world)",
                            rule.name
                        )));
                        continue;
                    }
                };
                for leader_name in &leader_name_names {
                    if leader_name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': leader_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                if rule.follower_selector.is_none() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': tracks requires 'follower_selector' — \
                         the JUDGED entities ({})",
                        rule.name,
                        if rule.leader_selector.is_some() {
                            "'all' is allowed here: 'everything must track the \
                             leader' is a legitimate wide demand"
                        } else {
                            ""
                        }
                    )));
                    continue;
                }
                for (label, path) in [
                    ("leader_path", rule.leader_path.as_deref()),
                    ("follower_path", rule.follower_path.as_deref()),
                ] {
                    match path {
                        Some(p) if p.trim().is_empty() => {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': '{label}' must be non-empty — a \
                                 blank path resolves the entity root, never a \
                                 numeric leaf",
                                rule.name
                            )));
                        }
                        None => {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': tracks requires '{label}' — the \
                                 numeric reflect path to the {} leaf (resolved \
                                 per entity: selector component first, Transform \
                                 fallback), e.g. \"translation.x\"",
                                rule.name,
                                if label == "leader_path" {
                                    "leader"
                                } else {
                                    "follower"
                                }
                            )));
                        }
                        _ => {}
                    }
                }
                let Some(tol) = rule.tolerance else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': tracks requires 'tolerance' — the \
                         agreement band; required because any default would \
                         silently author a band the game never chose (the \
                         must_stay doctrine)",
                        rule.name
                    )));
                    continue;
                };
                if !tol.is_finite() || tol < 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': tolerance must be a finite number \
                         >= 0 (got {tol}) — the agreement band cannot be \
                         negative and NaN never agrees with anything",
                        rule.name
                    )));
                }
                // window_s is OPTIONAL (absent = instant-fire: every
                // closed disagreement episode is a finding). The
                // driver triple rides the forbidden_window grammar
                // verbatim: both halves or neither, driver fields
                // require window_s, soaks measured in driver units.
                match rule.window_s {
                    None => {
                        if rule.driver_resource.is_some()
                            || rule.driver_path.is_some()
                            || rule.driver_units_per_second.is_some()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': tracks driver fields need \
                                 'window_s' — they measure the soak (the \
                                 legal-lag budget), and without a window there \
                                 is nothing to measure; omit them for the \
                                 instant-fire form",
                                rule.name
                            )));
                        }
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        let has_dr = rule.driver_resource.is_some();
                        let has_dp = rule.driver_path.is_some();
                        if has_dr != has_dp {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': 'driver_resource' and \
                                 'driver_path' are both halves of one driver \
                                 declaration — declare both or neither (the \
                                 default driver is the frame clock, seconds)",
                                rule.name
                            )));
                        }
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second \
                                         must be a finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some(window_s / rate)
                                }
                            }
                            None => Some(window_s),
                        };
                        if let Some(wall) = effective_wall_s {
                            if wall > scenario.duration_s {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': window_s {window_s} (driver \
                                     units) exceeds the run's duration_s {} — \
                                     an episode that could never soak would \
                                     never fire",
                                    rule.name, scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Foreign fields: the reserved surface of other
                // rules must not ride along silently.
                if rule.resource.is_some()
                    || rule.path.is_some()
                    || rule.check.is_some()
                    || rule.value.is_some()
                    || rule.target_selector.is_some()
                    || rule.anchor_selector.is_some()
                    || rule.anchor_half_extents.is_some()
                    || rule.must_stay.is_some()
                    || rule.arm_above.is_some()
                    || rule.drop_amount.is_some()
                    || rule.signal_path.is_some()
                    || rule.restore_to.is_some()
                    || rule.min_distance.is_some()
                    || rule.radius.is_some()
                    || rule.cap.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': tracks does not use the \
                         resource/predicate/bounds/anchor/L4 vocabulary \
                         (resource, path, check, value, target_selector, \
                         anchor_selector, anchor_half_extents, must_stay, \
                         arm_above, drop, signal_path, restore_to, \
                         min_distance, radius, cap, grace_frames, \
                         exclude_components) — its authoring surface is \
                         leader_selector, follower_selector, leader_path, \
                         follower_path, tolerance, window_s and the driver \
                         triple",
                        rule.name
                    )));
                }
            }
            InvariantRule::GrowingSince
            | InvariantRule::Response
            | InvariantRule::Stays
            | InvariantRule::DeclaredReset => {
                // L4 temporal family (judgement layer): four
                // resource-leaf operators on the
                // stagnant_resource recorder machinery. Common
                // base: a named reflected resource (`resource`),
                // a watched numeric leaf (`path`), and the
                // verbatim driver grammar — driver defaults to
                // the frame clock in seconds, both halves or
                // neither, driver fields require window_s,
                // windows soak in driver units.
                if let Some(_selector) = rule.target_selector.as_ref() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} does not use target_selector — name \
                         the resource via the 'resource' field instead (the L4 \
                         temporal operators are resource-leaf rules: game-wide \
                         singletons, never per-entity state)",
                        rule.name, rule.rule
                    )));
                    continue;
                }
                let Some(resource) = rule.resource.as_deref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} requires 'resource' — the registered \
                         resource type name (full path, or an unambiguous short \
                         path)",
                        rule.name, rule.rule
                    )));
                    continue;
                };
                if resource.trim().is_empty() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': 'resource' must be non-empty",
                        rule.name
                    )));
                }
                let Some(path) = rule.path.as_deref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} requires 'path' — the reflect path to \
                         the numeric watched leaf on the resource (e.g. \
                         \"queue.stuck\")",
                        rule.name, rule.rule
                    )));
                    continue;
                };
                if path.trim().is_empty() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': 'path' must be non-empty — a blank \
                         reflect path resolves the resource root, never a \
                         numeric leaf",
                        rule.name
                    )));
                }
                if rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                    || rule.variant_any.is_some()
                    || rule.margin_component.is_some()
                    || rule.margin_path.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} does not use bounds fields — those \
                         belong to nodes_in_bounds",
                        rule.name, rule.rule
                    )));
                }
                if rule.min_distance.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                    || rule.region.is_some()
                    || rule.allow_if.is_some()
                    || rule.eventually_s.is_some()
                    || rule.watch_path.is_some()
                    || rule.leaf_where.is_some()
                    || rule.radius.is_some()
                    || rule.cap.is_some()
                    || rule.order_selector.is_some()
                    || rule.min_distance_from.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} does not use \
                         min_distance/grace_frames/exclude_components/region/\
                         allow_if/eventually_s/watch_path/leaf_where/radius/cap/\
                         order_selector/min_distance_from — the L4 temporal \
                         operators are resource-leaf episode rules; the author's \
                         knobs are the operator fields plus the window/driver \
                         grammar",
                        rule.name, rule.rule
                    )));
                }
                // window_s: REQUIRED for all four. growing_since
                // needs the soak to discard fly-by bobbles;
                // response/stays/declared_reset need the
                // obligation deadline. A windowless temporal
                // obligation is unbounded forever or (for
                // growing_since) unjudgeable against transient
                // noise.
                let Some(window_s) = rule.window_s else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {} requires 'window_s' — the temporal \
                         obligation's horizon in driver-leaf units (default \
                         driver: the frame clock, so seconds); a windowless \
                         temporal rule is unbounded and unjudgeable",
                        rule.name, rule.rule
                    )));
                    continue;
                };
                if !window_s.is_finite() || window_s <= 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': window_s must be a finite number > 0 \
                         (got {window_s})",
                        rule.name
                    )));
                    continue;
                }
                // Declared-rate fit check: the
                // stagnant_resource arithmetic verbatim — a
                // soak the run can never elapse is unjudgeable.
                let effective_wall_s = match rule.driver_units_per_second {
                    Some(rate) => {
                        if !rate.is_finite() || rate <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': driver_units_per_second must be a \
                                 finite number > 0 (got {rate})",
                                rule.name
                            )));
                            None
                        } else {
                            Some((window_s / rate) as f64)
                        }
                    }
                    None => Some(window_s as f64),
                };
                if let Some(effective_wall_s) = effective_wall_s {
                    if effective_wall_s > scenario.duration_s as f64 {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': window ({window_s} driver units, \
                             {effective_wall_s:.1}s effective) exceeds the run \
                             duration ({duration}s) — a window the run can never \
                             elapse is unjudgeable; shorten window_s, or adjust \
                             driver_units_per_second",
                            rule.name,
                            duration = scenario.duration_s
                        )));
                    }
                }
                // Driver fields: both-halves-or-neither, the
                // stagnant_resource doctrine verbatim. NOTE:
                // unlike stagnant_resource, `driver_path` is
                // OPTIONAL here — the frame clock in seconds is
                // the default driver, exactly the
                // forbidden_region/pairwise form.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': {}'s driver needs both \
                         'driver_resource' and 'driver_path' — omit both to \
                         soak against the frame clock in seconds",
                        rule.name, rule.rule
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                for field in [rule.driver_resource.as_deref(), rule.driver_path.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if field.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': '{}' must be non-empty",
                            rule.name, field
                        )));
                    }
                }
                // tolerance: optional on growing_since and
                // declared_reset (the jitter guard / restore
                // slack); foreign on response and stays.
                match rule.rule {
                    InvariantRule::GrowingSince | InvariantRule::DeclaredReset => {
                        if let Some(tol) = rule.tolerance {
                            if !tol.is_finite() || tol < 0.0 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': tolerance must be a finite \
                                     number >= 0 (got {tol})",
                                    rule.name
                                )));
                            }
                        }
                    }
                    _ => {
                        if rule.tolerance.is_some() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': {} does not use tolerance — the \
                                 predicate window has no slack; a slightly-out-of-band \
                                 sample is an escape by definition",
                                rule.name, rule.rule
                            )));
                        }
                    }
                }
                // Operator-specific requirements.
                match rule.rule {
                    InvariantRule::GrowingSince => {
                        // growth_since watches a leaf and judges
                        // elevation episodes; check/value are the
                        // threshold-pin vocabulary and do not
                        // ride along.
                        if rule.check.is_some() || rule.value.is_some() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': growing_since does not use \
                                 check/value — the baseline is OBSERVED (the \
                                 pre-growth resting level), never a declared \
                                 threshold; declare a resource_check instead if \
                                 a flat threshold pin is the intent",
                                rule.name
                            )));
                        }
                    }
                    InvariantRule::Response => {
                        if rule.check.is_some() || rule.value.is_some() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': response does not use \
                                 check/value — the obligation is declared by \
                                 'arm_above' and 'drop'",
                                rule.name
                            )));
                        }
                        match rule.arm_above {
                            Some(a) if !a.is_finite() => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': arm_above must be a finite \
                                     number (got {a})",
                                    rule.name
                                )));
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': response requires \
                                     'arm_above' — the arming threshold: demand \
                                     is registered when the watched leaf rises \
                                     above it",
                                    rule.name
                                )));
                            }
                            _ => {}
                        }
                        match rule.drop_amount {
                            Some(d) if !d.is_finite() || d <= 0.0 => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': drop must be a finite \
                                     number > 0 (got {d}) — the service \
                                     obligation's magnitude, in leaf units",
                                    rule.name
                                )));
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': response requires 'drop' — \
                                     the amount the watched leaf must fall \
                                     within window_s of arming, in leaf units",
                                    rule.name
                                )));
                            }
                            _ => {}
                        }
                    }
                    InvariantRule::Stays => {
                        match rule.check {
                            Some(crate::enums::CheckOp::Lt)
                            | Some(crate::enums::CheckOp::Le)
                            | Some(crate::enums::CheckOp::Gt)
                            | Some(crate::enums::CheckOp::Ge) => {}
                            Some(other) => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': stays requires 'check' to \
                                     be one of lt/le/gt/ge — {other} has no \
                                     band semantics (a bound, not an equality)",
                                    rule.name
                                )));
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': stays requires 'check' \
                                     (one of lt/le/gt/ge) — with 'value' it \
                                     declares the band the leaf must stay in \
                                     once established",
                                    rule.name
                                )));
                            }
                        }
                        match rule.value.as_ref() {
                            Some(serde_json::Value::Number(n)) => {
                                if n.as_f64().is_none() {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': 'value' must be a finite \
                                         number",
                                        rule.name
                                    )));
                                }
                            }
                            _ => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': stays requires a numeric \
                                     'value' to bound the stays-predicate",
                                    rule.name
                                )));
                            }
                        }
                    }
                    InvariantRule::DeclaredReset => {
                        if rule.check.is_some() || rule.value.is_some() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': declared_reset does not use \
                                 check/value — the restore target is declared \
                                 by 'restore_to' (optionally relaxed by \
                                 'tolerance')",
                                rule.name
                            )));
                        }
                        match rule.signal_path.as_deref() {
                            Some(sp) if sp.trim().is_empty() => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': 'signal_path' must be \
                                     non-empty — a blank reflect path resolves \
                                     the resource root, never a numeric leaf",
                                    rule.name
                                )));
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': declared_reset requires \
                                     'signal_path' — a numeric leaf on the SAME \
                                     resource that the game raises when IT \
                                     declares a reset (typically a monotonic \
                                     restart counter)",
                                    rule.name
                                )));
                            }
                            _ => {}
                        }
                        if rule.signal_path.is_some()
                            && rule.signal_path.as_deref() == rule.path.as_deref()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': 'signal_path' must differ from \
                                 'path' — a leaf cannot be both the reset signal \
                                 and the watched restoration target",
                                rule.name
                            )));
                        }
                        match rule.restore_to {
                            Some(r) if !r.is_finite() => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': restore_to must be a finite \
                                     number (got {r})",
                                    rule.name
                                )));
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': declared_reset requires \
                                     'restore_to' — the declared initial value \
                                     the watched leaf must return to within \
                                     'tolerance' after each signal increment",
                                    rule.name
                                )));
                            }
                            _ => {}
                        }
                    }
                    _ => unreachable!("arm constrained by the match above"),
                }
            }
            InvariantRule::DerivedTransformConsistency => {
                // The compositional identity over Bevy's one
                // canonical derived relationship: for every entity
                // with a Parent, GlobalTransform must equal the
                // parent's GlobalTransform composed with the
                // entity's own Transform, as observed at the SAME
                // settled frame (the driver-loop recorder doctrine
                // — internal consistency of the stored pair, never
                // "did the game call propagate"). Both FP sources
                // the design doc names are addressed by grammar:
                // the `*` default selector means the whole
                // hierarchy is checked unless scoped, and
                // legitimate late-frame GlobalTransform writers
                // (camera smoothing, interpolation ghosts) opt out
                // via `exclude_components` prefixes or the in-game
                // `SkipDerivedConsistency` marker. The shape checks
                // below validate the full authoring surface; the
                // consistency recorder evaluates it per frame.

                // window_s here is the PERSISTENCE soak, not a
                // fly-by discard: consistency defects are state
                // bugs (frozen/stale globals), so a single
                // violating frame is noise and an episode must
                // persist past the soak to count. Required for the
                // same reason as pairwise's: the instant-fire form
                // is an authoring mistake caught once at load.
                match rule.window_s {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': derived_transform_consistency \
                             requires 'window_s' — the persistence soak in \
                             driver-leaf units (default driver: the frame \
                             clock, so seconds); an inconsistency episode \
                             shorter than the soak is transient noise, not a \
                             state defect",
                            rule.name
                        )));
                    }
                    Some(window_s) => {
                        if !window_s.is_finite() || window_s <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': window_s must be a finite \
                                 number > 0 (got {window_s})",
                                rule.name
                            )));
                        }
                        // Declared-rate fit check: same doctrine and
                        // arithmetic as the other driver-leaf rules
                        // — a soak the run can never elapse is
                        // unjudgeable, rejected at load. With no
                        // driver declared the soak is consumed in
                        // frame-clock seconds, so the same fit check
                        // applies at 1 unit/s: the window compares
                        // straight against duration_s (mirrors
                        // liveness.progress's unelapsed-window
                        // rejection). Without it, an over-long window
                        // silently discards every episode as
                        // sub-soak — a run that proves nothing.
                        let effective_wall_s = match rule.driver_units_per_second {
                            Some(rate) => {
                                if !rate.is_finite() || rate <= 0.0 {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': driver_units_per_second must be a \
                                         finite number > 0 (got {rate})",
                                        rule.name
                                    )));
                                    None
                                } else {
                                    Some((window_s / rate) as f64)
                                }
                            }
                            None => Some(window_s as f64),
                        };
                        if let Some(effective_wall_s) = effective_wall_s {
                            if effective_wall_s > scenario.duration_s as f64 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s} driver units, \
                                     {effective_wall_s:.1}s effective) exceeds the run \
                                     duration ({duration}s) — a soak the run can never \
                                     elapse is unjudgeable; shorten window_s, or adjust \
                                     driver_units_per_second",
                                    rule.name,
                                    duration = scenario.duration_s
                                )));
                            }
                        }
                    }
                }
                // Driver fields: pairwise's both-halves-or-neither
                // doctrine — there is no `resource` to default the
                // host to, and the frame-clock default is seconds
                // by definition (no declarable rate without a
                // driver).
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': derived_transform_consistency's driver \
                         needs both 'driver_resource' and 'driver_path' — omit \
                         both to soak against the frame clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                for dp in [rule.driver_path.as_deref()].into_iter().flatten() {
                    if dp.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_path' must be non-empty — \
                             a blank reflect path resolves the resource root, \
                             never a numeric leaf",
                            rule.name
                        )));
                    }
                }
                for dr in [rule.driver_resource.as_deref()].into_iter().flatten() {
                    if dr.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_resource' must be non-empty",
                            rule.name
                        )));
                    }
                }
                // Tolerance: optional, but a nonsense ε (zero or
                // negative) fires on float noise; a non-finite one
                // accepts everything.
                if let Some(tol) = rule.tolerance {
                    if !tol.is_finite() || tol <= 0.0 {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': tolerance must be a finite \
                             number > 0 (got {tol}) — it is the per-element \
                             slack between observed and parent-composed \
                             GlobalTransform; zero fires on f32 composition \
                             noise, non-finite accepts everything",
                            rule.name
                        )));
                    }
                }
                // exclude_components entries must be non-empty
                // strings; blank prefixes match every component.
                for prefix in &rule.exclude_components {
                    if prefix.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': exclude_components entries must \
                             be non-empty — a blank prefix excludes every \
                             component",
                            rule.name
                        )));
                    }
                }
                // A grace window that swallows the whole run leaves
                // no judged frame — the rule would silently prove
                // nothing. Same doctrine as liveness.timeout_s
                // shorter than one frame: reject loudly at load.
                // The frame count matches the driver's tick
                // arithmetic (duration_s * tps, ceiled) so the
                // message's number is the truth.
                if let Some(grace) = rule.grace_frames {
                    let total_frames = (scenario.duration_s * scenario.tps as f32).ceil() as u64;
                    if grace as u64 >= total_frames {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': grace_frames ({grace}) skips every \
                             frame of the run ({total_frames} frames from \
                             duration_s {duration}s at tps {tps}) — the rule \
                             would never be judged; shorten the grace or \
                             lengthen the run",
                            rule.name,
                            duration = scenario.duration_s,
                            tps = scenario.tps
                        )));
                    }
                    // The compound fit: grace and soak consume the
                    // same frame budget from opposite ends. An
                    // episode can only accrue span on JUDGED frames
                    // (post-grace), so a window longer than the
                    // post-grace remainder is unjudgeable even when
                    // it fits the whole run — the grace ate the only
                    // frames that could have accrued the span.
                    else if let Some(window_s) = rule.window_s {
                        if rule.driver_units_per_second.is_none() {
                            let judged_s =
                                scenario.duration_s - (grace as f32 / scenario.tps as f32);
                            if window_s > judged_s {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': soak window ({window_s}s) does not \
                                     fit the judged frames the grace leaves behind \
                                     ({juded}s after grace_frames {grace} of \
                                     {duration}s at tps {tps}) — the episode \
                                     could never accrue span past the soak; \
                                     shorten window_s or grace_frames",
                                    rule.name,
                                    juded = judged_s,
                                    duration = scenario.duration_s,
                                    tps = scenario.tps
                                )));
                            }
                        }
                    }
                }
                // Foreign fields: the reserved-field doctrine.
                // eventually_s is left to the generic check so one
                // defect yields one error.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_distance.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': derived_transform_consistency does \
                         not use check/value/path/resource/min_distance/bounds — \
                         it checks the GlobalTransform == \
                         parent-GlobalTransform ∘ Transform identity with \
                         tolerance and folds violating frames into \
                         episodes within window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::SpawnSafety => {
                // The archetype-entry spatial oracle (proposal §1):
                // entities are judged ONCE, at the frame they ENTER
                // the selected archetype — a newborn or a
                // pre-existing entity first acquiring the target
                // component — against anchors snapshotted at the END
                // of the same judging frame. Generation-tracked
                // (id, generation) diff semantics, NOT Added<T>:
                // id reuse can neither forge nor hide an entry.
                // Component-addition is the judged event by
                // default; `spawn_only: true` filters to brand-new
                // (id, generation) pairs.
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': spawn_safety requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' — \
                         the archetype whose entries are judged",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                let Some(_anchor) = rule.min_distance_from.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': spawn_safety requires 'min_distance_from' — \
                         the anchor selector (with_component or all) every entering \
                         entity must keep min_distance away from",
                        rule.name
                    )));
                    continue;
                };
                match rule.min_distance {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': spawn_safety requires 'min_distance' — \
                             the minimum distance between an entering entity and \
                             every same-frame anchor",
                            rule.name
                        )));
                    }
                    Some(d) => {
                        if !d.is_finite() || d <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': min_distance must be a finite \
                                 number > 0 (got {d})",
                                rule.name
                            )));
                        }
                    }
                }
                // The transition frame is judged, never soaked:
                // temporal knobs of every other rule are foreign
                // here. after_s/before_s are ALREADY rejected
                // universally (not-implemented), so they need no
                // arm; eventually_s is likewise left to the
                // generic eventually-mode check above (one
                // defect, one error); window_s/driver/tolerance/
                // grace/exclude/check/value/path/resource/bounds
                // are this rule's foreign surface.
                if rule.window_s.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': spawn_safety does not use window_s — \
                         entries are judged once at the transition frame, \
                         never folded into episodes",
                        rule.name
                    )));
                }
                if rule.driver_resource.is_some() || rule.driver_path.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': spawn_safety does not use \
                         driver_resource/driver_path — there is no soak and \
                         therefore no driver budget to consume",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': spawn_safety does not use \
                         driver_units_per_second — there is no soak and \
                         therefore no rate to declare",
                        rule.name
                    )));
                }
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': spawn_safety does not use \
                         check/value/path/resource/bounds — it \
                         judges entry-frame distance against min_distance, \
                         once (tolerance/grace_frames/exclude_components are \
                         rejected separately as DTC-only fields)",
                        rule.name
                    )));
                }
                // Pairwise shares min_distance by design (one
                // threshold field, one meaning: a distance floor);
                // `min_distance_from` is spawn_safety-only —
                // rejected elsewhere via the shared foreign-field
                // loop below.
            }
            InvariantRule::EntityStagnation => {
                // Per-entity rate-form liveness (judgement layer,
                // second vocabulary): the watched leaf on each
                // selected entity must not stay digest-constant
                // while the driver advances. Shape checks only
                // here — leaf_where/variant definite resolution is
                // a PROBE-TIME check (the registry is not
                // available at load), so a typo there surfaces as
                // an oracle_error, never a silent "never true".

                // Stagnation is per-ENTITY: `all` would watch
                // every Transform-carrying entity (walls,
                // cameras) which are legitimately inert — the
                // same argument as pairwise's selector
                // requirement.
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': entity_stagnation requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule watches a named component's entities; 'all' \
                         would stagnation-watch every Transform in the world \
                         (walls, cameras) that are legitimately inert",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                // The watched leaf: required, non-empty.
                match rule.watch_path.as_deref() {
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': entity_stagnation requires \
                             'watch_path' — the scoped reflect path on the \
                             selected component whose leaf digests are \
                             compared across samples (e.g. \"state.Queued.waited\")",
                            rule.name
                        )));
                    }
                    Some(wp) if wp.trim().is_empty() => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'watch_path' must be non-empty — \
                             a blank reflect path resolves the component root",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // leaf_where: narrow grammar `path == VariantName`.
                // Definite resolution (does the path resolve on
                // the component, does the variant exist in the
                // enum) is probe-time; here only the SHAPE is
                // checkable — but a malformed clause is an
                // authoring error caught once at load.
                if let Some(lw) = rule.leaf_where.as_deref() {
                    let mut parts = lw.split("==");
                    let lhs = parts.next();
                    let rhs = parts.next();
                    let extra = parts.next();
                    if lhs.is_none()
                        || rhs.map(str::trim).is_none_or(str::is_empty)
                        || extra.is_some()
                        || lhs.map(str::trim).is_none_or(str::is_empty)
                    {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'leaf_where' must be \
                             '<path> == <VariantName>' (e.g. \"state == Queued\") \
                             — got {:?}",
                            rule.name, lw
                        )));
                    }
                }
                // Driver discriminator: flat string, default
                // global_time. Anything else is a typo the author
                // must hear about at load, not a silent fallback.
                let driver = rule.driver.as_deref().unwrap_or("global_time");
                let rate = match driver {
                    "global_time" => {
                        // The frame-clock driver is seconds by
                        // definition; the driver triple belongs
                        // to the resource form.
                        if rule.driver_resource.is_some()
                            || rule.driver_path.is_some()
                            || rule.driver_units_per_second.is_some()
                        {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': driver \"global_time\" does \
                                 not use driver_resource/driver_path/\
                                 driver_units_per_second — the frame clock \
                                 advances 1 second per second by definition; \
                                 declare 'driver: \"resource\"' to soak against \
                                 a game leaf instead",
                                rule.name
                            )));
                        }
                        1.0
                    }
                    "resource" => {
                        // The driver triple VERBATIM
                        // (stagnant_resource grammar), with one
                        // stagnation-specific addition: the rate
                        // is REQUIRED because the sampling
                        // cadence is scheduled in frames and
                        // converting sampling_s out of driver-leaf
                        // units needs it.
                        let has_dr = rule.driver_resource.is_some();
                        let has_dp = rule.driver_path.is_some();
                        if !has_dr || !has_dp {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': driver \"resource\" needs \
                                 both 'driver_resource' and 'driver_path'",
                                rule.name
                            )));
                        }
                        for field in [rule.driver_resource.as_deref(), rule.driver_path.as_deref()]
                            .into_iter()
                            .flatten()
                        {
                            if field.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': '{}' must be non-empty",
                                    rule.name, field
                                )));
                            }
                        }
                        match rule.driver_units_per_second {
                            Some(r) if r.is_finite() && r > 0.0 => r,
                            Some(r) => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': driver_units_per_second \
                                     must be a finite number > 0 (got {r})",
                                    rule.name
                                )));
                                // Unusable rate: skip the
                                // rate-derived fit checks below
                                // rather than divide by it.
                                continue;
                            }
                            None => {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': driver \"resource\" \
                                     requires 'driver_units_per_second' — the \
                                     sampling cadence is scheduled in frames, \
                                     which needs the driver's advance rate to \
                                     convert sampling_s out of driver-leaf \
                                     units (the global_time default needs no \
                                     rate: the frame clock is seconds)",
                                    rule.name
                                )));
                                continue;
                            }
                        }
                    }
                    other => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver' must be \"global_time\" \
                             (the default — the run's frame clock) or \
                             \"resource\" (soak against a game leaf via \
                             driver_resource + driver_path); got {:?}",
                            rule.name, other
                        )));
                        continue;
                    }
                };
                // window_s: required (the soak), finite > 0.
                let Some(window_s) = rule.window_s else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_stagnation requires 'window_s' \
                         — the soak in driver-leaf units (default driver: \
                         the frame clock, so seconds); a stagnant stretch \
                         shorter than the soak is a sub-window lull, not a \
                         livelock",
                        rule.name
                    )));
                    continue;
                };
                if !window_s.is_finite() || window_s <= 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': window_s must be a finite number > 0 \
                         (got {window_s})",
                        rule.name
                    )));
                    continue;
                }
                // sampling_s: optional, default 1.0 driver-leaf
                // unit; finite > 0. The floor — window_s >= 2 x
                // sampling_s — is the rule's honesty floor: an
                // episode needs at least two consecutive
                // equal-digest samples to accrue ANY span, so a
                // window narrower than two samples can never fire
                // and would silently prove nothing.
                let sampling_s = rule.sampling_s.unwrap_or(1.0);
                if !sampling_s.is_finite() || sampling_s <= 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': sampling_s must be a finite number \
                         > 0 (got {sampling_s}) — it is the sampling cadence \
                         in driver-leaf units (default 1.0)",
                        rule.name
                    )));
                    continue;
                }
                if window_s < 2.0 * sampling_s {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': window_s ({window_s}) must be at \
                         least twice sampling_s ({sampling_s}) — a stagnation \
                         interval is two consecutive equal-digest samples, so \
                         a window narrower than two samples can never accrue \
                         span and the rule would silently prove nothing; \
                         widen window_s or coarsen sampling_s",
                        rule.name
                    )));
                }
                // Fit checks, in the run's own arithmetic: the
                // cadence is scheduled in frames
                // (sampling_wall_s >= one frame, else every frame
                // is a sample and the cadence collapses), and the
                // soak must fit the run's duration. Same doctrine
                // as liveness.progress's sample/window rejection.
                let frame_s = 1.0 / scenario.tps as f32;
                let sampling_wall_s = sampling_s / rate;
                if sampling_wall_s < frame_s {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': sampling cadence ({sampling_s} driver \
                         units, {:.4}s at {rate} units/s) is shorter than one \
                         frame at tps {} ({frame_s:.6}s) — sub-frame sampling \
                         collapses to repeated identical samples; raise \
                         sampling_s to at least one frame",
                        rule.name, sampling_wall_s, scenario.tps
                    )));
                }
                let window_wall_s = window_s / rate;
                if window_wall_s > scenario.duration_s {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': soak window ({window_s} driver units, \
                         {window_wall_s:.1}s effective) exceeds the run \
                         duration ({duration}s) — a soak the run can never \
                         elapse is unjudgeable; shorten window_s, or adjust \
                         driver_units_per_second",
                        rule.name,
                        duration = scenario.duration_s
                    )));
                }
                // Foreign fields: the reserved-field doctrine.
                // eventually_s is left to the generic check so one
                // defect yields one error. tolerance/grace_frames/
                // exclude_components are caught by the
                // derived_transform_consistency-only block above;
                // the stagnation-only fields are caught by the
                // entity_stagnation-only block above.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_distance.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': entity_stagnation does not use \
                         check/value/path/resource/min_distance/bounds — it \
                         digest-compares the leaf at watch_path across \
                         samples and folds the still-stuck set into \
                         episodes within window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::OccupancyCap => {
                // Local-density rule (judgement layer, spatial
                // family): more than `cap` selected entities
                // within `radius` of a selected entity's
                // position, folded into a union-timeline episode
                // and judged against the window_s soak. The
                // enumeration is ENTITY-WITNESSED (settlement):
                // the ring of entities spaced just past radius
                // around an empty center is a documented
                // NON-FIRING case — approximate counting is the
                // warn-phase doctrine, revisitable at promotion.
                //
                // WARN-ONLY by construction: the rule sits in
                // Rule::is_informational(), so its findings
                // (including this arm's recorder output) never
                // gate run status.
                //
                // Selector: required with_component, `all`
                // rejected (the same argument as pairwise — an
                // unbounded entity set makes a density claim
                // meaningless).
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': occupancy_cap requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule counts a named component's entities; 'all' \
                         would density-judge every Transform in the world \
                         (walls, cameras) that legitimately cluster",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                // radius: required, finite > 0 (min_distance's
                // arithmetic and phrasing — the neighborhood size
                // below which crowd counting degenerates).
                match rule.radius {
                    Some(r) if !r.is_finite() || r <= 0.0 => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': radius must be a finite \
                             number > 0 (got {r}) — the neighborhood size \
                             a crowd judgment counts within",
                            rule.name
                        )));
                    }
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': occupancy_cap requires 'radius' \
                             — the neighborhood size within which the \
                             selected entities are counted against cap",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // cap: required integer >= 1. The parse-time
                // INTEGER is the point (serde rejects 3.5/3.0
                // for Option<u32> free — never a float floor);
                // a zero cap is nonsense under self-inclusive
                // counting (the count is always >= 1, so cap 0
                // fires whenever any entity is selected).
                match rule.cap {
                    Some(0) => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': cap must be >= 1 (got 0) — \
                             the count is self-inclusive (a selected entity \
                             is within its own radius), so a zero cap fires \
                             on every populated frame; if the intent is \
                             \"no entities at all\", that is a different rule",
                            rule.name
                        )));
                    }
                    None => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': occupancy_cap requires 'cap' \
                             — the maximum number of selected entities \
                             allowed within radius (self-inclusive) before \
                             the crowd becomes a finding",
                            rule.name
                        )));
                    }
                    _ => {}
                }
                // window_s: REQUIRED (the soak), finite > 0,
                // with the pairwise fit check verbatim — the
                // window is consumed in driver units (default:
                // frame-clock seconds), so an unelidable soak is
                // rejected at load rather than silently proving
                // nothing.
                let Some(window_s) = rule.window_s else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': occupancy_cap requires 'window_s' \
                         — the soak in driver-leaf units (default driver: \
                         the frame clock, so seconds); crowd episodes shorter \
                         than the soak are discarded as transient gatherings",
                        rule.name
                    )));
                    continue;
                };
                if !window_s.is_finite() || window_s <= 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': window_s must be a finite number > 0 \
                         (got {window_s})",
                        rule.name
                    )));
                    continue;
                }
                {
                    let effective_wall_s = match rule.driver_units_per_second {
                        Some(rate) => {
                            if !rate.is_finite() || rate <= 0.0 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': driver_units_per_second must be a \
                                     finite number > 0 (got {rate})",
                                    rule.name
                                )));
                                None
                            } else {
                                Some((window_s / rate) as f64)
                            }
                        }
                        None => Some(window_s as f64),
                    };
                    if let Some(effective_wall_s) = effective_wall_s {
                        if effective_wall_s > scenario.duration_s as f64 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': soak window ({window_s} driver units, \
                                 {effective_wall_s:.1}s effective) exceeds the run \
                                 duration ({duration}s) — a soak the run can never \
                                 elapse is unjudgeable; shorten window_s, or adjust \
                                 driver_units_per_second",
                                rule.name,
                                duration = scenario.duration_s
                            )));
                        }
                    }
                }
                // Driver fields: pairwise's grammar exactly —
                // both halves or neither (occupancy has no
                // `resource` to default the host to), and a
                // declared rate without a declared driver is a
                // contradiction (the implicit driver is the frame
                // clock at 1 unit/s by definition).
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': occupancy_cap's driver needs \
                         both 'driver_resource' and 'driver_path' — like \
                         pairwise_separation there is no 'resource' to \
                         default the host to; omit both to soak against the \
                         frame clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                if let Some(dp) = rule.driver_path.as_deref() {
                    if dp.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_path' must be non-empty — \
                             a blank reflect path resolves the resource root, \
                             never a numeric leaf",
                            rule.name
                        )));
                    }
                }
                if let Some(dr) = rule.driver_resource.as_deref() {
                    if dr.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'driver_resource' must be non-empty",
                            rule.name
                        )));
                    }
                }
                // Foreign fields: the reserved-field doctrine.
                // eventually_s is left to the generic check so
                // one defect yields one error; tolerance/
                // grace_frames/exclude_components belong to the
                // DTC-only block; watch_path/leaf_where/driver/
                // sampling_s to the stagnation-only block;
                // region/allow_if to the forbidden-only check;
                // min_distance_from/spawn_only to the
                // spawn-safety-only loop.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_distance.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': occupancy_cap does not use \
                         check/value/path/resource/min_distance/bounds — it \
                         counts selected entities within radius against cap \
                         and folds crowd frames into episodes within window_s",
                        rule.name
                    )));
                }
            }
            InvariantRule::EventuallyEnters => {
                // At-least-once region membership (judgement
                // layer, spatial family): the pass-side
                // counterpart of forbidden_region — the SAME
                // RegionBox machinery judged for ENTRY instead
                // of absence. Selector: required with_component;
                // 'all' is rejected with the fly-over argument
                // (any static entity sitting inside the region
                // — walls, scenery, the region's own props —
                // would satisfy the obligation trivially and
                // the traversal reads proven when it never
                // happened; the false-confidence class this
                // rule exists to kill). Region: required and
                // validated finite, same arithmetic as
                // forbidden_region. Window: after_s/before_s
                // (frame-clock seconds — the existing field
                // vocabulary), DEFAULT 0..duration, effective
                // window printed in every finding. order_selector:
                // optional with_component converting the
                // no-order form (≥1 selected entity entering
                // suffices) into per-entity obligations.
                // warn_only: optional downgrade to the advisory
                // name. Everything else is foreign — including
                // window_s (an at-least-once obligation has no
                // dwell to soak: the grazing one-frame clip
                // counts EXACTLY as much as a committed stay;
                // that is the rule's point) and the driver
                // triple (the window is frame-clock seconds by
                // construction, not driver-leaf units).
                let name_names: Vec<String> = match rule.target_selector.as_ref() {
                    Some(crate::enums::TargetSelector::WithComponent { name }) => {
                        vec![name.clone()]
                    }
                    Some(crate::enums::TargetSelector::WithComponentAny { names }) => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': with_component_any list must name \
                                 at least one component",
                                rule.name
                            )));
                        }
                        names.clone()
                    }
                    _ => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': eventually_enters requires \
                         'target_selector: {{\"with_component\": {{\"name\": ...}}}}' \
                         — the rule proves a named component's entities enter \
                         the declared region, and 'all' would let any static \
                         entity already inside (walls, scenery) satisfy the \
                         obligation trivially — a fly-over reading green",
                            rule.name
                        )));
                        continue;
                    }
                };
                for name in &name_names {
                    if name.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': target_selector names must be non-empty",
                            rule.name
                        )));
                    }
                }
                let Some(region) = rule.region.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': eventually_enters requires 'region' — \
                         an author-declared destination box, e.g. \
                         {{\"center\": [0.0, 0.5, 0.0], \"half_extents\": [0.4, 1.0, 12.0]}}",
                        rule.name
                    )));
                    continue;
                };
                if region.center.iter().any(|c| !c.is_finite()) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': region center must be finite in \
                         every axis (got {:?})",
                        rule.name, region.center
                    )));
                }
                if region
                    .half_extents
                    .iter()
                    .any(|h| !h.is_finite() || *h <= 0.0)
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': region half_extents must be finite \
                         and > 0 in every axis (got {:?}) — a zero-thickness \
                         destination is a plane, not a volume; use positive \
                         extents",
                        rule.name, region.half_extents
                    )));
                }
                // order_selector: optional; with_component only.
                // 'all' is rejected twice over — an 'all' order
                // selector would obligate every Transform in the
                // world to enter the region (static scenery
                // included: a guaranteed miss dressed as an
                // obligation), and it reintroduces exactly the
                // trivial-satisfaction hole the target_selector
                // rejection closed.
                if let Some(order) = rule.order_selector.as_ref() {
                    match order {
                        crate::enums::TargetSelector::WithComponent { name: order_name } => {
                            if order_name.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': order_selector's \
                                     with_component name must be non-empty",
                                    rule.name
                                )));
                            }
                        }
                        crate::enums::TargetSelector::WithComponentAny { names } => {
                            if names.is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': order_selector's \
                                     with_component_any list must name at \
                                     least one component",
                                    rule.name
                                )));
                            }
                            for order_name in names {
                                if order_name.trim().is_empty() {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': order_selector's \
                                         with_component_any names must be \
                                         non-empty",
                                        rule.name
                                    )));
                                }
                            }
                        }
                        crate::enums::TargetSelector::All => {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': order_selector must be \
                                 '{{\"with_component\": {{\"name\": ...}}}}' \
                                 — 'all' would obligate every Transform in \
                                 the world (walls, camera, scenery) to enter \
                                 the region: a guaranteed miss dressed as an \
                                 obligation",
                                rule.name
                            )));
                        }
                    }
                }
                // Window: after_s/before_s, frame-clock seconds.
                // Defaults: 0 .. duration (the full run —
                // explicit in every finding, so the default is a
                // printed fact, never an assumption). Validation:
                // finite, non-negative, ordered, and FIT inside
                // the run — a window that opens after the run
                // ends can never be satisfied (unjudgeable), and
                // an end declared past duration silently
                // truncates at the run's end, which the author
                // would read as a satisfied window that was not
                // the one they declared.
                for (label, v) in [("after_s", rule.after_s), ("before_s", rule.before_s)] {
                    if let Some(v) = v {
                        if !v.is_finite() || v < 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': {label} must be a finite \
                                 number >= 0 (got {v}) — window bounds are \
                                 frame-clock seconds",
                                rule.name
                            )));
                        }
                    }
                }
                if let (Some(a), Some(b)) = (rule.after_s, rule.before_s) {
                    if a >= b && a.is_finite() && b.is_finite() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': after_s ({a}) must be < before_s \
                             ({b}) — an empty window can never be entered",
                            rule.name
                        )));
                    }
                }
                if rule
                    .after_s
                    .is_some_and(|a| a.is_finite() && a >= scenario.duration_s)
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': after_s ({}) is not before the run \
                         duration ({duration}s) — a window that opens at or \
                         after the run ends can never be entered; shorten \
                         after_s or lengthen the run",
                        rule.name,
                        rule.after_s.unwrap_or_default(),
                        duration = scenario.duration_s
                    )));
                }
                if rule
                    .before_s
                    .is_some_and(|b| b.is_finite() && b > scenario.duration_s)
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': before_s ({}) exceeds the run \
                         duration ({duration}s) — the run ends first, so the \
                         declared window silently truncates; declare the \
                         window you can actually observe",
                        rule.name,
                        rule.before_s.unwrap_or_default(),
                        duration = scenario.duration_s
                    )));
                }
                // Foreign fields: the reserved-field doctrine.
                // window_s is the notable one — it is rejected
                // deliberately (see the arm header: no dwell to
                // soak). allow_if is forbidden_region's
                // exemption concept and is rejected by the
                // generic region/allow_if block; the driver
                // triple measures a soak that does not exist
                // here (the window is frame-clock seconds by
                // construction).
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.window_s.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                    || rule.min_distance.is_some()
                    || rule.tolerance.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': eventually_enters does not use \
                         check/value/path/resource/window_s/bounds/\
                         min_distance/tolerance/grace_frames/\
                         exclude_components — it proves at-least-once entry \
                         into the declared region within the after_s/before_s \
                         window (frame-clock seconds); there is no dwell to \
                         soak, so window_s and the driver fields do not apply",
                        rule.name
                    )));
                }
                if rule.driver_resource.is_some()
                    || rule.driver_path.is_some()
                    || rule.driver_units_per_second.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': eventually_enters does not use \
                         driver_resource/driver_path/\
                         driver_units_per_second — the after_s/before_s \
                         window is frame-clock seconds by construction, not \
                         driver-leaf units; there is no soak to schedule",
                        rule.name
                    )));
                }
            }
            InvariantRule::ActionEffect => {
                // action_effect (judgement layer, the
                // agreement/relative-frame family's rung 3):
                // an injected scripted input opens an
                // obligation window at its injection frame;
                // entities matching `scoped_to` AT THAT FRAME
                // become obligated; within `window_s` each
                // obligated entity's observable must move in
                // the declared direction, optionally net of
                // ambient drift.

                // Required: the action, the scope, the
                // observable, and the window. Each has its
                // own doctrine below.
                let Some(action) = rule.action.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect requires 'action' \
                         — {{\"kind\": \"key\"|\"mouse_button\", \"code\": ..., \
                         \"frame\": ...}} naming the injected input that opens \
                         the obligation window",
                        rule.name
                    )));
                    continue;
                };
                let Some(scoped_to) = rule.scoped_to.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect requires 'scoped_to' — \
                         a with_component selector naming the obligated \
                         population at the action frame",
                        rule.name
                    )));
                    continue;
                };
                let Some(observable) = rule.observable.as_ref() else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect requires 'observable' \
                         — one of the three forms (leaf / vector / region), \
                         each naming what the action must move and in which \
                         direction",
                        rule.name
                    )));
                    continue;
                };
                let Some(window_s) = rule.window_s else {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect requires 'window_s' — \
                         the obligation's horizon in driver-leaf units \
                         (default driver: the frame clock, so seconds); an \
                         open-ended obligation is unjudgeable",
                        rule.name
                    )));
                    continue;
                };

                // Scope: with_component ONLY. `all` is a
                // guaranteed miss dressed as an obligation
                // (every Transform-bearing entity, scenery
                // included, would owe movement).
                match scoped_to {
                    crate::enums::TargetSelector::WithComponent { name } => {
                        if name.trim().is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': scoped_to with_component name \
                                 must be non-empty",
                                rule.name
                            )));
                        }
                    }
                    crate::enums::TargetSelector::WithComponentAny { names } => {
                        if names.is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': scoped_to with_component_any \
                                 list must name at least one component",
                                rule.name
                            )));
                        }
                        for name in names {
                            if name.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': scoped_to with_component_any \
                                     names must be non-empty",
                                    rule.name
                                )));
                            }
                        }
                    }
                    crate::enums::TargetSelector::All => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': action_effect requires the \
                             with_component form for 'scoped_to' — 'all' \
                             obligates every Transform-bearing entity \
                             including static scenery, a guaranteed miss \
                             dressed as an obligation",
                            rule.name
                        )));
                    }
                }

                // The action must name exactly one authored
                // injection: matched against the SAME bot
                // authoring lists the driver consumes. An
                // unmatched triple names an injection this
                // scenario never performs; a shared
                // kind+code+frame is ambiguous (occurrence
                // identity would be authoring order, an
                // unstable contract).
                //
                // Code matching is SPELLING-NORMALIZED on both
                // sides (MED-5): the driver normalizes key
                // names at injection ("space"/"Space"/
                // "Space"-aliases all inject KeyCode::Space),
                // so the action↔authoring match runs through
                // the SAME normalizers — an author who spells
                // the injection "Space" and the action "space"
                // names the same physical input. Un-
                // normalizable garbage falls back to the raw
                // comparison, so an unknown code still
                // rejects honestly (it matches nothing on
                // either side).
                let canon = |code: &str| -> String {
                    match action.kind {
                        ActionKind::Key => normalize_key_name(code)
                            .map(str::to_string)
                            .unwrap_or_else(|| code.to_string()),
                        ActionKind::MouseButton => normalize_mouse_button_name(code)
                            .map(str::to_string)
                            .unwrap_or_else(|| code.to_string()),
                    }
                };
                let action_code = canon(&action.code);
                let authored = match action.kind {
                    ActionKind::Key => scenario
                        .effective_bots()
                        .flat_map(|bot| bot.key_presses.iter())
                        .filter(|kp| kp.frame == action.frame && canon(&kp.key) == action_code)
                        .count(),
                    ActionKind::MouseButton => scenario
                        .effective_bots()
                        .flat_map(|bot| bot.mouse_clicks.iter())
                        .filter(|mc| mc.frame == action.frame && canon(&mc.button) == action_code)
                        .count(),
                };
                match authored {
                    0 => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': the action ({} '{}' at frame {}) \
                             names an injection this scenario never performs — \
                             the action's kind/code/frame must match an authored \
                             key_presses/mouse_clicks entry",
                            rule.name, action.kind, action.code, action.frame
                        )));
                    }
                    1 => {}
                    n => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': the action ({} '{}' at frame {}) \
                             matches {n} authored injections — the window \
                             opening is ambiguous; disambiguate by using \
                             distinct frames",
                            rule.name, action.kind, action.code, action.frame
                        )));
                    }
                }

                // The window must elapse: the
                // stagnant_resource arithmetic verbatim —
                // an obligation the run can never observe
                // the end of is unjudgeable.
                if !window_s.is_finite() || window_s <= 0.0 {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': window_s must be a finite number > 0 \
                         (got {window_s})",
                        rule.name
                    )));
                }
                let effective_wall_s = match rule.driver_units_per_second {
                    Some(rate) => {
                        if !rate.is_finite() || rate <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': driver_units_per_second must \
                                 be a finite number > 0 (got {rate})",
                                rule.name
                            )));
                            None
                        } else {
                            Some((window_s / rate) as f64)
                        }
                    }
                    None => Some(window_s as f64),
                };
                if let Some(effective_wall_s) = effective_wall_s {
                    // Window fit counts from the ACTION FRAME,
                    // not the run start: the obligation window
                    // opens at `action.frame` (wall seconds:
                    // frame / tps — the fixed-step contract),
                    // so what must fit inside `duration_s` is
                    // `action.frame / tps + effective_wall_s`
                    // (the review's MED-1: a whole-run fit
                    // check blessed a window that opens with
                    // most of the run already spent).
                    let action_wall_s = action.frame as f64 / scenario.tps.max(1) as f64;
                    if action_wall_s + effective_wall_s > scenario.duration_s as f64 {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': window ({window_s} driver units, \
                             {effective_wall_s:.3}s effective) opening at the action \
                             frame ({}, {action_wall_s:.3}s in) exceeds the run \
                             duration ({duration}s) — the obligation window can \
                             never elapse before the run ends, so it is \
                             unjudgeable; shorten window_s, move the action \
                             earlier, or adjust driver_units_per_second",
                            rule.name,
                            action.frame,
                            duration = scenario.duration_s
                        )));
                    }
                }
                // Driver fields: both-halves-or-neither, the
                // stagnant_resource doctrine verbatim; the
                // frame clock in seconds is the default driver.
                let has_dr = rule.driver_resource.is_some();
                let has_dp = rule.driver_path.is_some();
                if has_dr != has_dp {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect's driver needs both \
                         'driver_resource' and 'driver_path' — omit both to \
                         soak against the frame clock in seconds",
                        rule.name
                    )));
                }
                if rule.driver_units_per_second.is_some() && !(has_dr && has_dp) {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': driver_units_per_second needs the \
                         driver declared ('driver_resource' + 'driver_path') — \
                         the default frame-clock driver is seconds by \
                         definition and has no declarable rate",
                        rule.name
                    )));
                }
                for field in [rule.driver_resource.as_deref(), rule.driver_path.as_deref()]
                    .into_iter()
                    .flatten()
                {
                    if field.trim().is_empty() {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': '{}' must be non-empty",
                            rule.name, field
                        )));
                    }
                }

                // Observable-form validation.
                match observable {
                    ActionObservable::Leaf { leaf, direction } => {
                        if leaf.trim().is_empty() {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': the leaf observable form \
                                 requires a non-empty 'leaf' reflect path",
                                rule.name
                            )));
                        }
                        // `direction` is enum-typed: an
                        // unknown spelling already died at
                        // parse. Pin the exhaustive match so
                        // a future variant forces revisiting.
                        let _ = direction;
                    }
                    ActionObservable::Vector {
                        vector,
                        min_advancement,
                    } => {
                        let mag_sq = vector.iter().map(|c| c * c).sum::<f32>();
                        if !vector.iter().all(|c| c.is_finite()) || mag_sq <= 0.0 {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': the vector observable must be \
                                 finite and non-zero — a zero vector names no \
                                 direction and judges nothing",
                                rule.name
                            )));
                        }
                        if let Some(min_adv) = min_advancement {
                            if !min_adv.is_finite() || *min_adv < 0.0 {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': 'min_advancement' must be \
                                     a finite number >= 0 (got {min_adv}) — the \
                                     advancement threshold is a magnitude",
                                    rule.name
                                )));
                            }
                        }
                    }
                    ActionObservable::Region { region, .. } => {
                        let center_ok = region.center.iter().all(|c| c.is_finite());
                        let ext_ok = region
                            .half_extents
                            .iter()
                            .all(|c| c.is_finite() && *c > 0.0);
                        if !center_ok || !ext_ok {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': the region observable needs \
                                 a finite center and positive finite \
                                 half_extents — a distance trajectory to a \
                                 malformed region is unjudgeable",
                                rule.name
                            )));
                        }
                    }
                }

                // Ambient grammar: "subtract" REQUIRES a
                // reference population; a reference population
                // without subtraction is a parsed-but-never-read
                // knob.
                match (rule.ambient, rule.ambient_reference.as_ref()) {
                    (None, None) => {}
                    (Some(AmbientMode::Subtract), None) => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': ambient \"subtract\" requires \
                             'ambient_reference' — the mean delta of a \
                             non-acted reference population is the drift \
                             estimate being divided out",
                            rule.name
                        )));
                    }
                    (Some(AmbientMode::Subtract), Some(reference)) => match reference {
                        crate::enums::TargetSelector::WithComponent { name } => {
                            if name.trim().is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': ambient_reference \
                                         with_component name must be non-empty",
                                    rule.name
                                )));
                            }
                        }
                        crate::enums::TargetSelector::WithComponentAny { names } => {
                            if names.is_empty() {
                                errors.push(ScenarioError::Rejected(format!(
                                    "invariant '{}': ambient_reference \
                                         with_component_any list must name \
                                         at least one component",
                                    rule.name
                                )));
                            }
                            for name in names {
                                if name.trim().is_empty() {
                                    errors.push(ScenarioError::Rejected(format!(
                                        "invariant '{}': ambient_reference \
                                             with_component_any names must \
                                             be non-empty",
                                        rule.name
                                    )));
                                }
                            }
                        }
                        crate::enums::TargetSelector::All => {
                            errors.push(ScenarioError::Rejected(format!(
                                "invariant '{}': ambient_reference requires \
                                     the with_component form — 'all' would \
                                     include the obligated entities in their \
                                     own drift estimate",
                                rule.name
                            )));
                        }
                    },
                    (None, Some(_)) => {
                        errors.push(ScenarioError::Rejected(format!(
                            "invariant '{}': 'ambient_reference' is only read \
                             when 'ambient' is \"subtract\" — a reference \
                             population nobody subtracts is a foreign field",
                            rule.name
                        )));
                    }
                }

                // Foreign fields: the reserved-field
                // doctrine. Everything outside the
                // action/scoped_to/observable/window/ambient/
                // driver grammar would be silently parsed
                // otherwise.
                if rule.check.is_some()
                    || rule.value.is_some()
                    || rule.path.is_some()
                    || rule.resource.is_some()
                    || rule.min_x.is_some()
                    || rule.max_x.is_some()
                    || rule.min_y.is_some()
                    || rule.max_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_z.is_some()
                    || rule.min_distance.is_some()
                    || rule.tolerance.is_some()
                    || rule.grace_frames.is_some()
                    || !rule.exclude_components.is_empty()
                    || rule.region.is_some()
                    || rule.eventually_s.is_some()
                    || rule.after_s.is_some()
                    || rule.before_s.is_some()
                    || rule.target_selector.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         check/value/path/resource/bounds/min_distance/\
                         tolerance/grace_frames/exclude_components/region/\
                         eventually_s/after_s/before_s/target_selector — \
                         the action grammar is action/scoped_to/observable/\
                         window_s (+ optional ambient, ambient_reference, \
                         and the shared driver triple)",
                        rule.name
                    )));
                }
                if rule.order_selector.is_some() || rule.warn_only.is_some() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         order_selector/warn_only — the obligation scope is \
                         'scoped_to' (bound at the action frame), and the \
                         surface is deliberately minimal this slice (no \
                         advisory companion)",
                        rule.name
                    )));
                }
                if rule.leader_selector.is_some()
                    || rule.follower_selector.is_some()
                    || rule.leader_path.is_some()
                    || rule.follower_path.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         leader_selector/follower_selector/leader_path/\
                         follower_path — the differential agreement grammar \
                         is tracks' authoring surface; action_effect's \
                         measurable is the 'observable' form",
                        rule.name
                    )));
                }
                if rule.arm_above.is_some()
                    || rule.drop_amount.is_some()
                    || rule.signal_path.is_some()
                    || rule.restore_to.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         arm_above/drop/signal_path/restore_to — the L4 \
                         temporal operator fields are resource-leaf \
                         episode grammar; action_effect's obligation opens at \
                         the action frame",
                        rule.name
                    )));
                }
                if rule.watch_path.is_some()
                    || rule.leaf_where.is_some()
                    || rule.driver.is_some()
                    || rule.sampling_s.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         watch_path/leaf_where/driver/sampling_s — the \
                         entity_stagnation grammar has no action-triggered \
                         obligation form",
                        rule.name
                    )));
                }
                if rule.radius.is_some()
                    || rule.cap.is_some()
                    || rule.anchor_selector.is_some()
                    || rule.anchor_half_extents.is_some()
                    || rule.must_stay.is_some()
                    || rule.allow_if.is_some()
                    || rule.min_distance_from.is_some()
                    || rule.spawn_only.is_some()
                {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': action_effect does not use \
                         radius/cap/anchor_selector/anchor_half_extents/\
                         must_stay/allow_if/min_distance_from/spawn_only — \
                         those belong to the spatial/crowd/containment \
                         families; the action grammar is its own surface",
                        rule.name
                    )));
                }
            }
            InvariantRule::DanglingEntityRef => {
                // dangling_entity_ref (judgement layer, lifecycle
                // family): name-only surface — the registry IS the
                // selection (every registered game component with
                // reflect data is swept), there is no episode to
                // size, no selector to name, no threshold to pin.
                // EVERY reserved field on this arm is rejected:
                // a knob the harness parses but the rule never
                // reads is a lying authoring surface.
                let mut foreign: Vec<&str> = Vec::new();
                if rule.check.is_some() {
                    foreign.push("'check'");
                }
                if rule.value.is_some() {
                    foreign.push("'value'");
                }
                if rule.path.is_some() {
                    foreign.push("'path'");
                }
                if rule.resource.is_some() {
                    foreign.push("'resource'");
                }
                if rule.window_s.is_some() {
                    foreign.push("'window_s'");
                }
                if rule.watch_path.is_some() {
                    foreign.push("'watch_path'");
                }
                if rule.leaf_where.is_some() {
                    foreign.push("'leaf_where'");
                }
                if rule.driver.is_some() {
                    foreign.push("'driver'");
                }
                if rule.sampling_s.is_some() {
                    foreign.push("'sampling_s'");
                }
                if rule.target_selector.is_some() {
                    foreign.push("'target_selector'");
                }
                if rule.region.is_some() {
                    foreign.push("'region'");
                }
                if rule.cross_population_only.is_some() {
                    foreign.push("'cross_population_only'");
                }
                if rule.restore_to.is_some() {
                    foreign.push("'restore_to'");
                }
                if rule.leader_selector.is_some() {
                    foreign.push("'leader_selector'");
                }
                if rule.follower_selector.is_some() {
                    foreign.push("'follower_selector'");
                }
                if rule.leader_path.is_some() {
                    foreign.push("'leader_path'");
                }
                if rule.follower_path.is_some() {
                    foreign.push("'follower_path'");
                }
                if !rule.exclude_components.is_empty() {
                    foreign.push("'exclude_components'");
                }
                if rule.min_x.is_some()
                    || rule.min_y.is_some()
                    || rule.min_z.is_some()
                    || rule.max_x.is_some()
                    || rule.max_y.is_some()
                    || rule.max_z.is_some()
                {
                    foreign.push("'min_x/min_y/min_z/max_x/max_y/max_z'");
                }
                if rule.min_distance.is_some() {
                    foreign.push("'min_distance'");
                }
                if rule.min_distance_from.is_some() {
                    foreign.push("'min_distance_from'");
                }
                if rule.tolerance.is_some() {
                    foreign.push("'tolerance'");
                }
                if rule.grace_frames.is_some() {
                    foreign.push("'grace_frames'");
                }
                if rule.eventually_s.is_some() {
                    foreign.push("'eventually_s'");
                }
                if rule.after_s.is_some() {
                    foreign.push("'after_s'");
                }
                if rule.before_s.is_some() {
                    foreign.push("'before_s'");
                }
                if rule.order_selector.is_some() {
                    foreign.push("'order_selector'");
                }
                if rule.warn_only.is_some() {
                    foreign.push("'warn_only'");
                }
                if rule.radius.is_some() {
                    foreign.push("'radius'");
                }
                if rule.cap.is_some() {
                    foreign.push("'cap'");
                }
                if rule.anchor_selector.is_some() {
                    foreign.push("'anchor_selector'");
                }
                if rule.anchor_half_extents.is_some() {
                    foreign.push("'anchor_half_extents'");
                }
                if rule.must_stay.is_some() {
                    foreign.push("'must_stay'");
                }
                if rule.allow_if.is_some() {
                    foreign.push("'allow_if'");
                }
                if rule.spatial_frame.is_some() {
                    foreign.push("'spatial_frame'");
                }
                if rule.driver_resource.is_some() {
                    foreign.push("'driver_resource'");
                }
                if rule.driver_path.is_some() {
                    foreign.push("'driver_path'");
                }
                if rule.driver_units_per_second.is_some() {
                    foreign.push("'driver_units_per_second'");
                }
                if rule.arm_above.is_some() {
                    foreign.push("'arm_above'");
                }
                if rule.drop_amount.is_some() {
                    foreign.push("'drop'");
                }
                if rule.signal_path.is_some() {
                    foreign.push("'signal_path'");
                }
                if rule.variant_any.is_some() {
                    foreign.push("'variant_any'");
                }
                if rule.margin_component.is_some() {
                    foreign.push("'margin_component'");
                }
                if rule.margin_path.is_some() {
                    foreign.push("'margin_path'");
                }
                if rule.spawn_only.is_some() {
                    foreign.push("'spawn_only'");
                }
                if !foreign.is_empty() {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}': dangling_entity_ref does not use \
                         {} — the rule is name-only: the registry is the \
                         selection (every registered game component with \
                         reflect data is swept), there is no episode to \
                         size, no selector to name, no threshold to pin",
                        rule.name,
                        foreign.join(", "),
                    )));
                }
            }
        }
    }
    for rule in &scenario.invariants {
        let bound_pairs = [
            (rule.min_x, rule.max_x, "x"),
            (rule.min_y, rule.max_y, "y"),
            (rule.min_z, rule.max_z, "z"),
        ];
        for (min, max, axis) in bound_pairs {
            if let (Some(lo), Some(hi)) = (min, max) {
                if lo > hi {
                    errors.push(ScenarioError::Rejected(format!(
                        "invariant '{}' has min_{} ({}) > max_{} ({})",
                        rule.name, axis, lo, axis, hi
                    )));
                }
            }
        }
    }
    errors
}

/// Validate a scenario. Rejects (never silently degrades) on:
/// - bad tps/duration/liveness values
/// - compute-DoS caps
/// - Time\<Virtual\> max_delta clamp violations
/// - path-traversal in scenario names
/// - unimplemented bot types
/// - duplicate invariant names
/// - inconsistent invariant bounds/time windows
///
/// First-error-only form of [`lint_scenario`]: the FIRST error the
/// walker finds, as a `Result`. Both walk the same checks in the same
/// order, so a normal run's rejection reason and a lint run's first
/// finding are always the same error.
pub fn validate_scenario(scenario: &Scenario) -> Result<(), ScenarioError> {
    match lint_scenario(scenario).into_iter().next() {
        Some(err) => Err(err),
        // Post-lint steering compilation: the lints guarantee the
        // compile preconditions (exactly-one-of, no raw/steering
        // mix, sane sensitivities/geometries), so compiling a
        // scratch COPY here proves the compile succeeds at
        // load-time semantics without mutating the caller's
        // scenario (run_scenario compiles its own clone for
        // driving; the battery's lint/validate surfaces use this
        // copy for the same load-time contract).
        None => {
            let mut scratch = scenario.clone();
            // Steering compilation touches the SINGULAR bot's
            // mouse_motion only (rule 7: multi-bot entries carry
            // no mouse inputs, so the precondition holds trivially
            // for them — nothing to compile).
            if let Some(bot) = scratch.bot.as_mut() {
                crate::motion_compile::compile_into_deltas(&mut bot.mouse_motion)
            } else {
                Ok(())
            }
        }
    }
}
