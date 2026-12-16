//! Parameterized scenarios: the `params` axis, presets, and the
//! `bot_overrides` clause (roadmap item #13, bundling #14's genre
//! presets — a vote for #13 voted both on the second steering
//! ballot).
//!
//! # The seam
//!
//! Parameters substitute at the RAW-JSON level, before the strict
//! `Scenario` deserialization ever runs: a scenario file is first
//! parsed as a [`serde_json::Value`] tree, `{{key}}` tokens are
//! substituted against the merged parameter map, and only then is
//! the tree handed to the strict schema. That ordering puts the
//! authoring power exactly where the author already is — any
//! JSON value slot (a number, a bool, a string, an array element)
//! takes a parameter — and keeps every existing rejection (strict
//! `deny_unknown_fields`, load-time validation, lint) seeing the
//! POST-substitution document, so substitution can never widen the
//! accepted-document boundary: whatever a template expands to
//! still rejects exactly as if the author had written the
//! expanded value by hand.
//!
//! # Grammar
//!
//! - `params`: string-keyed map of JSON values, declared on the
//!   scenario document (loader vocabulary — consumed here, never
//!   visible to the strict schema).
//! - `preset`: optional name of a bundled parameter set. Layers,
//!   lowest first: preset params, then document `params`, then the
//!   EXTERNAL override layer ([`ScenarioOverrides`] via
//!   [`ENV_PARAMS`]; the battery parent, the sweep). Merging is
//!   per-key shallow: the highest layer declaring a key wins it
//!   outright.
//! - `{{key}}` as a WHOLE string splices the value's JSON verbatim
//!   (any value type: `"{{count}}"` with `"count": 4` yields the
//!   NUMBER `4`).
//! - `{{key}}` EMBEDDED in a longer string interpolates text:
//!   strings splice bare, numbers/bools/null their JSON literal,
//!   flat arrays of those scalars join with `,` — the
//!   name-ladder authoring case (`"scenario-{{n}}"` with
//!   `"n": 3` → `"scenario-3"`). Nested structures do not embed
//!   and reject loudly (use the whole-string form).
//!
//! # Anti-false-confidence doctrine (the slice's whole point)
//!
//! A parameterized run's report RECORDS the effective merged
//! parameters with per-key layer provenance ([`EffectiveParams`]):
//! the report is reproducible from its own contents, and "what did
//! this run actually run with" never requires the scenario file.
//! Every failure mode of parameterization is a LOUD load-time
//! rejection — none is silently tolerated:
//!
//! - a `{{token}}` naming a missing key,
//! - a DOCUMENT-DECLARED parameter that substituted nowhere (the
//!   authoring typo guard — the mirror image of
//!   `deny_unknown_fields`: a parameter believed to have
//!   configured the run when it configured nothing is exactly the
//!   believed-X-ran failure). PRESET keys are exempt: a preset is
//!   a starter bundle and partial adoption is the designed use,
//!   with the full adopted bundle still recorded in the report,
//! - an unknown preset name,
//! - an embedded nested-object/nested-array token,
//! - `preset`/`params` carrying the wrong JSON type.
//!
//! # Presets (#14)
//!
//! The crate ships built-in genre seeds ([`builtin_presets`]) and
//! a registration surface for games ([`register_preset`]) — called
//! from `PlaytestPlugin::build`, which runs before the takeover
//! loads any scenario. A preset is a parameter BUNDLE only, never
//! rule or bot fields: the expanded document is ordinary scenario
//! JSON and every strict rejection still applies to it.

use crate::scenario::BotOverrides;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

/// The `{{ }}` parameter-token delimiters. Doubled braces keep the
/// parameter syntax distinct from incidental single braces in
/// authored JSON (single braces are everywhere in scenario
/// documents).
pub const TOKEN_PREFIX: &str = "{{";
pub const TOKEN_SUFFIX: &str = "}}";

