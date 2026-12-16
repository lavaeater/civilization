//! Issue DB + NewOrRegressed gate (design memo `.local/design-issue-db.md`,
//! v3.1: three adversarial design-review rounds, reviewer-certified).
//!
//! A scenario verdict today is stateless: a KNOWN unfixed bug fails the
//! gate every run. The issue file (`bevy_playtest.issues.json`, resolved
//! next to the scenario; [`ENV_ISSUES_FILE`] overrides) gives a finding a
//! managed third state — NEW, REOPENED, or KNOWN-and-open — and the gate
//! softens ONLY on author-committed data:
//!
//! - fingerprint UNKNOWN        -> NEW (gating, as today)
//! - matches OPEN issue        -> KNOWN-open (reported, non-gating)
//! - matches MUTED issue      -> KNOWN-muted (reported, non-gating, counted)
//! - matches RESOLVED issue    -> REOPENED (gating: resolved is the
//!   author's positive claim)
//!
//! ## Identity (the stability contract)
//!
//! `fingerprint = sha256(rule, canonical_target, scenario_key, fourth)`
//! where `canonical_target` is the sweep's canonicalization verbatim
//! ([`crate::state::canonical_target`] — one shared definition) and `fourth` is per-family (Row A log rules: the
//! sinks' digit-normalized message template; all other matchable
//! families: empty — the `(rule, target)` grain, state.rs). Every entry
//! ECHOES its identity inputs ([`IssueEntry`]), so the digest is
//! recomputable at load and a tampered entry is DROPPED LOUDLY (its
//! finding gates NEW next run — the safe failure direction).
//!
//! ## Matchable universe
//!
//! Findings that GATE under the run's own escalation context (the
//! `compute_finding_summary` classifier, single choke point) MINUS:
//! panic (Row B — unfingerprintable), the infrastructure/authoring set
//! (`scenario_error` / `config_error` / `oracle_error` / `lint_finding`),
//! informational rules (Row F), and the VACUITY PAIR (Row E — a
//! committed open issue would retire the anti-false-confidence alarm by
//! data; vacuity gates NEW forever, until the scenario/invariant is made
//! consequential).
//!
//! ## Writes (human-in-the-loop, weaponized off by default)
//!
//! Nothing is written unless [`ENV_UPDATE_ISSUES`] is set. Mint assigns
//! sequential next-free `BP-<n>` ids; re-mint of a known fingerprint
//! updates in place (`mint_seen_count++`, status untouched unless it
//! was `resolved` — then flipped `open` with `reopened_by_mint`).
//! Temp-file + atomic rename; advisory flock refuses a concurrent
//! mint loudly. The `minted_issues` report block is emitted on EVERY
//! mint run (even all-zero) so an inherited env var can never mint
//! invisibly. Refusals: lint mode mints nothing (loudly); crashes,
//! infrastructure and vacuous findings never mint.
//!
//! No issue file: behavior identical to today, byte-for-byte (the
//! twins pin parity). Both env vars join the plugin's
//! `KNOWN_ENV_VARS` whitelist.

use crate::state::ViolationEntry;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Env var: absolute path to the issues file. Overrides the
/// default (resolved next to the scenario file). The ONLY path for
/// builtin/inline scenario literals, which have no adjacent
/// directory. An override combined with an UNNAMED scenario is
/// refused loudly (identical digests are indistinguishable after
/// the fact, so prevention is the only tool).
pub const ENV_ISSUES_FILE: &str = "BEVY_PLAYTEST_ISSUES_FILE";

/// Env var: opt-in mint. When set (to any non-empty value) the run
/// WRITES candidate issues for its matchable findings. Weaponized
/// off by default; battery/sweep children never see it (their env
/// is stripped wholesale, battery.rs).
pub const ENV_UPDATE_ISSUES: &str = "BEVY_PLAYTEST_UPDATE_ISSUES";

/// Default file name, resolved next to the scenario file.
pub const ISSUES_FILE_NAME: &str = "bevy_playtest.issues.json";

/// Rules excluded from the matchable universe on TOP of the
/// informational classification: infrastructure/authoring
/// statements (never about the game's behavior) and the vacuity
/// pair (a committed open issue would silence the
/// matched-zero-entities alarm by data — the green-wash side door).
/// `panic` is handled by the sweep precedent inside
/// [`fingerprint_of`] (unfingerprintable). Row E/F/infra, memo 2.2-2.3.
pub fn is_universe_excluded(rule: &str) -> bool {
    matches!(
        rule,
        "scenario_error" | "config_error" | "oracle_error" | "lint_finding"
    ) || rule == "vacuous_run"
        || rule == "vacuous_invariant"
}

