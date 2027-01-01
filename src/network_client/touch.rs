use super::*;
use bevy::picking::pointer::{PointerAction, PointerId, PointerInput};

#[derive(Component, Default)]
pub(crate) struct ScrollPane;

pub(super) fn board_size(size: Vec2) -> Vec2 {
    if size.x < 800.0 && size.y > size.x {
        Vec2::new(size.x, size.y * 0.52)
    } else {
        Vec2::new(size.x - panel_width(size), size.y)
    }
}

fn panel_width(size: Vec2) -> f32 {
    (size.x * 0.46).clamp(340., PANEL_WIDTH).min(size.x * 0.65)
}

pub(super) fn layout(
    state: Res<State<GameState>>,
    windows: Query<&Window>,
    mut scale: ResMut<UiScale>,
    mut panels: Query<&mut Node, With<OnlineUiRoot>>,
    panes: Query<&Children, With<ScrollPane>>,
    mut children: Query<&mut Node, Without<OnlineUiRoot>>,
    mut previous: Local<Option<f32>>,
) {
    let Ok(window) = windows.single() else { return };
    for list in &panes {
        for entity in list.iter() {
            if let Ok(mut node) = children.get_mut(entity)
                && node.flex_shrink != 0.
            {
                node.flex_shrink = 0.;
            }
        }
    }
    let size = window.size();
    let board = board_size(size);
    let factor = match state.get() {
        GameState::Online => {
            let bottom = board.x == size.x;
            if let Ok(mut panel) = panels.single_mut() {
                let height = if bottom { percent(48.) } else { percent(100.) };
                let width = if bottom {
                    percent(100.)
                } else {
                    px(panel_width(size).max(340.))
                };
                if panel.height != height || panel.width != width {
                    panel.height = height;
                    panel.width = width;
                }
            }
            if bottom {
                (size.x / 360.).min(1.)
            } else {
                (panel_width(size) / 340.).min(1.)
            }
        }
        GameState::Menu | GameState::OnlineSetup => (size.x / 380.).min(1.),
        _ => {
            if let Some(old) = previous.take() {
                scale.0 = old;
            }
            return;
        }
    };
    if previous.is_none() || scale.is_changed() {
        *previous = Some(scale.0);
    }
    let factor = factor.max(0.5);
    if scale.0 != factor {
        scale.0 = factor;
    }
}

pub(super) struct Contact {
    start: Vec2,
    panel: bool,
    canceled: bool,
}

// Keep Bevy's normal click path for taps, cancel releases after scrolling or multitouch.
pub(super) fn scroll(
    mut commands: Commands,
    pressed: Query<Entity, With<bevy::ui::Pressed>>,
    mut events: MessageMutator<PointerInput>,
    mut tap: ResMut<crate::board_input::BoardTap>,
    mut active: Local<std::collections::HashMap<u64, Contact>>,
    windows: Query<&Window>,
    state: Res<State<GameState>>,
    scale: Res<UiScale>,
    mut panes: Query<(&mut ScrollPosition, &ComputedNode, &UiGlobalTransform), With<ScrollPane>>,
) {
    let Ok(window) = windows.single() else { return };
    tap.0 = None;
    let board = board_size(window.size());
    for event in events.read() {
        let PointerId::Touch(id) = event.pointer_id else {
            continue;
        };
        let pos = event.location.position;
        match event.action {
            PointerAction::Press(_) => {
                let multi = !active.is_empty();
                for contact in active.values_mut() {
                    contact.canceled = true;
                }
                active.insert(
                    id,
                    Contact {
                        start: pos,
                        panel: *state.get() != GameState::Online || !pos.cmplt(board).all(),
                        canceled: multi,
                    },
                );
            }
            PointerAction::Move { delta } => {
                let single = active.len() == 1;
                if let Some(contact) = active.get_mut(&id) {
                    contact.canceled |= pos.distance(contact.start) > 12.;
                    if contact.panel
                        && single
                        && contact.canceled
                        && let Some((mut scroll, node, _)) =
                            panes.iter_mut().find(|(_, node, transform)| {
                                node.contains_point(
                                    **transform,
                                    contact.start * window.scale_factor(),
                                )
                            })
                    {
                        let max = ((node.content_size().y - node.size().y)
                            * node.inverse_scale_factor())
                        .max(0.);
                        scroll.y = (scroll.y - delta.y / scale.0).clamp(0., max);
                    }
                }
            }
            PointerAction::Release(_) | PointerAction::Cancel => {
                let Some(contact) = active.remove(&id) else {
                    continue;
                };
                if contact.canceled || pos.distance(contact.start) > 12. {
                    // Cancel only reaches the current hover target. A swipe can
                    // leave the original button before the finger lifts.
                    for button in &pressed {
                        commands.entity(button).remove::<bevy::ui::Pressed>();
                    }
                    event.action = PointerAction::Cancel;
                } else if *state.get() == GameState::Playing
                    && pressed.is_empty()
                    && matches!(event.action, PointerAction::Release(_))
                {
                    tap.0 = Some(pos);
                }
            }
            _ => {}
        }
    }
}

