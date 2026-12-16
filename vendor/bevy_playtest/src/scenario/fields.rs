//! Which invariant fields belong to which rules.
//!
//! `Invariant` is one flat struct shared by every rule, so a field that
//! belongs to one rule parses fine on any other and would then be
//! silently ignored. [`OWNED`] lists every field that only some rules
//! use, with its owners; [`foreign_field_errors`] rejects such a field
//! on any other rule. A new rule family adds its fields here.
//!
//! Fields shared by many rules (selectors, `path`, `check`, `value`,
//! `window_s`, the driver fields, bounds) are checked by each rule's own
//! validation, which knows whether it requires, allows or rejects them.

use super::Invariant;
use crate::enums::InvariantRule as R;

/// Fields owned by some rules only, with their owners, in the order
/// their errors are reported. The JSON name is used (`drop`, not
/// `drop_amount`).
const OWNED: &[(&str, &[R])] = &[
    // tolerance is shared: DTC's compositional slack, growing_since's
    // jitter guard, declared_reset's restore slack, tracks' band.
    (
        "tolerance",
        &[
            R::GrowingSince,
            R::DeclaredReset,
            R::Tracks,
            R::DerivedTransformConsistency,
        ],
    ),
    ("grace_frames", &[R::DerivedTransformConsistency]),
    ("exclude_components", &[R::DerivedTransformConsistency]),
    ("min_distance_from", &[R::SpawnSafety]),
    ("spawn_only", &[R::SpawnSafety]),
    ("variant_any", &[R::StructureClearance]),
    ("margin_component", &[R::StructureClearance]),
    ("margin_path", &[R::StructureClearance]),
    ("spatial_frame", &[R::PairwiseSeparation]),
    // The driver fields are shared grammar, unlocked per rule by that
    // rule's validation; `driver` is entity_stagnation's mode switch.
    ("watch_path", &[R::EntityStagnation]),
    ("leaf_where", &[R::EntityStagnation]),
    ("driver", &[R::EntityStagnation]),
    ("sampling_s", &[R::EntityStagnation]),
    ("radius", &[R::OccupancyCap]),
    ("cap", &[R::OccupancyCap]),
    // warn_only is not a generic posture knob: eventually_enters is the
    // one rule whose finding is a positive obligation an author may
    // want on the record without the teeth.
    ("order_selector", &[R::EventuallyEnters]),
    ("warn_only", &[R::EventuallyEnters]),
    // eventually_enters shares the box type (judged for entry instead of
    // absence), but not allow_if: exempting an entity from "must enter"
    // is just un-selecting it.
    ("region", &[R::ForbiddenRegion, R::EventuallyEnters]),
    ("allow_if", &[R::ForbiddenRegion]),
    ("anchor_selector", &[R::EntityContainment]),
    ("anchor_half_extents", &[R::EntityContainment]),
    ("must_stay", &[R::EntityContainment]),
    ("arm_above", &[R::Response]),
    ("drop", &[R::Response]),
    ("signal_path", &[R::DeclaredReset]),
    ("restore_to", &[R::DeclaredReset]),
    ("leader_selector", &[R::Tracks]),
    ("follower_selector", &[R::Tracks]),
    ("leader_path", &[R::Tracks]),
    ("follower_path", &[R::Tracks]),
    ("action", &[R::ActionEffect]),
    ("scoped_to", &[R::ActionEffect]),
    ("observable", &[R::ActionEffect]),
    ("ambient", &[R::ActionEffect]),
    ("ambient_reference", &[R::ActionEffect]),
];