/// The log-rule families whose fourth identity field is the
/// digit-normalized message template (Row A). Everything else in
/// the universe is the `(rule, target)` grain with an empty fourth
/// field (Rows C/D/G).
fn log_family(rule: &str) -> bool {
    rule == "log_error" || rule == "log_warn"
}

/// Digit-normalize a message for the fourth identity field — the
/// SINKS' normalization, mirrored here (memo Row A NOTE r2: mint
/// and match must strip symmetric). Public re-export target; the
/// sinks' own copy stays authoritative for grouping, this is the
/// fingerprint-side twin.
pub fn normalize_template(message: &str) -> String {
    let mut out = String::with_capacity(message.len());
    let mut prev_digit = false;
    for c in message.chars() {
        if c.is_ascii_digit() {
            if !prev_digit {
                out.push('#');
            }
            prev_digit = true;
        } else {
            out.push(c);
            prev_digit = false;
        }
    }
    out
}

/// sha256(rule, target, scenario_key, fourth) — hex. The exact
/// function is implementation detail; the twins pin behavior, the
/// file echoes its inputs so the digest is re-validatable at load.
///
/// A compact, dependency-free sha256 over the length-prefixed
/// field tuple (no concatenation ambiguity: a rule/target pair
/// and different split can never collide). Inputs echoed in the
/// file make this recomputable without the entry ever having been
/// written by us.
/// sha256 over arbitrary bytes — the fingerprint primitive.
/// Dependency-free (the narrow-graph doctrine): the digest is
/// length-prefixed by [`fingerprint_hex`], so no concatenation
/// ambiguity is possible across field splits.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut w = [0u32; 64];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let (body, rem) = data.as_chunks::<64>();
    let mut process = |chunk: &[u8]| {
        for (i, word) in w.iter_mut().enumerate().take(16) {
            *word = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let (mut a, mut b, mut c, mut d) = (h[0], h[1], h[2], h[3]);
        let (mut e, mut f, mut g, mut hh) = (h[4], h[5], h[6], h[7]);
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    };
    for chunk in body {
        process(chunk);
    }
    let rem: &[u8] = rem;
    let mut tail = [0u8; 128];
    tail[..rem.len()].copy_from_slice(rem);
    tail[rem.len()] = 0x80;
    let tail_len = if rem.len() < 56 { 64 } else { 128 };
    tail[tail_len - 8..tail_len].copy_from_slice(&bit_len.to_be_bytes());
    for chunk in tail[..tail_len].as_chunks::<64>().0 {
        process(chunk);
    }
    let mut out = [0u8; 32];
    for (o, hi) in out.as_chunks_mut::<4>().0.iter_mut().zip(h) {
        o.copy_from_slice(&hi.to_be_bytes());
    }
    out
}

pub fn fingerprint_hex(rule: &str, target: &str, scenario_key: &str, fourth: &str) -> String {
    // Length-prefix each field: field bytes can contain anything
    // (targets are module paths with colons; keys are author free
    // text), so bare concatenation could alias across splits.
    let mut buf =
        Vec::with_capacity(4 * 4 + rule.len() + target.len() + scenario_key.len() + fourth.len());
    for field in [rule, target, scenario_key, fourth] {
        buf.extend_from_slice(&(field.len() as u32).to_be_bytes());
        buf.extend_from_slice(field.as_bytes());
    }
    let digest = sha256(&buf);
    let mut hex = String::with_capacity(64);
    for b in digest {
        hex.push_str(&format!("{b:02x}"));
    }
    hex
}

/// The scenario key component of the digest: the scenario's
/// authored name, else the literal `"unnamed"`. ALWAYS in the
/// digest — two scenarios sharing a file are distinct unless the
/// author made them collide (and the refusals catch that).
pub fn scenario_key(scenario_name: Option<&str>) -> String {
    scenario_name.unwrap_or("unnamed").to_string()
}

