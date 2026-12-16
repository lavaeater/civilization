//! Unconsumed-messages audit (rider H): a game-owned `Message`
//! channel the game WRITES but nothing reads — dead wiring between
//! systems (the internal analogue of declared-but-dead input
//! bindings).
//!
//! INFORMATIONAL by design (the probe verdict, see the oracle
//! spec): the structural read is sound, but observer-held and
//! exclusive-held consumption is INVISIBLE in bevy 0.20 (observer
//! systems are `pub(crate)` in bevy_ecs, and an exclusive system's
//! runtime reads are opaque), so a "nothing reads this channel"
//! claim can only be made fail-OPEN: whenever the world carries an
//! observer, a non-driver exclusive system, or a read-all system,
//! per-channel findings are WITHHELD and exactly one
//! `unconsumed_messages_blind` memo discloses why plus the
//! candidate channel names. Promotion to gating is a later owner
//! ruling on real-game evidence (kickflip/camelback/overmind
//! seats are the natural validators).
//!
//! MECHANISM (all bevy_ecs-0.20.1 receipts):
//! - Channels: every registered `Messages<T>` wrapper RESOURCE
//!   whose INNER type is game-owned (the census's
//!   `MESSAGES_RESOURCE_PREFIX` spelling + `is_engine_type` filter
//!   — every wrapper path starts `bevy_ecs::`, so ownership
//!   filters the inner type; src/discovery/census.rs:319/:267).
//! - Writers: a system whose access set holds the WRITE bit on
//!   the wrapper's `ComponentId`. `MessageWriter<T>` is
//!   `ResMut<Messages<T>>` inside (src/message/message_writer.rs:
//!   30) and `Access::add_write` sets the READ bit too
//!   (src/query/access.rs:294-297) — the audit's central soundness
//!   fact: a WRITER'S OWN READ BIT MUST NOT ACQUIT its channel;
//!   the consumption signal is read-WITHOUT-write (a reader, be it
//!   a `MessageReader<T>` or plain `Res<Messages<T>>`, holds no
//!   write bit).
//! - End of run, whole-run judgment: writes and reads are
//!   structural access declarations, not runtime observations, so
//!   "written on frame 0, first read on frame 40" is live wiring
//!   by construction — a channel with ANY reader system anywhere
//!   in ANY initialized schedule is consumed, never flagged.
//! - Blindness (fail-open withholds, one disclosure memo):
//!   ANY observer not provably engine-owned (observer param access
//!   is `pub(crate)`, unreadable from outside bevy_ecs); ANY non-driver
//!   exclusive system (`&mut World` may read any channel at
//!   runtime); ANY read-all access (`Query<EntityRef>`-class);
//!   ANY uninitialized non-driver schedule (its systems' access
//!   sets were never computed); masked component names (channel
//!   classification needs readable names — graph-wide property,
//!   the captures `NamesMasked` precedent). Engine MACHINERY is
//!   exempt by exact/prefixed name (the census's
//!   `ENGINE_DRIVER_NAMES` list): the driver systems
//!   (`Main::run_main`, `FixedMain::run_fixed_main`,
//!   `message_update_system` — present in every App) and the
//!   KNOWN engine observers — bare `App::new()` +
//!   `TransformPlugin` already carries
//!   `ValidateParentHasComponentPlugin<GlobalTransform>`'s
//!   observer (bevy_transform-0.20.1 src/plugins.rs:25 ->
//!   bevy_app-0.20.1 src/hierarchy.rs:46-55), verified empirically;
//!   its system name is PUBLIC (`Observer::system_name()`,
//!   distributed_storage.rs:353) so engine-owned observers are
//!   exempt by name prefix and every OTHER observer (game code,
//!   masked, dynamic-runner, initializing) still blinds.
//! - Known residual hole (documented, absorbed by the
//!   informational tier): run-CONDITION-held reads are drained
//!   into `pub(super)` executor storage at schedule build time
//!   (bevy_ecs src/schedule/schedule.rs:1678 mem::take in
//!   update_schedule) and are unreadable post-build. A condition
//!   holding `Res<Messages<T>>`-class access on an otherwise
//!   read-less body would hide a real consumer. Whole-run
//!   informational findings tolerate this class of false
//!   positive; promoting to gating would not (it would need a
//!   capture-time census of run conditions, out of this slice's
//!   detour budget). The SAME tier absorbs
//!   `Commands::write_message` command WRITERS: the queued
//!   command writes the channel at flush time through exclusive
//!   world access (bevy_ecs-0.20.1 src/system/commands/
//!   command.rs:313-318 `world.resource_mut::<Messages<M>>`) and
//!   carries NO system access bit, so a game whose only writer
//!   is a command is invisible to the audit as a writer. Such a
//!   channel falls to the reader-side verdict and stays silent;
//!   informational-tier tolerance, and the same promotion bar.
//!
//! ZERO-TAINT by construction: the walk reads schedules and
//! component metadata, registers/spawns/inserts nothing
//! (`systems_with_access`, `Access::has_read/has_write`,
//! `Components::get_info` — pure queries).