/// Env var carrying the EXTERNAL parameter layer (takeover runs):
/// a JSON object `{"preset": ..., "params": {...},
/// "bot_overrides": {...}}` layered ABOVE the scenario document's
/// own declarations. Set by the battery parent
/// ([`crate::battery::BatteryConfig`]) and by hand for single-run
/// overrides. A malformed value is a CONFIG ERROR (exit 3),
/// matching the strict env contract: a typo'd setting must never
/// be mistaken for a configured option — and a wrong parameter
/// set believed to have run is the worst repro failure mode there
/// is.
pub const ENV_PARAMS: &str = "BEVY_PLAYTEST_PARAMS";

/// Per-key provenance: which layer contributed the effective value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ParamSource {
    /// The named preset bundle.
    Preset,
    /// The scenario document's `params` map.
    Scenario,
    /// The external layer ([`ENV_PARAMS`] / battery parent).
    External,
}

/// Post-run report block: the anti-false-confidence stamp of a
/// parameterized run. Present ONLY when a parameterization feature
/// was actually involved (a preset named, document params
/// declared, or an external layer supplied) — a plain scenario
/// never carries it, so absence means "not parameterized",
/// never "empty parameters" (the additive-field doctrine; older
/// readers deserialize it as absent).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveParams {
    /// The preset name whose bundle contributed the lowest layer,
    /// if any (the external layer's `preset` name wins a contested
    /// choice, mirroring the params precedence).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub preset: Option<String>,
    /// The effective merged parameter map. Every key here
    /// substituted at least one token (unused keys reject at
    /// load), so every recorded key is a key the run truly used.
    pub params: BTreeMap<String, serde_json::Value>,
    /// Winning layer per key (see [`ParamSource`]).
    pub sources: BTreeMap<String, ParamSource>,
    /// The bot overrides applied AFTER deserialization, if any —
    /// recorded verbatim so the report is reproducible without
    /// the invocation.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub bot_overrides: Option<BotOverrides>,
}

// ---------------------------------------------------------------------------
// Presets (#14)
// ---------------------------------------------------------------------------

/// One preset: a named parameter bundle. Parameters only — a
/// preset is NEVER allowed to carry rule or bot fields, so the
/// expanded document is ordinary scenario JSON and every strict
/// rejection still applies to it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// One-line genre meaning (the `Rule::meaning` doctrine).
    pub meaning: String,
    /// The parameter bundle.
    pub params: BTreeMap<String, serde_json::Value>,
}

/// Built-in genre presets (#14): parameter seeds for common
/// genres, deliberately minimal — starters, never straitjackets.
/// Every preset parameter is visible in the report
/// ([`EffectiveParams`]) and overridable per key by the
/// document's own `params`.
pub fn builtin_presets() -> Vec<Preset> {
    vec![
        Preset {
            name: "spatial_bracket".into(),
            meaning: "Coincident-body bracket pair for arcade/spatial \
                      games: a clean epsilon and a firing epsilon around \
                      the seat-measured human chord."
                .into(),
            params: BTreeMap::from([
                ("clean_min_distance".to_string(), serde_json::json!(0.55)),
                ("firing_min_distance".to_string(), serde_json::json!(0.65)),
                ("pair_soak_seconds".to_string(), serde_json::json!(2.0)),
            ]),
        },
        Preset {
            name: "crowd_density".into(),
            meaning: "Local-density crowd bracket for tycoon/park sims: \
                      occupancy radius, cap, and soak at the values one \
                      seat validated by hand."
                .into(),
            params: BTreeMap::from([
                ("crowd_radius".to_string(), serde_json::json!(0.6)),
                ("crowd_cap".to_string(), serde_json::json!(5)),
                ("crowd_soak_seconds".to_string(), serde_json::json!(2.5)),
            ]),
        },
    ]
}

/// Game-registered presets, populated from plugin-build time (which
/// runs strictly before the takeover's runner executes, so a preset
/// registered during `PlaytestPlugin::build` is visible to the
/// very first scenario load).
static REGISTERED_PRESETS: Mutex<Option<Vec<Preset>>> = Mutex::new(None);

/// Register a game-defined preset. Idempotent per name (re-
/// registering the same name replaces the bundle). Call before
/// scenario load — e.g. from `PlaytestPlugin::build`.
pub fn register_preset(preset: Preset) {
    let mut guard = REGISTERED_PRESETS.lock().expect("preset registry poisoned");
    let list = guard.get_or_insert_with(Vec::new);
    match list.iter_mut().find(|p| p.name == preset.name) {
        Some(existing) => *existing = preset,
        None => list.push(preset),
    }
}