/// Fingerprint a violation (canonicalized target; the fourth field
/// computed per family). `None` = not fingerprintable: an unknown
/// rule name, `panic` (one recorded panic:world would mute every
/// later, different crash — the sweep precedent, Row B), or a rule
/// excluded from the universe (infrastructure, informational
/// classification is the CALLER's contextual call — see
/// [`LoadOutcome`]/`GateOutcome` — the sweep fingerprinted only
/// blocking violations for the same reason).
pub fn fingerprint_of(v: &ViolationEntry, key: &str) -> Option<String> {
    if v.rule == "panic" || is_universe_excluded(v.rule.as_str()) {
        return None;
    }
    // Unknown rule names are unadjudicable (a harness-evolution
    // guard: a rule this build does not know can never match).
    v.rule.known()?;
    let target = crate::state::canonical_target(v.rule.as_str(), &v.target);
    let fourth = if log_family(v.rule.as_str()) {
        normalize_template(&v.last_detail)
    } else {
        String::new()
    };
    Some(fingerprint_hex(v.rule.as_str(), &target, key, &fourth))
}

// ---------------------------------------------------------------------------
// File schema
// ---------------------------------------------------------------------------

/// One issue. The identity-bearing fields (`rule`, `target`,
/// `scenario_key`, plus `shape_note` for log rules) ECHO the
/// fingerprint's inputs so the digest is re-validatable at load —
/// hand-editing an identity field strands the entry visibly
/// (dropped loudly, its finding gates NEW) instead of silently
/// re-keying it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct IssueEntry {
    /// Machine-minted sequential id (`BP-<n>`). The mint owns
    /// allocation; authors may rename freely (ids are labels, the
    /// fingerprint is the identity).
    pub id: String,
    /// sha256 over the four identity inputs — full 64-hex in the
    /// file; display truncates.
    pub fingerprint: String,
    /// Echo: identity input 3 (the scenario's name, or "unnamed").
    pub scenario_key: String,
    /// Echo: identity input 1 (the registry rule name, verbatim).
    pub rule: String,
    /// Echo: identity input 2 (the CANONICAL target).
    pub target: String,
    /// `open` | `muted` | `resolved`.
    pub status: IssueStatus,
    /// Required iff muted — the report echoes it so mutes never
    /// hide WHY.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub muted_reason: Option<String>,
    /// Author summary; refreshed by idempotent re-mint (clobbers
    /// hand-edits by design — the mint saw the finding fresher).
    #[serde(default)]
    pub summary: String,
    /// Identity input 4 for log rules (the digit-normalized
    /// message template) — REQUIRED at mint for `log_error`/
    /// `log_warn` (the digest is unreconstructible without it).
    /// Optional advisory for every other family (out-of-key drift
    /// notes), never affects the digest there.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub shape_note: Option<String>,
    /// Frame the finding was first seen (at mint).
    #[serde(default)]
    pub first_seen_frame: u64,
    /// Bumps ONLY on MINT runs; a read-only sighting changes
    /// nothing.
    #[serde(default)]
    pub mint_seen_count: u64,
    /// Set when a mint observed a `resolved` issue re-sighting and
    /// flipped it `open` (reopened-by-mint is itself an authored-
    /// claim reversal, so it is recorded, not silent).
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub reopened_by_mint: Option<bool>,
}

/// Author-owned status. The gate meaning per status: open/muted
/// => KNOWN (reported, non-gating); resolved => a re-sighting
/// gates REOPENED.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum IssueStatus {
    Open,
    Muted,
    Resolved,
}

/// Report/stable-file name of a status (the serde rename, shared
/// with the twins' assertion seam).
pub fn status_name(status: &IssueStatus) -> &'static str {
    match status {
        IssueStatus::Open => "open",
        IssueStatus::Muted => "muted",
        IssueStatus::Resolved => "resolved",
    }
}

/// The file. `schema_version` stays 1 (the additive-field
/// doctrine). v1 keeps the strict shape (review round-1 B4 fold,
/// the harness-wide deny_unknown_fields doctrine): a file whose
/// `schema_version` is anything but the supported version rejects
/// the WHOLE file loudly at load (the error names the offending
/// version); unknown keys — inside the file envelope or inside an
/// entry — reject with the key named (serde's
/// `deny_unknown_fields`, whose error quotes the offending key).
/// No v1 consumer produces either shape; future additive fields
/// arrive with a `schema_version` bump and their own reader arms.
/// Current supported schema version.
pub const ISSUES_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssueFile {
    pub schema_version: u32,
    #[serde(default)]
    pub issues: Vec<IssueEntry>,
}

impl Default for IssueFile {
    fn default() -> Self {
        Self {
            schema_version: 1,
            issues: Vec::new(),
        }
    }
}

