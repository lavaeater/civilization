//! Input shared by the standalone and network maps.
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

#[derive(Resource, Default)]
pub(crate) struct BoardTap(pub Option<Vec2>);

#[derive(bevy::ecs::system::SystemParam)]
pub struct BoardClick<'w, 's> {
    mouse: Res<'w, ButtonInput<MouseButton>>,
    windows: Query<'w, 's, &'static Window, With<PrimaryWindow>>,
    tap: Option<Res<'w, BoardTap>>,
}

impl BoardClick<'_, '_> {
    pub fn position(&self) -> Option<Vec2> {
        if self.mouse.just_pressed(MouseButton::Left) {
            self.windows.single().ok()?.cursor_position()
        } else {
            self.tap.as_ref()?.0
        }
    }
}

#[derive(Default)]
pub(crate) struct Pinch(Option<([u64; 2], [Vec2; 2])>);

impl Pinch {
    pub fn motion(&mut self, touches: &Touches, board: Vec2) -> Option<([Vec2; 2], [Vec2; 2])> {
        let previous = self.0.take();
        let mut fingers = touches.iter();
        let (Some(a), Some(b), None) = (fingers.next(), fingers.next(), fingers.next()) else {
            return None;
        };
        let (a, b) = if a.id() < b.id() { (a, b) } else { (b, a) };
        if ![a, b].iter().all(|t| t.start_position().cmplt(board).all()) {
            return None;
        }
        let ids = [a.id(), b.id()];
        let points = [a.position(), b.position()];
        self.0 = Some((ids, points));
        let (prev, old) = previous?;
        (prev == ids && old != points).then_some((old, points))
    }
}

/// Keep the same world point under the midpoint as the fingers move apart.
pub(crate) fn pan_zoom(
    center: &mut Vec3,
    scale: &mut f32,
    size: Vec2,
    fit: f32,
    old: [Vec2; 2],
    new: [Vec2; 2],
) {
    let span = |p: [Vec2; 2]| p[0].distance(p[1]).max(8.);
    let offset = |p: [Vec2; 2]| (p[0] + p[1] - size) * Vec2::new(0.5, -0.5);
    let next = (*scale * span(old) / span(new)).clamp(fit / 24., fit);
    *center += (offset(old) * *scale - offset(new) * next).extend(0.);
    *scale = next;
}
