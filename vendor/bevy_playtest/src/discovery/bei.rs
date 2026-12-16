//! bevy_enhanced_input (BEI) declared tier — reader, intent-tap,
//! and reconcile, mirroring [`super::lw`]'s three-part structure.
//!
//! ZERO BEI DEPENDENCY: the harness never links
//! `bevy_enhanced_input`. Everything is read via
//! [`AppTypeRegistry`] from the game's OWN registrations, matched
//! by type-path prefix — the same pure-reflection doctrine as
//! [`super::lw`]. BEI's plugin registers its surfaces automatically
//! (runtime-proven: 49 types including `Binding`, `TriggerState`,
//! `ActionEvents`, `ActionMock`, `ActionValue`, `BindingOf`,
//! `ModKeys`, and the `ActionOf<C>`/`ContextActivity<C>`/
//! `ContextPriority<C>` generics land in the registry with no game
//! opt-in; `add_input_context::<C>().finish()` is what installs
//! them — headless Apps must call `finish()` themselves, a trap
//! pinned in `fixtures/known_answer/tests/
//! bei_reflection_contracts.rs`).
//!
//! 1. **Reader** ([`read_declared`]): enumerate every binding
//!    entity (`Binding` component) and walk UP the BSN graph —
//!    binding <- `BindingOf(Entity)` <- action <- `Name`(full
//!    action type path) <- `ActionOf<C>`(context entity). Rows are
//!    per (context, action) ENTITY pair with the binding census
//!    nested under each row; action type names are LABELS, never
//!    dedupe keys (a duplicate action instance is a second row —
//!    the T-BEI-1 dup arm). The NINE-VARIANT Binding census is
//!    complete (Keyboard, MouseButton, MouseMotion, MouseWheel,
//!    GamepadButton, GamepadAxis, AnyKey, Custom, None) — the walk
//!    never crashes on AnyKey/None. Tap/alarm ELIGIBILITY: only
//!    Keyboard/MouseButton with EMPTY `mod_keys`.
//! 2. **Intent-tap** ([`tap_manager_pipeline`]): per-frame,
//!    post-update, outside all schedules (never a scheduled
//!    system). BEI evaluates in `PreUpdate`
//!    (`EnhancedInputSystems::Prepare/Update/Apply/Trigger`), so
//!    the post-update `TriggerState` + `ActionEvents` of a frame
//!    describe THIS frame's presses. Tap credit is exact per
//!    binding per tick: a press observed and a firing observed
//!    must share the tick for the manager pipeline to be credited
//!    (`manager_pipeline_ok`, the same-tick window the T-BEI-2
//!    twin pins). WIRING liveness ONLY (see the discipline in
//!    [`super::lw`]).
//! 3. **Reconciliation** ([`reconcile`]): the `DeclaredButDead`
//!    alarm per the LOCKED single-conjunction spec (design memo
//!    `.local/design-bei-reader.md` §3.3, review rounds 1-2):
//!    fires IFF (binding is bare Keyboard/MouseButton with empty
//!    mod_keys) AND (neither the binding nor its action carries a
//!    condition beyond the implicit Down) AND (its canonical key
//!    did not fire via ANY action during the run — consume_input
//!    shadowing exclusion, deliberately over-inclusive) AND (the
//!    context was active at press time) AND (the driver pressed
//!    the key) AND (the action's `TriggerState` never reached
//!    `Fired`). Notes never escalate to alarms; chord-class,
//!    context-inactive and never-pressed bindings are notes.
//!
//! Sever mechanism for twins: `ActionMock { state: None, enabled:
//! true, span: MockSpan::Manual }` on the action entity sits
//! OUTSIDE every exclusion (mock.rs: "Bindings will be ignored
//! while mocked"; `Manual` because `Updates(n)` expiry would make
//! a twin pass vacuously on long sweeps).
//!
//! Condition/modifier visibility: BEI attaches conditions to
//! BINDINGS as well as actions (condition.rs:89; binding-level
//! evaluate first). The reader detects condition-carrying
//! bindings/actions by enumerating the GAME'S registered condition
//! types (registry paths under
//! `bevy_enhanced_input::condition::`) present as components on
//! the walked entities — custom/unregistered conditions are
//! invisible, which the v1 conservative arm absorbs: anything the
//! reader cannot positively classify as condition-free is
//! chord-class (notes, never alarms). False-alarm-free over
//! inclusive, deliberately.
//!
//! Gamepad/AnyKey/Custom/Motion/Wheel/None bindings are
//! enumerated-with-note and never alarm and never seed the
//! explorer key pool (a key-press model — memo N4). Mouse-button
//! names join the canonical MOUSE space via
//! [`normalize_mouse_button_name`] — never the key normalizer,
//! whose "left" spelling collides with ArrowLeft.

use bevy_ecs::entity::Entity;
use bevy_ecs::name::Name;
use bevy_ecs::prelude::World;
use bevy_ecs::reflect::AppTypeRegistry;
use bevy_ecs::reflect::ReflectComponent;
use bevy_ecs::world::EntityRef;
use bevy_reflect::enums::Enum;
use bevy_reflect::{PartialReflect, ReflectRef, TypeRegistry};

use crate::scenario::{normalize_key_name, normalize_mouse_button_name};