pub(super) fn gesture(
    center: &mut Vec3,
    scale: &mut f32,
    size: Vec2,
    old: [Vec2; 2],
    new: [Vec2; 2],
) {
    let (home, fit) = map_frame(size);
    crate::board_input::pan_zoom(center, scale, size, fit, old, new);
    let next = *scale;
    let board = board_size(size);
    let origin = MAP_CENTER + (home - MAP_CENTER) * (next / fit);
    let limit = (board * (fit - next) * 0.5).extend(0.);
    *center = center.clamp(origin - limit, origin + limit);
}

#[test]
fn pinch_and_pan_keep_the_world_point_under_the_fingers() {
    for size in [
        Vec2::new(390., 844.),
        Vec2::new(844., 390.),
        Vec2::new(1024., 768.),
    ] {
        let (home, fit) = map_frame(size);
        let mut center = home;
        let mut scale = fit;
        let focus = board_size(size) * 0.4;
        let pair = |radius: f32| [focus - Vec2::X * radius, focus + Vec2::X * radius];
        let world = |camera: Vec3, zoom: f32, p: Vec2| {
            camera.truncate() + (p - size * 0.5) * Vec2::new(1., -1.) * zoom
        };
        let anchor = world(home, fit, focus);
        gesture(&mut center, &mut scale, size, pair(40.), pair(80.));
        assert!((scale - fit * 0.5).abs() < 0.00001);
        assert!(anchor.distance(world(center, scale, focus)) < 0.001);
        let delta = Vec2::new(20., -15.);
        gesture(
            &mut center,
            &mut scale,
            size,
            pair(80.),
            pair(80.).map(|p| p + delta),
        );
        assert!(anchor.distance(world(center, scale, focus + delta)) < 0.001);
        gesture(&mut center, &mut scale, size, pair(80.), pair(10.));
        assert_eq!(scale, fit);
        assert!(home.distance(center) < 0.001);
    }
}

#[test]
fn button_taps_release_but_swipes_and_two_finger_gestures_cancel() {
    use PointerAction::{Cancel, Move, Press, Release};
    use bevy::picking::pointer::{Location, PointerButton};
    let mut app = App::new();
    app.add_message::<PointerInput>()
        .init_resource::<crate::board_input::BoardTap>()
        .insert_resource(State::new(GameState::Online))
        .insert_resource(UiScale(1.))
        .add_systems(Update, scroll);
    app.world_mut().spawn(Window::default());
    let mut send = |id, y, action| {
        app.world_mut().write_message(PointerInput::new(
            PointerId::Touch(id),
            Location {
                target: bevy::camera::NormalizedRenderTarget::None {
                    width: 1280,
                    height: 720,
                },
                position: Vec2::new(1200., y),
            },
            action,
        ));
        app.world_mut().run_schedule(Update);
        app.world()
            .resource::<Messages<PointerInput>>()
            .iter_current_update_messages()
            .last()
            .unwrap()
            .action
    };
    let down = || Press(PointerButton::Primary);
    let up = || Release(PointerButton::Primary);
    send(1, 100., down());
    assert!(matches!(send(1, 102., up()), Release(_)));
    send(2, 100., down());
    send(
        2,
        140.,
        Move {
            delta: Vec2::Y * 40.,
        },
    );
    assert!(matches!(send(2, 100., up()), Cancel));
    send(3, 100., down());
    send(4, 200., down());
    assert!(matches!(send(3, 100., up()), Cancel));
    assert!(matches!(send(4, 200., up()), Cancel));
}

#[test]
fn standalone_board_accepts_only_single_taps_outside_pressed_controls() {
    use crate::board_input::BoardTap;
    use bevy::picking::pointer::{Location, PointerButton};
    let mut app = App::new();
    app.add_message::<PointerInput>()
        .init_resource::<BoardTap>()
        .insert_resource(State::new(GameState::Playing))
        .insert_resource(UiScale(0.5))
        .add_systems(Update, scroll);
    app.world_mut().spawn(Window::default());
    let point = Vec2::new(192., 300.);
    let send = |app: &mut App, id, action| {
        app.world_mut().write_message(PointerInput::new(
            PointerId::Touch(id),
            Location {
                target: bevy::camera::NormalizedRenderTarget::None {
                    width: 390,
                    height: 844,
                },
                position: point,
            },
            action,
        ));
        app.world_mut().run_schedule(Update);
        app.world().resource::<BoardTap>().0
    };
    let press = PointerAction::Press(PointerButton::Primary);
    let release = PointerAction::Release(PointerButton::Primary);
    assert_eq!(send(&mut app, 1, press), None);
    assert_eq!(send(&mut app, 1, release), Some(point));
    app.world_mut().run_schedule(Update);
    assert_eq!(app.world().resource::<BoardTap>().0, None);
    send(&mut app, 2, press);
    send(&mut app, 3, press);
    assert_eq!(send(&mut app, 2, release), None);
    assert_eq!(send(&mut app, 3, release), None);
    send(&mut app, 4, press);
    app.world_mut().spawn(bevy::ui::Pressed);
    assert_eq!(send(&mut app, 4, release), None);
}
