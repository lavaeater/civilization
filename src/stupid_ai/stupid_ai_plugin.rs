use crate::stupid_ai::*;
use crate::{GameActivity, GameState};
use bevy::app::{Plugin, Update};
use bevy::prelude::{App, IntoScheduleConfigs, OnEnter, SystemCondition, in_state};

pub struct StupidAiPlugin;

impl Plugin for StupidAiPlugin {
    fn build(&self, app: &mut App) {
        app.add_message::<StupidAiMessage>()
            .add_message::<SelectStupidMove>()
            .register_type::<Personality>()
            .init_resource::<AiMoveQueue>()
            .init_resource::<MovementLoopGuard>()
            .add_systems(OnEnter(GameActivity::Movement), reset_movement_loop_guard)
            .add_systems(
                Update,
                (
                    setup_stupid_ai.run_if(in_state(GameState::Playing)),
                    drain_ai_move_queue.run_if(in_state(GameState::Playing)),
                    select_stupid_pop_exp.run_if(in_state(GameActivity::PopulationExpansion)),
                    select_stupid_movement.run_if(in_state(GameActivity::Movement)),
                    select_stupid_city_building.run_if(in_state(GameActivity::CityConstruction)),
                    select_stupid_city_elimination.run_if(
                        in_state(GameActivity::CheckCitySupportAfterRemoveSurplusPopulation)
                            .or_else(in_state(
                                GameActivity::CheckCitySupportAfterResolveCalamities,
                            )),
                    ),
                    select_stupid_trade_move.run_if(in_state(GameActivity::Trade)),
                    select_stupid_civ_card_move
                        .run_if(in_state(GameActivity::AcquireCivilizationCards)),
                ),
            )
            .add_observer(on_add_available_moves);
    }
}