/// BEI's crate-rooted path anchors (the harness never links BEI;
/// these strings are the only coupling).
const BINDING_PATH: &str = "bevy_enhanced_input::binding::Binding";
const BINDING_OF_PATH: &str = "bevy_enhanced_input::binding::relationship::BindingOf";
const ACTION_OF_PREFIX: &str = "bevy_enhanced_input::action::relationship::ActionOf<";
const TRIGGER_STATE_PATH: &str = "bevy_enhanced_input::action::TriggerState";
const ACTION_EVENTS_PATH: &str = "bevy_enhanced_input::action::events::ActionEvents";
const ACTION_MOCK_PATH: &str = "bevy_enhanced_input::action::mock::ActionMock";
const CONTEXT_ACTIVITY_PREFIX: &str = "bevy_enhanced_input::context::ContextActivity<";
const CONDITION_MODULE_PREFIX: &str = "bevy_enhanced_input::condition::";

/// One declared binding, nested under its action row. Shapes the
/// nine-variant census ([`BeiBinding::kind`] is never crashed
/// on — AnyKey/None classify, they do not trip the walk).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BeiBinding {
    /// The binding entity. Unique per row set (identity within
    /// the action).
    pub binding_entity: Entity,
    /// Canonical key name (`"Space"`, `"KeyW"`, ...) for
    /// Keyboard/MouseButton bindings; `None` for ineligible kinds
    /// (motion/wheel/gamepad/custom/anykey/none). Joins the
    /// sweep/chaos canonical spaces.
    pub canonical_key_name: Option<String>,
    /// The enum variant kind (`"Keyboard"`, `"MouseButton"`,
    /// `"MouseMotion"`, `"MouseWheel"`, `"GamepadButton"`,
    /// `"GamepadAxis"`, `"AnyKey"`, `"Custom"`, `"None"`).
    pub kind: String,
    /// True when modded (non-empty `ModKeys`) or condition-decorated
    /// (binding- or action-level): expected misses on this binding
    /// are notes, never alarms (memo §3.3 clauses 1-2; round-1 D3,
    /// round-2 C1).
    pub chord_class: bool,
    /// Tap/alarm eligibility (bare Keyboard/MouseButton, empty
    /// mod_keys, no condition beyond the implicit Down at either
    /// level).
    pub eligible: bool,
}

/// One declared (context, action) row with its binding census.
///
/// Serializable so it can ride a `PlaytestReport` field out of
/// probe-child processes (same wire discipline as [`super::lw`]). `Entity`
/// serializes as its raw index+generation pair, which is stable
/// within a run — the rows are per-run evidence, never persisted
/// beyond the report.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BeiDeclaration {
    /// Full type path of the action's generic parameter, read from
    /// the action entity's `Name` component (BEI sets
    /// `Name::new(any::type_name::<A>())` in its require chain).
    /// A label, never a dedupe key.
    pub action_type_name: String,
    /// The context entity this action belongs to (BSN graph parent).
    /// Identity key component #1.
    pub context_entity: Entity,
    /// The action entity (BSN graph node). Identity key #2.
    pub action_entity: Entity,
    /// This action's declared bindings (the census; never empty for
    /// a real row — a bindingless action is not walked because the
    /// walk starts AT binding entities).
    pub bindings: Vec<BeiBinding>,
}

/// One frame's tap observation for one (context, action) pair —
/// the shape [`tap_manager_pipeline`] returns. Fresh rows each
/// call; run-wide accumulation is the driver's job (it absorbs
/// these into [`BeiRunStat`] via [`BeiTapStats::absorb_into`]).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BeiTapStats {
    /// Full action type path label (from `Name`).
    pub action_type_name: String,
    pub context_entity: Entity,
    pub action_entity: Entity,
    /// Wiring liveness for THIS frame: at least one declared
    /// binding's canonical key was pressed this frame AND the
    /// action fired this frame (state `Fired` or events FIRE/
    /// ONGOING). The same-tick window — a press on one tick and
    /// a firing on another never earns credit (T-BEI-2).
    pub manager_pipeline_ok: bool,
    /// Canonical key names of THIS action's declared bindings the
    /// driver pressed THIS frame (per-binding press evidence for
    /// the absorber).
    #[serde(default)]
    pub pressed_inputs: std::collections::BTreeSet<String>,
    /// The action fired THIS frame (either witness).
    pub fired_this_frame: bool,
    /// Context observed INACTIVE this frame (clause-4 note fuel).
    pub context_inactive_now: bool,
    /// Active `ActionMock` observed on the action this frame
    /// (sever evidence — annotates, never excludes; memo §3.3).
    pub mocked_now: bool,
}

/// Run-wide accumulated evidence for one (context, action) pair —
/// what [`reconcile`] consumes. The driver (or a test absorbing
/// frame rows) merges [`BeiTapStats`] observations into these.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BeiRunStat {
    /// Full action type path label (from `Name`).
    pub action_type_name: String,
    pub context_entity: Entity,
    pub action_entity: Entity,
    /// Canonical key names of declared bindings the driver was
    /// observed pressing at least once (memo clause 5 fuel).
    #[serde(default)]
    pub pressed_inputs: std::collections::BTreeSet<String>,
    /// Frames any declared binding was pressed.
    pub pressed_frames: u64,
    /// Frames the action fired under tap observation.
    pub fired_frames: u64,
    /// Sticky: the context entity was observed with an INACTIVE
    /// `ContextActivity` at any tapped frame (ContextUnverified
    /// evidence — a note grade, never an alarm).
    pub context_inactive_observed: bool,
    /// Sticky: the action entity carried an active `ActionMock` at
    /// any tapped frame (the alarm's sever surface — the twins
    /// sever through it; recorded as evidence, the alarm still
    /// evaluates, see [`reconcile`]).
    pub mocked_observed: bool,
}