/// Reset the registered-preset registry. Test isolation only:
/// production code never clears a game's registrations.
pub fn clear_registered_presets() {
    let mut guard = REGISTERED_PRESETS.lock().expect("preset registry poisoned");
    *guard = None;
}

/// Look up a preset by name: registered presets first (a game's
/// own bundle outranks the built-in seeds of the same name — the
/// game is the authority on its genre), then built-ins.
pub fn find_preset(name: &str) -> Option<Preset> {
    let guard = REGISTERED_PRESETS.lock().expect("preset registry poisoned");
    if let Some(list) = guard.as_ref() {
        if let Some(p) = list.iter().find(|p| p.name == name) {
            return Some(p.clone());
        }
    }
    drop(guard);
    builtin_presets().into_iter().find(|p| p.name == name)
}

/// All known preset names (registered first, then built-ins).
pub fn known_presets() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    if let Ok(guard) = REGISTERED_PRESETS.lock() {
        if let Some(list) = guard.as_ref() {
            names.extend(list.iter().map(|p| p.name.clone()));
        }
    }
    for p in builtin_presets() {
        if !names.contains(&p.name) {
            names.push(p.name);
        }
    }
    names
}

// ---------------------------------------------------------------------------
// The external override layer
// ---------------------------------------------------------------------------

/// The externally-supplied parameter/bot layer ([`ENV_PARAMS`] on
/// the child; the battery parent writes it), layered ABOVE the
/// scenario document's own declarations.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScenarioOverrides {
    /// Preset name to resolve INSTEAD of the document's own when
    /// set (a preset is a name lookup — only one bundle can
    /// contribute; the higher layer's choice wins).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    /// Per-key shallow param override (top layer).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, serde_json::Value>,
    /// Bot overrides applied AFTER deserialization, typed
    /// arm-level (see [`BotOverrides`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_overrides: Option<BotOverrides>,
}

impl ScenarioOverrides {
    /// Whether this layer carries any parameterization at all —
    /// the trigger (with the document's own declaration) for
    /// stamping [`EffectiveParams`] on the report.
    pub fn involved(&self) -> bool {
        self.preset.is_some() || !self.params.is_empty() || self.bot_overrides.is_some()
    }
}

/// Parse the raw [`ENV_PARAMS`] value. Strict: malformed content
/// is an error string the caller turns into CONFIG_ERROR (exit 3).
pub fn parse_env_params(raw: &str) -> Result<ScenarioOverrides, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(ScenarioOverrides::default());
    }
    serde_json::from_str::<ScenarioOverrides>(trimmed)
        .map_err(|err| format!("{ENV_PARAMS} is not valid overrides JSON: {err}"))
}

// ---------------------------------------------------------------------------
// Document extraction
// ---------------------------------------------------------------------------

/// The parameterization fields pulled out of a raw scenario
/// document. `preset`/`params` are loader vocabulary: extracted
/// here so the strict schema never sees them.
#[derive(Debug, Clone, Default)]
pub struct DocumentParams {
    pub preset: Option<String>,
    pub params: BTreeMap<String, serde_json::Value>,
}

/// Extract `preset`/`params` from a raw document (removing them).
/// A non-object document extracts nothing — the strict schema
/// produces its own rejection for it; parameterization has no
/// opinion about non-object documents.
pub fn extract_document_params(doc: &mut serde_json::Value) -> Result<DocumentParams, String> {
    let Some(obj) = doc.as_object_mut() else {
        return Ok(DocumentParams::default());
    };
    let preset = match obj.remove("preset") {
        None => None,
        Some(serde_json::Value::String(s)) => Some(s),
        Some(other) => {
            return Err(format!(
                "'preset' must be a string naming a parameter bundle, got {other}"
            ));
        }
    };
    let params = match obj.remove("params") {
        None => BTreeMap::new(),
        Some(serde_json::Value::Object(map)) => map.into_iter().collect(),
        Some(other) => {
            return Err(format!(
                "'params' must be an object mapping parameter names to JSON \
                 values, got {other}"
            ));
        }
    };
    Ok(DocumentParams { preset, params })
}

