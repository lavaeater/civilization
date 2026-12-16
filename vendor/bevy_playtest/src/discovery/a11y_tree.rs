//! Measured accessibility-tree dump: the tree a platform screen
//! reader (AccessKit consumer) would see, captured from the game's
//! ECS on the `ui_surface` recapture cadence and attached to the
//! playtest report as the additive `a11y_tree` field.
//!
//! Scope doctrine (memo `.local/a11y_tree_probe.md`): this is an
//! INFORMATIONAL measurement, not an oracle — no pass/fail verdict
//! is derived from it. It mirrors `bevy_winit`'s platform adapter
//! semantics wherever the two could disagree:
//!
//! - UNFILTERED ITERATION: the adapter walks every
//!   `AccessibilityNode` regardless of visibility, so a hidden
//!   button still reaches the platform tree and is still dumped
//!   here (with a disclosure note). `ui_surface`'s hidden-node
//!   EXCLUSION is deliberately not mirrored — the two report
//!   fields measure different things (platform tree vs actionable
//!   interactables).
//! - COMPONENTS, NOT THE ADAPTER'S NODES: `bevy_winit` assembles
//!   `AccessKit`s only when `AccessibilityRequested` is set
//!   (never in headless runs), so this dump reads the SOURCE
//!   `AccessibilityNode` components directly — the same data the
//!   adapter would forward.
//! - HIERARCHY VIA THE IMMEDIATE PARENT (bevy's platform-tree
//!   rule, bevy_a11y's doc + bevy_winit's adapter): a node's
//!   parent is its IMMEDIATE parent IF that parent carries
//!   `AccessibilityNode`; anything else makes the node an
//!   immediate child of the primary window (parent `null`,
//!   depth 0). No nearest-a11y-ancestor chaining — a
//!   restructured tree is a fabrication relative to the mission
//!   of screen-reader parity.
//! - GEOMETRY REUSED FROM `ui_surface`: window-space rects via
//!   `ComputedUiTargetCamera` + `physical_viewport_rect` — never
//!   accesskit's node-local centered bounds (those are
//!   parent-relative, not window space).
//!
//! Honesty bounds: the walk is census-neutral (`QueryState::
//! try_new` tolerance — bare worlds dump empty, not panic) and the
//! node list is capped ([`MAX_A11Y_TREE_NODES`]) with the exact
//! suppressed count disclosed (`truncated`), never silently
//! dropped. Absent entries prove nothing; `complete: false` marks
//! partial dumps.

use std::collections::{HashMap, HashSet};

use bevy_a11y::AccessibilityNode;
use bevy_ecs::entity::Entity;
use bevy_ecs::prelude::ChildOf;
use bevy_ecs::query::QueryState;
use bevy_ecs::world::World;
use bevy_math::Vec2;
use bevy_ui::prelude::{ComputedNode, ComputedUiTargetCamera, UiGlobalTransform};

use crate::discovery::ui_surface::Rect;
use serde::{Deserialize, Serialize};

/// Upper bound on dumped nodes (the `MAX_SURFACE_DELTA_NOTES`
/// bounding precedent applied to nodes): keeps pathological UI
/// trees (thousands of nodes) from bloating the report. The exact
/// suppressed count is disclosed via `truncated` — bounding is a
/// SIZE decision, never a silence decision.
pub const MAX_A11Y_TREE_NODES: usize = 512;

/// The shared empty-world note (both the unregistered-plugin path
/// and the zero-node world say the same thing, so consumers never
/// guess which emptiness they got).
const NO_NODES_NOTE: &str = "no accessibility nodes exist: bevy populates the tree only for \
     widgets (bevy_ui_widgets) and authored nodes — a count of 0 is what \
     a screen reader would also see";

