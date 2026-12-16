//! The input channels the harness bots write.
//!
//! Bots write Bevy's own input messages (keyboard, mouse, scroll,
//! gamepad, window events) the way winit or gilrs would. [`prepare_channels`]
//! makes sure every channel and the `ButtonInput` / accumulator resources
//! games read exist, and runs Bevy's translation systems on apps that
//! have no `InputPlugin` (e.g. `MinimalPlugins`).

use bevy_app::App;
use bevy_ecs::schedule::IntoScheduleConfigs;
use bevy_input::keyboard::{KeyCode, KeyboardFocusLost, KeyboardInput};
use bevy_input::prelude::ButtonInput;

/// Register the input channels and resources the bots write and games
/// read, plus Bevy's translation systems when the app has no
/// `InputPlugin`.
pub(crate) fn prepare_channels(app: &mut App) {
    // The harness writes keyboard messages; ensure they are registered
    // even on apps that never set up input. Games commonly read
    // ButtonInput<KeyCode>; MinimalPlugins lacks InputPlugin, so the
    // harness seeds the resource AND runs the event->ButtonInput
    // translation system. Without it, synthetic KeyboardInput events are
    // never observed by ButtonInput-based games (silent vacuous pass).
    app.add_message::<KeyboardInput>();
    app.add_message::<KeyboardFocusLost>();
    app.init_resource::<ButtonInput<KeyCode>>();
    app.init_resource::<ButtonInput<bevy_input::keyboard::Key>>();
    // Mouse messages: same seeding rationale as keyboard — games read
    // ButtonInput<MouseButton>; MinimalPlugins lacks InputPlugin, so the
    // harness registers the message, seeds the resource and runs the
    // event->ButtonInput translation system.
    app.add_message::<bevy_input::mouse::MouseButtonInput>();
    app.init_resource::<ButtonInput<bevy_input::mouse::MouseButton>>();
    // Raw mouse motion: same seeding rationale — winit writes
    // `MouseMotion` (derived from device events) and InputPlugin's
    // `accumulate_mouse_motion_system` sums it into
    // `AccumulatedMouseMotion`, which motion-reader games (camera
    // pan, look controls) poll each frame. MinimalPlugins apps lack
    // both, so the harness registers the message, seeds the resource
    // and runs the accumulator. Under InputPlugin graphs the
    // accumulator must NOT be duplicated: two copies double-sum the
    // same messages and games read 2× deltas — vacuously failing
    // motion-magnitude thresholds, desyncing replay comparisons.
    app.add_message::<bevy_input::mouse::MouseMotion>();
    app.init_resource::<bevy_input::mouse::AccumulatedMouseMotion>();
    // Raw scroll wheel: same seeding rationale as motion — winit writes
    // `MouseWheel` and InputPlugin's `accumulate_mouse_scroll_system`
    // sums it into `AccumulatedMouseScroll`, which zoom-reader games
    // poll each frame. MinimalPlugins apps lack both, so the harness
    // registers the message, seeds the resource and runs the
    // accumulator. Under InputPlugin graphs the accumulator must NOT
    // be duplicated (same double-sum argument as motion above).
    app.add_message::<bevy_input::mouse::MouseWheel>();
    app.init_resource::<bevy_input::mouse::AccumulatedMouseScroll>();
    // Gamepad channels: the bot plays the backend role (spawn pad
    // entity + GamepadConnectionEvent + RawGamepadEvent feed —
    // exactly what bevy_gilrs writes in a live run), so the raw
    // channels must exist even on apps that never set up input.
    // MinimalPlugins lacks InputPlugin's gamepad arm, so the harness
    // registers the raw channels AND the engine's own processing
    // pair (see the !InputPlugin fallback below). Derived channels
    // (GamepadEvent, Gamepad*ChangedEvent) are registered by the
    // same fallback or by InputPlugin; the bot never writes them
    // (the engine derives them — the gamepad dual-form doctrine).
    app.add_message::<bevy_input::gamepad::RawGamepadEvent>();
    app.add_message::<bevy_input::gamepad::RawGamepadButtonChangedEvent>();
    app.add_message::<bevy_input::gamepad::RawGamepadAxisChangedEvent>();
    app.add_message::<bevy_input::gamepad::GamepadConnectionEvent>();
    app.add_message::<bevy_input::gamepad::GamepadEvent>();
    app.add_message::<bevy_input::gamepad::GamepadButtonChangedEvent>();
    app.add_message::<bevy_input::gamepad::GamepadButtonStateChangedEvent>();
    app.add_message::<bevy_input::gamepad::GamepadAxisChangedEvent>();
    // Wrapped window-event forms: bevy_picking's mouse backend reads
    // `WindowEvent::CursorMoved`/`WindowEvent::MouseButtonInput` (what
    // winit writes). The mouse bots write these alongside the raw
    // forms so pointer-driven games (bevy_ui picking) see bot input.
    app.add_message::<bevy_window::WindowEvent>();
    // Order: translate BEFORE game systems in Update so games observe the
    // same-frame state (matching InputPlugin's placement in PreUpdate).
    // ONLY register when the app has no input plugin of its own: a second
    // copy of `keyboard_input_system` in PreUpdate is not harmless —
    // `ButtonInput::clear()` in the second copy wipes the first copy's
    // fresh `just_pressed` state before Update runs. Both copies read the
    // same message queue, so a release+repress batch in one frame
    // self-heals (the re-press re-inserts `just_pressed`) — but an
    // ISOLATED press on a key already in `pressed` is a no-op in the
    // second copy, and the transition is lost. Games polling
    // `just_pressed` — the standard Bevy idiom — then never see isolated
    // presses, silently: `pressed` still works, so movement bots look
    // fine while menu/selection logic is deaf. Guarding on the plugin
    // (rather than probing schedules) keeps MinimalPlugins apps working:
    // the resource seeding above still applies, and the translation
    // systems run exactly once regardless of plugin graph.
    if !app.is_plugin_added::<bevy_input::InputPlugin>() {
        app.add_systems(
            bevy_app::prelude::PreUpdate,
            (
                bevy_input::keyboard::keyboard_input_system,
                bevy_input::mouse::mouse_button_input_system,
                bevy_input::mouse::accumulate_mouse_motion_system,
                bevy_input::mouse::accumulate_mouse_scroll_system,
                bevy_input::gamepad::gamepad_connection_system,
                bevy_input::gamepad::gamepad_event_processing_system
                    .after(bevy_input::gamepad::gamepad_connection_system),
            ),
        );
    }
}