// ---------------------------------------------------------------------------
// Prepare: merge + substitute + guards
// ---------------------------------------------------------------------------

/// Merge the parameter layers and resolve the preset, recording
/// per-key winning-layer provenance.
type MergedLayers = (
    BTreeMap<String, serde_json::Value>,
    BTreeMap<String, ParamSource>,
    Option<String>,
);

fn merge_layers(
    doc: &DocumentParams,
    external: &ScenarioOverrides,
) -> Result<MergedLayers, String> {
    // Preset name precedence: the external layer's choice wins a
    // contested name (higher layer), else the document's.
    let preset_name = external.preset.clone().or_else(|| doc.preset.clone());
    let mut params = BTreeMap::new();
    let mut sources = BTreeMap::new();
    if let Some(name) = &preset_name {
        let Some(preset) = find_preset(name) else {
            return Err(format!(
                "unknown preset '{name}' (known: {})",
                known_presets().join(", ")
            ));
        };
        for (k, v) in preset.params {
            sources.insert(k.clone(), ParamSource::Preset);
            params.insert(k, v);
        }
    }
    for (k, v) in &doc.params {
        sources.insert(k.clone(), ParamSource::Scenario);
        params.insert(k.clone(), v.clone());
    }
    for (k, v) in &external.params {
        sources.insert(k.clone(), ParamSource::External);
        params.insert(k.clone(), v.clone());
    }
    Ok((params, sources, preset_name))
}

/// Outcome of [`prepare`]: the substituted document plus the
/// provenance the caller stamps on the report.
#[derive(Debug)]
pub struct Prepared {
    /// The POST-substitution document (strict-schema-ready).
    pub document: serde_json::Value,
    /// Report provenance; `None` when no parameterization was
    /// involved (a plain scenario never carries the block —
    /// absence means "not parameterized", never "empty params").
    pub effective: Option<EffectiveParams>,
}

/// Full load-time preparation: extract the document's
/// parameterization fields, merge the three layers (preset,
/// document, external), substitute every token, run the
/// unused-param guard. Every error is a loud load-time rejection
/// (exit 3 in the takeover).
pub fn prepare(
    mut doc: serde_json::Value,
    external: &ScenarioOverrides,
) -> Result<Prepared, String> {
    let document_params = extract_document_params(&mut doc)?;
    let document_involved = document_params.preset.is_some() || !document_params.params.is_empty();
    let (params, sources, preset_name) = merge_layers(&document_params, external)?;

    let mut used: BTreeSet<String> = BTreeSet::new();
    substitute_tree(&mut doc, &params, &mut used)?;

    // Unused-param guard: every DOCUMENT-DECLARED parameter must
    // have substituted at least one token. An unused parameter is
    // an authoring typo with high probability, and tolerating it
    // invites the believed-it-ran-with-X repro failure.
    //
    // PRESET KEYS ARE EXEMPT: a preset is a starter bundle, and
    // using 2 of its 3 keys is the designed use — rejecting partial
    // adoption would force authors to copy the whole bundle into
    // `params` to silence the guard, defeating the point. The
    // exemption is visible in `EffectiveParams.sources` (preset
    // keys are recorded whether used or not, with their values, so
    // the report stays a full record); ONLY document-declared keys
    // must earn their place.
    let unused: Vec<String> = document_params
        .params
        .keys()
        .filter(|k| !used.contains(*k))
        .cloned()
        .collect();
    if !unused.is_empty() {
        return Err(format!(
            "unused parameter(s): {} — every declared parameter must \
             substitute at least one {{{{token}}}}; an unused parameter is \
             almost always a typo (check the spelling against the document's \
             tokens)",
            unused.join(", ")
        ));
    }

    let effective = if document_involved || external.involved() {
        Some(EffectiveParams {
            preset: preset_name,
            params,
            sources,
            bot_overrides: external.bot_overrides.clone(),
        })
    } else {
        None
    };
    Ok(Prepared {
        document: doc,
        effective,
    })
}

// ---------------------------------------------------------------------------
// Substitution
// ---------------------------------------------------------------------------