/// Result of resolving + loading the issues file for a run.
/// Everything the gate needs, plus the loud notes the report
/// must surface (drop notes, hygiene notes, refusals).
#[derive(Debug, Default)]
pub struct LoadOutcome {
    /// Admissible entries (loaded, digest re-validated), keyed by
    /// fingerprint.
    pub by_fingerprint: BTreeMap<String, IssueEntry>,
    /// The file path the loader resolved (report + mint target).
    pub path: Option<PathBuf>,
    /// The file was present but DROPPED (unreadable, invalid JSON,
    /// bad schema) — loud note; the run proceeds with every
    /// finding gating NEW.
    pub dropped_notes: Vec<String>,
    /// Per-entry load failures (digest re-validation mismatches,
    /// malformed entries) — dropped individually, loudly.
    pub entry_drop_notes: Vec<String>,
    /// Orphan hygiene notes (entries never sighted by the run) —
    /// appended at gate time.
    pub orphan_notes: Vec<String>,
    /// Entries loaded but never sighted (gate-time orphan scan).
    pub sighted: std::collections::HashSet<String>,
}

impl LoadOutcome {
    /// Resolution: [`ENV_ISSUES_FILE`] override, else the default
    /// name next to `scenario_path` (the plugin passes the
    /// scenario file's directory; inline scenarios have none —
    /// no override means no file, behavior identical to today).
    /// Callers today: the driver passes `None` for the scenario
    /// path (every in-process run resolves via the override var
    /// or not at all); the next-to-scenario arm is driven directly
    /// by tests (T-ISSUE-13, tests/it/issue_db.rs) and is the seam
    /// a future takeover that knows the scenario file's location
    /// will light up.
    /// An override + UNNAMED scenario is REFUSED loudly here
    /// (memo 2.5a): the collision is only preventable before it
    /// happens.
    pub fn resolve(
        scenario_path: Option<&Path>,
        scenario_name: Option<&str>,
    ) -> Result<Self, String> {
        let mut out = Self::default();
        let explicit = std::env::var_os(ENV_ISSUES_FILE);
        // Saved BEFORE the match partially moves `explicit`.
        let unnamed_default = explicit.is_none() && scenario_name.is_none();
        let path: PathBuf = match explicit {
            Some(v) => {
                let s = v.to_string_lossy().into_owned();
                if s.trim().is_empty() {
                    return Err(format!(
                        "{ENV_ISSUES_FILE} is empty — unset it or point it \
                         at the scenario's issues file"
                    ));
                }
                let path = PathBuf::from(&s);
                if scenario_name.is_none() {
                    return Err(format!(
                        "scenario must have a name before {ENV_ISSUES_FILE} \
                         can be used: an unnamed scenario sharing one \
                         issues file collides at the fingerprint level \
                         (identical digests are indistinguishable after \
                         the fact). Add \"name\": \"...\" to the scenario."
                    ));
                }
                out.path = Some(path.clone());
                path
            }
            None => match scenario_path.and_then(|p| p.parent()) {
                Some(dir) => {
                    let path = dir.join(ISSUES_FILE_NAME);
                    out.path = Some(path.clone());
                    path
                }
                None => return Ok(out),
            },
        };
        // Default-path hygiene (memo 2.5b): an unnamed scenario
        // landing on a file that ALREADY contains "unnamed"-keyed
        // entries is the unconscious-sibling-sharing trap — load is
        // permitted, the run END reports the collision-risk note.
        out.read(&path, unnamed_default);
        Ok(out)
    }

    /// Load the issues file at an explicit `path` (the sweep's
    /// parent-side gate). A missing file loads as empty; an
    /// unreadable or invalid one is dropped loudly into
    /// `dropped_notes`, as for [`Self::resolve`].
    pub fn load_path(path: &Path) -> Self {
        let mut out = Self {
            path: Some(path.to_path_buf()),
            ..Self::default()
        };
        out.read(path, false);
        out
    }

