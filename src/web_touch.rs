//! Forward canvas contacts to both Bevy picking and the game's touch systems.
use bevy::input::touch::TouchPhase;
use bevy::prelude::*;
use bevy::window::{PrimaryWindow, WindowEvent};
use std::cell::RefCell;
use std::collections::VecDeque;

thread_local! {
    static INPUT: RefCell<Queue> = RefCell::default();
}

#[derive(Default)]
struct Queue {
    pending: VecDeque<(u64, TouchPhase, Vec2)>,
}

impl Queue {
    // A slow frame can contain a whole tap or pinch. Picking needs a frame
    // to establish the pressed button, and the camera needs the initial span.
    fn drain_frame(&mut self, mut send: impl FnMut(u64, TouchPhase, Vec2)) {
        let Some(&(_, first, _)) = self.pending.front() else {
            return;
        };
        while let Some(&(id, phase, pos)) = self.pending.front() {
            if phase != first {
                break;
            }
            self.pending.pop_front();
            send(id, phase, pos);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(super) fn install(app: &mut App) {
    use std::collections::HashSet;
    use web_sys::wasm_bindgen::{JsCast, closure::Closure};
    let Some(canvas) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.get_element_by_id("bevy"))
    else {
        return;
    };
    let mut active = HashSet::new();
    let target = canvas.clone();
    let handler =
        Closure::<dyn FnMut(web_sys::PointerEvent)>::new(move |event: web_sys::PointerEvent| {
            if event.pointer_type() != "touch" {
                return;
            }
            // Own touch only. Avoid a duplicate winit contact or compatibility click.
            event.stop_immediate_propagation();
            event.prevent_default();
            let pointer = event.pointer_id();
            let id = pointer as u64;
            let rect = target.get_bounding_client_rect();
            let pos = Vec2::new(
                (f64::from(event.client_x()) - rect.left()) as f32,
                (f64::from(event.client_y()) - rect.top()) as f32,
            );
            let phase = match event.type_().as_str() {
                "pointerdown" => {
                    let _ = target.set_pointer_capture(pointer);
                    active.insert(id);
                    TouchPhase::Started
                }
                "pointermove" => {
                    if !active.contains(&id) {
                        return;
                    }

                    TouchPhase::Moved
                }
                kind => {
                    if !active.remove(&id) {
                        return;
                    }
                    if kind == "pointerup" {
                        TouchPhase::Ended
                    } else {
                        TouchPhase::Canceled
                    }
                }
            };
            INPUT.with_borrow_mut(|q| q.pending.push_back((id, phase, pos)));
        });
    for name in [
        "pointerdown",
        "pointermove",
        "pointerup",
        "pointercancel",
        "lostpointercapture",
    ] {
        canvas
            .add_event_listener_with_callback_and_bool(name, handler.as_ref().unchecked_ref(), true)
            .expect("canvas pointer listener");
    }
    handler.forget();
    app.add_systems(
        First,
        pump.after(bevy::ecs::message::MessageUpdateSystems)
            .before(bevy::picking::PickingSystems::Input),
    );
}

fn pump(
    _main_thread: bevy::ecs::system::NonSendMarker,
    window: Single<Entity, With<PrimaryWindow>>,
    mut picking: MessageWriter<WindowEvent>,
    mut touches: MessageWriter<TouchInput>,
) {
    INPUT.with_borrow_mut(|q| {
        q.drain_frame(|id, phase, position| {
            let input = TouchInput {
                window: *window,
                id,
                phase,
                position,
                force: None,
            };
            picking.write(WindowEvent::TouchInput(input));
            touches.write(input);
        })
    });
}
#[test]
fn fast_tap_and_pinch_keep_distinct_frames() {
    use TouchPhase::{Ended, Moved, Started};
    let mut q = Queue::default();
    for (id, phase) in [
        (1, Started),
        (1, Ended),
        (2, Started),
        (3, Started),
        (2, Moved),
        (3, Moved),
        (2, Ended),
        (3, Ended),
    ] {
        q.pending.push_back((id, phase, Vec2::ZERO));
    }
    for expected in [
        vec![Started],
        vec![Ended],
        vec![Started; 2],
        vec![Moved; 2],
        vec![Ended; 2],
    ] {
        let mut frame = vec![];
        q.drain_frame(|_, phase, _| frame.push(phase));
        assert_eq!(frame, expected);
    }
    assert!(q.pending.is_empty());
}

#[test]
fn queued_tap_activates_a_bevy_button_once() {
    use bevy::picking::{
        InteractionPlugin, PickingPlugin, PickingSystems,
        backend::{HitData, PointerHits},
        input::touch_pick_events,
        pointer::PointerId,
    };
    use bevy::ui_widgets::{Activate, Button, ButtonPlugin};
    #[derive(Resource, Default)]
    struct Clicks(u32);
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        PickingPlugin,
        InteractionPlugin,
        ButtonPlugin,
    ))
    .add_message::<WindowEvent>()
    .add_message::<TouchInput>()
    .init_resource::<Clicks>()
    .add_systems(
        First,
        pump.after(bevy::ecs::message::MessageUpdateSystems)
            .before(PickingSystems::Input),
    )
    .add_systems(First, touch_pick_events.in_set(PickingSystems::Input));
    let window = app
        .world_mut()
        .spawn((Window::default(), PrimaryWindow))
        .id();
    let button = app
        .world_mut()
        .spawn(Button)
        .observe(|_: On<Activate>, mut count: ResMut<Clicks>| count.0 += 1)
        .id();
    INPUT.with_borrow_mut(|q| {
        for phase in [TouchPhase::Started, TouchPhase::Ended] {
            q.pending.push_back((1, phase, Vec2::splat(60.)));
        }
    });
    for _ in 0..2 {
        // Substitute only the renderer's hit test.
        app.world_mut().write_message(PointerHits::new(
            PointerId::Touch(1),
            vec![(button, HitData::new(window, 0., None, None))],
            1.,
        ));
        app.update();
    }
    assert_eq!(app.world().resource::<Clicks>().0, 1);
}