use bevy_app::App;
use bevy_ecs::prelude::Schedules;
use bevy_ecs::query::Access;
use bevy_ecs::system::SystemAccess;
use bevy_ecs::world::World;

use crate::discovery::census::{
    is_engine_type, ENGINE_DRIVER_NAMES, MASKED_NAME_SENTINEL, MESSAGES_RESOURCE_PREFIX,
};

// `ENGINE_DRIVER_NAMES` is imported from `census` (the single
// authoritative list; see its doc comment there). Masked builds
// degrade to treating the drivers as ordinary exclusive systems,
// i.e. BLINDING the audit: fail-open, never fail-closed.

/// System-name PREFIXES of engine-owned OBSERVERS the harness's
/// own app graphs provably carry (NOT an exhaustive census of
/// bevy-internal `add_observer` sites in the 0.20.1 graph:
/// bevy_extract's SyncWorldPlugin, bevy_input_focus,
/// bevy_scene, bevy_ui's widget interaction observers and
/// bevy_pbr's light observers are also engine-owned but absent
/// here — an app carrying one of those gets an extra blind
/// memo, which is fail-SAFE, merely noisy; none of them appear
/// in the harness's headless test apps). A bare
/// `App::new()` + `TransformPlugin` world carries
/// `ValidateParentHasComponentPlugin<GlobalTransform>`'s
/// observer, so WITHOUT this exemption the informational audit
/// would memoize EVERY realistic run instead of ever judging a
/// channel. Anything absent from this list — game observers,
/// masked-name builds (the DebugName sentinel), dynamic runners
/// ("<system is initializing>") — still blinds: fail-open.
const ENGINE_OBSERVER_NAME_PREFIXES: &[&str] = &[
    // bevy_app::hierarchy::validate_parent_has_component<C> (added by
    // ValidateParentHasComponentPlugin<C>; TransformPlugin adds it for
    // GlobalTransform — bevy_app-0.20.1 src/hierarchy.rs:46-55).
    "bevy_app::hierarchy::validate_parent_has_component<",
    // bevy_app::propagate::on_r_inserted<C, F, R> / on_r_removed<...>
    // (bevy_propagate::PropagatePlugin).
    "bevy_app::propagate::on_r_inserted<",
    "bevy_app::propagate::on_r_removed<",
];

/// One candidate channel's verdict inputs, resolved from world
/// metadata.
#[derive(Debug)]
pub(crate) struct ChannelAccess {
    /// Readable inner type path (`game::events::Whack`).
    pub(crate) inner_type: String,
    /// Any system in any initialized schedule holds the write bit
    /// on the wrapper's ComponentId.
    pub(crate) written: bool,
    /// Any system holds read-WITHOUT-write on it (the consumption
    /// signal).
    pub(crate) consumed: bool,
}

/// Which schedules blinded the walk, for the disclosure memo.
#[derive(Debug, Default)]
pub(crate) struct Blindness {
    pub(crate) observers: bool,
    pub(crate) exclusive_system: bool,
    pub(crate) read_all: bool,
    pub(crate) uninitialized_schedule: bool,
    pub(crate) masked_names: bool,
}

impl Blindness {
    pub(crate) fn any(&self) -> bool {
        self.observers
            || self.exclusive_system
            || self.read_all
            || self.uninitialized_schedule
            || self.masked_names
    }