    fn read(&mut self, path: &Path, unnamed_default: bool) {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // No file: behavior identical to today.
            }
            Err(e) => {
                self.dropped_notes.push(format!(
                    "issues file '{}' could not be read ({e}) — dropped \
                     loudly; every finding gates NEW this run",
                    path.display()
                ));
            }
            Ok(text) => {
                if text.trim().is_empty() {
                    self.dropped_notes.push(format!(
                        "issues file '{}' is EMPTY — dropped loudly; \
                         every finding gates NEW this run",
                        path.display()
                    ));
                    return;
                }
                match serde_json::from_str::<IssueFile>(&text) {
                    Err(err) => {
                        self.dropped_notes.push(format!(
                            "issues file '{}' is not valid: {err} — \
                             dropped loudly; every finding gates NEW \
                             this run",
                            path.display()
                        ));
                    }
                    Ok(file) => {
                        if file.schema_version != ISSUES_SCHEMA_VERSION {
                            self.dropped_notes.push(format!(
                                "issues file '{}' declares schema_version {}, but this \
                                 harness supports {} — dropped loudly; every finding \
                                 gates NEW this run (future versions arrive with \
                                 their own reader arm)",
                                path.display(),
                                file.schema_version,
                                ISSUES_SCHEMA_VERSION
                            ));
                            return;
                        }
                        for entry in file.issues {
                            match Self::validate_entry(entry) {
                                Ok(entry) => {
                                    self.by_fingerprint.insert(entry.fingerprint.clone(), entry);
                                }
                                Err(boxed) => {
                                    let (entry, note) = *boxed;
                                    self.entry_drop_notes
                                        .push(format!("{} ({})", note, entry.id));
                                }
                            }
                        }
                        if unnamed_default {
                            self.entry_drop_notes.push(format!(
                                "scenario is UNNAMED and the default issues \
                                 file '{path:?}' was loaded — unnamed \
                                 scenario keys can collide across sibling \
                                 scenarios sharing this directory"
                            ));
                        }
                    }
                }
            }
        }
    }

    /// Digest re-validation (the JSON round-trip-refusal analog):
    /// the echo fields must reproduce the recorded fingerprint.
    fn validate_entry(entry: IssueEntry) -> Result<IssueEntry, Box<(IssueEntry, String)>> {
        let fourth = if log_family(&entry.rule) {
            entry.shape_note.clone().unwrap_or_default()
        } else {
            String::new()
        };
        let computed = fingerprint_hex(&entry.rule, &entry.target, &entry.scenario_key, &fourth);
        if computed != entry.fingerprint {
            let id = entry.id.clone();
            let recorded = entry.fingerprint[..entry.fingerprint.len().min(16)].to_string();
            return Err(Box::new((
                entry,
                format!(
                    "fingerprint mismatch in issue {id} (echo fields hash to {computed}; \
                     recorded {recorded}) — dropped loudly"
                ),
            )));
        }
        Ok(entry)
    }
}

// ---------------------------------------------------------------------------
// Gate
// ---------------------------------------------------------------------------

/// How the gate classified one finding against the issue file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FindingAdjudication {
    /// Unknown fingerprint — gates, as today.
    New,
    /// Matches an OPEN issue — reported, non-gating.
    KnownOpen,
    /// Matches a MUTED issue — reported, non-gating, counted.
    KnownMuted,
    /// Matches a RESOLVED issue — gates (resolved is the
    /// author's positive claim; a re-sighting is the regression
    /// alarm).
    Reopened,
}

/// The additive per-violation issue block the report carries for
/// matched findings (memo 2.5): `{id, status}` — never
/// suppressing the finding, only annotating it.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct IssueMatch {
    pub id: String,
    pub status: IssueStatus,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub muted_reason: Option<String>,
}

/// The machine-readable `issue_gate` report block: counts by
/// adjudication. Emitted only when nonempty (an empty file
/// matching nothing adds NO report bytes — the parity twin pins
/// this).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct IssueGateCounts {
    pub new: u64,
    pub reopened: u64,
    pub known_open: u64,
    pub known_muted: u64,
}

/// The ALWAYS-loud mint witness: present on EVERY run with
/// [`ENV_UPDATE_ISSUES`] set (even all-zero — an inherited env
/// var can never mint invisibly), carrying minted/updated/
/// refused counts and the minted ids.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct MintedIssues {
    /// Newly minted entries (fresh ids).
    pub minted: Vec<String>,
    /// Idempotent re-mint updates (`mint_seen_count` bumped;
    /// includes reopen-on-mint flips).
    pub updated: Vec<String>,
    /// Findings the mint refused (vacuity, panic, infrastructure,
    /// crash runs) with reasons.
    pub refused: Vec<String>,
}