impl BeiTapStats {
    /// Merge this frame observation into run-wide evidence.
    pub fn absorb_into(&self, run: &mut Vec<BeiRunStat>) {
        let idx = run
            .iter()
            .position(|r| {
                r.context_entity == self.context_entity && r.action_entity == self.action_entity
            })
            .unwrap_or_else(|| {
                run.push(BeiRunStat {
                    action_type_name: self.action_type_name.clone(),
                    context_entity: self.context_entity,
                    action_entity: self.action_entity,
                    pressed_inputs: Default::default(),
                    pressed_frames: 0,
                    fired_frames: 0,
                    context_inactive_observed: false,
                    mocked_observed: false,
                });
                run.len() - 1
            });
        let r = &mut run[idx];
        if !self.pressed_inputs.is_empty() {
            r.pressed_inputs.extend(self.pressed_inputs.iter().cloned());
            r.pressed_frames += 1;
        }
        if self.fired_this_frame {
            r.fired_frames += 1;
        }
        if self.context_inactive_now {
            r.context_inactive_observed = true;
        }
        if self.mocked_now {
            r.mocked_observed = true;
        }
    }
}

/// The key-ELIGIBLE declared key pool (memo §3.4, T-BEI-5):
/// canonical names of bare Keyboard/MouseButton bindings with
/// empty mod_keys, in deterministic reader row order. Motion/
/// wheel/gamepad/AnyKey/Custom/None and modded/chord-class
/// bindings never seed a key-press pool (memo N4: the bot is a
/// key-press model). Mouse buttons enter THEIR canonical space
/// ("left" et al) — a mouse press, not a key collision (the
/// key normalizer's "left" means ArrowLeft).
pub fn declared_key_pool(declared: &[BeiDeclaration]) -> Vec<String> {
    declared
        .iter()
        .flat_map(|row| row.bindings.iter())
        .filter(|b| b.eligible)
        .filter_map(|b| b.canonical_key_name.clone())
        .collect()
}

/// The chaos keyboard candidate pool with BEI seeding (T-BEI-5):
/// when the scenario authored NO `raw_surface` and the reader
/// published a non-empty declared pool, the pool REPLACES the
/// blind backbone fallback — the chaos bot starts from the
/// game's real intent surface. Authored surfaces stay
/// authoritative (§3.4 precedence: `raw_surface` wins over the
/// declared tier); an empty declared pool (game declares no
/// key-eligible bindings, or a bei-off build) keeps the
/// backbone. Pure function: byte-stable output.
pub fn chaos_key_candidates<'a>(
    authored: Option<&[&'a str]>,
    declared_pool: Option<&'a [String]>,
) -> Vec<&'a str> {
    match (authored, declared_pool) {
        (Some(keys), _) => keys.to_vec(),
        (None, Some(pool)) if !pool.is_empty() => pool.iter().map(String::as_str).collect(),
        _ => crate::scenario::BACKBONE_KEYS.to_vec(),
    }
}

/// The keys/mouse-buttons the driver effectively pressed THIS
/// frame (post-update `just_pressed` sets, canonical names).
/// Spans BOTH canonical spaces (keyboard and mouse) because BEI
/// declares mouse-button bindings as first-class eligible rows.
pub fn pressed_keys_this_frame(world: &World) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    if let Some(input) =
        world.get_resource::<bevy_input::ButtonInput<bevy_input::keyboard::KeyCode>>()
    {
        for code in input.get_just_pressed() {
            let raw = format!("{code:?}");
            if let Some(name) = normalize_key_name(&raw) {
                out.insert(name.to_string());
            }
        }
    }
    if let Some(input) =
        world.get_resource::<bevy_input::ButtonInput<bevy_input::mouse::MouseButton>>()
    {
        for button in input.get_just_pressed() {
            let raw = format!("{button:?}");
            if let Some(name) = normalize_mouse_button_name(&raw) {
                out.insert(name.to_string());
            }
        }
    }
    out
}