#[test]
fn queued_pinch_zooms_online_camera_before_both_fingers_lift() {
    use TouchPhase::{Ended, Moved, Started};
    let mut app = App::new();
    app.add_plugins(MinimalPlugins)
        .add_message::<WindowEvent>()
        .add_message::<TouchInput>()
        .init_resource::<Touches>()
        .insert_resource(State::new(crate::GameState::Online))
        .add_systems(First, pump.after(bevy::ecs::message::MessageUpdateSystems))
        .add_systems(PreUpdate, bevy::input::touch::touch_screen_input_system)
        .add_systems(Update, crate::network_client::frame_online_map);
    app.world_mut().spawn((
        Window {
            resolution: (390, 844).into(),
            ..default()
        },
        PrimaryWindow,
    ));
    let camera = app
        .world_mut()
        .spawn((
            crate::civilization::GameCamera,
            Transform::default(),
            Projection::Orthographic(OrthographicProjection::default_2d()),
        ))
        .id();
    INPUT.with_borrow_mut(|q| {
        for (phase, radius) in [(Started, 50.), (Moved, 100.), (Ended, 100.)] {
            for (id, x) in [(1, 195. - radius), (2, 195. + radius)] {
                q.pending.push_back((id, phase, Vec2::new(x, 200.)));
            }
        }
    });
    let mut step = || {
        app.update();
        let Projection::Orthographic(ortho) = app.world().get::<Projection>(camera).unwrap() else {
            panic!()
        };
        ortho.scale
    };
    let fit = step();
    assert!((step() - fit / 2.).abs() < 0.0001);
    assert!((step() - fit / 2.).abs() < 0.0001);
}
