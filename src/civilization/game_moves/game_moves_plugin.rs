use crate::GameActivity;
use crate::civilization::concepts::{
    recalculate_civ_card_moves_for_player, recalculate_trade_moves_for_player,
};
use crate::civilization::game_moves::game_moves_components::AvailableMoves;
use crate::civilization::game_moves::game_moves_events::RecalculatePlayerMoves;
use crate::civilization::game_moves::game_moves_systems::*;
use crate::civilization::game_moves::game_moves_triggers::*;
use bevy::prelude::{App, IntoScheduleConfigs, Plugin, SystemCondition, Update, in_state};

pub struct GameMovesPlugin;

impl Plugin for GameMovesPlugin {
    fn build(&self, app: &mut App) {
        app.register_type::<AvailableMoves>()
            .add_message::<RecalculatePlayerMoves>()
            .add_systems(
                Update,
                (
                    recalculate_pop_exp_moves_for_player
                        .run_if(in_state(GameActivity::PopulationExpansion)),
                    recalculate_movement_moves_for_player.run_if(in_state(GameActivity::Movement)),
                    recalculate_city_construction_moves_for_player
                        .run_if(in_state(GameActivity::CityConstruction)),
                    recalculate_city_support_moves_for_player.run_if(
                        in_state(GameActivity::CheckCitySupportAfterRemoveSurplusPopulation)
                            .or_else(in_state(
                                GameActivity::CheckCitySupportAfterResolveCalamities,
                            )),
                    ),
                    recalculate_trade_moves_for_player.run_if(in_state(GameActivity::Trade)),
                    recalculate_civ_card_moves_for_player
                        .run_if(in_state(GameActivity::AcquireCivilizationCards)),
                ),
            )
            .add_observer(on_add_manual_expansion)
            .add_observer(on_add_perform_movement)
            .add_observer(on_add_is_building)
            .add_observer(on_add_has_just_moved)
            .add_observer(on_add_has_too_many_cities)
            .add_observer(on_add_needs_trade_move)
            .add_observer(on_add_player_acquiring_civ_cards);
    }
}
