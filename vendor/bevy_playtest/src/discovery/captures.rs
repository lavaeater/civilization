//! Scenario-authored captures — the walkthrough build's engine
//! (`screen` feature).
//!
//! A scenario authors `captures: [{ frame, tag, caption, ... }]`;
//! this engine fulfills them: for each capture a harness-owned
//! capture CAMERA renders the game's view into a private offscreen
//! `Image` at the trigger (plus settle) frame, the readback lands
//! asynchronously, and the engine persists it as a PNG under a
//! run-indexed outdir and records the row in the report and the
//! manifest. Walkthrough evidence cannot silently vanish: a capture
//! that never lands is a GATING `capture_unfulfilled` finding
//! (D6a), and a landed capture that is near-uniform and matches
//! the capture camera's effective clear color trips the GATING
//! `capture_clear_trap` tripwire (D5) unless the author opts out
//! with `expect_clear`.
//!
//! # Design (memo-locked, round-2 READY)
//!
//! - **Rig extension, not a sibling (D2)**: one capture wire, one
//!   sink, one pending map — the screen-liveness rig owns the
//!   observer and the between-tick drain discipline; this engine
//!   discriminates its pending entries by PURPOSE (liveness
//!   sample vs authored capture) and takes PRECEDENCE over the
//!   liveness cadence (NG-4: an authored capture never waits for
//!   a liveness sample to finish; per-target one-in-flight is
//!   preserved because the two purposes use DISTINCT targets).
//!   An authored capture request is STICKY (D2-ii): on skip it
//!   re-attempts next tick until served; a slow GPU may delay an
//!   authored capture, it may never silently drop one.
//! - **Capture-camera contract (D3)**: the game camera is cloned
//!   (full `EntityCloner` clone, minus the `RenderTarget` which
//!   is replaced) into a fresh entity carrying
//!   `RenderTarget::Image` FROM BIRTH — clone-at-spawn makes the
//!   camera `is_added()` on its first pass so `camera_system`
//!   computes `target_info` immediately (mutating an existing
//!   camera's `RenderTarget` does NOT reliably trigger the
//!   recompute — the bevy_mcp_harness scar). The clone is tagged
//!   [`HarnessInjected`] so it stays out of every census and
//!   camera-sensitive oracle query.
//! - **Selection rule (R2)**: run lazily at the FIRST authored
//!   need. Exactly one game camera ⇒ take it. Else the
//!   highest-`order` camera targeting a window; ties at the top
//!   order ⇒ the capture is unfulfilled with the candidate list
//!   named — never a guess.
//! - **Triggers**: `frame` (+`settle_frames`) fires at the
//!   authored absolute tick; `on_transition` fires when a
//!   reflected resource's field (reflect-compared value; an
//!   absent `from`/`to` matches any) transitions, on EVERY
//!   occurrence (multi-fire, D5a), with a settle countdown per
//!   occurrence. **`on_event`** (fast-follow, memo-locked) fires
//!   when a registered `Messages<T>` channel's wrapper resource
//!   `changed`-tick advances since the previous frame - the
//!   M1-GENERIC poll (name resolved at LOAD against registered
//!   resource component names; NO Reflect on `T`; tick-delta the
//!   ONLY observable, P2).
//! - **Persistence (D6/R1)**: PNG via the `image` crate directly
//!   (upstream `save_to_disk` requires an AssetServer; the
//!   driver-loop context has none), written ATOMICALLY (temp
//!   file + rename inside the run outdir — a crash mid-write can
//!   leave an orphan temp file, never a truncated PNG mistaken
//!   for evidence). The manifest `captures.json` is written at
//!   finish, rows sorted by requested frame. Outdirs are
//!   run-indexed exclusive-create (`<root>/<scenario>/<n>/`) so
//!   reruns never touch each other's files.
//! - **Attestation** (the report-row upgrade): every row is
//!   self-describing evidence — `status` (honest outcome:
//!   `captured` / `capture_failed`), `width`/`height` (to
//!   interpret the digest), `png_file_name` (with `outdir`,
//!   locates the PNG unambiguously),
//!   `digest_absent_reason` (a null digest is named, never
//!   silent) and `state_digest_at_frame` (the run's state
//!   digest AT the requested frame, when `record_digest` was
//!   on). A capture that LANDS but cannot persist still gets
//!   its row (status `capture_failed`, digest KEPT — the
//!   pixels were read back before persistence failed);
//!   never-landed captures stay violations-only. The manifest
//!   carries the same rows, so its diff against the report's
//!   stable subset is the deterministic visual-regression
//!   check: two runs of the same seeded scenario produce
//!   byte-identical manifests (run-allocated facts — the outdir
//!   index/path — live in the report row only, never in the
//!   manifest).
//! - **Verdict isolation**: digests land in the report row but
//!   never join the pass/fail verdict; the ONLY capture findings
//!   are the two gating rules above. Conversely, landed captures
//!   never flip a pass.
//! - **Honest gaps**: multi-camera composites are not captured
//!   (the single highest-priority camera's view is); a camera
//!   rendering to its own image target is selected only by the
//!   window rule when nothing else exists.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use bevy_asset::RenderAssetUsages;
use bevy_camera::{Camera, ClearColor, ClearColorConfig, RenderTarget};
use bevy_ecs::entity::EntityCloner;
use bevy_ecs::prelude::Entity;
use bevy_ecs::query::Without;
use bevy_ecs::world::World;
use bevy_image::Image;
use bevy_render::render_resource::TextureFormat;

use std::ops::Deref;

use crate::discovery::census::{MASKED_NAME_SENTINEL, MESSAGES_RESOURCE_PREFIX};
use crate::injected::HarnessInjected;
use crate::rules::Rule;
use crate::scenario::{CaptureSpec, Scenario};
use crate::state::{ReportCapture, Violations};

/// Default offscreen capture target resolution (D3c): 1280x720.
pub const CAPTURE_W: u32 = 1280;
pub const CAPTURE_H: u32 = 720;

/// Clear-trap threshold: a capture whose pixels are MORE than
/// this fraction near-uniform AND match the capture camera's
/// effective clear color (within tolerance) trips (D5/NG-5). A
/// scene that draws anything at 1280x720 covers >1% of the image
/// except at extreme zooms.
const CLEAR_TRAP_FRACTION: f64 = 0.99;

/// Row/manifest `status` for a capture whose PNG persisted (the
/// walkthrough duty discharged). The pair with
/// [`STATUS_CAPTURE_FAILED`] is the row's honest-outcome field.
pub(crate) const STATUS_CAPTURED: &str = "captured";

/// Row/manifest `status` for a capture that LANDED but whose
/// evidence could not persist (PNG write failure, outdir
/// allocation failure). The finding rides `violations` as
/// `capture_unfulfilled`; the row stays as the attested record —
/// digest absence on such a row is named BY the status, never
/// silent.
pub(crate) const STATUS_CAPTURE_FAILED: &str = "capture_failed";

/// `digest_absent_reason` for a `captured` row whose readback
/// bytes could not hash (empty/short pixel data — phash_4b
/// refuses degenerate input rather than guessing).
pub(crate) const UNREADABLE_PIXEL_DATA: &str = "unreadable_pixel_data";

/// Per-channel tolerance for matching a pixel to the clear color
/// (quantization noise between the rendered clear and the
/// sRGB-encoded readback).
const CLEAR_COLOR_TOLERANCE: i32 = 3;

/// One authored occurrence's runtime state machine (Pending →
/// InFlight → Landed/Unfulfilled). A capture may fire MANY times
/// (D5a multi-fire); each OCCURRENCE gets its own entry.
//
// Landed carries the full readback Image; the other variants
// are tiny. Boxing would churn every landing path for no gain —
// the state machine is fully engine-internal and short-lived.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub(crate) enum Slot {
    /// Waiting for its trigger (frame countdown or transition
    /// watch). `fire_at` is the absolute tick the REQUEST should
    /// be dispatched (trigger frame + settle).
    Pending { fire_at: Option<u64> },
    /// Request dispatched; readback in flight.
    InFlight { dispatched_at: u64 },
    /// Landed (terminal for FRAME captures; transition captures
    /// re-arm to Pending in record_landing). The image itself
    /// lives in `landed_evidence` the moment it pairs (B2); the
    /// slot's Landed state is only wire bookkeeping for the
    /// unfulfilled audit.
    Landed,
    /// Terminal failure with the loud reason (becomes a
    /// capture_unfulfilled finding at finish).
    Unfulfilled(String),
}