/// Read every declared (context, action) row with its binding
/// census from the game's BEI state via the BSN-graph walk.
/// Returns rows sorted deterministically
/// (context_entity, action_entity). Empty when the game does not
/// use (or has not yet spawned) BEI state.
pub fn read_declared(world: &World) -> Vec<BeiDeclaration> {
    let mut rows: Vec<(Entity, Entity, String, Vec<BeiBinding>)> = Vec::new();
    let Some(registry_arc) = world.get_resource::<AppTypeRegistry>() else {
        return Vec::new();
    };
    let registry = registry_arc.0.read();

    let (Some(binding_rc), Some(binding_of_rc)) = (
        component_data_for(&registry, BINDING_PATH),
        component_data_for(&registry, BINDING_OF_PATH),
    ) else {
        return Vec::new();
    };

    // Registered condition types (the game's OWN condition
    // registrations — everything BEI's plugin registers under
    // condition:: plus any customs the game added).
    let condition_paths: Vec<String> = registry
        .iter()
        .map(|r| r.type_info().type_path().to_string())
        .filter(|p| p.starts_with(CONDITION_MODULE_PREFIX))
        .collect();

    for entity_ref in world.iter_entities() {
        let Some(binding) = binding_rc.reflect(entity_ref) else {
            continue;
        };
        let Some(binding_of) = binding_of_rc.reflect(entity_ref) else {
            continue;
        };
        // BindingOf is a tuple STRUCT wrapping the action Entity.
        let ReflectRef::TupleStruct(t) = binding_of.reflect_ref() else {
            continue;
        };
        let Some(field) = t.field(0) else { continue };
        let Some(action_entity) = field.try_downcast_ref::<Entity>() else {
            continue;
        };
        let Some(action_ref) = world.get_entity(*action_entity).ok() else {
            continue;
        };
        let Some(action_type_name) = action_ref.get::<Name>().map(|n| n.to_string()) else {
            // Scope rule: an entity without a Name is not a
            // BEI action (or the graph is inconsistent) — skip.
            continue;
        };
        let (context_entity, action_conditioned) =
            action_owner(&registry, &condition_paths, &action_ref);
        let kind = match binding.reflect_ref() {
            ReflectRef::Enum(e) => e.variant_name().to_string(),
            _ => String::new(),
        };
        let (canonical_key_name, binding_modded) = canonical_name_from_binding(binding, &kind);
        let binding_conditioned = entity_conditioned(&registry, &condition_paths, &entity_ref);
        let chord_class = binding_modded
            || binding_conditioned
            || action_conditioned
            || canonical_key_name.is_none();
        let eligible = canonical_key_name.is_some()
            && !binding_modded
            && !binding_conditioned
            && !action_conditioned;
        let row = match rows
            .iter_mut()
            .find(|(ctx, act, _, _)| *ctx == context_entity && *act == *action_entity)
        {
            Some(row) => row,
            None => {
                rows.push((context_entity, *action_entity, action_type_name, Vec::new()));
                rows.last_mut().expect("just pushed")
            }
        };
        row.3.push(BeiBinding {
            binding_entity: entity_ref.id(),
            canonical_key_name,
            kind,
            chord_class,
            eligible,
        });
    }

    let mut out: Vec<BeiDeclaration> = rows
        .into_iter()
        .map(
            |(context_entity, action_entity, action_type_name, bindings)| BeiDeclaration {
                action_type_name,
                context_entity,
                action_entity,
                bindings,
            },
        )
        .collect();
    out.sort_by(|a, b| {
        (a.context_entity, a.action_entity).cmp(&(b.context_entity, b.action_entity))
    });
    for row in &mut out {
        row.bindings.sort_by_key(|b| b.binding_entity);
        row.bindings.dedup_by_key(|b| b.binding_entity);
    }
    out.dedup_by(|a, b| a.context_entity == b.context_entity && a.action_entity == b.action_entity);
    out
}

/// Resolve the action's owner context and condition status via
/// `ActionOf<C>` — the reflected registry component whose path
/// starts with `ActionOf<` for the GAME's context types. The
/// context ENTITY rides the reflected `entity` field; the context
/// TYPE NAME rides the generic parameter of the registration path
/// (round-1 review N1).
fn action_owner(
    registry: &TypeRegistry,
    condition_paths: &[String],
    action_ref: &EntityRef,
) -> (Entity, bool) {
    let mut context = action_ref.id(); // degenerate fallback: self
    for type_reg in registry.iter() {
        let path = type_reg.type_info().type_path();
        if !path.starts_with(ACTION_OF_PREFIX) {
            continue;
        }
        let Some(rc) = type_reg.data::<ReflectComponent>() else {
            continue;
        };
        let Some(value) = rc.reflect(action_ref) else {
            // This generic registration is not present on this
            // action; try the next registered context type.
            continue;
        };
        // ActionOf<C>: struct { entity: Entity, marker: ignored }.
        if let ReflectRef::Struct(s) = value.reflect_ref() {
            if let Some(field) = s.field("entity") {
                if let Some(owner) = field.try_downcast_ref::<Entity>() {
                    context = *owner;
                }
            }
            break;
        }
    }
    (
        context,
        entity_conditioned(registry, condition_paths, action_ref),
    )
}

/// Condition-carries check: any registered BEI condition component
/// present on the entity. Covers bindings AND actions alike (the
/// caller picks the entity; condition.rs:89 — conditions attach
/// to both). An AUTHORED `Down` component is treated as any other
/// condition (conservative: chord-class) — only the DEFAULT
/// evaluation (no component) is condition-free-equivalent.
fn entity_conditioned(
    registry: &TypeRegistry,
    condition_paths: &[String],
    entity_ref: &EntityRef,
) -> bool {
    for path in condition_paths {
        let Some(reg) = registry.get_with_type_path(path) else {
            continue;
        };
        let Some(rc) = reg.data::<ReflectComponent>() else {
            continue;
        };
        if rc.reflect(entity_ref).is_some() {
            return true;
        }
    }
    false
}

fn component_data_for(registry: &TypeRegistry, path: &str) -> Option<ReflectComponent> {
    registry
        .get_with_type_path(path)?
        .data::<ReflectComponent>()
        .cloned()
}