/// One accessibility node as dumped. Field names follow
/// accesskit's vocabulary (`role`, `label`, ...) so the dump reads
/// like a platform-tree fragment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct A11yNodeInfo {
    /// Generational entity id (serialization requires the
    /// `bevy_ecs/serialize` feature, chained by `takeover`).
    pub entity: Entity,
    /// AccessKit role, the stable `Debug` variant name (e.g.
    /// `Button`, `Dialog`) — the platform vocabulary, not
    /// `ui_surface`'s widget-derived roles.
    pub role: String,
    /// Accessible name (accesskit `label`), if authored.
    pub label: Option<String>,
    /// Accessible description, if authored.
    pub description: Option<String>,
    /// Tri-state toggle, serialized as the Debug variant name:
    /// `True`, `False` or `Mixed`. `None` when the node carries
    /// no toggle state.
    pub toggled: Option<String>,
    /// The node's IMMEDIATE parent's entity IF that parent carries
    /// `AccessibilityNode`, `None` for window-level roots (a node
    /// whose immediate parent lacks the component attaches directly
    /// to the primary window, exactly as bevy's platform tree does
    /// — bevy_a11y's documented rule). This is the PARENT THE
    /// PLATFORM TREE USES, never a re-chained ancestor.
    pub parent: Option<Entity>,
    /// Depth counting a11y hops: window/root = 0, one a11y
    /// immediate parent = 1. UI-only layers do not increment
    /// depth (their descendants re-attach at window level).
    pub depth: u32,
    /// Direct a11y children (entities whose immediate parent is
    /// this node and that carry an AccessibilityNode).
    pub child_count: u32,
    /// Window-space rect (min/max corners, physical pixels),
    /// resolved with `ui_surface`'s target-camera geometry when the
    /// node also carries UI layout. `None` when not a UI node or
    /// geometry is not resolvable.
    pub rect: Option<Rect>,
}

/// The measured accessibility-tree snapshot attached to the
/// report's `a11y_tree` field.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct A11yTreeDump {
    /// Dumped nodes, ordered by entity index (deterministic).
    pub nodes: Vec<A11yNodeInfo>,
    /// Count of nodes with no accessibility ancestor.
    pub roots: usize,
    /// Largest a11y-chain depth among dumped nodes.
    pub depth_max: u32,
    /// Nodes suppressed past [`MAX_A11Y_TREE_NODES`]: the exact
    /// count, so bounding stays a size decision, never silence.
    pub truncated: usize,
    /// Disclosure notes (truncation, visibility inclusion,
    /// node-less games), bounded and honest.
    pub notes: Vec<String>,
    /// Whether the dump carries every accessibility node that
    /// existed: `false` iff `truncated > 0` (partial-dump
    /// semantics — absent entries prove nothing).
    pub complete: bool,
}