    /// Prose reasons for the memo, in a stable order.
    fn reasons(&self) -> Vec<&'static str> {
        let mut r = Vec::new();
        if self.observers {
            r.push(
                "a non-engine observer is present (observer access sets are private in bevy 0.20)",
            );
        }
        if self.exclusive_system {
            r.push("an exclusive system is present (it may read any channel at runtime)");
        }
        if self.read_all {
            r.push("a read-all system is present (it may observe any channel)");
        }
        if self.uninitialized_schedule {
            r.push("at least one non-driver schedule was never initialized (its systems' access is invisible)");
        }
        if self.masked_names {
            r.push("component names are masked in this build (channels cannot be classified)");
        }
        r
    }
}

/// Whether a system's access reads the channel WITHOUT writing it
/// — the consumption signal. Belt-and-braces: `add_write` implies
/// the read bit (access.rs:294-297), so the intended split is
/// strictly `has_read && !has_write`; checking `has_read` first
/// keeps the intent legible and future-proof.
fn access_consumes(access: &Access, cid: bevy_ecs::component::ComponentId) -> bool {
    access.has_read(cid) && !access.has_write(cid)
}

/// Classify one resource-component name as a game-owned message
/// channel: `Ok(Some(inner_path))` for `Messages<game::Type>`,
/// `Ok(None)` for everything else (non-channel resources, engine-
/// owned channels — every wrapper path starts `bevy_ecs::`, so the
/// ownership filter applies to the INNER type only; the census
/// `game_message_channels` spelling), and `Err(())` when the name
/// is masked (masking is graph-wide; the captures
/// `classify_resource_components` precedent — the caller turns
/// that into blindness).
fn classify_channel_name(name: &str) -> Result<Option<&str>, ()> {
    if name == MASKED_NAME_SENTINEL {
        return Err(());
    }
    if let Some(inner) = name.strip_prefix(MESSAGES_RESOURCE_PREFIX) {
        let inner = inner.strip_suffix('>').unwrap_or(inner);
        if !is_engine_type(inner) {
            return Ok(Some(inner));
        }
    }
    Ok(None)
}

/// Enumerate every registered game-owned message channel's
/// ComponentId + inner path (see [`classify_channel_name`]).
fn game_channels(world: &World) -> Result<Vec<(bevy_ecs::component::ComponentId, String)>, ()> {
    let mut out = Vec::new();
    for (id, _entity) in world.resource_entities().iter() {
        let Some(info) = world.components().get_info(id) else {
            continue;
        };
        let name: &str = &info.name();
        match classify_channel_name(name) {
            Err(()) => return Err(()),
            Ok(Some(inner)) => out.push((id, inner.to_string())),
            Ok(None) => {}
        }
    }
    Ok(out)
}

/// The whole-run audit: one access verdict per game-owned channel
/// plus any blindness, computed from the POST-RUN world (every
/// schedule that ran is initialized by then; schedules that never
/// ran are counted as blindness when they hold non-driver systems).
///
/// Pure read; registers nothing (zero-taint).
pub(crate) fn audit(app: &App) -> (Vec<ChannelAccess>, Blindness) {
    let world = app.world();
    let mut blindness = Blindness::default();

    // Observer blindness: any observer not provably engine-owned
    // hides EVERY per-channel finding (an observer closure may
    // read any channel beside its trigger param, and observer
    // param access is `pub(crate)` in bevy 0.20). Engine-owned observers
    // are exempt by PUBLIC system name (`Observer::system_name()`
    // — `ENGINE_OBSERVER_NAME_PREFIXES`); masked names and
    // initializing dynamic runners are NOT exempt (fail-open).
    for e in world.iter_entities() {
        if let Some(observer) = world.get::<bevy_ecs::observer::Observer>(e.id()) {
            let name = observer.system_name().to_string();
            if !ENGINE_OBSERVER_NAME_PREFIXES
                .iter()
                .any(|prefix| name.starts_with(prefix))
            {
                blindness.observers = true;
            }
        }
    }

    let channels = match game_channels(world) {
        Ok(c) => c,
        Err(()) => {
            // Masked build: no channel classification is possible.
            blindness.masked_names = true;
            return (Vec::new(), blindness);
        }
    };

    let mut written: Vec<bool> = vec![false; channels.len()];
    let mut consumed: Vec<bool> = vec![false; channels.len()];

    let Some(schedules) = world.get_resource::<Schedules>() else {
        // No schedule graph at all: nothing can read OR write;
        // every WRITTEN channel would be dead — but a world with
        // no Schedules cannot have writer systems either (writes
        // come from systems), so every written flag stays false
        // and the audit finds nothing. No blindness needed.
        return (Vec::new(), blindness);
    };

    for (_label, schedule) in schedules.iter() {
        let Ok(systems) = schedule.systems_with_access() else {
            // Uninitialized schedule: its systems may include a
            // consumer. Names are readable pre-initialization —
            // driver-only uninitialized schedules (FixedMain on
            // apps with no fixed work) hide nothing.
            if schedule.graph().systems.iter().any(|(_k, system, _c)| {
                !ENGINE_DRIVER_NAMES.contains(&system.name().to_string().as_str())
            }) {
                blindness.uninitialized_schedule = true;
            }
            continue;
        };
        for (_key, swa) in systems {
            let name = swa.system().name();
            let name: &str = &name;
            let is_engine_driver = ENGINE_DRIVER_NAMES.contains(&name);
            match swa.access() {
                SystemAccess::Exclusive => {
                    if !is_engine_driver {
                        blindness.exclusive_system = true;
                    }
                }
                SystemAccess::Shared(filtered) => {
                    let access = filtered.combined_access();
                    if access.has_read_all() || access.has_write_all() {
                        blindness.read_all = true;
                        continue;
                    }
                    for (idx, (cid, _inner)) in channels.iter().enumerate() {
                        if access.has_write(*cid) {
                            written[idx] = true;
                        }
                        if access_consumes(access, *cid) {
                            consumed[idx] = true;
                        }
                    }
                }
                SystemAccess::None => {}
            }
        }
    }

    let verdicts = channels
        .into_iter()
        .zip(written)
        .zip(consumed)
        .map(|(((cid, inner_type), written), consumed)| {
            let _ = cid;
            ChannelAccess {
                inner_type,
                written,
                consumed,
            }
        })
        .collect();
    (verdicts, blindness)
}