/// The walkthrough capture engine. Constructed per run by the
/// driver when the scenario authors captures. Runs alongside the
/// screen-liveness rig (which owns the observer and the sink);
/// this engine owns the authored bookkeeping and the persistence.
pub(crate) struct CaptureEngine {
    /// Authored specs, by index (stable across the run).
    specs: Vec<CaptureSpec>,
    /// State machine per spec index (frame captures: one
    /// occurrence each; transition captures: the CURRENT
    /// occurrence until it lands, then re-armed Pending).
    slots: Vec<Slot>,
    /// Settled-fire counters for on_transition captures: a
    /// trigger fired at tick T; the request dispatches at
    /// T + settle. A capture may fire MANY times (D5a); each
    /// occurrence pushes a (index, fire_at) and appends a row.
    queued_fires: Vec<(usize, u64)>,
    /// Per-spec last observed transition value (as comparable
    /// text), for on_transition edge detection. None = not yet
    /// observed (the first observation establishes the baseline
    /// and never fires — a transition needs a from-side).
    transition_seen: Vec<Option<String>>,
    /// Resolution for the offscreen target.
    resolution: (u32, u32),
    /// Allocated run outdir (`<root>/<scenario>/<n>/`),
    /// exclusive-created at construction. `None` when
    /// allocation failed (every capture then reports the
    /// allocation failure loudly — never a silent pass).
    outdir: Option<PathBuf>,
    /// The capture camera clone (spawned lazily at first
    /// dispatch) and its private target image handle.
    camera: Option<Entity>,
    target_handle: Option<bevy_asset::Handle<Image>>,
    /// Request entity -> (capture index, dispatch tick). OUR
    /// pending map: pairing by entity decides ownership between
    /// the two wire users (D2-i) — the rig pairs sink entries
    /// against ITS map and ROUTES the rest here; every entry in
    /// this map is an authored request by construction.
    pending: HashMap<Entity, (usize, u64)>,
    /// LANDED occurrence evidence, appended the MOMENT a readback
    /// pairs (B2: mid-run landings must survive the multi-fire
    /// re-arm; the slot goes back to watching while the image is
    /// retained here for finish-time persistence and judging).
    landed_evidence: Vec<(usize, u64, Image)>,
    /// Per-spec count of OBSERVED transition occurrences (N1:
    /// the unfulfilled audit must never claim "never observed"
    /// after a transition fired — false evidence is worse than
    /// silence). Counts edge hits in watch_transitions.
    observed_fires: Vec<u32>,
    /// Per-spec last resource-watch error (N1: a permanently
    /// unresolvable resource names its error in the unfulfilled
    /// reason, never masquerades as "never observed").
    watch_errors: Vec<Option<String>>,
    /// on_event (M1-GENERIC): per-spec armed watch, resolved at
    /// load. `None` = not an event capture. The tuple is the
    /// wrapper resource's ComponentId, its full type path (the
    /// arming census line prints it), and the LAST frame's
    /// changed-tick snapshot (the poll invariant's comparison
    /// basis: delta vs PREVIOUS frame, never an at-load baseline).
    event_watches: Vec<Option<EventWatch>>,
}

/// Whether this spec's trigger is the WATCHING class
/// (on_transition / on_event): multi-fire (D5a — one PNG per
/// occurrence that can land, re-arm on landing) and the
/// run-end truthfulness special case (a watched capture with
/// landed occurrences is FULFILLED; misses disclose as
/// InFlight/queued findings).
fn is_watch_trigger(spec: &CaptureSpec) -> bool {
    spec.on_transition.is_some() || spec.on_event.is_some()
}

/// One armed on_event watch (per spec), per the locked poll
/// invariant: poll EXACTLY ONCE PER DRIVER FRAME at the
/// post-update recorder slot (this engine's `tick` — the driver
/// calls it after `app.update()`, hence after
/// `message_update_system`); compare the wrapper resource's
/// changed tick to the PREVIOUS frame's snapshot; a delta is ONE
/// occurrence (same-frame multi-sends coalesce — the documented
/// v1 gap). Cleared-but-bumped counts: the registry's buffer
/// swap runs under `bypass_change_detection`, but buffer swaps
/// NEVER SET the changed tick — only `Mut` writes do — and
/// `Messages::clear` resets buffers WITHOUT touching ticks, so a
/// write is observable at the post-update slot regardless of
/// what the registry did to the buffers in between.
pub(crate) struct EventWatch {
    component_id: bevy_ecs::component::ComponentId,
    /// Full registered wrapper path (arming line + findings).
    pub(crate) full_path: String,
    /// Previous frame's changed-tick snapshot (u32; the poll
    /// compares raw values — see `watch_events` for the
    /// saturation rationale).
    last_changed_tick: u32,
}

/// Where captures persist when the scenario does not name a
/// root. Kept next to the run's artifacts: `<temp>/
/// bevy_playtest/captures/`. Scenario-authored roots are used
/// verbatim (OQ5: a scenario field, never an env var — the
/// battery strips every BEVY_PLAYTEST_* variable).
fn default_captures_root() -> PathBuf {
    std::env::temp_dir().join("bevy_playtest").join("captures")
}

impl CaptureEngine {
    /// Construct the engine for a scenario that authors
    /// captures. `scenario_name` is the directory-safe scenario
    /// identity (falls back to "unnamed"); the run outdir is
    /// allocated exclusively so reruns never overwrite.
    pub(crate) fn new(
        scenario: &Scenario,
        scenario_name: Option<&str>,
        event_watches: Vec<Option<EventWatch>>,
    ) -> Self {
        let specs = scenario.captures.clone();
        let n = specs.len();
        let resolution = scenario
            .captures_resolution
            .unwrap_or((CAPTURE_W, CAPTURE_H));
        let transition_seen = specs.iter().map(|_| None).collect::<Vec<_>>();
        let mut slots = Vec::with_capacity(n);
        for spec in &specs {
            if let Some(frame) = spec.frame {
                slots.push(Slot::Pending {
                    fire_at: Some(frame + spec.settle_frames.unwrap_or(0)),
                });
            } else if spec.on_transition.is_some() {
                slots.push(Slot::Pending { fire_at: None });
            } else if spec.on_event.is_some() {
                // on_event: resolution happened at run start (the
                // driver fills event_watches BEFORE construction —
                // unresolvable/masked names never reach an engine).
                // Pending with fire_at None = watching.
                slots.push(Slot::Pending { fire_at: None });
            } else {
                // Validation rejects on_event and no-trigger forms
                // at load; unreachable here. Loud, not silent.
                slots.push(Slot::Unfulfilled(
                    "validation should have rejected this trigger form".to_string(),
                ));
            }
        }
        // Run-indexed exclusive-create outdir allocation (D6):
        // try n = 0, 1, 2, ... until create_dir succeeds. A
        // concurrent second run therefore lands in a distinct
        // directory; overwriting a previous run's files is
        // impossible by construction.
        let root = scenario
            .captures_root
            .as_deref()
            .map(PathBuf::from)
            .unwrap_or_else(default_captures_root);
        let scenario_slug = sanitize_dir_name(scenario_name.unwrap_or("unnamed"));
        let parent = root.join(scenario_slug);
        let mut outdir = None;
        for i in 0..1000u32 {
            let candidate = parent.join(i.to_string());
            if std::fs::create_dir_all(&parent).is_ok() && std::fs::create_dir(&candidate).is_ok() {
                outdir = Some(candidate);
                break;
            }
        }
        Self {
            specs,
            slots,
            queued_fires: Vec::new(),
            transition_seen,
            resolution,
            outdir,
            camera: None,
            target_handle: None,
            pending: HashMap::new(),
            landed_evidence: Vec::new(),
            observed_fires: vec![0; scenario.captures.len()],
            watch_errors: vec![None; scenario.captures.len()],
            event_watches,
        }
    }

    /// Record one AUTHORED landing the rig routed to us (D2-i):
    /// (request entity, image). The dispatch tick comes from OUR
    /// pending map (inserted at dispatch time). Moves the slot's
    /// current occurrence to Landed. Non-authored entities (the
    /// game's own screenshots) pair with nothing here and are
    /// dropped — the rule never judges the game's own tooling.
    pub(crate) fn route_landed(&mut self, entity: Entity, image: Image) {
        self.record_landing(entity, image);
    }

    /// Record one AUTHORED landing the rig paired for us:
    /// (request entity, image, dispatch tick). Moves the slot's
    /// current occurrence to Landed.
    pub(crate) fn record_landing(&mut self, entity: Entity, image: Image) {
        let Some((index, dispatched_at)) = self.pending.remove(&entity) else {
            // Not ours (cannot happen — the rig pairs via OUR
            // pending map); ignore defensively.
            return;
        };
        // Retain the landing the moment it pairs (B2): the
        // evidence vec is the source of truth at finish; the SLOT
        // tracks only the CURRENT occurrence's wire state.
        self.landed_evidence
            .push((index, dispatched_at, image.clone()));
        if is_watch_trigger(&self.specs[index]) {
            // Multi-fire (D5a): back to watching immediately —
            // the slot never rests on a landed watching
            // occurrence.
            self.slots[index] = Slot::Pending { fire_at: None };
        } else {
            self.slots[index] = Slot::Landed;
        }
    }