/// Canonical key name from a reflected `Binding`, plus whether the
/// binding is modded. Returns `(None, _)` for non-key kinds;
/// `(None, true)` for modded key bindings.
fn canonical_name_from_binding(binding: &dyn PartialReflect, kind: &str) -> (Option<String>, bool) {
    let ReflectRef::Enum(e) = binding.reflect_ref() else {
        return (None, false);
    };
    match kind {
        "Keyboard" => {
            let (key, modded) = enum_binding_parts(e, "key");
            let name = key
                .as_deref()
                .and_then(normalize_key_name)
                .map(str::to_string);
            (name, modded)
        }
        "MouseButton" => {
            let (button, modded) = enum_binding_parts(e, "button");
            let name = button
                .as_deref()
                .and_then(normalize_mouse_button_name)
                .map(str::to_string);
            (name, modded)
        }
        // MouseMotion, MouseWheel, GamepadButton, GamepadAxis,
        // AnyKey, Custom, None: enumerated-with-note only.
        _ => (None, false),
    }
}

/// Read a named field of a struct-variant Binding plus its
/// `mod_keys` emptiness. `Binding::Keyboard { key: KeyCode,
/// mod_keys: ModKeys }` — the key reflects as an enum whose
/// variant name IS the key spelling ("Space").
fn enum_binding_parts(e: &dyn Enum, field: &str) -> (Option<String>, bool) {
    let raw = e.field(field).map(|value| match value.reflect_ref() {
        // KeyCode reflects as an enum whose variant name IS
        // the key spelling ("Space", "KeyW", ...).
        ReflectRef::Enum(inner) => inner.variant_name().to_string(),
        _ => String::new(),
    });
    let modded = e
        .field("mod_keys")
        .map(|mk| bits_u8(mk).is_some_and(|bits| bits != 0))
        .unwrap_or(false);
    (raw, modded)
}

/// Read the inner `u8` of a bitflags-backed tuple-struct
/// (`ModKeys`, `ActionEvents`) via reflection. Returns `None` on
/// any unexpected shape — callers treat unknown as absent rather
/// than crashing (the census promise: never crash on exotic
/// bindings).
fn bits_u8(value: &dyn PartialReflect) -> Option<u8> {
    match value.reflect_ref() {
        ReflectRef::TupleStruct(t) => t.field(0).and_then(|f| f.try_downcast_ref::<u8>()).copied(),
        ReflectRef::Struct(s) => s
            .field_at(0)
            .and_then(|f| f.try_downcast_ref::<u8>())
            .copied(),
        _ => None,
    }
}

/// One frame's intent-tap observation pass: run AFTER
/// `app.update()` in the driver loop (outside all schedules, like
/// the digest recorder, so it never appears in the game's schedule).
///
/// Returns a fresh [`BeiTapStats`] row per declared (context,
/// action) pair — INCLUDING pairs never pressed (a never-pressed
/// action still gets a row with empty `pressed_inputs`; callers
/// wanting only evidence rows filter on it).
///
/// `manager_pipeline_ok` credits ONLY when a declared binding's
/// canonical key press and the action's firing coincide on THIS
/// frame (BEI evaluates in `PreUpdate`, so the post-update state
/// describes this frame's presses — the same-tick window the
/// T-BEI-2 twin pins). WIRING liveness ONLY: a credited action the
/// game ignores is a note, never an alarm (see [`reconcile`]).
pub fn tap_manager_pipeline(
    world: &World,
    pressed_this_frame: std::collections::BTreeSet<String>,
) -> Vec<BeiTapStats> {
    let declared = read_declared(world);
    let mut out = Vec::new();
    let Some(registry_arc) = world.get_resource::<AppTypeRegistry>() else {
        return out;
    };
    let registry = registry_arc.0.read();
    let Some(trigger_rc) = component_data_for(&registry, TRIGGER_STATE_PATH) else {
        return out;
    };
    let Some(events_rc) = component_data_for(&registry, ACTION_EVENTS_PATH) else {
        return out;
    };
    let mock_rc = component_data_for(&registry, ACTION_MOCK_PATH);
    let activity_rc = registry
        .iter()
        .find(|r| {
            r.type_info()
                .type_path()
                .starts_with(CONTEXT_ACTIVITY_PREFIX)
        })
        .and_then(|r| r.data::<ReflectComponent>().cloned());

    for decl in declared {
        // Press correlation: per-binding evidence, exact per tick.
        let mut pressed_inputs = std::collections::BTreeSet::new();
        for binding in &decl.bindings {
            if binding
                .canonical_key_name
                .as_ref()
                .is_some_and(|name| pressed_this_frame.contains(name))
            {
                pressed_inputs.insert(binding.canonical_key_name.clone().expect("checked above"));
            }
        }
        let mut fired_this_frame = false;
        let mut mocked_now = false;
        if let Ok(action_ref) = world.get_entity(decl.action_entity) {
            // Firing witness: TriggerState::Fired covers the
            // state; ActionEvents bits cover the Fired->Fired edge
            // (FIRE = 0b100, ONGOING = 0b010) the state alone
            // hides. Either counts; both read THIS frame's
            // post-update snapshot.
            if let Some(state) = trigger_rc.reflect(action_ref) {
                if let ReflectRef::Enum(e) = state.reflect_ref() {
                    if e.variant_name() == "Fired" {
                        fired_this_frame = true;
                    }
                }
            }
            if let Some(events) = events_rc.reflect(action_ref) {
                const FIRE: u8 = 0b100;
                const ONGOING: u8 = 0b010;
                if bits_u8(events).is_some_and(|bits| bits & (FIRE | ONGOING) != 0) {
                    fired_this_frame = true;
                }
            }
            // Sever evidence: an active ActionMock (enabled: true)
            // on the action entity. Annotates only — the alarm
            // still evaluates (memo §3.3).
            if let Some(mock) = mock_rc.as_ref().and_then(|rc| rc.reflect(action_ref)) {
                if let ReflectRef::Struct(s) = mock.reflect_ref() {
                    if let Some(enabled) = s.field("enabled") {
                        if enabled.try_downcast_ref::<bool>() == Some(&true) {
                            mocked_now = true;
                        }
                    }
                }
            }
        }
        // Context inactivity: clause-4 note fuel (memo §3.3).
        let mut context_inactive_now = false;
        if let Some(rc) = activity_rc.as_ref() {
            if let Ok(ctx_ref) = world.get_entity(decl.context_entity) {
                if let Some(activity) = rc.reflect(ctx_ref) {
                    if let ReflectRef::Struct(s) = activity.reflect_ref() {
                        if let Some(f) = s.field("active") {
                            if f.try_downcast_ref::<bool>() == Some(&false) {
                                context_inactive_now = true;
                            }
                        }
                    }
                }
            }
        }
        out.push(BeiTapStats {
            action_type_name: decl.action_type_name.clone(),
            context_entity: decl.context_entity,
            action_entity: decl.action_entity,
            manager_pipeline_ok: fired_this_frame && !pressed_inputs.is_empty(),
            pressed_inputs,
            fired_this_frame,
            context_inactive_now,
            mocked_now,
        });
    }
    out
}

