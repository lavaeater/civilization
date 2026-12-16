//! Measured entity-to-pixel projection: every interactive-world
//! entity (a `Sprite`, `Text2d`, `Mesh2d` or `Mesh3d` carrier)
//! projected to the screen-space center and AABB rect in PHYSICAL
//! pixels of the chosen camera, captured on the `ui_surface`
//! recapture cadence and attached to the playtest report as the
//! additive `entities_on_screen` field. The 2D-world counterpart
//! to `ui_surface`'s declared-widget enumeration (mirrors
//! bevy_mcp_harness's screen-position feature).
//!
//! Scope doctrine (informational measurement, not an oracle - no
//! pass/fail verdict is derived from it):
//!
//! - MARKER PREDICATE: an entity qualifies if it carries any of
//!   the four engine renderable markers. That is the smallest
//!   principled "interactive-world thing" predicate bevy offers:
//!   every 2D/3D game object a harness could interact with draws
//!   through one of these. `GlobalTransform` is required by each
//!   of them, so every candidate has geometry. Bevy `Camera`,
//!   `bevy_ui` nodes, lights and harness probes are excluded by
//!   construction (no marker) or by the `HarnessInjected` filter.
//! - UNFILTERED ITERATION: hidden entities are still projected
//!   (geometry is an observable fact, not an actionability
//!   claim; the same unfiltered doctrine the a11y-tree dump
//!   uses); any hidden candidate is disclosed in `notes`.
//! - CAMERA PICK: bevy has no "primary camera" marker, so the dump
//!   documents its own deterministic rule: among ACTIVE cameras
//!   with a resolvable viewport, the LOWEST `Camera.order` wins
//!   (bevy's own draw-arbitration key, `sort_cameras`), ties
//!   broken by ascending entity index; harness-injected probe
//!   cameras are excluded. The winning camera's entity id and
//!   the count of eligible cameras are disclosed (`camera`,
//!   `cameras_eligible`), so a consumer can detect an ambiguous
//!   world rather than guess.
//! - GEOMETRY REUSE: the ui_surface camera-correction pipeline
//!   doctrine (`src/discovery/ui_surface.rs`): `world_to_viewport`
//!   yields LOGICAL window coordinates (the viewport rect's
//!   origin is already folded in by bevy's
//!   `world_to_viewport_core`, bevy_camera-0.20.1 camera.rs:540);
//!   physical pixels = logical * `RenderTargetInfo.scale_factor`.
//!   Centers/rects come from the entity's engine-maintained `Aabb`
//!   (`VisibilitySystems::CalculateBounds` populates it for all
//!   four marker classes), transformed by `GlobalTransform` and
//!   projected corner-wise: EVERY Aabb corner is projected
//!   through the camera and min/max is taken in screen space,
//!   so rotated footprints stay enclosed and tight.
//!
//! Honesty bounds: census-neutral (`QueryState::try_new`
//! tolerance - bare worlds dump empty, never panic), no camera
//! means entries carry `null` geometry with a disclosure note
//! (never a silent empty list, never fabricated pixels), and the
//! list is capped ([`MAX_ENTITIES_ON_SCREEN`]) with the exact
//! suppressed count disclosed (`truncated`), never silently
//! dropped. Absent entries prove nothing; `complete: false`
//! marks partial dumps.

use bevy_camera::primitives::Aabb;
use bevy_camera::Camera;
use bevy_ecs::entity::Entity;
use bevy_ecs::query::{QueryState, With, Without};
use bevy_ecs::world::World;
use bevy_transform::components::GlobalTransform;

use crate::discovery::ui_surface::Rect;
use crate::injected::HarnessInjected;
use serde::{Deserialize, Serialize};
/// Upper bound on dumped entities (the `MAX_A11Y_TREE_NODES`
/// bounding precedent, halved: world entities outnumber a11y
/// nodes in practice): keeps pathological scenes (tens of
/// thousands of sprites) from bloating the report. The exact
/// suppressed count is disclosed via `truncated` - bounding is a
/// SIZE decision, never a silence decision.
pub const MAX_ENTITIES_ON_SCREEN: usize = 256;