    /// Between-tick hook (after the screen-liveness rig's tick):
    /// watch transitions, and dispatch DUE requests (frame and
    /// transition alike) when our target is free. Sticky retry:
    /// a due request that cannot dispatch stays due (it retries
    /// every tick until served; D2-ii).
    pub(crate) fn tick(&mut self, world: &mut World, tick: u64) {
        // 1a. Event watch (BEFORE firing, same slot discipline as
        //     transitions; the driver calls tick exactly once per
        //     frame, AFTER app.update() — hence after
        //     message_update_system — satisfying the poll
        //     invariant's slot-after-update requirement). A tick
        //     delta since LAST frame's snapshot is one occurrence.
        self.watch_events(world, tick);

        // 1b. Transition watch (on BEFORE firing: a change this
        //    tick queues a fire with settle counted from here).
        self.watch_transitions(world, tick);

        // 2. Dispatch all due captures. Our own target is free
        //    iff no authored request is outstanding (one in
        //    flight per target — the upstream duplicate-target
        //    discipline; our target is PRIVATE to the engine, so
        //    the liveness rig's occupancy never blocks us and
        //    ours never blocks it).
        if self.pending.is_empty() {
            // Frame captures due this tick (sticky: dispatch on
            // the FIRST free tick at-or-after fire_at).
            let mut due: Vec<usize> = Vec::new();
            for (index, slot) in self.slots.iter().enumerate() {
                if let Slot::Pending {
                    fire_at: Some(fire_at),
                } = slot
                {
                    if *fire_at <= tick {
                        due.push(index);
                    }
                }
            }
            for index in due {
                self.dispatch(world, index, tick);
                if !self.pending.is_empty() {
                    // One in flight: later due captures stay
                    // Pending and retry next tick (D2-ii).
                    break;
                }
            }
            // Queued transition fires: earliest first (FIFO
            // matches the wire). Pop by POSITION (B3): retaining
            // by index would wipe EVERY queued occurrence of the
            // same spec — two rapid transitions queue two
            // occurrences and both must eventually dispatch.
            if self.pending.is_empty() {
                if let Some(pos) = self
                    .queued_fires
                    .iter()
                    .position(|&(_, fire_at)| fire_at <= tick)
                {
                    let (index, _fire_at) = self.queued_fires.remove(pos);
                    self.dispatch(world, index, tick);
                }
            }
        }
        // (Re-arm now happens in record_landing, the moment a
        // transition occurrence's readback pairs — B2: mid-run
        // landings must immediately return the slot to watching
        // while their images are retained as evidence.)
    }

    /// Fire detection for `on_event` captures (M1-GENERIC poll,
    /// memo-locked): per armed spec, poll the wrapper resource
    /// entity's `changed` tick by ComponentId and compare to the
    /// PREVIOUS frame's snapshot (delta, never an at-load
    /// baseline). A delta is exactly ONE occurrence (same-frame
    /// multi-sends coalesce — the documented v1 gap); it queues
    /// a fire at `tick + settle` exactly like a transition. The
    /// tick-delta is the ONLY observable consulted (P2): buffer
    /// state (messages_a/messages_b) is never read. Saturation is
    /// a non-issue (review rounds 1 and 3): ticks are plain u32s
    /// (no compressed range), a false-equality collision needs a
    /// full ~2^32 wrap between consecutive polls, and
    /// `Tick::check_tick` only re-basepoints PAST ticks once they
    /// exceed MAX_CHANGE_AGE (~3.26B; its sampling threshold is
    /// CHECK_TICK_THRESHOLD = 518.4M) — both orders of magnitude
    /// beyond the validator's frame cap, which the per-frame poll
    /// cadence makes unreachable anyway.
    fn watch_events(&mut self, world: &World, tick: u64) {
        for index in 0..self.specs.len() {
            let Some(watch) = self.event_watches[index].as_ref() else {
                continue;
            };
            if !matches!(self.slots[index], Slot::Pending { fire_at: None }) {
                // Not in the watching state (in flight, landed
                // awaiting re-arm, or terminal): skip the POLL too
                // (the snapshot must not advance while we are not
                // looking, or the return-to-watch poll would eat
                // fires that happened mid-flight).
                continue;
            }
            let Some(entity) = world.resource_entities().get(watch.component_id) else {
                continue;
            };
            let Some(ticks) = world
                .get_entity(entity)
                .ok()
                .and_then(|e| e.get_change_ticks_by_id(watch.component_id))
            else {
                continue;
            };
            let now = ticks.changed.get();
            let prev = watch.last_changed_tick;
            if now != prev {
                // One occurrence. Record BEFORE queueing so a
                // later never-landed audit can distinguish
                // "observed N fires, M landed" from "never
                // observed" (N1 truthfulness parity).
                self.observed_fires[index] += 1;
                let settle = self.specs[index].settle_frames.unwrap_or(0);
                self.queued_fires.push((index, tick + settle));
            }
            // Advance the snapshot UNCONDITIONALLY after the poll
            // (even mid-gap polls where the slot was skipped: the
            // skip branch above early-continues BEFORE here, so
            // this line only runs on POLLED frames — the
            // comparison basis stays the previous POLLED frame,
            // which for a watching slot is the previous frame).
            if let Some(watch) = self.event_watches[index].as_mut() {
                watch.last_changed_tick = now;
            }
        }
    }

    /// Fire detection for `on_transition` captures: read the
    /// reflected resource field, compare to the baseline, queue a
    /// fire on change. Errors never fire and never abort the run;
    /// the LATEST error is remembered per spec and the run-end
    /// unfulfilled audit NAMES it when the resource was never
    /// resolvable across the whole run (a resource that arrives
    /// late simply starts watching — first observation is the
    /// baseline).
    fn watch_transitions(&mut self, world: &World, tick: u64) {
        use bevy_reflect::GetPath;
        let Some(atr) = world.get_resource::<bevy_ecs::reflect::AppTypeRegistry>() else {
            return;
        };
        let atr = atr.read();
        for index in 0..self.specs.len() {
            let Some(tr) = self.specs[index].on_transition.clone() else {
                continue;
            };
            if !matches!(self.slots[index], Slot::Pending { fire_at: None }) {
                // Not in the watching state (in flight, landed
                // awaiting re-arm, or terminal): skip.
                continue;
            }
            let view = match crate::invariant_eval::reflect_resource(world, &atr, &tr.resource) {
                Ok(v) => v,
                Err(why) => {
                    // Unknown-for-now is common early (registration
                    // races); remember the LATEST error so a
                    // permanently unresolvable resource names it
                    // at the unfulfilled audit (N1).
                    self.watch_errors[index] = Some(why);
                    continue;
                }
            };
            let current: Option<String> = match &view {
                crate::invariant_eval::ResourceView::Absent => continue,
                crate::invariant_eval::ResourceView::Value(value) => {
                    match tr.field.as_deref() {
                        None => Some(render_reflect_value(value.as_partial_reflect())),
                        Some(field) => {
                            // Same segment-walk the state digest and
                            // consistency oracle use (enum-variant
                            // segments confirm; named fields route).
                            // GetPath is implemented on Reflect (the
                            // resource value is fully reflected), and
                            // the walk ends on a Reflect leaf (the
                            // consistency oracle's helper pattern).
                            let mut current: &dyn bevy_reflect::Reflect = value.as_reflect();
                            let mut resolved = true;
                            for segment in field.split('.').filter(|s| !s.is_empty()) {
                                let is_variant = matches!(
                                    current.as_partial_reflect().reflect_ref(),
                                    bevy_reflect::ReflectRef::Enum(e)
                                    if e.variant_name() == segment
                                );
                                if is_variant {
                                    // Variant confirmation: consume the
                                    // segment and stay on the enum.
                                    continue;
                                }
                                let seg = format!(".{segment}");
                                match current
                                    .reflect_path(seg.as_str())
                                    .ok()
                                    .and_then(|next| next.try_as_reflect())
                                {
                                    Some(next) => current = next,
                                    None => {
                                        resolved = false;
                                        break;
                                    }
                                }
                            }
                            resolved.then(|| render_reflect_value(current.as_partial_reflect()))
                        }
                    }
                }
            };
            let Some(current) = current else {
                // Field unresolvable NOW (resource shape differs or
                // not yet populated); leave the baseline alone
                // rather than treat unresolvable as a value.
                continue;
            };
            match &self.transition_seen[index] {
                None => self.transition_seen[index] = Some(current),
                Some(prev) if *prev != current => {
                    // From/to filters (both optional; absent
                    // matches any). Compare against the OBSERVED
                    // previous value and the current value as
                    // reflect text.
                    let from_ok = tr.from.as_deref().is_none_or(|f| f == prev);
                    let to_ok = tr.to.as_deref().is_none_or(|t| t == current);
                    if from_ok && to_ok {
                        self.observed_fires[index] += 1;
                        let settle = self.specs[index].settle_frames.unwrap_or(0);
                        let fire_at = tick + settle;
                        self.queued_fires.push((index, fire_at));
                    }
                    self.transition_seen[index] = Some(current);
                }
                Some(_) => {}
            }
        }
    }