/// Reconcile the declared tier against run-wide tap evidence: the
/// `DeclaredButDead` alarm per the locked single-conjunction
/// spec, plus chord-class/context coverage notes.
///
/// ALARM (memo §3.3, all six clauses required):
/// 1. binding eligible (bare Keyboard/MouseButton, empty
///    mod_keys);
/// 2. no condition beyond the implicit Down at binding or action
///    level (folded into `eligible` by the reader);
/// 3. the canonical key did NOT fire via ANY action during the
///    run (consume_input shadowing exclusion — over-inclusive:
///    a key that fired somewhere proves the pipeline carried it);
/// 4. the action's context was ACTIVE at press time (sticky
///    inactivity demotes to a ContextUnverified note);
/// 5. the driver pressed this binding's canonical key;
/// 6. the action never reached `Fired` across the run.
///
/// The sever twin (`ActionMock` with Manual span and enabled=true)
/// satisfies 1-6 by construction: bindings are ignored while
/// mocked, so 6 holds; the mock does not mark the binding
/// condition, modded, or the context inactive — clauses 1, 2, 4
/// hold; the driver's press supplies 5; and if the KEY fired via
/// some OTHER action, that action would be the one severed-free
/// — the twin binds the key exclusively to the mocked action, so
/// 3 holds.
pub fn reconcile(declared: &[BeiDeclaration], stats: &[BeiRunStat]) -> Vec<BeiFinding> {
    let mut findings = Vec::new();
    // Clause 3: keys that fired ANYWHERE (sticky per run).
    let fired_keys: std::collections::BTreeSet<&str> = stats
        .iter()
        .filter(|row| row.fired_frames > 0)
        .flat_map(|row| {
            declared
                .iter()
                .filter(|d| {
                    d.context_entity == row.context_entity && d.action_entity == row.action_entity
                })
                .flat_map(|d| d.bindings.iter())
                .filter_map(|b| b.canonical_key_name.as_deref())
        })
        .collect();

    for decl in declared {
        let Some(row) = stats.iter().find(|row| {
            row.context_entity == decl.context_entity && row.action_entity == decl.action_entity
        }) else {
            continue;
        };
        for binding in &decl.bindings {
            let Some(key) = binding.canonical_key_name.as_deref() else {
                continue;
            };
            if !row.pressed_inputs.contains(key) {
                continue; // clause 5: never pressed — no evidence.
            }
            if row.fired_frames > 0 {
                continue; // clause 6: it did fire.
            }
            if fired_keys.contains(key) {
                continue; // clause 3: key carried by another action.
            }
            if row.context_inactive_observed {
                // clause 4: context was not live at press time.
                findings.push(BeiFinding::ContextUnverified {
                    action: decl.action_type_name.clone(),
                    key: key.to_string(),
                });
                continue;
            }
            if !binding.eligible {
                // clauses 1-2: chord-class (modded/conditioned/
                // non-key) — a note, never an alarm.
                findings.push(BeiFinding::ChordClassMiss {
                    action: decl.action_type_name.clone(),
                    key: key.to_string(),
                    kind: binding.kind.clone(),
                });
                continue;
            }
            findings.push(BeiFinding::DeclaredButDead {
                action: decl.action_type_name.clone(),
                key: key.to_string(),
                mocked: row.mocked_observed,
            });
        }
    }
    findings
}