/// The shared no-camera note (the dump refuses to pretend: with
/// no camera, geometry is unanswerable, and saying so beats an
/// empty list that reads as "nothing on screen").
const NO_CAMERA_NOTE: &str =
    "no camera: no active camera with a resolvable viewport existed at capture, \
     so every entity's geometry is null (positions were not measured, not zero)";

const TRUNCATED_NOTE_PREFIX: &str = "truncated:";

/// One projected entity. Field names follow `ui_surface`'s
/// `Interactable` vocabulary (`entity`, `center`, `rect`) so the
/// two report fields read side by side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntityOnScreen {
    /// Generational entity id (serialization requires the
    /// `bevy_ecs/serialize` feature, chained by `takeover`).
    pub entity: Entity,
    /// `Name` component, if the entity carries one.
    pub name: Option<String>,
    /// Which marker class admitted the entity: `mesh3d`,
    /// `sprite`, `text2d` or `mesh2d` (fixed precedence when an
    /// entity carries several; `sprite` outranks the `Mesh2d`
    /// quad `SpriteMeshPlugin` injects, mirroring bevy's own
    /// `calculate_bounds_2d` dominance rules).
    pub class: String,
    /// Screen-space center in physical pixels, if a camera
    /// resolved and the point is inside the camera's frustum.
    /// `None` when no camera resolved (disclosed in notes) or
    /// the projection fell outside the frustum.
    pub center: Option<bevy_math::Vec2>,
    /// Screen-space AABB rect (min/max corners, physical
    /// pixels), from the engine-maintained `Aabb`. `None` under
    /// the same conditions as `center`, or when the entity has no
    /// computed `Aabb` (e.g. `NoFrustumCulling` opt-outs).
    pub rect: Option<Rect>,
}

/// The measured entity-projection snapshot attached to the
/// report's `entities_on_screen` field.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitiesOnScreenDump {
    /// Projected entities, ordered by entity index
    /// (deterministic).
    pub entities: Vec<EntityOnScreen>,
    /// The camera that produced the geometry (entity id of the
    /// winner of the documented lowest-order pick), `null` when
    /// none resolved.
    pub camera: Option<Entity>,
    /// How many active cameras were eligible at capture -
    /// more than one means the pick is an arbitration the
    /// consumer should know about.
    pub cameras_eligible: usize,
    /// Entities suppressed past [`MAX_ENTITIES_ON_SCREEN`]: the
    /// exact count, so bounding stays a size decision, never
    /// silence.
    pub truncated: usize,
    /// Disclosure notes (truncation, camera absence/arbitration).
    pub notes: Vec<String>,
    /// Whether the dump carries every qualifying entity:
    /// `false` iff `truncated > 0` (partial-dump semantics -
    /// absent entries prove nothing).
    pub complete: bool,
}

/// Project one interactive-world entity to the screen, reusing
/// the ui_surface camera-correction doctrine: `world_to_viewport`
/// already folds the viewport origin into LOGICAL window coords
/// (bevy_camera-0.20.1 camera.rs:540-568), so physical pixels are
/// logical * `RenderTargetInfo.scale_factor`.
fn project_world_point(
    camera: &Camera,
    camera_transform: &GlobalTransform,
    world_point: bevy_math::Vec3,
) -> Option<bevy_math::Vec2> {
    let scale = camera.target_scaling_factor()?;
    let logical = camera
        .world_to_viewport(camera_transform, world_point)
        .ok()?;
    Some(logical * scale)
}