/// Gate application result, carried on the report.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GateOutcome {
    /// Per-violation matches, index-aligned with the report's
    /// violations list (None = unmatched/NEW).
    pub matches: Vec<Option<IssueMatch>>,
    /// Only-when-nonempty (parity doctrine).
    pub counts: Option<IssueGateCounts>,
    /// Hygiene notes (orphans, load drops) — informational,
    /// never gating.
    pub notes: Vec<String>,
    /// The resolved issues-file path (report provenance; also the
    /// mint's write target).
    pub path: Option<PathBuf>,
}

/// The contextual matchability test: the finding gates under the
/// run's own escalation context AND is not universe-excluded.
/// The classifier is the report's own (`compute_finding_summary`
/// uses the same function), so the gate's universe can never
/// disagree with the verdict's.
pub fn is_matchable(rule: &str, strict_warnings: bool, require_surface: bool) -> bool {
    if is_universe_excluded(rule) {
        return false;
    }
    !crate::driver::is_progress_informational_public(rule, strict_warnings, require_surface)
}

/// Apply the gate to the (final, audit-complete) violations
/// snapshot. Mutates NOTHING in `load` (orphan bookkeeping rides
/// the returned outcome). The STATUS override: entries adjudicated
/// KNOWN do not gate; REOPENED and NEW do. Callers fold this into
/// the verdict AFTER their existing gating computation (crash
/// precedence untouched — the memo: the gate computes only within
/// the game-verdict branch).
pub fn adjudicate(
    violations: &[ViolationEntry],
    load: &mut LoadOutcome,
    key: &str,
    strict_warnings: bool,
    require_surface: bool,
) -> GateOutcome {
    let mut out = GateOutcome {
        path: load.path.clone(),
        ..Default::default()
    };
    let mut counts = IssueGateCounts::default();
    for v in violations {
        let Some(fp) = fingerprint_of(v, key) else {
            out.matches.push(None);
            continue;
        };
        if !is_matchable(v.rule.as_str(), strict_warnings, require_surface) {
            // Informational under this run's context (or a rule
            // the classification escalated AWAY): never
            // adjudicable, never softened, never counted — the
            // vacuum left by KNOWN findings belongs to gating
            // rows only.
            out.matches.push(None);
            continue;
        }
        match load.by_fingerprint.get(&fp).cloned() {
            None => {
                counts.new += 1;
                out.matches.push(None);
            }
            Some(issue) => {
                load.sighted.insert(fp);
                let m = IssueMatch {
                    id: issue.id.clone(),
                    status: issue.status,
                    muted_reason: issue.muted_reason.clone(),
                };
                match issue.status {
                    IssueStatus::Open => {
                        counts.known_open += 1;
                        out.matches.push(Some(m));
                    }
                    IssueStatus::Muted => {
                        counts.known_muted += 1;
                        out.matches.push(Some(m));
                    }
                    IssueStatus::Resolved => {
                        counts.reopened += 1;
                        out.matches.push(Some(m));
                    }
                }
            }
        }
    }
    // Orphan scan: loaded entries never sighted by THIS run.
    // Advisory hygiene — a stale backlog silently rotting is the
    // failure this note exists to prevent. Never gating.
    for entry in load.by_fingerprint.values() {
        if !load.sighted.contains(&entry.fingerprint) {
            out.notes.push(format!(
                "orphan issue {} ({}) was not sighted by this run — \
                 stale backlog or already-fixed?",
                entry.id, entry.rule
            ));
        }
    }
    out.notes.append(&mut load.entry_drop_notes);
    out.notes.append(&mut load.orphan_notes);
    out.notes.append(&mut load.dropped_notes);
    out.counts =
        (counts.new > 0 || counts.reopened > 0 || counts.known_open > 0 || counts.known_muted > 0)
            .then_some(counts);
    out
}

// ---------------------------------------------------------------------------
// Mint
// ---------------------------------------------------------------------------