/// Whether `inv` sets the field named `field` (a name from [`OWNED`]).
fn is_set(inv: &Invariant, field: &str) -> bool {
    match field {
        "tolerance" => inv.tolerance.is_some(),
        "grace_frames" => inv.grace_frames.is_some(),
        "exclude_components" => !inv.exclude_components.is_empty(),
        "min_distance_from" => inv.min_distance_from.is_some(),
        "spawn_only" => inv.spawn_only.is_some(),
        "variant_any" => inv.variant_any.is_some(),
        "margin_component" => inv.margin_component.is_some(),
        "margin_path" => inv.margin_path.is_some(),
        "spatial_frame" => inv.spatial_frame.is_some(),
        "watch_path" => inv.watch_path.is_some(),
        "leaf_where" => inv.leaf_where.is_some(),
        "driver" => inv.driver.is_some(),
        "sampling_s" => inv.sampling_s.is_some(),
        "radius" => inv.radius.is_some(),
        "cap" => inv.cap.is_some(),
        "order_selector" => inv.order_selector.is_some(),
        "warn_only" => inv.warn_only.is_some(),
        "region" => inv.region.is_some(),
        "allow_if" => inv.allow_if.is_some(),
        "anchor_selector" => inv.anchor_selector.is_some(),
        "anchor_half_extents" => inv.anchor_half_extents.is_some(),
        "must_stay" => inv.must_stay.is_some(),
        "arm_above" => inv.arm_above.is_some(),
        "drop" => inv.drop_amount.is_some(),
        "signal_path" => inv.signal_path.is_some(),
        "restore_to" => inv.restore_to.is_some(),
        "leader_selector" => inv.leader_selector.is_some(),
        "follower_selector" => inv.follower_selector.is_some(),
        "leader_path" => inv.leader_path.is_some(),
        "follower_path" => inv.follower_path.is_some(),
        "action" => inv.action.is_some(),
        "scoped_to" => inv.scoped_to.is_some(),
        "observable" => inv.observable.is_some(),
        "ambient" => inv.ambient.is_some(),
        "ambient_reference" => inv.ambient_reference.is_some(),
        _ => unreachable!("field {field} is not in OWNED"),
    }
}

/// "a", "a and b", "a, b and c".
fn and_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

/// One error per group of fields `inv` sets but its rule does not own,
/// grouped by owners: "invariant 't': 'radius', 'cap' are not supported
/// by pairwise_separation — these fields belong to occupancy_cap only".
pub(super) fn foreign_field_errors(inv: &Invariant) -> Vec<String> {
    let mut groups: Vec<(&[R], Vec<String>)> = Vec::new();
    for &(field, owners) in OWNED {
        if owners.contains(&inv.rule) || !is_set(inv, field) {
            continue;
        }
        let quoted = format!("'{field}'");
        match groups.iter_mut().find(|(o, _)| *o == owners) {
            Some((_, fields)) => fields.push(quoted),
            None => groups.push((owners, vec![quoted])),
        }
    }
    groups
        .into_iter()
        .map(|(owners, fields)| {
            let one = fields.len() == 1;
            let owners: Vec<String> = owners.iter().map(ToString::to_string).collect();
            format!(
                "invariant '{}': {} {} not supported by {} — {} to {} only",
                inv.name,
                fields.join(", "),
                if one { "is" } else { "are" },
                inv.rule,
                if one {
                    "this field belongs"
                } else {
                    "these fields belong"
                },
                and_list(&owners),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field in OWNED is one `is_set` knows (it panics otherwise).
    #[test]
    fn every_owned_field_is_checkable() {
        let inv: Invariant = serde_json::from_value(serde_json::json!({
            "name": "t", "rule": "nodes_in_bounds"
        }))
        .unwrap();
        for (field, _) in OWNED {
            assert!(!is_set(&inv, field));
        }
    }

    #[test]
    fn foreign_fields_group_by_owner() {
        let inv: Invariant = serde_json::from_value(serde_json::json!({
            "name": "t", "rule": "pairwise_separation",
            "radius": 2.0, "cap": 5, "region": {"center": [0.0, 0.0, 0.0], "half_extents": [1.0, 1.0, 1.0]}
        }))
        .unwrap();
        assert_eq!(
            foreign_field_errors(&inv),
            [
                "invariant 't': 'radius', 'cap' are not supported by pairwise_separation \
                 — these fields belong to occupancy_cap only",
                "invariant 't': 'region' is not supported by pairwise_separation \
                 — this field belongs to forbidden_region and eventually_enters only",
            ]
        );
    }
}