/// One template token found in a string.
#[derive(Debug, PartialEq)]
struct Token<'a> {
    key: &'a str,
    /// Byte range of the whole `{{key}}` span in the host string.
    span: (usize, usize),
}

/// Scan a string for `{{key}}` tokens. Keys must be non-empty and
/// contain no braces (`{`/`}` inside a key span means the `{{` was
/// authored brace soup, not a token — `{{unclosed {{x}}` then
/// scans as one clean `{{x}}` token and the earlier `{{` stays
/// literal text). Malformed forms stay literal too: brace soup is
/// ordinary authored JSON and must not break a document that
/// substitutes fine elsewhere.
fn scan_tokens(text: &str) -> Vec<Token<'_>> {
    let mut tokens = Vec::new();
    let mut i = 0;
    while let Some(open) = text[i..].find(TOKEN_PREFIX) {
        let start = i + open;
        let key_start = start + TOKEN_PREFIX.len();
        let Some(close_rel) = text[key_start..].find(TOKEN_SUFFIX) else {
            break;
        };
        let key_end = key_start + close_rel;
        // A `{` or `}` inside the key span means the first `{{`
        // was not really a token opener (nested/dangling braces):
        // skip forward one byte and rescan, keeping that `{{`
        // literal.
        if text[key_start..key_end].contains('{') || text[key_start..key_end].contains('}') {
            i = start + 1;
            continue;
        }
        tokens.push(Token {
            key: &text[key_start..key_end],
            span: (start, key_end + TOKEN_SUFFIX.len()),
        });
        i = key_end + TOKEN_SUFFIX.len();
    }
    tokens
}

/// Substitute every token in one string against the merged map
/// (EMBEDDED tokens only — a string that is exactly one whole
/// `{{key}}` is intercepted one level up, in [`substitute_tree`],
/// and replaced node-wise). `used` records which keys
/// substituted somewhere (the unused-param guard runs once over
/// the whole document).
///
/// Errors: a token naming no key; an embedded nested token.
fn substitute_string(
    text: &str,
    params: &BTreeMap<String, serde_json::Value>,
    used: &mut BTreeSet<String>,
) -> Result<String, String> {
    let tokens = scan_tokens(text);
    if tokens.is_empty() {
        return Ok(text.to_string());
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for token in tokens {
        let Some(value) = params.get(token.key) else {
            return Err(format!(
                "parameter token '{{{{{key}}}}}' has no matching params entry",
                key = token.key
            ));
        };
        used.insert(token.key.to_string());
        let piece = render_embedded(value, token.key)?;
        out.push_str(&text[cursor..token.span.0]);
        out.push_str(&piece);
        cursor = token.span.1;
    }
    out.push_str(&text[cursor..]);
    Ok(out)
}

/// Text form for an EMBEDDED token: strings bare, scalars their
/// JSON literal, flat scalar arrays comma-joined; nested
/// structures reject.
fn render_embedded(value: &serde_json::Value, key: &str) -> Result<String, String> {
    match value {
        serde_json::Value::String(s) => Ok(s.clone()),
        serde_json::Value::Number(n) => Ok(n.to_string()),
        serde_json::Value::Bool(b) => Ok(b.to_string()),
        serde_json::Value::Null => Ok("null".to_string()),
        serde_json::Value::Array(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    serde_json::Value::String(s) => parts.push(s.clone()),
                    serde_json::Value::Number(n) => parts.push(n.to_string()),
                    serde_json::Value::Bool(b) => parts.push(b.to_string()),
                    serde_json::Value::Null => parts.push("null".to_string()),
                    _ => {
                        return Err(format!(
                            "parameter '{key}' is nested; only flat arrays \
                             of strings/numbers/bools/null embed inside a \
                             longer string (use the whole-string form \
                             '{{{{{key}}}}}' to splice the full structure)",
                        ));
                    }
                }
            }
            Ok(parts.join(","))
        }
        serde_json::Value::Object(_) => Err(format!(
            "parameter '{key}' is an object; objects do not embed inside a \
             longer string (use the whole-string form '{{{{{key}}}}}' to \
             splice the full object)",
        )),
    }
}