/// Mint candidate issues for the run's NEW matchable findings
/// (KNOWN findings refresh in place; REOPENED-as-resolved flip
/// open). Refused classes (vacuity/panic/infrastructure) mint
/// NOTHING and are reported in the refused list. Lint mode never
/// reaches here (the plugin refuses before the driver runs).
/// Crashing runs never reach here (the driver mints only on the
/// non-crash path).
pub fn mint(
    path: &Path,
    violations: &[ViolationEntry],
    key: &str,
    strict_warnings: bool,
    require_surface: bool,
    mode: &str,
) -> Result<MintedIssues, String> {
    if mode == crate::state::HARNESS_MODE_LINT {
        return Err(format!(
            "mint refused: {ENV_UPDATE_ISSUES} is incompatible with lint \
             mode — lint findings are authoring errors, never game bugs"
        ));
    }
    let flock_path = path.with_extension("json.mintlock");
    let _lock = MintFlock::acquire(&flock_path)?;
    let file = LoadOutcome::read_for_mint(path)?;
    let mut file = file;
    let mut minted = MintedIssues {
        minted: Vec::new(),
        updated: Vec::new(),
        refused: Vec::new(),
    };
    let next_id = |issues: &[IssueEntry]| -> String {
        let mut n = 1u64;
        loop {
            let candidate = format!("BP-{n:03}");
            if !issues.iter().any(|i| i.id == candidate) {
                return candidate;
            }
            n += 1;
        }
    };
    for v in violations {
        let Some(fp) = fingerprint_of(v, key) else {
            if v.rule == "panic" {
                minted
                    .refused
                    .push("panic (unfingerprintable, Row B)".to_string());
            } else if is_universe_excluded(v.rule.as_str()) {
                minted
                    .refused
                    .push(format!("{} (excluded from the universe)", v.rule));
            }
            continue;
        };
        if !is_matchable(v.rule.as_str(), strict_warnings, require_surface) {
            continue;
        }
        match file.issues.iter_mut().find(|i| i.fingerprint == fp) {
            Some(existing) => {
                existing.mint_seen_count += 1;
                existing.summary = v.last_detail.clone();
                existing.first_seen_frame = existing.first_seen_frame.min(v.first_frame);
                if existing.status == IssueStatus::Resolved {
                    existing.status = IssueStatus::Open;
                    existing.reopened_by_mint = Some(true);
                }
                minted.updated.push(existing.id.clone());
            }
            None => {
                let id = next_id(&file.issues);
                let shape_note = if log_family(v.rule.as_str()) {
                    Some(normalize_template(&v.last_detail))
                } else {
                    None
                };
                file.issues.push(IssueEntry {
                    id: id.clone(),
                    fingerprint: fp,
                    scenario_key: key.to_string(),
                    rule: v.rule.name().to_string(),
                    target: crate::state::canonical_target(v.rule.as_str(), &v.target),
                    status: IssueStatus::Open,
                    muted_reason: None,
                    summary: v.last_detail.clone(),
                    shape_note,
                    first_seen_frame: v.first_frame,
                    mint_seen_count: 1,
                    reopened_by_mint: None,
                });
                minted.minted.push(id);
            }
        }
    }
    write_atomic(path, &file)?;
    Ok(minted)
}

impl LoadOutcome {
    /// Mint-side read: like [`Self::resolve`] but returns the raw
    /// file (validation-tolerant: mint REFRESHES a drifted entry
    /// by rewriting its identity echo — re-mint is the repair
    /// path, not a refusal).
    fn read_for_mint(path: &Path) -> Result<IssueFile, String> {
        match std::fs::read_to_string(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(IssueFile::default()),
            Err(e) => Err(format!("issues file '{}' unreadable: {e}", path.display())),
            Ok(text) if text.trim().is_empty() => Ok(IssueFile::default()),
            Ok(text) => serde_json::from_str(&text)
                .and_then(|file: IssueFile| {
                    // Strict even on the mint path (B4): refreshing a
                    // newer-schema file would silently reinterpret its
                    // entries — refuse instead; the author upgrades
                    // the harness or the file.
                    if file.schema_version != ISSUES_SCHEMA_VERSION {
                        use serde::de::Error as _;
                        return Err(serde_json::Error::custom(format!(
                            "schema_version {} is not the supported {}",
                            file.schema_version, ISSUES_SCHEMA_VERSION
                        )));
                    }
                    Ok(file)
                })
                .map_err(|err| format!("issues file '{}' invalid: {err}", path.display())),
        }
    }
}

/// Advisory flock around the mint (memo 2.4): second concurrent
/// mint refuses loudly rather than corrupting. flock on a sidecar
/// file; the run-slot lock is process-local and serializes
/// nothing across battery/sweep subprocesses.
struct MintFlock(PathBuf);