/// Walk the world's renderable-marker entities and produce the
/// dump. Pure `fn(&World)`: no system state, no scheduling -
/// callable from any capture point. Census-neutral: a world with
/// no marker registration dumps empty, never panics (mirrors
/// `ui_surface`'s and `a11y_tree`'s `QueryState::try_new`
/// tolerance).
pub fn dump_entities_on_screen(world: &World) -> EntitiesOnScreenDump {
    let mut dump = EntitiesOnScreenDump {
        complete: true,
        ..Default::default()
    };

    // Marker carriers, census-neutral per class. An entity
    // qualifying via several markers keeps the highest-precedence
    // class. `SpriteMeshPlugin` inserts a `Mesh2d` quad into every
    // `Sprite` entity (bevy_sprite_render-0.20.1 sprite_mesh/mod.rs:59-78),
    // and bevy's own bounds queries treat the `Sprite` as dominant
    // (`calculate_bounds_2d`'s mesh branch is `Without<Sprite>`,
    // bevy_sprite-0.20.1 lib.rs:113-118) - so `sprite` ranks ABOVE
    // `mesh2d`; a genuine `Mesh3d` outranks the injected quad.
    let class_of = |world: &World, e: Entity| -> Option<&'static str> {
        if world.get::<bevy_mesh::Mesh3d>(e).is_some() {
            Some("mesh3d")
        } else if world.get::<bevy_sprite::Sprite>(e).is_some() {
            Some("sprite")
        } else if world.get::<bevy_sprite::Text2d>(e).is_some() {
            Some("text2d")
        } else if world.get::<bevy_mesh::Mesh2d>(e).is_some() {
            Some("mesh2d")
        } else {
            None
        }
    };

    // The entity universe: union of the four marker queries.
    let mut candidates: Vec<Entity> = Vec::new();
    {
        if let Some(mut state) = QueryState::<Entity, With<bevy_sprite::Sprite>>::try_new(world) {
            for entity in state.iter(world) {
                candidates.push(entity);
            }
            drop(state);
        }
        if let Some(mut state) = QueryState::<Entity, With<bevy_sprite::Text2d>>::try_new(world) {
            for entity in state.iter(world) {
                candidates.push(entity);
            }
            drop(state);
        }
        if let Some(mut state) = QueryState::<Entity, With<bevy_mesh::Mesh2d>>::try_new(world) {
            for entity in state.iter(world) {
                candidates.push(entity);
            }
            drop(state);
        }
        if let Some(mut state) = QueryState::<Entity, With<bevy_mesh::Mesh3d>>::try_new(world) {
            for entity in state.iter(world) {
                candidates.push(entity);
            }
            drop(state);
        }
    }
    candidates.sort_unstable_by_key(|e| e.index());
    candidates.dedup();

    // Harness probes (probe cameras, capture avatars) are not
    // game state in any enumeration - the injected.rs doctrine.
    let injected: std::collections::HashSet<Entity> =
        match QueryState::<Entity, With<HarnessInjected>>::try_new(world) {
            Some(mut state) => {
                let set: std::collections::HashSet<Entity> = state.iter(world).collect();
                drop(state);
                set
            }
            None => Default::default(),
        };

    // Camera pick: the documented rule - active, resolvable
    // viewport, non-injected; lowest `order` wins (bevy's own
    // draw-arbitration key, `sort_cameras`), ties by ascending
    // entity index.
    let mut chosen: Option<(Entity, isize, u32, &Camera, &GlobalTransform)> = None;
    let mut eligible = 0usize;
    if let Some(mut cameras) =
        QueryState::<(Entity, &Camera, &GlobalTransform), Without<HarnessInjected>>::try_new(world)
    {
        for (entity, camera, cam_transform) in cameras.iter(world) {
            if !camera.is_active || camera.physical_viewport_size().is_none() {
                continue;
            }
            eligible += 1;
            if chosen.as_ref().is_none_or(|(_, order, idx, _, _)| {
                (camera.order, entity.index().index()) < (*order, *idx)
            }) {
                chosen = Some((
                    entity,
                    camera.order,
                    entity.index().index(),
                    camera,
                    cam_transform,
                ));
            }
        }
        drop(cameras);
    }

    let (camera_entity, camera, camera_transform) = match chosen {
        Some((entity, _, _, camera, cam_transform)) => {
            (Some(entity), Some(camera), Some(cam_transform))
        }
        None => {
            dump.notes.push(NO_CAMERA_NOTE.to_string());
            (None, None, None)
        }
    };
    dump.camera = camera_entity;
    dump.cameras_eligible = eligible;
    if eligible > 1 {
        dump.notes.push(format!(
            "camera arbitration: {eligible} active cameras eligible; picked the lowest order"
        ));
    }

    let mut hidden_present = false;
    let mut frustum_out = 0usize;
    let mut missing_aabb = 0usize;
    for entity in candidates {
        if injected.contains(&entity) {
            continue;
        }
        let Some(class) = class_of(world, entity) else {
            // Candidate came from a marker whose registration
            // disappeared mid-iteration - impossible in a frozen
            // &World; skip defensively.
            continue;
        };

        let name = world
            .get::<bevy_ecs::name::Name>(entity)
            .map(|n| n.as_str().to_string());
        let global = world.get::<GlobalTransform>(entity);

        if let Some(vis) = world.get::<bevy_camera::visibility::Visibility>(entity) {
            if *vis == bevy_camera::visibility::Visibility::Hidden {
                hidden_present = true;
            }
        }

        let (center, rect) = match (camera, camera_transform, global) {
            (Some(camera), Some(camera_transform), Some(global)) => {
                let aabb_center: bevy_math::Vec3 = world
                    .get::<Aabb>(entity)
                    .map(|a| a.center.into())
                    .unwrap_or_default();
                let world_center = global.transform_point(aabb_center);
                let center = project_world_point(camera, camera_transform, world_center);
                // ALL-corners projection: every Aabb corner goes
                // through the camera and min/max is taken in
                // screen space (T-EOS-10). Under a rotated
                // GlobalTransform the min/max corner pair alone
                // yields a rect neither tight nor enclosing.
                let rect = world.get::<Aabb>(entity).and_then(|aabb| {
                    let min: bevy_math::Vec3 = aabb.min().into();
                    let max: bevy_math::Vec3 = aabb.max().into();
                    let mut screen_min: Option<bevy_math::Vec2> = None;
                    let mut screen_max: Option<bevy_math::Vec2> = None;
                    for dx in [min.x, max.x] {
                        for dy in [min.y, max.y] {
                            for dz in [min.z, max.z] {
                                let corner =
                                    global.transform_point(bevy_math::Vec3::new(dx, dy, dz));
                                let px = project_world_point(camera, camera_transform, corner)?;
                                screen_min = Some(match screen_min {
                                    None => px,
                                    Some(cur) => cur.min(px),
                                });
                                screen_max = Some(match screen_max {
                                    None => px,
                                    Some(cur) => cur.max(px),
                                });
                            }
                        }
                    }
                    match (screen_min, screen_max) {
                        (Some(min), Some(max)) => Some(Rect { min, max }),
                        _ => None,
                    }
                });
                (center, rect)
            }
            _ => (None, None),
        };

        if camera.is_some() && world.get::<Aabb>(entity).is_none() {
            missing_aabb += 1;
        }
        if camera.is_some() && rect.is_none() {
            frustum_out += 1;
        }

        dump.entities.push(EntityOnScreen {
            entity,
            name,
            class: class.to_string(),
            center,
            rect,
        });
    }

    if hidden_present {
        dump.notes.push(
            "hidden entities included: geometry is an observable fact, \
             not an actionability claim"
                .to_string(),
        );
    }
    // Null-geometry reasons ride the notes (the no-camera /
    // truncation disclosure doctrine): every case of an entry
    // with null rect/center carries its reason here.
    if missing_aabb > 0 {
        dump.notes.push(format!(
            "null geometry: {missing_aabb} entr{} had no computed Aabb \
             (bounds systems not run or opted out); their rect is null",
            if missing_aabb == 1 { "y" } else { "ies" }
        ));
    }
    if frustum_out > 0 {
        dump.notes.push(format!(
            "null geometry: {frustum_out} entr{} fell outside the picked \
             camera's frustum; their rect/center is null",
            if frustum_out == 1 { "y" } else { "ies" }
        ));
    }

    // Bounding: cap the list, disclose the suppressed count.
    // Truncation keeps the low-entity-index prefix (stable), so
    // repeated captures are comparable.
    if dump.entities.len() > MAX_ENTITIES_ON_SCREEN {
        dump.truncated = dump.entities.len() - MAX_ENTITIES_ON_SCREEN;
        dump.entities.truncate(MAX_ENTITIES_ON_SCREEN);
        dump.notes.push(format!(
            "{TRUNCATED_NOTE_PREFIX} {} entities suppressed past the {}-entity cap \
             (lowest-entity-index kept); absent entries prove nothing",
            dump.truncated, MAX_ENTITIES_ON_SCREEN
        ));
        dump.complete = false;
    }

    dump
}