/// The reconcile's output grades (mirrors the lw findings' honesty
/// ladder: exactly one alarm grade, notes below it).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BeiFinding {
    /// The pressed binding's wiring never fired: alarm-grade.
    DeclaredButDead {
        action: String,
        key: String,
        /// Whether an active `ActionMock` was observed on the
        /// action (the sever evidence — the alarm fires either
        /// way; the flag surfaces DELIBERATE deadness for the
        /// report reader).
        mocked: bool,
    },
    /// Chord-class binding pressed and silent: note grade.
    ChordClassMiss {
        action: String,
        key: String,
        kind: String,
    },
    /// Context inactive at press time: note grade (memo Q1 —
    /// note-grade in v1, matching the lw.rs live-context
    /// precedent).
    ContextUnverified { action: String, key: String },
}

// ---------------------------------------------------------------------------
// Harness-side twins: T-BEI-3/T-BEI-4 (reconcile alarm matrix) and
// T-BEI-5 (explorer seeding). Synthetic declarations/stats, `reconcile`
// called directly — same doctrine as the lw.rs reconcile twins. RED
// recorded verbatim in `.local/red-twin-record-bei.md` (this batch was
// part of the committed-RED plan: the four committed fixture twins were
// compile-RED on the missing module; these harness-side twins pin the
// grades the fixture runs cannot reach without a driver).
#[cfg(test)]
mod tests {
    use super::*;

    fn ent(i: u32) -> Entity {
        // Synthetic entity ids: reconcile/pool logic keys on the
        // PAIR, never on real-world allocation. from_raw_u32 is
        // infallible for plain indices.
        Entity::from_raw_u32(i).unwrap()
    }

    fn decl(
        action: &str,
        context: u32,
        action_ent: u32,
        bindings: Vec<BeiBinding>,
    ) -> BeiDeclaration {
        BeiDeclaration {
            action_type_name: format!("t::{action}"),
            context_entity: ent(context),
            action_entity: ent(action_ent),
            bindings,
        }
    }

    fn kb(binding_ent: u32, key: &str, chord_class: bool, eligible: bool) -> BeiBinding {
        BeiBinding {
            binding_entity: ent(binding_ent),
            canonical_key_name: Some(key.to_string()),
            kind: "Keyboard".to_string(),
            chord_class,
            eligible,
        }
    }

    fn stat(
        action: &str,
        context: u32,
        action_ent: u32,
        pressed: &[&str],
        fired: u64,
        context_inactive: bool,
        mocked: bool,
    ) -> BeiRunStat {
        BeiRunStat {
            action_type_name: format!("t::{action}"),
            context_entity: ent(context),
            action_entity: ent(action_ent),
            pressed_inputs: pressed.iter().map(|s| s.to_string()).collect(),
            pressed_frames: pressed.len() as u64,
            fired_frames: fired,
            context_inactive_observed: context_inactive,
            mocked_observed: mocked,
        }
    }