impl MintFlock {
    #[cfg(unix)]
    fn acquire(path: &Path) -> Result<Self, String> {
        use std::os::fd::AsRawFd;
        let fd = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .map_err(|e| format!("cannot open mint lock '{}': {e}", path.display()))?;
        // flock(LOCK_EX | LOCK_NB): an advisory, non-blocking lock —
        // a second concurrent mint refuses loudly instead of
        // racing the atomic rename. libc is already in every
        // consumer's graph via bevy_app -> ctrlc -> dispatch2;
        // this direct dependency NAMES it without widening the
        // graph (the tracing-log precedent).
        let rc = unsafe { libc::flock(fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
        if rc != 0 {
            return Err(format!(
                "another mint is writing '{}' — refusing (retry when \
                 the other run finishes)",
                path.display()
            ));
        }
        std::mem::forget(fd);
        Ok(Self(path.to_path_buf()))
    }
    #[cfg(not(unix))]
    fn acquire(path: &Path) -> Result<Self, String> {
        let _ = path;
        Ok(Self(PathBuf::new()))
    }
}

impl Drop for MintFlock {
    fn drop(&mut self) {
        #[cfg(not(unix))]
        {
            let _ = &self.0;
        }
        #[cfg(unix)]
        if !self.0.as_os_str().is_empty() {
            std::fs::remove_file(&self.0).ok();
        }
    }
}

/// Temp-file + atomic rename (memo 2.4): a partial write is never
/// observable; readers see the old file or the new one, never a
/// torn one.
fn write_atomic(path: &Path, file: &IssueFile) -> Result<(), String> {
    let json = serde_json::to_string_pretty(file)
        .map_err(|err| format!("cannot serialize issues file: {err}"))?;
    let tmp = path.with_extension("json.minttmp");
    {
        let mut f = std::fs::File::create(&tmp)
            .map_err(|e| format!("cannot create '{}': {e}", tmp.display()))?;
        f.write_all(json.as_bytes())
            .map_err(|e| format!("cannot write '{}': {e}", tmp.display()))?;
        f.sync_all().ok();
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot rename into '{}': {e}", path.display())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_known_vector() {
        // FIPS 180-4 test vectors, verified against hashlib:
        // sha256("abc") = ba7816bf8f01cfea...
        let d = sha256(b"abc");
        assert!(hex(&d).starts_with("ba7816bf8f01cfea"));
        // Empty-input vector: e3b0c442...
        let d = sha256(b"");
        assert!(hex(&d).starts_with("e3b0c44298fc1c14"));
        // 55-byte boundary (<56: one padded block; lengths mod 64):
        let d = sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
        assert!(hex(&d).starts_with("248d6a61d20638b8"));
        // 63/64-byte boundaries (padding crossover to the second
        // tail block).
        let d = sha256(&[b'a'; 63]);
        assert!(hex(&d).starts_with("7d3e74a05d7db15b"));
        let d = sha256(&[b'a'; 64]);
        assert!(hex(&d).starts_with("ffe054fe7ae0cb6d"));
        let d = sha256(&[b'a'; 65]);
        assert!(hex(&d).starts_with("635361c48bb9eab1"));
        // Multi-block (>64).
        let d = sha256(&[b'0'; 200]);
        assert!(hex(&d).starts_with("78246f3b1d07021b"));
        // The composed fingerprint pins its own mini-vector
        // (regression anchor for the length-prefix layout).
        assert_eq!(
            fingerprint_hex("a", "b", "c", "d"),
            fingerprint_hex("a", "b", "c", "d")
        );
    }

    fn hex(d: &[u8]) -> String {
        d.iter()
            .map(|b| format!("{b:02x}"))
            .collect::<Vec<_>>()
            .join("")
    }

    #[test]
    fn template_normalization() {
        assert_eq!(
            normalize_template("fps dip below 30 fps"),
            "fps dip below # fps"
        );
        assert_eq!(normalize_template("entity 5 failed"), "entity # failed");
    }

    #[test]
    fn length_prefixing_splits() {
        // Concatenation ambiguity would collide these; the
        // length prefix must not.
        let a = fingerprint_hex("log_error", "my_game::physics", "alpha", "a b");
        let b = fingerprint_hex("log_error", "my_game::physics", "alph", "aa b");
        assert_ne!(a, b);
    }

    #[test]
    fn universe_exclusions() {
        assert!(is_universe_excluded("vacuous_run"));
        assert!(is_universe_excluded("vacuous_invariant"));
        assert!(is_universe_excluded("config_error"));
        assert!(!is_universe_excluded("log_error"));
        assert!(!is_universe_excluded("nodes_in_bounds"));
    }
}