/// Walk a JSON tree substituting tokens in every string. Numbers,
/// bools, nulls, and map KEYS pass through untouched: the tree's
/// shape stays authored; only string text mutates. (A token in an
/// object KEY position is therefore ignored — a key is structural
/// naming, not a value slot; if that need ever arises it gets its
/// own explicit grammar.)
///
/// A string that IS exactly one whole `{{key}}` is special: the
/// string NODE is replaced by the parameter value itself, so
/// `"{{count}}"` with `"count": 4` yields the NUMBER `4` (the
/// whole-point form: any JSON value type slots into any value
/// position). All other strings substitute as text (embedded
/// tokens).
fn substitute_tree(
    value: &mut serde_json::Value,
    params: &BTreeMap<String, serde_json::Value>,
    used: &mut BTreeSet<String>,
) -> Result<(), String> {
    match value {
        serde_json::Value::String(text) => {
            let tokens = scan_tokens(text);
            let whole =
                tokens.len() == 1 && tokens[0].span.0 == 0 && tokens[0].span.1 == text.len();
            if whole {
                let key = tokens[0].key.to_string();
                let Some(param) = params.get(&key) else {
                    return Err(format!(
                        "parameter token '{{{{{key}}}}}' has no matching params entry"
                    ));
                };
                used.insert(key);
                *value = param.clone();
            } else if !tokens.is_empty() {
                *text = substitute_string(text, params, used)?;
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                substitute_tree(item, params, used)?;
            }
        }
        serde_json::Value::Object(map) => {
            for (_k, v) in map.iter_mut() {
                substitute_tree(v, params, used)?;
            }
        }
        serde_json::Value::Number(_) | serde_json::Value::Bool(_) | serde_json::Value::Null => {}
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn whole_string_token_splices_number_verbatim() {
        // "{{count}}" with count: 4 becomes the NUMBER 4 (node
        // replacement, not text), and the post-substitution doc
        // deserializes strict-typed.
        let doc = json!({
            "bot": {"type": "chaos", "seed": "{{count}}"},
            "duration_s": 0.1,
            "tps": 60,
            "params": {"count": 4},
        });
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["bot"]["seed"], json!(4));
        // Provenance: preset absent, one param, scenario-sourced.
        let eff = prepared.effective.expect("involved");
        assert_eq!(eff.preset, None);
        assert_eq!(eff.sources["count"], ParamSource::Scenario);
    }

    #[test]
    fn embedded_number_interpolates_text() {
        let doc = json!({"name": "scenario-{{n}}", "params": {"n": 3}});
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["name"], json!("scenario-3"));
    }

    #[test]
    fn embedded_string_interpolates_bare() {
        let doc = json!({
            "name": "sector-{{kind}}",
            "params": {"kind": "north"},
        });
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["name"], json!("sector-north"));
    }

    #[test]
    fn embedded_flat_scalar_array_joins_commas() {
        let doc = json!({
            "targets": "watch-{{ids}}",
            "params": {"ids": [1, "two", 3]},
        });
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["targets"], json!("watch-1,two,3"));
    }

    #[test]
    fn embedded_nested_object_rejects_loudly() {
        let doc = json!({
            "x": "use {{obj}}",
            "params": {"obj": {"a": 1}},
        });
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("do not embed"), "{err}");
    }

    #[test]
    fn missing_param_token_rejects() {
        let doc = json!({"name": "{{typo_here}}"});
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("typo_here"), "{err}");
    }

    #[test]
    fn unused_param_rejects() {
        // The authoring typo guard: a declared param that matched no
        // token anywhere in the document rejects (mirror of
        // deny_unknown_fields).
        let doc = json!({"name": "fixed", "params": {"unused_key": 1}});
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("unused parameter"), "{err}");
        assert!(err.contains("unused_key"), "{err}");
    }

    #[test]
    fn preset_partial_adoption_is_allowed_doc_typo_still_rejects() {
        // Presets are starter bundles: using 2 of 3 keys is the
        // designed use and must NOT trip the unused guard. But a
        // DOCUMENT-declared key that matches no token still
        // rejects, even with a preset in play (the typo guard
        // scopes to the author's own declarations only).
        let ext = ScenarioOverrides {
            preset: Some("spatial_bracket".into()),
            params: BTreeMap::new(),
            bot_overrides: None,
        };
        // Partial adoption: uses two preset keys, skips one.
        let doc_ok = json!({
            "name": "n-{{used}}",
            "params": {"used": 1},
            "extra": "{{clean_min_distance}} {{pair_soak_seconds}}",
        });
        let prepared = prepare(doc_ok, &ext).unwrap();
        let eff = prepared.effective.unwrap();
        assert_eq!(eff.preset.as_deref(), Some("spatial_bracket"));
        assert_eq!(eff.sources["clean_min_distance"], ParamSource::Preset);
        assert_eq!(eff.sources["used"], ParamSource::Scenario);
        // The unused preset key still appears in the record
        // (firing_min_distance) with its value — the report stays
        // a full record of what the preset contributed.
        assert!(eff.params.contains_key("firing_min_distance"));

        // Document typo under the same preset: rejects.
        let doc_typo = json!({
            "name": "n",
            "params": {"used": 1, "never_referenced": 2},
        });
        let err = prepare(doc_typo, &ext).unwrap_err();
        assert!(err.contains("unused parameter"), "{err}");
        assert!(err.contains("never_referenced"), "{err}");
    }

    #[test]
    fn external_layer_tops_document_params() {
        let doc = json!({
            "name": "{{n}}",
            "params": {"n": 1},
        });
        let ext = ScenarioOverrides {
            preset: None,
            params: BTreeMap::from([("n".to_string(), json!(9))]),
            bot_overrides: None,
        };
        let prepared = prepare(doc, &ext).unwrap();
        assert_eq!(prepared.document["name"], json!(9));
        assert_eq!(
            prepared.effective.unwrap().sources["n"],
            ParamSource::External
        );
    }

    #[test]
    fn external_preset_name_wins_contested_choice() {
        // External names crowd_density while the document names
        // spatial_bracket: the higher layer's choice wins the NAME
        // (one bundle contributes), and the document's own
        // clean_min_distance token resolves from the EXTERNAL
        // params layer.
        let doc = json!({
            "name": "{{clean_min_distance}}",
            "preset": "spatial_bracket",
            "params": {},
        });
        let ext = ScenarioOverrides {
            preset: Some("crowd_density".into()),
            params: BTreeMap::from([("clean_min_distance".to_string(), json!(0.75))]),
            bot_overrides: None,
        };
        let prepared = prepare(doc, &ext).unwrap();
        let eff = prepared.effective.unwrap();
        assert_eq!(eff.preset.as_deref(), Some("crowd_density"));
        assert_eq!(prepared.document["name"], json!(0.75));
        assert_eq!(eff.sources["clean_min_distance"], ParamSource::External);
    }

    #[test]
    fn external_preset_unused_preset_keys_exempt_from_guard() {
        // External layer names a preset the document never draws
        // keys from: preset keys are exempt from the guard, so
        // this PREPARES (and records the adopted bundle) — an
        // external preset pinning a bundle for future tokens is a
        // legitimate layered configuration, and the report still
        // discloses it.
        let doc = json!({"name": "{{x}}", "params": {"x": 1}});
        let ext = ScenarioOverrides {
            preset: Some("spatial_bracket".into()),
            params: BTreeMap::new(),
            bot_overrides: None,
        };
        let prepared = prepare(doc, &ext).unwrap();
        let eff = prepared.effective.unwrap();
        assert_eq!(eff.preset.as_deref(), Some("spatial_bracket"));
        assert!(eff.params.contains_key("clean_min_distance"));
    }

    #[test]
    fn unknown_preset_rejects_with_known_names() {
        let doc = json!({"preset": "does_not_exist", "params": {}});
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("unknown preset 'does_not_exist'"), "{err}");
        assert!(err.contains("spatial_bracket"), "{err}");
    }

    #[test]
    fn plain_scenario_carries_no_effective_block() {
        let doc = json!({"bot": {"type": "chaos", "seed": 3}, "duration_s": 0.1, "tps": 60});
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert!(prepared.effective.is_none());
    }

    #[test]
    fn malformed_params_field_type_rejects() {
        let doc = json!({"params": "not-a-map"});
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("'params' must be an object"), "{err}");
        let doc = json!({"preset": {"nested": true}});
        let err = prepare(doc, &ScenarioOverrides::default()).unwrap_err();
        assert!(err.contains("'preset' must be a string"), "{err}");
    }

    #[test]
    fn non_object_document_passes_through() {
        // Parameterization has no opinion about trivia; the strict
        // schema produces its own rejection.
        let doc = json!([1, 2, 3]);
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert!(prepared.effective.is_none());
        assert!(prepared.document.is_array());
    }

    #[test]
    fn brace_soup_stays_literal() {
        // Single braces and unmatched {{ are authored JSON text,
        // not tokens: they must pass through untouched.
        let doc = json!({
            "note": "keep {this} and {{unclosed plus {{x}}",
            "params": {"x": 1},
        });
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(
            prepared.document["note"],
            json!("keep {this} and {{unclosed plus 1")
        );
    }

    #[test]
    fn tokens_inside_arrays_substitute() {
        let doc = json!({
            "arr": ["{{a}}", "mid-{{b}}", "plain"],
            "params": {"a": 7, "b": "beta"},
        });
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["arr"][0], json!(7));
        assert_eq!(prepared.document["arr"][1], json!("mid-beta"));
        assert_eq!(prepared.document["arr"][2], json!("plain"));
    }

    #[test]
    fn whole_string_null_splices_null() {
        let doc = json!({"v": "{{n}}", "params": {"n": null}});
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["v"], json!(null));
    }

    #[test]
    fn registered_preset_lookup_works() {
        // Unique name: the registry is process-global and tests
        // run in parallel, so the stub must not shadow the builtin
        // for any concurrently running test.
        clear_registered_presets();
        register_preset(Preset {
            name: "params_registry_test_stub".into(),
            meaning: "test".into(),
            params: BTreeMap::from([("stub_key".to_string(), json!(0.123))]),
        });
        let doc = json!({"x": "{{stub_key}}", "preset": "params_registry_test_stub"});
        let prepared = prepare(doc, &ScenarioOverrides::default()).unwrap();
        assert_eq!(prepared.document["x"], json!(0.123));
        clear_registered_presets();
    }

    #[test]
    fn parse_env_params_accepts_full_shape_and_rejects_typos() {
        let overrides = parse_env_params(
            r#"{"preset":"spatial_bracket","params":{"a":1},"bot_overrides":{"passive":true}}"#,
        )
        .unwrap();
        assert_eq!(overrides.preset.as_deref(), Some("spatial_bracket"));
        assert_eq!(overrides.params["a"], json!(1));
        assert_eq!(overrides.bot_overrides.unwrap().passive, Some(true));

        let err = parse_env_params(r#"{"params":{"a":1},"wrong_field":2}"#).unwrap_err();
        assert!(err.contains("BEVY_PLAYTEST_PARAMS"), "{err}");
        let err = parse_env_params("not json").unwrap_err();
        assert!(err.contains("not valid overrides JSON"), "{err}");
        // Empty (or whitespace) value = no overrides at all.
        assert_eq!(parse_env_params("").unwrap(), ScenarioOverrides::default());
    }

    #[test]
    fn scenario_overrides_serde_shape_is_queryable() {
        // The public API surface: an overrides struct can be built
        // from JSON and applied via BotOverrides::apply.
        let o: ScenarioOverrides = serde_json::from_str(r#"{"bot_overrides":{"seed":7}}"#).unwrap();
        let mut bot = crate::scenario::BotConfig {
            bot_type: crate::enums::BotType::Chaos,
            seed: 3,
            input_rate_hz: 10,
            key_presses: vec![],
            mouse_clicks: vec![],
            mouse_motion: vec![],
            mouse_scrolls: vec![],
            gamepad_connects: vec![],
            gamepad_buttons: vec![],
            gamepad_axes: vec![],
            raw_surface: None,
            explore: false,
            passive: false,
        };
        o.bot_overrides.unwrap().apply(&mut bot);
        assert_eq!(bot.seed, 7);
    }
}