/// Prose reasons helper exposure for the driver's memo.
pub(crate) fn blindness_reasons(b: &Blindness) -> Vec<String> {
    b.reasons().iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifier_accepts_game_channels_only() {
        // Game-owned: kept, inner path extracted.
        assert_eq!(
            classify_channel_name(
                "bevy_ecs::message::messages::Messages<it::unconsumed_messages::HsDeadSignal>"
            )
            .ok()
            .flatten(),
            Some("it::unconsumed_messages::HsDeadSignal")
        );
        // Engine-owned inner type (the engine prefix applies INSIDE
        // the brackets): not a game channel.
        assert_eq!(
            classify_channel_name(
                "bevy_ecs::message::messages::Messages<bevy_input::keyboard::KeyboardInput>"
            )
            .ok()
            .flatten(),
            None
        );
        // Harness-owned inner type: the digest's `bevy_` prefix
        // filter intentionally excludes `bevy_playtest::` paths
        // too (harness-injected channels are not gameplay).
        assert_eq!(
            classify_channel_name(
                "bevy_ecs::message::messages::Messages<bevy_playtest::driver::RunState>"
            )
            .ok()
            .flatten(),
            None
        );
        // Non-channel resource.
        assert_eq!(
            classify_channel_name("bevy_ecs::schedule::schedule::Schedules")
                .ok()
                .flatten(),
            None
        );
        // Masked name: graph-wide poison.
        assert!(classify_channel_name(MASKED_NAME_SENTINEL).is_err());
    }

    #[test]
    fn engine_observer_prefixes_match_real_names() {
        // Verified empirically against bevy 0.20.1
        // (App::new() + TransformPlugin):
        // `Observer::system_name()` of
        // ValidateParentHasComponentPlugin<GlobalTransform>.
        let name = "bevy_app::hierarchy::validate_parent_has_component<bevy_transform::components::global_transform::GlobalTransform>";
        assert!(ENGINE_OBSERVER_NAME_PREFIXES
            .iter()
            .any(|p| name.starts_with(p)));
        // A game observer must NOT match.
        let game = "it::unconsumed_messages::some_observer_system";
        assert!(!ENGINE_OBSERVER_NAME_PREFIXES
            .iter()
            .any(|p| game.starts_with(p)));
        // Dynamic-runner placeholder must NOT match (fail-open).
        let initializing = "<system is initializing>";
        assert!(!ENGINE_OBSERVER_NAME_PREFIXES
            .iter()
            .any(|p| initializing.starts_with(p)));
    }
}
