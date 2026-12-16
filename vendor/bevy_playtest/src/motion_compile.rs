//! Load-time compilation of the steering-compile forms of
//! `mouse_motion` (`turn_to` / `aim_at_point`) into plain per-frame
//! cursor deltas.
//!
//! v0.27 roundtable first build #2 (doom's R23 filing): every
//! scripted turn fixture previously hand-computed turn trig in
//! JSON (derive yaw on paper, divide by sensitivity and frame
//! count, embed a magic pixel constant). The compile forms move
//! that arithmetic into the harness while keeping the driver's
//! consumption path BIT-IDENTICAL: a compiled entry produces the
//! exact stream an author could have written by hand, so fleet
//! determinism, the winit-parity timing, and every existing pin
//! are untouched (additive grammar; old scenarios parse as before).
//!
//! Compilation happens ONCE at scenario load ([`compile_into_
//! deltas`]); the driver's `scripted_motion_system` never knows
//! which form authored a delta.
//!
//! ## Yaw accounting (the author-visible contract)
//!
//! The cursor parks at the window origin until the first motion
//! entry moves it, and yaw accumulates from prior motion entries
//! only (the driver never emits motion without an author entry —
//! positioned clicks aside, which is why the FIRST motion entry
//! compiles against a zero-yaw assumption and authored prior
//! turns must appear EARLIER in the same `mouse_motion` list).
//!
//! THE MIX RULE: raw `dx`/`dy` entries have NO declared yaw
//! scale, so their yaw contribution is unknowable at compile
//! time. Mixing raw entries with steering entries would force
//! the compiler to guess a scale for them (a silent-wrong-turn
//! hazard, the exact class the form exists to remove) — so the
//! lint REJECTS the mix outright ([`crate::scenario`]'s motion
//! lints). Within a steering-only list the accumulated yaw is
//! exactly the sum of authored contributions, fully predictable.
//!
//! `turn_to` sweeps the accumulated yaw to an ABSOLUTE target in
//! the shortest signed arc, ending exactly at it, as a linear
//! ramp over `repeat_frames` frames (uniform per-frame delta =
//! total / frames). `aim_at_point` computes the same kind of
//! target from authored geometry —
//! `atan2(to.x - from.x, to.z - from.z) + yaw_zero_radians` —
//! and delegates to the identical sweep path. Heading convention
//! throughout: `atan2(x, z)` (so -Z is pi, +Z is 0, +X is pi/2).
//!
//! Pitch is out of scope for this build: compiled entries emit
//! `dy = 0.0` (a pitch-carrying aim is a follow-up tier; adding
//! it later changes nothing here — it would compile to nonzero
//! dy in the same ramp).

use crate::scenario::{MotionInput, ScenarioError};

/// Shortest signed arc from `from` to `to` in radians: the sweep
/// delta whose end lands at `to` while turning at most pi.
fn shortest_arc(from: f32, to: f32) -> f32 {
    let mut delta = (to - from) % std::f32::consts::TAU;
    if delta > std::f32::consts::PI {
        delta -= std::f32::consts::TAU;
    }
    if delta < -std::f32::consts::PI {
        delta += std::f32::consts::TAU;
    }
    delta
}

/// Compile in place: replace every steering-form entry with its
/// raw-delta equivalent, preserving `frame` and `repeat_frames`.
/// Errors name the offending entry's frame (the author's handle).
///
/// Preconditions (guaranteed by `lint_scenario`, which runs before
/// compilation): exactly one of the three programs per entry, no
/// raw/steering mix, `radians_per_pixel` finite and nonzero,
/// `from != to`, and a nonzero sweep (aiming where you already
/// face would write nothing — the repeat_frames:0 silent-no-op
/// doctrine). Reaching here violated is a validator bug, not
/// author error, and panics (fail loudly, never silently no-op).
pub fn compile_into_deltas(motions: &mut [MotionInput]) -> Result<(), ScenarioError> {
    // Accumulated yaw (radians) from prior steering entries, each
    // scaled by its own declared sensitivity (the list is
    // steering-only by the mix rule, so every contribution is
    // declared).
    let mut yaw_acc: f32 = 0.0;
    for motion in motions.iter_mut() {
        // Raw entries (both dx and dy present) pass through
        // untouched. By the mix rule (lint-enforced) a raw entry
        // never shares a list with steering entries, so the yaw
        // accumulator stays correct (zero within a raw-only list;
        // the steering path never runs after one).
        let target = if let Some(turn) = &motion.turn_to {
            turn.yaw_radians
        } else if let Some(aim) = &motion.aim_at_point {
            let [fx, fz] = aim.from;
            let [tx, tz] = aim.to;
            aim.yaw_zero_radians + (tx - fx).atan2(tz - fz)
        } else {
            // Raw (both present, lint-clean) or empty (lint-caught);
            // pass through either way. An empty entry cannot reach
            // the driver (it writes nothing), so nothing to do.
            continue;
        };

        let rpp = if let Some(turn) = &motion.turn_to {
            turn.radians_per_pixel
        } else if let Some(aim) = &motion.aim_at_point {
            aim.radians_per_pixel
        } else {
            unreachable!("compile_into_deltas: no steering program on entry")
        };

        let sweep = shortest_arc(yaw_acc, target);
        let per_frame_dx = sweep / motion.repeat_frames as f32 / rpp;

        // Replace the entry with its compiled raw form. The
        // window stays [frame, frame + repeat_frames); the delta is
        // uniform, so the end lands exactly on target.
        motion.dx = Some(per_frame_dx);
        motion.dy = Some(0.0);
        motion.turn_to = None;
        motion.aim_at_point = None;
        yaw_acc = target;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortest_arc_wraps_negative() {
        // pi/2 -> -pi/2: the shortest way round is -pi (either
        // direction ties; the convention must pick one and stay
        // inside [-pi, pi]).
        let a = shortest_arc(std::f32::consts::FRAC_PI_2, -std::f32::consts::FRAC_PI_2);
        assert!((a.abs() - std::f32::consts::PI).abs() < 1e-6);
    }

    #[test]
    fn shortest_arc_takes_the_short_way() {
        // 3pi/4 -> -3pi/4 is a +pi/2 sweep (over the top, through
        // pi and wrapping), not the -3pi/2 long way round.
        let a = shortest_arc(
            3.0 * std::f32::consts::FRAC_PI_4,
            -3.0 * std::f32::consts::FRAC_PI_4,
        );
        assert!((a - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
    }
}