    /// Whether the capture target has no request in flight
    /// (upstream despawns duplicate-target requests — one in
    /// flight per target).
    fn target_free(&self) -> bool {
        self.pending.is_empty()
    }

    /// Dispatch the screenshot request for capture `index` at
    /// `tick`: lazily select+clone the capture camera (first
    /// dispatch only), then spawn the request entity. Selection
    /// failure (no camera / ambiguous) resolves the slot to
    /// Unfulfilled immediately with the candidates named.
    fn dispatch(&mut self, world: &mut World, index: usize, tick: u64) {
        if self.camera.is_none() && !self.ensure_capture_camera(world, index) {
            return; // slot already Unfulfilled by the selector
        }
        debug_assert!(self.target_free());
        let handle = self
            .target_handle
            .clone()
            .expect("ensure_capture_camera guarantees the handle");
        let request_entity = world
            .spawn((
                bevy_render::view::screenshot::Screenshot::image(handle),
                HarnessInjected,
            ))
            .id();
        world.flush();
        self.pending.insert(request_entity, (index, tick));
        self.slots[index] = Slot::InFlight {
            dispatched_at: tick,
        };
    }

    /// Lazy camera selection + clone (D3/R2). True on success.
    /// Failure resolves the slot to Unfulfilled (candidates
    /// named) and returns false.
    fn ensure_capture_camera(&mut self, world: &mut World, index: usize) -> bool {
        let selection = select_capture_camera(world);
        match selection {
            Ok(src) => {
                // Private offscreen target image: render-world
                // only (readbacks arrive as fresh CPU images).
                let (w, h) = self.resolution;
                let mut target =
                    Image::new_target_texture(w, h, TextureFormat::Rgba8UnormSrgb, None);
                target.asset_usage = RenderAssetUsages::RENDER_WORLD;
                let handle = world
                    .resource_mut::<bevy_asset::Assets<Image>>()
                    .add(target);
                self.target_handle = Some(handle.clone());
                // Clone-at-spawn (D3): full clone of the game
                // camera into a fresh entity whose RenderTarget is
                // REPLACED with our image FROM BIRTH — is_added()
                // is true on the clone's first pass, so
                // camera_system computes target_info immediately
                // (the mutate-in-place recompute trap does not
                // apply).
                //
                // Deny subtlety (bevy 0.20 EntityCloner): a denied
                // component PROPAGATES the denial to everything
                // requiring it — denying RenderTarget naively
                // would also deny Camera (#[require(RenderTarget)])
                // and, transitively, Camera2d — producing a camera
                // PROXY that renders nothing. The scoped
                // `without_required_by_components` mode denies
                // ONLY the target component; Camera and friends
                // clone normally.
                let mut cloner_builder = EntityCloner::build_opt_out(world);
                cloner_builder.without_required_by_components(|b| {
                    b.deny::<bevy_camera::RenderTarget>();
                });
                cloner_builder.deny::<HarnessInjected>();
                let mut cloner = cloner_builder.finish();
                let dst = cloner.spawn_clone(world, src);
                world
                    .entity_mut(dst)
                    .insert((RenderTarget::Image(handle.into()), HarnessInjected));
                self.camera = Some(dst);
                true
            }
            Err(why) => {
                self.slots[index] = Slot::Unfulfilled(why);
                false
            }
        }
    }

