// ---------------------------------------------------------------------------
// Key-name parsing (bevy-free: maps to canonical KeyCode names, not types)
// ---------------------------------------------------------------------------
/// Canonical key names accepted by scenarios. The in-process driver maps
/// these to `bevy_input::keyboard::KeyCode`; the schema layer only knows
/// strings, keeping `bevy_playtest` bevy-free.
pub const KNOWN_KEY_NAMES: &[&str] = &[
    "Space",
    "Enter",
    "Escape",
    "Tab",
    "Backspace",
    "ArrowUp",
    "ArrowDown",
    "ArrowLeft",
    "ArrowRight",
    "ShiftLeft",
    "ControlLeft",
    "AltLeft",
    "KeyA",
    "KeyB",
    "KeyC",
    "KeyD",
    "KeyE",
    "KeyF",
    "KeyG",
    "KeyH",
    "KeyI",
    "KeyJ",
    "KeyK",
    "KeyL",
    "KeyM",
    "KeyN",
    "KeyO",
    "KeyP",
    "KeyQ",
    "KeyR",
    "KeyS",
    "KeyT",
    "KeyU",
    "KeyV",
    "KeyW",
    "KeyX",
    "KeyY",
    "KeyZ",
    "Digit0",
    "Digit1",
    "Digit2",
    "Digit3",
    "Digit4",
    "Digit5",
    "Digit6",
    "Digit7",
    "Digit8",
    "Digit9",
];

/// Normalize a scenario key name to its canonical `KeyCode` spelling
/// (e.g. "w" -> "KeyW", "space" -> "Space"). Returns `None` for unknown
/// names. The driver converts the canonical name to a real KeyCode.
pub fn normalize_key_name(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    let canonical: &'static str = match lower.as_str() {
        "space" => "Space",
        "enter" | "return" => "Enter",
        "escape" | "esc" => "Escape",
        "tab" => "Tab",
        "backspace" => "Backspace",
        "up" | "arrowup" => "ArrowUp",
        "down" | "arrowdown" => "ArrowDown",
        "left" | "arrowleft" => "ArrowLeft",
        "right" | "arrowright" => "ArrowRight",
        "shift" | "shiftleft" => "ShiftLeft",
        "ctrl" | "control" | "controlleft" => "ControlLeft",
        "alt" | "altleft" => "AltLeft",
        s => {
            // Accept "KeyA"-style names as well as bare letters and digits.
            if let Some(rest) = s.strip_prefix("key") {
                if rest.len() == 1 {
                    if let Some(c) = rest.chars().next() {
                        if c.is_ascii_lowercase() {
                            return letter_name(c);
                        }
                    }
                }
            }
            if let Some(rest) = s.strip_prefix("digit") {
                if rest.len() == 1 {
                    if let Some(c) = rest.chars().next() {
                        if c.is_ascii_digit() {
                            return digit_name(c);
                        }
                    }
                }
            }
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            match c {
                'a'..='z' => return letter_name(c),
                '0'..='9' => return digit_name(c),
                _ => return None,
            }
        }
    };
    Some(canonical)
}

fn letter_name(c: char) -> Option<&'static str> {
    let idx = c as usize - 'a' as usize;
    KNOWN_KEY_NAMES
        .iter()
        .copied()
        .find(|n| {
            n.len() == 4
                && n.starts_with("Key")
                && n.as_bytes()[3] as char == c.to_ascii_uppercase()
        })
        .filter(|_| idx < 26)
}

fn digit_name(c: char) -> Option<&'static str> {
    KNOWN_KEY_NAMES
        .iter()
        .copied()
        .find(|n| n.len() == 6 && n.starts_with("Digit") && n.as_bytes()[5] as char == c)
}
