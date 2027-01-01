//! Clicks on the hand-rolled game buttons (calamity, city, trade, civ-card and sandbox
//! UIs).
//!
//! Bevy 0.20 deprecated `Interaction` in favour of `ui_widgets::Button`, which reports
//! a click as an `Activate` entity event, and picking's `Hovered`/`Pressed` for state.
//! The button systems here are ordinary state-gated systems that look up an action
//! component on the clicked entity, so one global observer forwards every `Activate`
//! as a [`ButtonActivated`] message they can read. Hover and press colours come from
//! lava_ui_builder's `InteractionPalette`, which reads `Hovered`/`Pressed`.
//!
//! `Activate` fires when the pointer is released over the button (or on ENTER/SPACE
//! while focused), where `Interaction::Pressed` used to fire on press.

use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::{Activate, Button};

/// A clickable game button: the headless widget plus hover tracking for its palette.
pub fn game_button() -> impl Bundle {
    (Button, Hovered::default())
}

/// A button entity was clicked (released over it, or activated from the keyboard).
#[derive(Message, Clone, Copy, Debug)]
pub struct ButtonActivated(pub Entity);

pub struct ButtonActivationPlugin;

impl Plugin for ButtonActivationPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(
            PostUpdate,
            fit_board_panels.before(bevy::ui::UiSystems::Prepare),
        )
        .add_message::<ButtonActivated>()
        .add_observer(
            |activate: On<Activate>, mut activated: MessageWriter<ButtonActivated>| {
                activated.write(ButtonActivated(activate.entity));
            },
        );
    }
}

/// Default desktop placement of the phase controls. On narrow screens the
/// whole group sits above the status strip, including its picking geometry.
#[derive(Component)]
pub(crate) enum BoardPanel {
    Movement,
    Construction,
}

fn fit_board_panels(
    windows: Query<&Window>,
    scale: Option<Res<UiScale>>,
    mut panels: Query<(&BoardPanel, &ComputedNode, &mut Node, &mut UiTransform)>,
) {
    let (Ok(window), Some(scale)) = (windows.single(), scale) else {
        return;
    };
    for (panel, computed, mut node, mut transform) in &mut panels {
        let compact = window.width() < 1000.;
        let (left, top, bottom, placement) = if compact {
            let size = (computed.size() * computed.inverse_scale_factor()).max(Vec2::ONE);
            let room = Vec2::new(window.width() - 24., window.height() * 0.43);
            let zoom = (room / size).min_element().clamp(0.5, 2.) / scale.0;
            (
                percent(50.),
                Val::Auto,
                px(144.),
                UiTransform {
                    translation: Val2::percent(-50., (1. - zoom) * 50.),
                    scale: Vec2::splat(zoom),
                    ..default()
                },
            )
        } else {
            match panel {
                BoardPanel::Movement => {
                    (percent(58.), percent(58.), Val::Auto, UiTransform::IDENTITY)
                }
                BoardPanel::Construction => {
                    (percent(50.), Val::Auto, px(20.), UiTransform::IDENTITY)
                }
            }
        };
        if (node.left, node.top, node.bottom) != (left, top, bottom) {
            node.left = left;
            node.top = top;
            node.bottom = bottom;
        }
        transform.set_if_neq(placement);
    }
}