    /// T-BEI-3 + T-BEI-4: the locked six-clause alarm conjunction.
    /// Alarms fire ONLY on the proven-dead arm; every exclusion
    /// demotes to a note or to silence. Both sides asserted
    /// OUTRIGHT (house lesson 1/3 — no "landed || finding"
    /// vacuity, no substring scans on liar text).
    #[test]
    fn reconcile_alarm_matrix() {
        let declared = vec![
            // Alive: pressed and fires.
            decl("Alive", 0, 10, vec![kb(1, "KeyJ", false, true)]),
            // T-BEI-3 sever: ActionMock Manual on the action; the
            // binding is bare/eligible, context live, key pressed,
            // never fired -> the ALARM arm, annotated mocked=true.
            decl("MockSevered", 0, 11, vec![kb(2, "KeyN", false, true)]),
            // Binding-level condition (C1): chord_class binding ->
            // note, never alarm.
            decl(
                "ConditionedBinding",
                0,
                12,
                vec![kb(3, "KeyO", true, false)],
            ),
            // Modded binding (Ctrl+Space class): chord-class note.
            decl("ModdedBinding", 0, 13, vec![kb(4, "Space", true, false)]),
            // Never pressed: no evidence, silence (clause 5).
            decl("NeverPressed", 0, 14, vec![kb(5, "KeyP", false, true)]),
            // Context inactive at press: ContextUnverified note (c4).
            decl("GatedContext", 0, 15, vec![kb(6, "KeyH", false, true)]),
        ];
        let stats = vec![
            stat("Alive", 0, 10, &["KeyJ"], 1, false, false),
            stat("MockSevered", 0, 11, &["KeyN"], 0, false, true),
            stat("ConditionedBinding", 0, 12, &["KeyO"], 0, false, false),
            stat("ModdedBinding", 0, 13, &["Space"], 0, false, false),
            stat("NeverPressed", 0, 14, &[], 0, false, false),
            stat("GatedContext", 0, 15, &["KeyH"], 0, true, false),
        ];
        let findings = reconcile(&declared, &stats);

        let alarm = findings
            .iter()
            .filter_map(|f| match f {
                BeiFinding::DeclaredButDead { action, mocked, .. } => {
                    Some((action.as_str(), *mocked))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            alarm,
            vec![("t::MockSevered", true)],
            "exactly one alarm: the mocked-severed pressed binding, \
             annotated mocked=true"
        );

        let notes = findings
            .iter()
            .filter(|f| !matches!(f, BeiFinding::DeclaredButDead { .. }))
            .collect::<Vec<_>>();
        assert_eq!(notes.len(), 3, "exactly the three note grades");
        assert!(notes.iter().any(|f| matches!(
            f,
            BeiFinding::ChordClassMiss { action, key, kind }
                if action == "t::ConditionedBinding"
                    && key == "KeyO" && kind == "Keyboard"
        )));
        assert!(notes.iter().any(|f| matches!(
            f,
            BeiFinding::ChordClassMiss { key, .. } if key == "Space"
        )));
        assert!(notes.iter().any(|f| matches!(
            f,
            BeiFinding::ContextUnverified { key, .. } if key == "KeyH"
        )));

        // Silence asserted outright: Alive, NeverPressed produce no
        // findings at all.
        assert!(findings.iter().all(|f| !{
            let (a, _) = match f {
                BeiFinding::DeclaredButDead { action, .. } => (Some(action.as_str()), ()),
                BeiFinding::ChordClassMiss { action, .. } => (Some(action.as_str()), ()),
                BeiFinding::ContextUnverified { action, .. } => (Some(action.as_str()), ()),
            };
            a == Some("t::Alive") || a == Some("t::NeverPressed")
        }));
    }

    /// T-BEI-4 consume_input shadowing: the key fired via ANOTHER
    /// action (sticky clause 3), so the silent action's pressed
    /// binding cannot alarm — and the FIRING action is credited
    /// (silence is lack of evidence, not suppression of truth).
    #[test]
    fn consume_input_shadowed_key_never_false_alarms() {
        let declared = vec![
            decl("Consumer", 0, 20, vec![kb(1, "KeyX", false, true)]),
            decl("ShadowedSibling", 0, 21, vec![kb(2, "KeyX", false, true)]),
        ];
        let stats = vec![
            stat("Consumer", 0, 20, &["KeyX"], 1, false, false),
            stat("ShadowedSibling", 0, 21, &["KeyX"], 0, false, false),
        ];
        let findings = reconcile(&declared, &stats);
        assert!(
            findings.is_empty(),
            "the consuming action's firing shadows the sibling: \
             clause-3 exclusion is sticky per-key, false-alarm-free"
        );
    }

    /// T-BEI-5: explorer seeding. The declared KEY-ELIGIBLE pool is
    /// exactly the bare key bindings (modded/conditioned/gamepad/
    /// motion/wheel/none never seed a key-press pool — memo N4),
    /// and the chaos candidates REPLACE the backbone only when no
    /// surface is authored and the pool is non-empty. Authoring
    /// precedence: `raw_surface` wins over the declared tier.
    #[test]
    fn explorer_seeding_draws_only_eligible_declared_keys() {
        let declared = vec![
            decl(
                "Eligibles",
                0,
                30,
                vec![
                    kb(1, "KeyW", false, true),
                    kb(2, "Space", false, true),
                    // Modded: eligible=false, chord_class=true.
                    kb(3, "Space", true, false),
                ],
            ),
            decl(
                "Ineligibles",
                0,
                31,
                vec![
                    // Bare keyboard with a binding-level condition.
                    kb(4, "KeyZ", true, false),
                    // Non-key kinds: canonical_key_name None.
                    BeiBinding {
                        binding_entity: ent(5),
                        canonical_key_name: None,
                        kind: "MouseWheel".to_string(),
                        chord_class: false,
                        eligible: false,
                    },
                ],
            ),
        ];
        let pool = declared_key_pool(&declared);
        assert_eq!(pool, vec!["KeyW".to_string(), "Space".to_string()]);
        // Deduped? The pool may hold duplicates if two actions bind
        // the same key — chaos sampling does not care (it samples
        // uniformly), so the pool is ROW-FAITHFUL, not deduped.
        // Pin that too: two eligible rows both contribute.
        let declared_dup = vec![
            decl("A", 0, 40, vec![kb(1, "KeyW", false, true)]),
            decl("B", 0, 41, vec![kb(2, "KeyW", false, true)]),
        ];
        assert_eq!(
            declared_key_pool(&declared_dup),
            vec!["KeyW".to_string(), "KeyW".to_string()]
        );
    }

    /// T-BEI-5 precedence: authored surface beats declared pool;
    /// empty declared pool keeps the backbone; declared pool with
    /// no authored surface replaces the backbone. Deterministic
    /// (byte-stable) output.
    #[test]
    fn chaos_candidate_precedence() {
        let backbone: Vec<&str> = crate::scenario::BACKBONE_KEYS.to_vec();
        let pool = vec!["KeyW".to_string(), "Space".to_string()];

        // Authored wins.
        let authored: Vec<&str> = vec!["KeyK"];
        assert_eq!(
            chaos_key_candidates(Some(authored.as_slice()), Some(pool.as_slice())),
            vec!["KeyK"]
        );
        // No authoring + non-empty pool: the pool.
        let out = chaos_key_candidates(None, Some(pool.as_slice()));
        assert_eq!(out, vec!["KeyW", "Space"]);
        // No authoring + empty pool: the backbone.
        assert_eq!(chaos_key_candidates(None, Some(&[])), backbone);
        // No authoring + no reader (bei-off build): the backbone.
        assert_eq!(chaos_key_candidates(None, None), backbone);
        // Byte-stable across calls.
        assert_eq!(
            chaos_key_candidates(None, Some(pool.as_slice())),
            chaos_key_candidates(None, Some(pool.as_slice()))
        );
    }
}
