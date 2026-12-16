//! Provenance grades for the discovery IR ([`crate::discovery::surface::SurfaceEntry`]).
//!
//! A grade records HOW an entry earned its place in the surface —
//! which method vouched for it. It is deliberately orthogonal to
//! confidence: grades are the disagreement channel between methods
//! (a `Declared` entry the probes refute is a declared-but-dead
//! FINDING, not a silently-dropped entry; see
//! `crate::discovery::surface::DiscoveryFindingKind`).
//!
//! Only grades with a producer exist (today: the Leafwing reconcile's
//! declared and intent-tap tiers). A new producing method adds its
//! grade with it; serialized names are the contract, so never rename
//! one.
//!
//! Honest-claim discipline, grade by grade: each variant's docs say
//! what the grade ASSERTS and what it NEVER asserts. A grade that
//! gets quietly upgraded ("probe verified it, so it's live") is a
//! lying report.

use serde::{Deserialize, Serialize};

/// Canonical intent-tap stage names. The intent-tap producer (D1-d)
/// records WHERE along the input pipeline a tap was observed;
/// these constants are the closed vocabulary so serialized evidence
/// stays stable as more stages appear. More constants arrive with
/// their producers — [`Evidence::TapObserved`](crate::discovery::surface::Evidence::TapObserved)
/// carries the string verbatim.
pub const TAP_STAGE_MANAGER_PIPELINE: &str = "manager_pipeline";

/// How a [`SurfaceEntry`](crate::discovery::surface::SurfaceEntry)
/// earned its place in the discovered surface.
///
/// Wire format: snake_case (`declared`, `manager_pipeline_ok`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProvenanceGrade {
    /// Read from a declared binding source (Leafwing `InputMap`,
    /// bespoke resource). ASSERTS: the game code declares this
    /// binding. NEVER asserts: that the binding is live — a
    /// declared entry that never fires under the driver's presses is
    /// the declared-but-dead alarm channel, and mutation-harness
    /// negative controls test exactly that alarm.
    Declared,
    /// Intent-tap confirmed the manager pipeline fired (probe →
    /// `ActionState` action observed). ASSERTS: the driver's input
    /// reached the input manager and matched a binding — WIRING
    /// liveness, a localization grade. NEVER asserts game liveness:
    /// a wiring-forgotten binding fires the action with zero world
    /// effect. Effect-signature observation (attribution core, D2+)
    /// completes the triple-check; until then a tap-only verdict is
    /// reported with this grade, not promoted.
    ManagerPipelineOk,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grades_serialize_snake_case_as_the_roadmap_names_them() {
        // Wire vocabulary is contract: downstream tooling must never
        // see synonyms. Pin the bytes both ways for every grade.
        let expected = [
            (ProvenanceGrade::Declared, "declared"),
            (ProvenanceGrade::ManagerPipelineOk, "manager_pipeline_ok"),
        ];
        for (grade, wire) in expected {
            let json = serde_json::to_string(&grade).unwrap();
            assert_eq!(json, format!("\"{wire}\""), "{json}");
            let back: ProvenanceGrade = serde_json::from_str(&json).unwrap();
            assert_eq!(back, grade);
        }
    }

    #[test]
    fn tap_stage_constant_is_the_wire_name() {
        // The stage constant and the grade share the "manager
        // pipeline" vocabulary; the constant is what an
        // Evidence::TapObserved { stage } will carry once the D1-d
        // producer exists.
        assert_eq!(TAP_STAGE_MANAGER_PIPELINE, "manager_pipeline");
    }
}