/// Walk the world's `AccessibilityNode` components and produce the
/// dump. Pure `fn(&World)`: no system state, no scheduling —
/// callable from any capture point. Census-neutral: a world with
/// no `AccessibilityNode` registration dumps empty with a note,
/// never panics (mirrors `ui_surface`'s `QueryState::try_new`
/// tolerance).
pub fn dump_a11y_tree(world: &World) -> A11yTreeDump {
    let mut dump = A11yTreeDump::default();

    // `QueryState::try_new` works from `&World` (immutable, safe).
    // `None` => AccessibilityNode not registered in this world
    // (the a11y plugin never ran): census-neutral emptiness.
    let Some(mut nodes_state) = QueryState::<(Entity, &AccessibilityNode)>::try_new(world) else {
        dump.notes.push(NO_NODES_NOTE.to_string());
        dump.complete = true;
        return dump;
    };
    let mut all: Vec<(Entity, &AccessibilityNode)> = nodes_state.iter(world).collect();
    drop(nodes_state);

    // Zero nodes (bespoke Node+Text UI): dump 0 with the honesty
    // note, never invent declarations the game did not author.
    if all.is_empty() {
        dump.notes.push(NO_NODES_NOTE.to_string());
        dump.complete = true;
        return dump;
    }

    // Sort by entity index for deterministic output (QueryState
    // iteration order is not contractual).
    all.sort_by_key(|(e, _)| e.index());
    let carried: HashSet<Entity> = all.iter().map(|(e, _)| *e).collect();

    // Parent/depth by bevy's IMMEDIATE-PARENT rule (the screen-reader
    // tree a platform consumer receives): a node's parent is its
    // immediate `ChildOf` target IF that target carries an
    // `AccessibilityNode`; anything else (no parent, or a non-a11y
    // immediate parent) makes the node an immediate child of the
    // primary window - parent `None`, depth 0. Chaining to a deeper
    // a11y ancestor would RESTRUCTURE the tree a screen reader sees
    // (review MAJOR-1, chair ruling: fix the walk, not the docs).
    let mut parent_of: HashMap<Entity, Entity> = HashMap::new();
    for (entity, _) in &all {
        if let Some(child_of) = world.get::<ChildOf>(*entity) {
            let parent = child_of.parent();
            if carried.contains(&parent) && parent != *entity {
                parent_of.insert(*entity, parent);
            }
        }
    }

    for (entity, node_comp) in &all {
        let node = &**node_comp;
        let parent = parent_of.get(entity).copied();
        // Depth = immediate-a11y-parent chain length. Visited set:
        // a malformed ChildOf cycle (only constructible by
        // overwriting the relationship component - bevy's spawn
        // paths cannot make one) must terminate, not spin to
        // overflow (review MINOR-2; 'cannot panic on exotic
        // worlds' holds for this loop too).
        let depth = match parent {
            None => 0,
            Some(mut ancestor) => {
                let mut hops = 1u32;
                let mut visited: HashSet<Entity> = HashSet::new();
                while let Some(up) = parent_of.get(&ancestor) {
                    if !visited.insert(ancestor) {
                        break;
                    }
                    hops = hops.saturating_add(1);
                    ancestor = *up;
                }
                hops
            }
        };
        let child_count = parent_of.values().filter(|p| **p == *entity).count() as u32;
        dump.nodes.push(A11yNodeInfo {
            entity: *entity,
            role: format!("{:?}", node.role()),
            label: node.label().map(str::to_string),
            description: node.description().map(str::to_string),
            toggled: node.toggled().map(|t| format!("{t:?}")),
            parent,
            depth,
            child_count,
            rect: resolve_window_rect(world, *entity),
        });
    }

    // Bounding: cap the node list, disclose the suppressed count.
    // Truncation keeps the low-entity-index prefix (stable), so
    // repeated captures are comparable.
    if dump.nodes.len() > MAX_A11Y_TREE_NODES {
        dump.truncated = dump.nodes.len() - MAX_A11Y_TREE_NODES;
        dump.nodes.truncate(MAX_A11Y_TREE_NODES);
        dump.notes.push(format!(
            "truncated: {} nodes suppressed past the {}-node cap \
             (lowest-entity-index kept); absent entries prove nothing",
            dump.truncated, MAX_A11Y_TREE_NODES
        ));
        dump.complete = false;
    } else {
        dump.complete = true;
    }

    // Aggregates over the DUMPED nodes (post-truncation honesty:
    // roots/depth describe exactly what shipped).
    dump.roots = dump.nodes.iter().filter(|n| n.parent.is_none()).count();
    dump.depth_max = dump.nodes.iter().map(|n| n.depth).max().unwrap_or(0);

    // Visibility disclosure: the platform adapter does not filter
    // hidden nodes, so neither does the dump — but the difference
    // vs `ui_surface` (which excludes them) must never be silent.
    // INHERITED visibility (the same definition ui_surface uses)
    // covers the most common real-world mechanism — an ancestor
    // hidden while the node's own flag stays Visible (review
    // MINOR-3); the node's own Visibility::Hidden alone does not
    // suffice.
    let any_hidden = dump.nodes.iter().any(|n| {
        world
            .get::<bevy_camera::visibility::InheritedVisibility>(n.entity)
            .is_some_and(|vis| !vis.get())
            || matches!(
                world.get::<bevy_camera::visibility::Visibility>(n.entity),
                Some(bevy_camera::visibility::Visibility::Hidden)
            )
    });
    if any_hidden {
        dump.notes.push(
            "hidden nodes are included: the platform tree (bevy_winit's \
             adapter) is unfiltered by visibility, so the dump mirrors it — \
             hidden does not mean off the tree"
                .to_string(),
        );
    }

    dump
}

/// Window-space rect for an entity, resolving UI layout with the
/// SAME geometry pipeline `ui_surface` uses:
/// `ComputedUiTargetCamera` -> camera `physical_viewport_rect`
/// offset + node translation +- half `ComputedNode` size. `None`
/// for non-UI entities (world-space a11y nodes have no window
/// rect) or unresolvable geometry — never a fabricated rect.
fn resolve_window_rect(world: &World, entity: Entity) -> Option<Rect> {
    let computed = world.get::<ComputedNode>(entity)?;
    let transform = world.get::<UiGlobalTransform>(entity)?;
    // No camera target: outside any UI viewport — no window rect.
    let camera_entity = world
        .get::<ComputedUiTargetCamera>(entity)
        .and_then(ComputedUiTargetCamera::get)?;
    let offset = world
        .get::<bevy_camera::prelude::Camera>(camera_entity)?
        .physical_viewport_rect()?
        .min
        .as_vec2();
    if computed.size() == Vec2::ZERO {
        return None;
    }
    let center = transform.affine().translation + offset;
    let half = computed.size() * 0.5;
    Some(Rect {
        min: center - half,
        max: center + half,
    })
}

// The RED-first contract twins live in tests/it/a11y_tree.rs.