    /// Post-run (FINISH): GPU wait-poll once (idempotent with the
    /// rig's — a second poll is cheap) so late readbacks from the
    /// final frames land; sweep the direct channel for OUR
    /// requests; persist PNGs + manifest; emit findings; produce
    /// the report rows. Runs OUTSIDE the panic boundary (the
    /// driver's finish seam) so pre-crash landings survive (T10).
    pub(crate) fn finish(
        mut self,
        world: &mut World,
        violations: &mut Violations,
    ) -> Vec<ReportCapture> {
        if let Some(device) = world.get_resource::<bevy_render::renderer::RenderDevice>() {
            let _ = device
                .wgpu_device()
                .poll(bevy_render::render_resource::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
        }
        // Direct channel drain (post-run escape hatch: no
        // schedule ticks here). Pair by OUR pending map; the rig
        // sweeps the same channel for ITS entries and leaves ours
        // (pairing is by entity; both sweeps coexist).
        let mut stranded: Vec<(usize, u64, Image)> = Vec::new();
        if let Some(chan) =
            world.get_resource::<bevy_render::view::screenshot::CapturedScreenshots>()
        {
            let chan = chan.lock().unwrap();
            while let Ok((entity, image)) = chan.try_recv() {
                if let Some((index, dispatched_at)) = self.pending.remove(&entity) {
                    // Face 2 of R2-1: a straggler rescued HERE is
                    // a real landing — the SLOT must tell the
                    // truth afterwards (frame captures land,
                    // transition captures re-arm to watching).
                    // Without this, an InFlight slot would still
                    // report "never landed" next to its own
                    // landed row: evidence and findings may never
                    // contradict.
                    self.slots[index] = if is_watch_trigger(&self.specs[index]) {
                        Slot::Pending { fire_at: None }
                    } else {
                        Slot::Landed
                    };
                    stranded.push((index, dispatched_at, image));
                }
            }
        }
        // R2-1 (audit/evidence desync): landed counts per spec,
        // computed BEFORE landed_evidence is consumed — the
        // source of truth the unfulfilled audit must consult.
        // (The previous fulfillment-skip read the vec AFTER
        // mem::take, i.e. always empty: healthy multi-fire runs
        // shipped a false "no occurrence landed" gating finding
        // next to their own 3/3 landed PNGs.)
        let mut landed_counts: Vec<u32> = vec![0; self.specs.len()];
        for (index, _, _) in self.landed_evidence.iter() {
            landed_counts[*index] += 1;
        }
        for (index, _, _) in stranded.iter() {
            landed_counts[*index] += 1;
        }
        // Landed evidence (B2): every mid-run pairing already
        // retained its image in `landed_evidence`; the finish
        // channel sweep contributes any stragglers. The SLOTS
        // carry only wire state; the audit reads slots AND these
        // counts together.
        let mut occ: Vec<(usize, u64, Image)> = std::mem::take(&mut self.landed_evidence);
        occ.extend(stranded);
        // Sort by dispatch tick: the manifest and rows are
        // deterministic in LANDING order per occurrence.
        occ.sort_by_key(|(index, dispatched, _)| (*dispatched, *index));

        let mut rows: Vec<ReportCapture> = Vec::new();
        // Walkthrough doc sections (tag, png file, requested
        // frame, landed frame, caption, tripwire status) — only
        // for captures that PERSISTED and were judged.
        let mut walkthrough: Vec<WalkthroughSection> = Vec::new();
        // Per-frame state digests (opt-in `record_digest: true`):
        // looked up once so every row can weld its VISUAL
        // evidence to the state hash at its requested frame.
        // The recorder is still in the world here — the driver
        // removes it AFTER the capture engine finishes.
        let state_digest_series: Vec<(u64, u64)> = world
            .get_resource::<crate::digest::StateDigestRecorder>()
            .map(|r| r.digests.iter().map(|d| (d.frame, d.hash)).collect())
            .unwrap_or_default();
        for (index, dispatched_at, image) in occ {
            let spec = &self.specs[index];
            let digest = crate::discovery::screen_liveness::phash_4b(
                image.data.as_deref().unwrap_or_default(),
                image.width(),
                image.height(),
            );
            // Digest honesty: a hashable capture whose hash came
            // back None may NOT carry a silent null — the row
            // names the reason (degenerate readback bytes).
            let digest_absent_reason = digest.is_none().then(|| UNREADABLE_PIXEL_DATA.to_string());
            // Persist (D6): tag + requested-frame filename. The
            // REQUESTED frame is the authored trigger (the
            // scenario-author's timeline); it is the memo's
            // occurrence-disambiguation key (a multi-fire
            // transition tag never collides with itself).
            let requested_frame = requested_frame_of(spec, index, dispatched_at);
            let file = format!("{}_{requested_frame}.png", spec.tag);
            let (w, h) = (image.width(), image.height());
            let state_digest_at_frame = state_digest_series
                .iter()
                .find(|(frame, _)| *frame == requested_frame)
                .map(|(_, hash)| *hash);
            let tripwire = self.judge_one(world, index, &image, violations, spec);
            let mut persisted = false;
            let mut failure: Option<String> = None;
            if let Some(dir) = &self.outdir {
                let path = dir.join(&file);
                match encode_png(&image, &path) {
                    Ok(()) => persisted = true,
                    Err(why) => {
                        // A PNG that failed to write is missing
                        // evidence: LOUD, never silent.
                        failure = Some(format!(
                            "PNG could not be written to {}: {why}",
                            path.display()
                        ));
                    }
                }
            } else {
                // Outdir allocation failed at construction:
                // evidence cannot persist — report it.
                failure = Some(
                    "the run outdir could not be created \
                     (captures_root unwritable?) — the PNG cannot persist"
                        .to_string(),
                );
            }
            if let Some(reason) = &failure {
                violations.report(
                    Rule::CaptureUnfulfilled,
                    &spec.tag,
                    format!(
                        "capture '{tag}' landed but its evidence could not \
                         persist: {reason}",
                        tag = spec.tag
                    ),
                    dispatched_at,
                );
            }
            let status = if persisted {
                STATUS_CAPTURED
            } else {
                STATUS_CAPTURE_FAILED
            };
            rows.push(ReportCapture {
                tag: spec.tag.clone(),
                requested_frame,
                landed_frame: dispatched_at,
                digest,
                caption: spec.caption.clone(),
                outdir: self.outdir.as_ref().map(|p| p.display().to_string()),
                status: Some(status.to_string()),
                width: Some(w),
                height: Some(h),
                png_file_name: persisted.then(|| file.clone()),
                digest_absent_reason,
                state_digest_at_frame,
            });
            if persisted {
                // Persisted and judged: a walkthrough section for
                // this capture (the doc refers to the PNG on disk).
                walkthrough.push(WalkthroughSection {
                    tag: spec.tag.clone(),
                    file: file.clone(),
                    requested_frame,
                    landed_frame: dispatched_at,
                    caption: spec.caption.clone(),
                    tripwire_status: tripwire.clone(),
                });
            }
        }
        // Manifest (D6/R1): sorted by requested frame, written
        // even on partial runs (crash evidence survives). The
        // header carries the expected-vs-landed count (D6a).
        let mut walkthrough_status: std::collections::HashMap<(String, u64), Option<String>> =
            std::collections::HashMap::new();
        for section in &walkthrough {
            walkthrough_status.insert(
                (section.tag.clone(), section.requested_frame),
                section.tripwire_status.clone(),
            );
        }
        if let Some(dir) = &self.outdir {
            let mut manifest_rows = rows.clone();
            manifest_rows.sort_by_key(|r| (r.requested_frame, r.landed_frame));
            // `landed` counts the captures whose evidence PERSISTED
            // (the walkthrough duty: one PNG per occurrence that
            // landed); `capture_failed` rows ride `captures` as the
            // attested record of a landed-but-unpersistable capture
            // so cross-run diffs surface a disappearance instead
            // of hiding it in a count.
            let persisted_count = manifest_rows
                .iter()
                .filter(|r| r.status.as_deref() == Some(STATUS_CAPTURED))
                .count() as u64;
            let manifest = ManifestDoc {
                expected: self.specs.len() as u64,
                landed: persisted_count,
                captures: manifest_rows
                    .iter()
                    .map(|r| ManifestRow {
                        tag: r.tag.clone(),
                        requested_frame: r.requested_frame,
                        landed_frame: r.landed_frame,
                        digest: r.digest,
                        caption: r.caption.clone(),
                        tripwire_status: walkthrough_status
                            .get(&(r.tag.clone(), r.requested_frame))
                            .cloned()
                            .flatten(),
                        width: r.width,
                        height: r.height,
                        png_file_name: r.png_file_name.clone(),
                        status: r.status.clone(),
                        digest_absent_reason: r.digest_absent_reason.clone(),
                        state_digest_at_frame: r.state_digest_at_frame,
                    })
                    .collect(),
            };
            match serde_json::to_string_pretty(&manifest) {
                Ok(json) => {
                    // Atomic manifest write too: a truncated
                    // manifest would look like an empty run.
                    let path = dir.join("captures.json");
                    let tmp = dir.join("captures.json.tmp");
                    if std::fs::write(&tmp, json)
                        .and_then(|_| std::fs::rename(&tmp, &path))
                        .is_err()
                    {
                        // The PNGs survive; the manifest failure
                        // is disclosed as a violation — evidence
                        // never silently degrades.
                        violations.report(
                            Rule::CaptureUnfulfilled,
                            "captures.json",
                            "the capture manifest could not be written — \
                             PNGs may exist without an index (check \
                             captures_root writability)"
                                .to_string(),
                            0,
                        );
                    }
                }
                Err(why) => {
                    violations.report(
                        Rule::CaptureUnfulfilled,
                        "captures.json",
                        format!("the capture manifest could not be serialized: {why}"),
                        0,
                    );
                }
            }
            // The walkthrough doc (the build's named goal):
            // markdown referring to the landed PNGs, sorted on
            // the authored timeline. Written under the same
            // evidence contract — failure discloses, never
            // silently degrades.
            let mut doc = String::new();
            doc.push_str("# Walkthrough\n\n");
            doc.push_str(&format!(
                "Scenario-authored captures: {} expected, {} landed.\n\n",
                self.specs.len(),
                rows.len()
            ));
            for section in &walkthrough {
                doc.push_str("## ");
                doc.push_str(&section.tag);
                doc.push('\n');
                if let Some(caption) = &section.caption {
                    doc.push('\n');
                    doc.push_str(caption);
                    doc.push('\n');
                }
                doc.push_str(&format!(
                    "\nTrigger frame {}, landed at frame {}.\n\n",
                    section.requested_frame, section.landed_frame
                ));
                doc.push_str(&format!("![{}](./{})\n\n", section.tag, section.file));
            }
            let doc_path = dir.join("walkthrough.md");
            let doc_tmp = dir.join("walkthrough.md.tmp");
            if std::fs::write(&doc_tmp, doc)
                .and_then(|_| std::fs::rename(&doc_tmp, &doc_path))
                .is_err()
            {
                violations.report(
                    Rule::CaptureUnfulfilled,
                    "walkthrough.md",
                    "the walkthrough document could not be written — PNGs \
                     and manifest may exist without the doc (check \
                     captures_root writability)"
                        .to_string(),
                    0,
                );
            }
        }
        // Post-run unfulfilled audit (D6a): every non-landed slot
        // becomes a capture_unfulfilled finding naming the tag
        // and the WHY (renderless apps land here with every slot
        // still Pending — the engine-absence boundary is loud,
        // never a silent pass and never a crash). Runs INSIDE
        // finish so the driver only shuttles one value.
        // R3-1 (queued occurrence disclosure): whatever STILL
        // sits in queued_fires after the final tick is a missed
        // occurrence - observed, never dispatched, never
        // readback. The audit may neither lie NOR omit; each
        // residue entry becomes a capture_unfulfilled finding
        // naming the occurrence's trigger/settle frame (after
        // the stranded sweep, so rescues are already counted).
        // This is the queued half of the promised "misses surface
        // as InFlight/queued findings".
        for &(index, fire_at) in &self.queued_fires {
            let tag = &self.specs[index].tag;
            violations.report(
                Rule::CaptureUnfulfilled,
                tag,
                format!(
                    "capture '{tag}' occurrence triggered (settle due \
                     at frame {fire_at}) never dispatched: the capture \
                     wire stayed occupied until the run ended"
                ),
                fire_at,
            );
        }
        self.audit_unfulfilled(violations, &landed_counts);
        rows
    }

    /// The clear-color tripwire (D5/NG-5) for ONE landed image:
    /// operand is the capture camera's EFFECTIVE clear color
    /// (camera override or the world's `ClearColor` resource),
    /// compared per-pixel as sRGB u8 within tolerance, over the
    /// fraction of pixels matching. Strict
    /// uniformity-to-clear-color, NEVER luma. Returns the judged
    /// status for the manifest (T7-masking: reruns compare with
    /// `tripwire_status` masked, never sorted on it).
    fn judge_one(
        &self,
        world: &World,
        _index: usize,
        image: &Image,
        violations: &mut Violations,
        spec: &CaptureSpec,
    ) -> Option<String> {
        if spec.expect_clear.unwrap_or(false) {
            return Some("opted_out".to_string()); // author's clear moment
        }
        let Some(camera) = self.camera else {
            return None; // camera gone before judge time — the
                         // unfulfilled audit owns the missing-camera story
        };
        let Some(effective) = effective_clear_color(world, camera) else {
            return Some("skipped_no_effective_clear".to_string());
        };
        let Some(mismatch_frac) = clear_mismatch_fraction(image, effective) else {
            return None; // unreadable format — never guessed
        };
        if (1.0 - mismatch_frac) >= CLEAR_TRAP_FRACTION {
            violations.report(
                Rule::CaptureClearTrap,
                &spec.tag,
                format!(
                    "capture '{tag}' is {pct:.1}% uniform and matches the \
                     capture camera's effective clear color (the \
                     render-target-not-rendering trap); if this moment is \
                     a legitimate clear screen, author \
                     expect_clear: true on the capture",
                    tag = spec.tag,
                    pct = 100.0 * (1.0 - mismatch_frac)
                ),
                0,
            );
            return Some("tripped".to_string());
        }
        Some("ok".to_string())
    }

    /// Post-run unfulfilled audit (D6a): every non-landed slot
    /// becomes a capture_unfulfilled finding naming the tag and
    /// the WHY. Runs INSIDE `finish` — renderless apps (where
    /// the engine never dispatched) land here with every slot
    /// still Pending, surfacing the engine-absence boundary
    /// loudly.
    fn audit_unfulfilled(&self, violations: &mut Violations, landed_counts: &[u32]) {
        for index in 0..self.specs.len() {
            let tag = &self.specs[index].tag;
            let landed = landed_counts[index];
            match &self.slots[index] {
                Slot::Unfulfilled(why) if why != "consumed at finish" => {
                    violations.report(
                        Rule::CaptureUnfulfilled,
                        tag,
                        format!("capture '{tag}' was never fulfilled: {why}"),
                        0,
                    );
                }
                Slot::Pending { fire_at } => {
                    // N1 (evidence honesty): a transition capture
                    // that landed at least one occurrence is
                    // FULFILLED — the slot sits in re-armed
                    // watching (D5a asks for one PNG per occurrence
                    // that CAN land; misses surface as InFlight/
                    // queued findings, never as erasure of the
                    // landed evidence). Consult the COUNTS captured
                    // before consumption (R2-1: reading the
                    // evidence vec here post-take saw only
                    // emptiness and LIED about healthy runs).
                    if is_watch_trigger(&self.specs[index]) && landed > 0 {
                        continue;
                    }
                    let why = match fire_at {
                        Some(f) => format!(
                            "triggered at frame {f} but the run ended before the \
                             request could dispatch (render path or run too \
                             short)"
                        ),
                        None => {
                            // Trigger-class-aware wording: the
                            // event class must name the EVENT
                            // SHORT NAME (T-EVENT-2 — the finding
                            // identifies the message type, not
                            // just the tag); transitions keep
                            // their established wording.
                            if let Some(short_name) = &self.specs[index].on_event {
                                match self.observed_fires[index] {
                                    0 => format!(
                                        "the event '{short_name}' was armed but \
                                         never written before the run ended"
                                    ),
                                    n => format!(
                                        "the event '{short_name}' was observed \
                                         {n} time(s) but no occurrence landed \
                                         before the run ended (readback raced \
                                         the run end?)"
                                    ),
                                }
                            } else {
                                match self.observed_fires[index] {
                                    0 => match &self.watch_errors[index] {
                                        Some(err) => format!(
                                            "the on_transition resource was \
                                             never resolvable across the whole \
                                             run: {err}"
                                        ),
                                        None => "the on_transition condition \
                                              was never observed before the \
                                              run ended"
                                            .to_string(),
                                    },
                                    n => format!(
                                        "the on_transition condition was \
                                         observed {n} time(s) but no occurrence \
                                         landed before the run ended (readback \
                                         raced the run end?)"
                                    ),
                                }
                            }
                        }
                    };
                    violations.report(
                        Rule::CaptureUnfulfilled,
                        tag,
                        format!("capture '{tag}' was never fulfilled: {why}"),
                        0,
                    );
                }
                Slot::InFlight { dispatched_at } => {
                    // Truthful per-occurrence miss (R2-1): names
                    // the dispatched frame of THE missed
                    // occurrence. A stranded-sweep rescue already
                    // moved the slot out of InFlight, so reaching
                    // here means this occurrence's readback
                    // genuinely never arrived.
                    violations.report(
                        Rule::CaptureUnfulfilled,
                        tag,
                        format!(
                            "capture '{tag}' occurrence dispatched at frame \
                             {dispatched_at} did not land before the run ended \
                             (slow GPU readback? render teardown race?)"
                        ),
                        *dispatched_at,
                    );
                }
                _ => {}
            }
        }
    }
}

/// The manifest document (`captures.json`, D6/R1). Sorted by
/// requested frame; header carries expected-vs-landed counts.
#[derive(serde::Serialize)]
struct ManifestDoc {
    expected: u64,
    landed: u64,
    captures: Vec<ManifestRow>,
}

/// One walkthrough-doc section (written at finish):
/// the PNG as persisted on disk, on the authored timeline.
struct WalkthroughSection {
    tag: String,
    file: String,
    requested_frame: u64,
    landed_frame: u64,
    caption: Option<String>,
    tripwire_status: Option<String>,
}

#[derive(serde::Serialize)]
struct ManifestRow {
    tag: String,
    requested_frame: u64,
    landed_frame: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    digest: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    caption: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tripwire_status: Option<String>,
    /// Captured image width in pixels (attestation: interprets
    /// the digest's 8x8 cells and sanity-checks cross-run
    /// manifest diffs).
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u32>,
    /// Captured image height in pixels (see `width`).
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u32>,
    /// The persisted PNG's file name (`None` on failed rows —
    /// no file exists to name).
    #[serde(skip_serializing_if = "Option::is_none")]
    png_file_name: Option<String>,
    /// Honest outcome: `captured` / `capture_failed` (report
    /// row parity — the manifest is byte-comparable against
    /// the report's stable subset).
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    digest_absent_reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    state_digest_at_frame: Option<u64>,
}

/// Compute the requested (authored trigger) frame for a spec.
/// Frame triggers: authored frame + settle. Transition triggers:
/// the OBSERVED fire tick (which the engine records per
/// occurrence); here the settle-adjusted fire is unknown at row
/// time — the row's requested_frame is the dispatch tick of
/// THIS occurrence (multi-fire occurrences disambiguate by
/// dispatch tick; the manifest sorts by it).
fn requested_frame_of(spec: &CaptureSpec, index: usize, dispatched_at: u64) -> u64 {
    let _ = index;
    if let Some(frame) = spec.frame {
        frame + spec.settle_frames.unwrap_or(0)
    } else {
        // Transition occurrence: the dispatch tick IS the
        // requested frame for this occurrence (the fire tick
        // minus settle was earlier; dispatch is what the author
        // can correlate with the storyboard).
        dispatched_at
    }
}

/// Select the capture camera source (R2). Exactly-one rule:
/// - one game camera total ⇒ that one;
/// - else among window-targeting cameras, the highest `order`;
///   ties at the top ⇒ Err naming the candidates (never a guess).
/// - zero cameras ⇒ Err naming the emptiness.
fn select_capture_camera(world: &World) -> Result<Entity, String> {
    use bevy_ecs::query::QueryState;
    // All game cameras (harness clones excluded by marker), via
    // the read-only QueryState (the game_camera2d_exists
    // precedent in the liveness rig).
    let candidates: Vec<(Entity, &Camera, &RenderTarget)> =
        QueryState::<(Entity, &Camera, &RenderTarget), Without<HarnessInjected>>::try_new(world)
            .map(|mut q| q.iter(world).collect::<Vec<_>>())
            .unwrap_or_default();
    if candidates.is_empty() {
        return Err(
            "no game camera exists to capture from (the scenario authors \
             a walkthrough capture but the app has no camera)"
                .to_string(),
        );
    }
    if candidates.len() == 1 {
        return Ok(candidates[0].0);
    }
    // Window-targeting candidates (Primary or an explicit window
    // entity — headless-test apps may have neither, in which
    // case the error below keeps the author informed; a lone
    // camera on its own image was already accepted above).
    let primaries: Vec<(Entity, &Camera, &RenderTarget)> = candidates
        .iter()
        .filter(|(_, _, target)| matches!(target, RenderTarget::Window(_)))
        .copied()
        .collect();
    if primaries.is_empty() {
        return Err(format!(
            "{} cameras exist but none targets a window — the capture \
             camera contract needs a window camera to clone (candidates: \
             {})",
            candidates.len(),
            candidates
                .iter()
                .map(|(e, c, _)| format!("{}(order {})", e.index(), c.order))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let max_order = primaries.iter().map(|(_, c, _)| c.order).max().unwrap();
    let top: Vec<(Entity, &Camera, &RenderTarget)> = primaries
        .iter()
        .filter(|(_, c, _)| c.order == max_order)
        .copied()
        .collect();
    if top.len() == 1 {
        return Ok(top[0].0);
    }
    Err(format!(
        "camera selection is ambiguous: {n} cameras tie at order {max_order} on the \
         primary window (candidates: {cands}) — make the intended view's order unique",
        n = top.len(),
        cands = top
            .iter()
            .map(|(e, c, _)| format!("{}(order {})", e.index(), c.order))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Render a reflected value as comparable text (transition edge
/// detection; uses Debug reflection, stable within a run).
fn render_reflect_value(value: &dyn bevy_reflect::PartialReflect) -> String {
    format!("{value:?}")
}

/// Fraction of pixels that do NOT match the effective clear
/// color (within tolerance). None if the image is unreadable
/// (unexpected format — Bgra readbacks convert; other formats
/// are skipped honestly, never guessed).
fn clear_mismatch_fraction(image: &Image, clear: [u8; 4]) -> Option<f64> {
    let data = image.data.as_deref()?;
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 || data.len() < (w as usize * h as usize * 4) {
        return None;
    }
    let mut mismatches = 0u64;
    let total = w as u64 * h as u64;
    for px in data.as_chunks::<4>().0 {
        let close = (px[0] as i32 - clear[0] as i32).abs() <= CLEAR_COLOR_TOLERANCE
            && (px[1] as i32 - clear[1] as i32).abs() <= CLEAR_COLOR_TOLERANCE
            && (px[2] as i32 - clear[2] as i32).abs() <= CLEAR_COLOR_TOLERANCE;
        if !close {
            mismatches += 1;
        }
    }
    Some(mismatches as f64 / total as f64)
}

/// The capture camera's EFFECTIVE clear color (NG-5): the
/// camera's own override, else the world's `ClearColor`
/// resource. Returned as sRGB u8 RGBA. None when undefined
/// (`ClearColorConfig::None`, no camera, no resource) — the
/// tripwire operand must be well-defined or skipped.
fn effective_clear_color(world: &World, camera: Entity) -> Option<[u8; 4]> {
    use bevy_color::ColorToPacked;
    let cam = world.get::<Camera>(camera)?;
    let out = match cam.clear_color {
        ClearColorConfig::Custom(color) => {
            let [r, g, b, _] = color.to_srgba().to_u8_array();
            Some([r, g, b, 255])
        }
        ClearColorConfig::None => None, // no clear ⇒ trap undefined
        ClearColorConfig::Default => match world.get_resource::<ClearColor>() {
            Some(cc) => {
                let [r, g, b, _] = cc.0.to_srgba().to_u8_array();
                Some([r, g, b, 255])
            }
            None => None,
        },
    };
    out
}

/// Encode a bevy `Image` (Rgba8-family) as PNG at `path`,
/// ATOMICALLY (temp + rename in the same directory).
fn encode_png(image: &Image, path: &Path) -> Result<(), String> {
    use image::ImageFormat;
    let dynamic = image
        .clone()
        .try_into_dynamic()
        .map_err(|e| {
            format!(
                "readback could not convert to an encodable image: {e:?} \
                 (capture format: {:?})",
                image.texture_descriptor.format
            )
        })?
        .to_rgba8();
    let tmp = path.with_extension("png.tmp");
    {
        let file = std::fs::File::create(&tmp)
            .map_err(|e| format!("could not create temp file {}: {e}", tmp.display()))?;
        let mut writer = std::io::BufWriter::new(file);
        dynamic
            .write_to(&mut writer, ImageFormat::Png)
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        use std::io::Write;
        writer
            .flush()
            .map_err(|e| format!("PNG write failed: {e}"))?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not publish {}: {e}", path.display())
    })
}

/// Directory-safe slug for the scenario name (path separators
/// and surprises stripped; empty falls back).
fn sanitize_dir_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        "unnamed".to_string()
    } else {
        cleaned
    }
}

// ---------------------------------------------------------------------------
// on_event (fast-follow, memo-locked): M1-GENERIC load-time resolution
// ---------------------------------------------------------------------------

/// One registered message channel extracted from the world: the
/// `Messages<T>` wrapper resource component's id, its readable
/// full type path, and the inner message type `T`'s path (the
/// short-name match key).
#[derive(Debug)]
pub(crate) struct EventChannel {
    /// ComponentId of the `Messages<T>` wrapper RESOURCE — the
    /// change-tick poll target (the probe's verified chain).
    pub(crate) component_id: bevy_ecs::component::ComponentId,
    /// Full registered type path of the wrapper
    /// (`bevy_ecs::message::messages::Messages<path::T>`),
    /// printed by the arming census line (review B1's twinning
    /// sentence).
    pub(crate) full_path: String,
    /// The inner `T`'s type path (stripped of the wrapper prefix
    /// and suffix); FINAL SEGMENT of this is the short-name key.
    pub(crate) inner_type: String,
}

/// Why an `on_event` short name could not be resolved at load.
/// The rejection MUST say WHICH class it is (review round-1 P1):
/// a typo and a masked build are DIFFERENT failures with
/// different remediations.
#[derive(Debug)]
pub(crate) enum EventResolutionFailure {
    /// No registered message channel's inner type has this final
    /// path segment (typo / never added / spelled with full path).
    /// Carries the authored name and the resolvable channel
    /// count (context: "0 channels registered" reads very
    /// differently from "3 channels, none named that").
    Unresolvable { short_name: String, channels: usize },
    /// The short name matches MORE THAN ONE registered channel
    /// (distinct types sharing a final path segment). Never a
    /// silent pick: carries the authored name and EVERY
    /// candidate's full wrapper path so the author can qualify
    /// (rename one type or consolidate).
    Ambiguous {
        short_name: String,
        candidates: Vec<String>,
    },
    /// The short name RESOLVED but arming the watch failed — a
    /// nearly unreachable edge (add_message registered the
    /// ComponentInfo yet the wrapper resource entity is gone,
    /// or exposes no change ticks). Carries the resolved path,
    /// never a (misleading) channel count.
    ArmFailed {
        full_path: String,
        why: &'static str,
    },
    /// Component names are MASKED in this host build — a
    /// GRAPH-WIDE property (the `debug` feature lives in the
    /// shared bevy_ecs the whole dependency graph uses; when
    /// masked, ALL name resolution fails, not just some names —
    /// P1's correction). Honest counting limitation: classifying
    /// a resource as a `Messages<T>` wrapper NEEDS readable
    /// names, so this carries the count of registered resource
    /// components that could not be INSPECTED, not of message
    /// channels per se (the engine's own channel registry is
    /// private in bevy_ecs 0.20.1).
    NamesMasked { uninspectable_resources: usize },
}

impl std::fmt::Display for EventResolutionFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unresolvable {
                short_name,
                channels,
            } => write!(
                f,
                "no registered message channel matches the on_event short \
                 name '{short_name}' ({channels} resolvable channel(s) \
                 registered) — the event type must be registered with \
                 app.add_message::<T>() in the game and named by its final \
                 path segment (check the spelling)"
            ),
            Self::Ambiguous {
                short_name,
                candidates,
            } => write!(
                f,
                "the on_event short name '{short_name}' is AMBIGUOUS — it \
                 matches {} registered channels ({}); qualify by \
                 renaming one of the event types (or consolidating \
                 them)",
                candidates.len(),
                candidates
                    .iter()
                    .map(|c| c.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Self::ArmFailed { full_path, why } => write!(
                f,
                "the message channel {full_path} resolved but its \
                 wrapper resource could not be watched: {why}"
            ),
            Self::NamesMasked {
                uninspectable_resources,
            } => write!(
                f,
                "names masked — {uninspectable_resources} registered resource \
                 component(s) could not be inspected, so the on_event short \
                 name cannot be resolved in this build: enable the \
                 bevy_ecs/debug feature (or bevy's debug feature) in the \
                 game's dependency graph and rebuild"
            ),
        }
    }
}

/// Extract the world's registered message channels (load-time,
/// before the first tick): every `Messages<T>` wrapper resource
/// component whose inner type is NOT engine machinery (same
/// ownership filter as the census's channel count). A masked
/// name means the TABLE cannot be built — masking is graph-wide
/// (`DebugName` is compile-time feature-gated in bevy_utils), so
/// partial tables are impossible; the caller gets the masked
/// count diagnostic instead.
pub(crate) fn registered_message_channels(
    world: &World,
) -> Result<Vec<EventChannel>, EventResolutionFailure> {
    // Walk RESOURCE entities only (the census's channel count
    // precedent: `Messages<T>` wrappers are resources; the
    // resource-entities sparse set bounds the walk too).
    let mut entries: Vec<(bevy_ecs::component::ComponentId, String)> = Vec::new();
    for (id, _entity) in world.resource_entities().iter() {
        let Some(info) = world.components().get_info(id) else {
            continue;
        };
        entries.push((id, info.name().deref().to_string()));
    }
    classify_resource_components(&entries)
}

/// PURE classification of registered resource-component names
/// into message channels (T-EVENT-6's unit-twin seam: the masked
/// sentinel is fed here directly, no World needed). Returns
/// `Err(masked_count)` when ANY entry carries the masked
/// sentinel — masking is graph-wide, so one masked name poisons
/// the whole table (partial resolution is impossible by
/// construction). The masked count is the closest HONEST
/// measure available: classifying a resource as a `Messages<T>`
/// wrapper NEEDS readable names, and bevy_ecs 0.20.1's own
/// channel registry is private, so "registered message channels"
/// cannot be counted exactly in a masked build — the count is of
/// un-inspectable registered resource components.
fn classify_resource_components(
    entries: &[(bevy_ecs::component::ComponentId, String)],
) -> Result<Vec<EventChannel>, EventResolutionFailure> {
    let mut channels = Vec::new();
    for (id, name) in entries {
        if name == MASKED_NAME_SENTINEL {
            let masked = entries
                .iter()
                .filter(|(_, n)| n == MASKED_NAME_SENTINEL)
                .count();
            return Err(EventResolutionFailure::NamesMasked {
                uninspectable_resources: masked,
            });
        }
        let Some(inner) = name.as_str().strip_prefix(MESSAGES_RESOURCE_PREFIX) else {
            continue;
        };
        let inner = inner.strip_suffix('>').unwrap_or(inner);
        if crate::discovery::census::is_engine_type(inner) {
            continue;
        }
        channels.push(EventChannel {
            component_id: *id,
            full_path: name.clone(),
            inner_type: inner.to_string(),
        });
    }
    Ok(channels)
}

/// Arm one resolved channel: look up the wrapper resource
/// ENTITY and take the INITIAL changed-tick snapshot (the poll
/// invariant's comparison basis is the PREVIOUS FRAME'S
/// snapshot — for frame 0 this IS the baseline, so the
/// first driver-frame poll compares against it). Run start only;
/// no dispatch here.
pub(crate) fn arm_event_watch(
    world: &World,
    channel: EventChannel,
) -> Result<EventWatch, EventResolutionFailure> {
    let Some(entity) = world.resource_entities().get(channel.component_id) else {
        return Err(EventResolutionFailure::ArmFailed {
            full_path: channel.full_path.clone(),
            why: "the resource entity is not in the World (deregistered?)",
        });
    };
    let ticks = world
        .get_entity(entity)
        .ok()
        .and_then(|e| e.get_change_ticks_by_id(channel.component_id));
    let Some(ticks) = ticks else {
        return Err(EventResolutionFailure::ArmFailed {
            full_path: channel.full_path.clone(),
            why: "the entity exposes no change ticks for the wrapper component",
        });
    };
    Ok(EventWatch {
        component_id: channel.component_id,
        full_path: channel.full_path,
        last_changed_tick: ticks.changed.get(),
    })
}

/// Resolve ONE `on_event` short name against the extracted
/// channels: final path-segment match (probe-verified form —
/// `ObjectiveWon` matches `my_game::events::ObjectiveWon` and
/// `ObjectiveWon` itself). More than one distinct channel
/// matching the same final segment is AMBIGUITY, never a silent
/// pick: returns the candidates so the load rejection names all.
pub(crate) fn resolve_event_short_name(
    channels: &[EventChannel],
    short_name: &str,
) -> Result<EventChannel, EventResolutionFailure> {
    let matches: Vec<&EventChannel> = channels
        .iter()
        .filter(|ch| {
            ch.inner_type
                .rsplit("::")
                .next()
                .is_some_and(|seg| seg == short_name)
        })
        .collect();
    match matches.len() {
        0 => Err(EventResolutionFailure::Unresolvable {
            short_name: short_name.to_string(),
            channels: channels.len(),
        }),
        1 => Ok(EventChannel {
            component_id: matches[0].component_id,
            full_path: matches[0].full_path.clone(),
            inner_type: matches[0].inner_type.clone(),
        }),
        _ => {
            let mut candidates: Vec<String> = matches.iter().map(|c| c.full_path.clone()).collect();
            candidates.sort();
            Err(EventResolutionFailure::Ambiguous {
                short_name: short_name.to_string(),
                candidates,
            })
        }
    }
}

// ---------------------------------------------------------------------------
// Unit twins: on_event resolution seam (T-EVENT-6 and companions).
// The masked-names case CANNOT be produced from the `it` suite (the
// host graph carries bevy_ecs/debug via the bevy metacrate), so the
// resolution/classification seam is pure over fed inputs and pinned
// here.
// ---------------------------------------------------------------------------
#[cfg(test)]
mod event_resolution_tests {
    use super::*;

    fn cid(i: u8) -> bevy_ecs::component::ComponentId {
        // Synthetic ids: the classification keys on them, never on
        // real-world allocation.
        bevy_ecs::component::ComponentId::new(i as usize)
    }

    /// Clean build (names readable): game channels extract with
    /// full paths; engine-internal channels are filtered out.
    #[test]
    fn classification_extracts_game_channels_only() {
        let entries = vec![
            (
                cid(1),
                "bevy_ecs::message::messages::Messages<trinc::events::Whack>".to_string(),
            ),
            // Engine-owned message channel: filtered (same
            // ownership rule as the census channel count).
            (
                cid(2),
                "bevy_ecs::message::messages::Messages<bevy_ecs::message::MessageCursor<bevy_ecs::message::Wack>>".to_string(),
            ),
            // Unrelated resource: not a message wrapper at all.
            (cid(3), "my_game::resources::ScoreBoard".to_string()),
        ];
        let channels = classify_resource_components(&entries).expect("readable names classify");
        assert_eq!(channels.len(), 1, "only the game channel survives");
        assert_eq!(channels[0].inner_type, "trinc::events::Whack");
        assert_eq!(
            channels[0].full_path,
            "bevy_ecs::message::messages::Messages<trinc::events::Whack>"
        );
    }

    /// T-EVENT-6 (the masked-names twin, P3): a masked entry in
    /// the resource table REJECTS with the count-diagnostic and
    /// the game-developer remediation — the TYPO wording never
    /// appears (that is T-EVENT-4's class), and the count names
    /// how many registered resources could not be inspected.
    #[test]
    fn masked_names_reject_with_count_diagnostic_not_typo_wording() {
        let entries = vec![
            (cid(1), MASKED_NAME_SENTINEL.to_string()),
            (cid(2), MASKED_NAME_SENTINEL.to_string()),
            (cid(3), "my_game::resources::ScoreBoard".to_string()),
        ];
        let err = classify_resource_components(&entries).unwrap_err();
        match &err {
            EventResolutionFailure::NamesMasked {
                uninspectable_resources,
            } => {
                assert_eq!(
                    *uninspectable_resources, 2,
                    "the count names the un-inspectable resources"
                );
            }
            other => panic!("masked names must yield NamesMasked, got {other:?}"),
        }
        let msg = err.to_string();
        assert!(
            msg.contains("names masked"),
            "the diagnostic must carry the masked class marker, got: {msg}"
        );
        assert!(
            msg.contains("2"),
            "the diagnostic carries the count, got: {msg}"
        );
        assert!(
            msg.contains("debug"),
            "the diagnostic states the remediation in game-developer \
             terms (enable bevy_ecs/debug in the game's dependency \
             graph), got: {msg}"
        );
        assert!(
            !msg.contains("spelling"),
            "masked is NOT the typo class — no spelling wording, got: {msg}"
        );
        assert!(
            !msg.contains("add_message"),
            "masked is NOT the typo class — no add_message remediation, \
             got: {msg}"
        );
    }

    /// Short-name resolution (T-EVENT-4's seam, pure half): final
    /// path-segment match; ambiguity is loud, never a silent pick.
    #[test]
    fn short_name_resolution_matches_final_segment_and_rejects_ambiguity_loudly() {
        let entries = vec![
            (
                cid(1),
                "bevy_ecs::message::messages::Messages<trinc::events::Whack>".to_string(),
            ),
            (
                cid(2),
                "bevy_ecs::message::messages::Messages<menu::Whack>".to_string(),
            ),
            (
                cid(3),
                "bevy_ecs::message::messages::Messages<trinc::events::MenuOpened>".to_string(),
            ),
        ];
        let channels = classify_resource_components(&entries).unwrap();
        // Unique final segment: arms the RIGHT channel.
        let hit = resolve_event_short_name(&channels, "MenuOpened").expect("unique name arms");
        assert_eq!(hit.component_id, cid(3));
        assert_eq!(hit.inner_type, "trinc::events::MenuOpened");
        // Ambiguous final segment: loud, naming BOTH candidates,
        // in its OWN diagnostic arm — must NOT carry the typo
        // wording (no "matches"-negation lead, no add_message /
        // check-the-spelling remediation) nor the channel-count
        // parenthetical (round-3 F3: a reused arm garbles two
        // contradictory clauses into one message).
        let err = resolve_event_short_name(&channels, "Whack").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("ambiguous") || msg.contains("AMBIGUOUS"),
            "an ambiguous short name never picks silently, got: {msg}"
        );
        assert!(
            msg.contains("menu::Whack") && msg.contains("trinc::events::Whack"),
            "the ambiguity names every candidate, got: {msg}"
        );
        assert!(
            !msg.contains("no registered message channel"),
            "the ambiguity diagnostic must not open with the typo lead \
             (two channels DO match), got: {msg}"
        );
        assert!(
            !msg.contains("check the spelling"),
            "spelling remediation is wrong for ambiguity, got: {msg}"
        );
        // Typo class: counts the resolvable channels as context.
        let err = resolve_event_short_name(&channels, "MonkWhak").unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("MonkWhak") && msg.contains("3 resolvable"),
            "the typo rejection names the authored name and channel \
             context, got: {msg}"
        );
        assert!(
            msg.contains("add_message"),
            "the typo remediation is in game-developer terms, got: {msg}"
        );
    }
}
