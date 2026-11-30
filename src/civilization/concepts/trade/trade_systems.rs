use crate::GameActivity;
use crate::civilization::concepts::acquire_trade_cards::PlayerTradeCards;
use crate::civilization::concepts::acquire_trade_cards::TradeCard;
use crate::civilization::concepts::trade::trade_components::{
    AvailableTradeOfferActions, CanTrade, CreateOfferButton, CreateOfferModal, DoneTradingButton,
    InSettlement, NeedsTradeMove, OpenTradeOffer, PlayerSettlements, PlayerTradeInterests,
    PublishedOffer, SettlementModal, TradeOffer,
};
use crate::civilization::concepts::trade::trade_events::SendTradingCardsCommand;
use crate::civilization::concepts::trade::trade_functions::{
    AiOfferPlan, cheapest_cards_to_give, describe_outcome, plan_ai_dump_offers, plan_ai_offers,
    plan_ai_offers_to,
};
use crate::civilization::concepts::trade::trade_inbox::{
    InboxCardContainer, InboxCounterText, MyDealsContainer, OnTheTableContainer, OnTheTableTitle,
    TableLogContainer, TableLogToggle, TableTickerText, TradeInbox,
};
use crate::civilization::concepts::trade::trade_resources::{
    CreateOfferState, TradeCountdown, TradePhaseState, TradeUiState,
};
use crate::civilization::concepts::trade::trade_rounds::{
    DealPayment, HumanRound, LeavingTrade, MAX_TRADE_ROUNDS, REPLY_USED, RoundStep, RoundSubmitted,
    TradeRounds, WATCHED_ROUND_SECONDS, can_cover, incoming_senders, promised_elsewhere,
};
use crate::civilization::concepts::trade::trade_table_ui::{SayButton, TalkComposerModal};
use crate::civilization::concepts::trade::trade_talk::RepliesUsed;
use crate::civilization::concepts::trade::trade_talk::{TableKnowledge, TalkKind, TradeTalk};
use crate::civilization::game_moves::RecalculatePlayerMoves;
use crate::civilization::game_moves::{
    AcquireCivilizationCardsMove, AvailableMoves, GameMove, TradeMove,
};
use crate::civilization::ui::{ButtonActivated, game_button};
use crate::civilization::{
    AvailableCivCards, CivCardName, PlayerCities, PlayerCivilizationCards, TradeCardTrait,
    TradePhaseUiRoot,
};
use crate::stupid_ai::{
    AgentControlled, DEFAULT_TRUST, HIDDEN_CALAMITY_COST, IsHuman, Personality, TradeTrust,
    accepts_calamity_offload, best_treachery_victim, calamity_dump_allowance, deceit,
    hidden_cards_to_trade, honesty_of_delivery, offer_creation_chance, stop_trading_round,
    trade_accept_margin, treachery_victim_value,
};
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use lava_ui_builder::{InteractionPalette, LavaTheme};
use rand::RngExt;

pub fn check_trade_gate(
    players_can_trade: Query<(Entity, &CanTrade)>,
    trade_offers: Query<(Entity, &TradeOffer)>,
    mut commands: Commands,
    mut next_state: ResMut<NextState<GameActivity>>,
) {
    // Only end trading when NO players remain. Individual players leaving
    // (including the human) should not end the phase — the countdown timer
    // or all players finishing will eventually bring this to zero.
    if players_can_trade.iter().len() == 0 {
        debug!("No players left trading. Ending trade phase.");
        for (entity, _) in trade_offers.iter() {
            commands.entity(entity).despawn();
        }
        next_state.set(GameActivity::ResolveCalamities);
    }
}

pub fn settle_trades(
    mut commands: Commands,
    mut trades_query: Query<(Entity, &mut TradeOffer)>,
    mut command_writer: MessageWriter<SendTradingCardsCommand>,
) {
    for (trade_offer_entity, mut offer) in &mut trades_query {
        if offer.is_player_settled() {
            debug!("Players have settled this trade, let's send out some cards!");
            command_writer.write(SendTradingCardsCommand::new(
                offer.initiator,
                offer.receiver,
                offer.initiator_cards.clone(),
            ));
            command_writer.write(SendTradingCardsCommand::new(
                offer.receiver,
                offer.initiator,
                offer.receiver_cards.clone(),
            ));
            offer.system_settled = true;
        } else if offer.is_system_settled() {
            commands.entity(trade_offer_entity).despawn();
        }
    }
}

/// Hover and press colours for the trade panel's buttons. The palette system owns
/// their `BackgroundColor`, so recolour them by changing these, not the colour.
pub(crate) const CREATE_OFFER_PALETTE: InteractionPalette = InteractionPalette {
    none: Color::srgb(0.2, 0.5, 0.3),
    hovered: Color::srgb(0.3, 0.6, 0.4),
    pressed: Color::srgb(0.3, 0.6, 0.4),
};
pub(crate) const DONE_TRADING_PALETTE: InteractionPalette = InteractionPalette {
    none: Color::srgb(0.5, 0.3, 0.2),
    hovered: Color::srgb(0.6, 0.4, 0.3),
    pressed: Color::srgb(0.3, 0.6, 0.3),
};
pub(crate) const ACCEPT_OFFER_PALETTE: InteractionPalette = InteractionPalette {
    none: Color::srgb(0.2, 0.5, 0.3),
    hovered: Color::srgb(0.25, 0.55, 0.35),
    pressed: Color::srgb(0.3, 0.7, 0.4),
};

pub fn setup_trade(
    mut commands: Commands,
    trading_players_query: Query<(&PlayerTradeCards, Entity, Has<IsHuman>, &Name)>,
    _ui_theme: Res<LavaTheme>,
    mut trade_ui_state: ResMut<TradeUiState>,
    mut next_state: ResMut<NextState<GameActivity>>,
    mut rounds: ResMut<TradeRounds>,
    mut replies: ResMut<RepliesUsed>,
) {
    rounds.start();
    replies.0.clear();
    let mut players_that_can_trade_count: usize = 0;
    for (trade_cards, player, is_human, name) in trading_players_query.iter() {
        if trade_cards.has_tradeable_calamity() {
            // Self-play diagnostics: who starts trading with a calamity to pass on.
            info!(
                "[TRADE_DIAG] {name} starts with a calamity: commodities={} tradeable={} can_trade={}",
                trade_cards.commodity_cards().values().sum::<usize>(),
                trade_cards.number_of_tradeable_cards(),
                trade_cards.can_trade()
            );
        }
        if trade_cards.can_trade() {
            if is_human {
                trade_ui_state.human_player = Some(player);
            }
            commands.entity(player).insert(CanTrade);
            commands
                .entity(player)
                .insert(PlayerTradeInterests::from_trade_cards(trade_cards));
            players_that_can_trade_count += 1;
        }
    }
    // Skip trade phase entirely if fewer than 2 players can trade at the start
    if players_that_can_trade_count < 2 {
        debug!("Not enough players can trade at start. Skipping trade phase.");
        next_state.set(GameActivity::ResolveCalamities);
    }
}

pub fn remove_rejected_trades(
    trade_offers: Query<(Entity, &TradeOffer), With<PublishedOffer>>,
    mut commands: Commands,
) {
    for (entity, offer) in trade_offers.iter() {
        if offer.trade_rejected() || offer.is_system_settled() {
            commands.entity(entity).despawn();
        }
    }
}

/// Reset the trade countdown timer for every published trade offer that has been accepted.
/// This queue is needed because a player can only accept one trade at a time. We need to
/// prevent them from accepting multiple trades, and prevent other players from accepting trades.
/// While another player is in the middle of a trade.
/// Good description, but does it make any sense whatsoever?
/// Yes, it kinda does, actually. This makes everyone on hold until the trade is DONE. Huh.
///
pub fn delay_trade_moves_if_offers_are_accepted(
    trade_offers: Query<&TradeOffer, With<PublishedOffer>>,
    mut trade_countdown: ResMut<TradeCountdown>,
) {
    for offer in trade_offers.iter() {
        if offer.trade_accepted() {
            trade_countdown.trade_timer.reset();
        }
    }
}

pub fn begin_trade_settlement(
    trade_offers: Query<(Entity, &TradeOffer), (With<PublishedOffer>, Without<InSettlement>)>,
    mut player_settlement_query: Query<&mut PlayerSettlements>,
    mut commands: Commands,
) {
    for (trade_entity, offer) in trade_offers.iter() {
        if offer.trade_accepted() {
            /* So much needs to happen here! */
            /*
            First, this is actually interactive. Say for instance that we are doing a trade with
            only three cards each. Ok, fine, but we still need to figure out what the hidden card is.
            Also, we need to "lock" that player from accepting other trades right now, until this
            particular trade is done. We need some kind of settlement order for trades. We could end
            up with a previously accepted trade that no longer is viable for either party.

            So a trade, when ending up here, needs to be... prioritized?
            Needs a queue number? Needs to be put in a resource?

            No, we use components, as per usual. Use the ECS.

            So what we do is we check if a player already has a trade settlement in progress.

            But that trade settlement needs to have a queue of sorts to keep track of all trades that needs settling.

            So the trade itself needs to be marked as "in settlement" and then added to a queue for the
            players involved with it.
             */
            let initiator = offer.initiator;
            let receiver = offer.receiver;

            // `commands.entity(..).insert(..)` is deferred, so we must not insert and then immediately
            // expect the component to be visible via `player_settlement_query` in the same system run.
            // Instead, if the component is missing, insert an initialized value that already includes
            // this trade.
            if let Ok(mut initiator_settlements) = player_settlement_query.get_mut(initiator) {
                initiator_settlements.trades.push_back(trade_entity);
            } else {
                let mut initiator_settlements = PlayerSettlements::default();
                initiator_settlements.trades.push_back(trade_entity);
                commands.entity(initiator).insert(initiator_settlements);
            }

            if let Ok(mut receiver_settlements) = player_settlement_query.get_mut(receiver) {
                receiver_settlements.trades.push_back(trade_entity);
            } else {
                let mut receiver_settlements = PlayerSettlements::default();
                receiver_settlements.trades.push_back(trade_entity);
                commands.entity(receiver).insert(receiver_settlements);
            }

            commands.entity(trade_entity).insert(InSettlement); //Makes sure we don't end up here again!
        }
    }
}

/// On `NeedsTradeMove` components on AI players after a trade countdown finishes.
///
/// This system ticks the `TradeCountdown` timer every frame and checks if it has just finished. If it
/// has, all AI players with a `CanTrade` component but without a `NeedsTradeMove` or `IsHuman` component
/// are given a `NeedsTradeMove` component, triggering the AI to make a trade move.
pub fn trigger_trade_moves(
    time: Res<Time>,
    mut trade_countdown: ResMut<TradeCountdown>,
    can_trade_query: Query<Entity, (With<CanTrade>, Without<NeedsTradeMove>, Without<IsHuman>)>,
    mut commands: Commands,
) {
    if trade_countdown
        .trade_timer
        .tick(time.delta())
        .just_finished()
    {
        for entity in can_trade_query.iter() {
            debug!("This guy needs a trade move!");
            commands.entity(entity).insert(NeedsTradeMove);
        }
    }
}

pub fn handle_send_trading_cards_command(
    mut command_reader: MessageReader<SendTradingCardsCommand>,
    mut player_trading_cards: Query<&mut PlayerTradeCards>,
) {
    for event in command_reader.read() {
        debug!("Sending trading cards!");
        let mut sender_trade_cards = player_trading_cards.get_mut(event.sending_player).unwrap();
        let mut cards_to_send: HashMap<TradeCard, usize> = HashMap::new();
        for (trade_card, count) in &event.cards_to_send {
            if let Some(cards) = sender_trade_cards.remove_n_trade_cards(*count, *trade_card) {
                cards_to_send.insert(*trade_card, cards);
            }
        }
        if !cards_to_send.is_empty() {
            let mut target_trade_cards = player_trading_cards
                .get_mut(event.receiving_player)
                .unwrap();
            for (card, count) in cards_to_send {
                // Records the sender for any calamity in the bundle: rule
                // 29.61 bars them from being a secondary victim of it, and
                // 30.221 makes them the beneficiary of Treachery.
                target_trade_cards.add_traded_cards(card, count, event.sending_player);
            }
        }
    }
}

pub fn recalculate_civ_card_moves_for_player(
    mut recalc_player_reader: MessageReader<RecalculatePlayerMoves>,
    player_query: Query<(
        &PlayerTradeCards,
        &PlayerCivilizationCards,
        Option<&crate::civilization::Treasury>,
    )>,
    cards: Res<AvailableCivCards>,
    mut commands: Commands,
) {
    for event in recalc_player_reader.read() {
        if let Ok((player_trade_cards, player_civ_cards, treasury)) = player_query.get(event.player)
        {
            commands.entity(event.player).remove::<AvailableMoves>();
            let mut moves: HashMap<usize, GameMove> = HashMap::default();
            let mut command_index = 0;

            let credits = cards.total_credits(&player_civ_cards.cards);
            let has_mining = player_civ_cards.owns(&CivCardName::Mining);
            // Rule 31.1: a purchase is met by commodity cards *and* treasury
            // tokens (one point each), so both count toward what is affordable.
            let buying_power = player_trade_cards.total_stack_value_with_mining(has_mining)
                + treasury.map_or(0, crate::civilization::Treasury::tokens_in_treasury);

            let affordable_cards: Vec<CivCardName> = cards
                .cards
                .iter()
                .filter(|card| {
                    !player_civ_cards.owns(&card.name)
                        && player_civ_cards.has_prerequisites(&card.prerequisites)
                        && card.calculate_cost(&credits) as usize <= buying_power
                })
                .map(|card| card.name)
                .collect();

            for card_name in &affordable_cards {
                command_index += 1;
                moves.insert(
                    command_index,
                    GameMove::AcquireCivilizationCards(AcquireCivilizationCardsMove::AcquireCard(
                        *card_name,
                    )),
                );
            }

            command_index += 1;
            moves.insert(
                command_index,
                GameMove::AcquireCivilizationCards(
                    AcquireCivilizationCardsMove::DoneAcquiringCards,
                ),
            );

            commands
                .entity(event.player)
                .insert(AvailableMoves { moves });
        }
    }
}

pub fn recalculate_trade_moves_for_player(
    mut recalc_player_reader: MessageReader<RecalculatePlayerMoves>,
    player_cards_query: Query<&PlayerTradeCards, With<CanTrade>>,
    player_wants_query: Query<(Entity, &PlayerTradeInterests)>,
    trade_offer_query: Query<(Entity, &TradeOffer)>,
    mut player_settlements_query: Query<&mut PlayerSettlements>,
    mut commands: Commands,
) {
    /*
    So, what is a trade move? How do we define it so it can be chosen by an AI player?
     */

    for event in recalc_player_reader.read() {
        commands.entity(event.player).remove::<AvailableMoves>();
        let mut moves = HashMap::default();
        let mut command_index = 0;
        let mut is_not_settling_trade = true;
        // we cannot create new trades or stop trading while we need to settle a trade.
        if let Ok(mut player_settlement) = player_settlements_query.get_mut(event.player) {
            if !player_settlement.trades.is_empty() && player_settlement.current_trade.is_none() {
                player_settlement.current_trade =
                    Some(player_settlement.trades.pop_front().unwrap());
            }
            if let Some(current_trade) = player_settlement.current_trade {
                debug!("Player needs to settle a trade");
                is_not_settling_trade = false;
                command_index += 1;
                moves.insert(
                    command_index,
                    GameMove::Trade(TradeMove::SettleTrade(current_trade)),
                );
            } else {
                commands.entity(event.player).remove::<PlayerSettlements>();
            }
        }
        if is_not_settling_trade {
            if let Ok(trading_cards) = player_cards_query.get(event.player) {
                for (receiver, player_wants) in player_wants_query
                    .iter()
                    .filter(|(receiver, _)| *receiver != event.player)
                {
                    // We could make this happen only for computer players, not human players.
                    let matching_cards = trading_cards
                        .commodity_cards()
                        .iter()
                        .filter(|(card, _)| player_wants.wants.contains(card))
                        .map(|(card, size)| (*card, *size))
                        .collect::<HashMap<TradeCard, usize>>();

                    command_index += 1;
                    moves.insert(
                        command_index,
                        GameMove::Trade(TradeMove::ProposeTrade(receiver, matching_cards.clone())),
                    );

                    for (trade_offer_entity, trade_offer) in trade_offer_query.iter() {
                        if let Some(offer_actions) =
                            trade_offer.get_trade_offer_actions(event.player)
                        {
                            for action in offer_actions {
                                match action {
                                    AvailableTradeOfferActions::CanAccept => {
                                        command_index += 1;
                                        moves.insert(
                                            command_index,
                                            GameMove::Trade(TradeMove::AcceptOrDeclineTrade(
                                                trade_offer_entity,
                                            )),
                                        );
                                    }
                                    AvailableTradeOfferActions::Decline => {
                                        command_index += 1;
                                        moves.insert(
                                            command_index,
                                            GameMove::Trade(TradeMove::AutoDeclineTrade(
                                                trade_offer_entity,
                                            )),
                                        );
                                    }
                                }
                            }
                        }
                    }
                    command_index += 1;
                    moves.insert(command_index, GameMove::Trade(TradeMove::StopTrading));
                }
            }
            commands.entity(event.player).remove::<NeedsTradeMove>();
        }
        if moves.is_empty() {
            commands.entity(event.player).remove::<CanTrade>();
        } else {
            commands
                .entity(event.player)
                .insert(AvailableMoves::new(moves));
        }
    }
}

/// Marker component for the countdown timer text
#[derive(bevy::prelude::Component, Default)]
pub struct TradeCountdownText;

/// Marker component for the player's cards display
#[derive(bevy::prelude::Component, Default)]
pub struct PlayerCardsDisplay;

/// Set up the trade phase UI overlay
pub fn setup_trade_phase_ui(
    mut commands: Commands,
    trade_ui_state: Res<TradeUiState>,
    human_player_query: Query<(&Name, &PlayerTradeCards), With<IsHuman>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
    mut inbox: ResMut<TradeInbox>,
) {
    inbox.reset();
    trade_phase_state.human_done = false;
    trade_phase_state.create_offer_modal_open = false;
    trade_phase_state.settlement_modal_open = false;
    trade_phase_state.talk_modal_open = false;

    // Get human player's cards for display - handle case where no human player exists
    let human_data = if let Some(human) = trade_ui_state.human_player {
        human_player_query.get(human).ok()
    } else {
        human_player_query.iter().next()
    };

    let Some((player_name, player_cards)) = human_data else {
        // No human player - skip trade UI setup (AI-only game)
        debug!("No human player found, skipping trade phase UI");
        return;
    };

    // Build the trade UI overlay
    commands
        .spawn((
            TradePhaseUiRoot,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(20.0),
                top: Val::Percent(10.0),
                width: Val::Percent(60.0),
                height: Val::Percent(80.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(16.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.1, 0.1, 0.15, 0.95)),
        ))
        .with_children(|parent| {
            // Header row with title and countdown
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(50.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    margin: UiRect::bottom(Val::Px(16.0)),
                    ..Default::default()
                })
                .with_children(|header| {
                    // Title
                    header.spawn((
                        Text::new("⚖️ TRADE PHASE"),
                        TextFont {
                            font_size: FontSize::Px(28.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.9, 0.8, 0.3)),
                    ));

                    // Which round, and who it waits for.
                    header.spawn((
                        TradeCountdownText,
                        Text::new("Round 1"),
                        TextFont {
                            font_size: FontSize::Px(24.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.8, 0.8, 0.8)),
                    ));
                });

            // Buttons first, so a long offers list can never push them off screen.
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(50.0),
                    flex_shrink: 0.0,
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    margin: UiRect::bottom(Val::Px(8.0)),
                    ..Default::default()
                })
                .with_children(|buttons| {
                    // Create Offer button
                    buttons
                        .spawn((
                            game_button(),
                            CreateOfferButton,
                            Node {
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                                justify_content: JustifyContent::Center,
                                ..Default::default()
                            },
                            BackgroundColor(CREATE_OFFER_PALETTE.none),
                            CREATE_OFFER_PALETTE,
                        ))
                        .with_child((
                            Text::new("➕ Propose"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));

                    // Say what you want or have, to the table.
                    buttons
                        .spawn((
                            game_button(),
                            SayButton,
                            Node {
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                                justify_content: JustifyContent::Center,
                                ..Default::default()
                            },
                            BackgroundColor(CREATE_OFFER_PALETTE.none),
                            CREATE_OFFER_PALETTE,
                        ))
                        .with_child((
                            Text::new("💬 Say…"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));

                    // End this round: what you did goes to the table.
                    buttons
                        .spawn((
                            game_button(),
                            EndRoundButton,
                            Node {
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                                justify_content: JustifyContent::Center,
                                ..Default::default()
                            },
                            BackgroundColor(ACCEPT_OFFER_PALETTE.none),
                            ACCEPT_OFFER_PALETTE,
                        ))
                        .with_child((
                            EndRoundLabel,
                            Text::new("End round ▶"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));

                    // Done Trading button
                    buttons
                        .spawn((
                            game_button(),
                            DoneTradingButton,
                            Node {
                                padding: UiRect::axes(Val::Px(20.0), Val::Px(12.0)),
                                justify_content: JustifyContent::Center,
                                ..Default::default()
                            },
                            BackgroundColor(DONE_TRADING_PALETTE.none),
                            DONE_TRADING_PALETTE,
                        ))
                        .with_child((
                            Text::new("Done Trading"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));
                });
            // Player trading status row
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Row,
                    flex_wrap: FlexWrap::Wrap,
                    margin: UiRect::bottom(Val::Px(8.0)),
                    ..Default::default()
                })
                .with_children(|status_row| {
                    status_row.spawn((
                        Text::new("Trading: "),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.6, 0.6, 0.6)),
                    ));
                    status_row.spawn((
                        PlayerTradingStatusDisplay,
                        Text::new("Loading..."),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.7, 0.9, 0.7)),
                    ));
                });

            // Player's cards section
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Auto,
                    flex_direction: FlexDirection::Column,
                    margin: UiRect::bottom(Val::Px(16.0)),
                    padding: UiRect::all(Val::Px(12.0)),
                    ..Default::default()
                })
                .insert(BackgroundColor(Color::srgba(0.15, 0.15, 0.2, 0.8)))
                .with_children(|cards_section| {
                    // Section header
                    cards_section.spawn((
                        Text::new(format!("Your Cards ({player_name})")),
                        TextFont {
                            font_size: FontSize::Px(16.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.7, 0.7, 0.7)),
                    ));

                    // Cards display
                    cards_section
                        .spawn((
                            PlayerCardsDisplay,
                            Node {
                                width: Val::Percent(100.0),
                                height: Val::Auto,
                                flex_direction: FlexDirection::Row,
                                flex_wrap: FlexWrap::Wrap,
                                margin: UiRect::top(Val::Px(8.0)),
                                ..Default::default()
                            },
                        ))
                        .with_children(|cards_row| spawn_hand_chips(cards_row, player_cards));
                });

            // The inbox: one card at a time, what is waiting, your own
            // deals, and the rest of the table as a quiet log.
            parent
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_grow: 1.0,
                    // Shrink to the space left; the log scrolls inside.
                    min_height: Val::Px(0.0),
                    flex_direction: FlexDirection::Column,
                    ..Default::default()
                })
                .with_children(|inbox| {
                    inbox.spawn((
                        InboxCardContainer,
                        Node {
                            width: Val::Percent(100.0),
                            min_height: Val::Px(150.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(12.0)),
                            border: UiRect::left(Val::Px(4.0)),
                            ..Default::default()
                        },
                        BackgroundColor(Color::srgba(0.18, 0.17, 0.14, 0.95)),
                        BorderColor::all(Color::srgb(0.85, 0.65, 0.25)),
                    ));
                    inbox.spawn((
                        InboxCounterText,
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(12.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.85, 0.75, 0.4)),
                        Node {
                            margin: UiRect::vertical(Val::Px(6.0)),
                            ..Default::default()
                        },
                    ));
                    inbox.spawn((
                        Text::new("Your deals"),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.7, 0.7, 0.7)),
                    ));
                    inbox.spawn((
                        MyDealsContainer,
                        Node {
                            width: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(6.0)),
                            margin: UiRect::bottom(Val::Px(8.0)),
                            ..Default::default()
                        },
                        BackgroundColor(Color::srgba(0.12, 0.14, 0.2, 0.7)),
                    ));
                    inbox.spawn((
                        OnTheTableTitle,
                        Text::new("On the table"),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.7, 0.7, 0.7)),
                    ));
                    inbox.spawn((
                        OnTheTableContainer,
                        Node {
                            width: Val::Percent(100.0),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            padding: UiRect::all(Val::Px(6.0)),
                            margin: UiRect::bottom(Val::Px(8.0)),
                            ..Default::default()
                        },
                        BackgroundColor(Color::srgba(0.14, 0.12, 0.18, 0.7)),
                    ));
                    inbox
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            align_items: AlignItems::Center,
                            flex_shrink: 0.0,
                            ..Default::default()
                        })
                        .with_children(|row| {
                            row.spawn((
                                game_button(),
                                TableLogToggle,
                                Node {
                                    padding: UiRect::axes(Val::Px(8.0), Val::Px(3.0)),
                                    margin: UiRect::right(Val::Px(8.0)),
                                    ..Default::default()
                                },
                                BackgroundColor(CREATE_OFFER_PALETTE.none),
                                CREATE_OFFER_PALETTE,
                            ))
                            .with_child((
                                Text::new("Table log"),
                                TextFont {
                                    font_size: FontSize::Px(11.0),
                                    ..Default::default()
                                },
                                TextColor(Color::WHITE),
                            ));
                            row.spawn((
                                TableTickerText,
                                Text::new(""),
                                TextFont {
                                    font_size: FontSize::Px(11.0),
                                    ..Default::default()
                                },
                                TextColor(Color::srgb(0.55, 0.55, 0.6)),
                            ));
                        });
                    inbox.spawn((
                        TableLogContainer,
                        Node {
                            display: Display::None,
                            width: Val::Percent(100.0),
                            flex_grow: 1.0,
                            min_height: Val::Px(0.0),
                            flex_direction: FlexDirection::Column,
                            justify_content: JustifyContent::FlexEnd,
                            overflow: Overflow::clip_y(),
                            margin: UiRect::top(Val::Px(4.0)),
                            padding: UiRect::all(Val::Px(6.0)),
                            ..Default::default()
                        },
                        BackgroundColor(Color::srgba(0.1, 0.1, 0.12, 0.5)),
                    ));
                });
        });
}

/// One coloured chip per card in the hand: commodities, then calamities.
fn spawn_hand_chips(cards_row: &mut ChildSpawnerCommands, player_cards: &PlayerTradeCards) {
    let mut commodities: Vec<(TradeCard, usize)> =
        player_cards.commodity_cards().into_iter().collect();
    commodities.sort_by_key(|(card, _)| card.value());
    let chips = commodities
        .into_iter()
        .flat_map(|(card, count)| std::iter::repeat_n((card, commodity_color(card)), count))
        .chain(
            player_cards
                .calamity_cards()
                .into_iter()
                .map(|card| (card, Color::srgb(0.8, 0.2, 0.2))),
        );
    for (card, color) in chips {
        cards_row
            .spawn((
                Node {
                    padding: UiRect::axes(Val::Px(8.0), Val::Px(4.0)),
                    margin: UiRect::all(Val::Px(2.0)),
                    ..Default::default()
                },
                BackgroundColor(color),
            ))
            .with_child((
                Text::new(format!("{card}")),
                TextFont {
                    font_size: FontSize::Px(12.0),
                    ..Default::default()
                },
                TextColor(ink_on(color)),
            ));
    }
}

/// Keep "Your Cards" in step with the hand: trades settle while the panel
/// is open, and it used to show the hand the phase started with.
pub fn refresh_player_cards_display(
    mut commands: Commands,
    trade_ui_state: Res<TradeUiState>,
    changed_cards: Query<&PlayerTradeCards, (With<IsHuman>, Changed<PlayerTradeCards>)>,
    display: Query<Entity, With<PlayerCardsDisplay>>,
) {
    let Some(human) = trade_ui_state.human_player else {
        return;
    };
    let Ok(cards) = changed_cards.get(human) else {
        return;
    };
    for entity in &display {
        commands
            .entity(entity)
            .despawn_related::<Children>()
            .with_children(|row| spawn_hand_chips(row, cards));
    }
}

/// Text colour that reads on `background`: dark on the pale commodities
/// (Salt, Ivory, Papyrus, Gold...), white on the rest.
pub(crate) fn ink_on(background: Color) -> Color {
    let c = background.to_linear();
    let luminance = 0.2126 * c.red + 0.7152 * c.green + 0.0722 * c.blue;
    if luminance > 0.25 {
        Color::srgb(0.08, 0.08, 0.1)
    } else {
        Color::WHITE
    }
}

pub(crate) fn commodity_color(card: TradeCard) -> Color {
    match card {
        TradeCard::Hides => Color::srgb(0.6, 0.4, 0.2),
        TradeCard::Ochre => Color::srgb(0.8, 0.4, 0.2),
        TradeCard::Iron => Color::srgb(0.5, 0.5, 0.5),
        TradeCard::Papyrus => Color::srgb(0.9, 0.9, 0.7),
        TradeCard::Salt => Color::srgb(0.9, 0.9, 0.9),
        TradeCard::Grain => Color::srgb(0.8, 0.7, 0.3),
        TradeCard::Cloth => Color::srgb(0.6, 0.3, 0.6),
        TradeCard::Bronze => Color::srgb(0.8, 0.5, 0.2),
        TradeCard::Spices => Color::srgb(0.7, 0.5, 0.3),
        TradeCard::Resin => Color::srgb(0.5, 0.3, 0.1),
        TradeCard::Gems => Color::srgb(0.3, 0.7, 0.9),
        TradeCard::Dye => Color::srgb(0.8, 0.2, 0.5),
        TradeCard::Wine => Color::srgb(0.6, 0.1, 0.2),
        TradeCard::Oil => Color::srgb(0.3, 0.4, 0.2),
        TradeCard::Silver => Color::srgb(0.7, 0.7, 0.8),
        TradeCard::Ivory => Color::srgb(0.95, 0.95, 0.9),
        TradeCard::Gold => Color::srgb(0.9, 0.8, 0.2),
        _ => Color::srgb(0.4, 0.4, 0.4), // Calamities and unknown
    }
}

/// Clean up the trade phase UI when leaving trade
pub fn cleanup_trade_phase_ui(
    mut commands: Commands,
    trade_ui_query: Query<Entity, With<TradePhaseUiRoot>>,
    open_offers_query: Query<Entity, With<OpenTradeOffer>>,
    modals: Query<
        Entity,
        Or<(
            With<CreateOfferModal>,
            With<SettlementModal>,
            With<TalkComposerModal>,
        )>,
    >,
    talk: Query<Entity, With<TradeTalk>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
) {
    for entity in &talk {
        commands.entity(entity).despawn();
    }
    // The dialogs are top-level, and the systems that close them only run
    // during Trade, so a dialog open when the time ran out stayed up for good.
    for entity in &modals {
        commands.entity(entity).despawn();
    }
    trade_phase_state.create_offer_modal_open = false;
    trade_phase_state.settlement_modal_open = false;
    trade_phase_state.talk_modal_open = false;
    trade_phase_state.settling_offer_entity = None;
    for entity in trade_ui_query.iter() {
        commands.entity(entity).despawn();
    }
    for entity in open_offers_query.iter() {
        commands.entity(entity).despawn();
    }
}

/// Update the countdown timer display and end trade when timer expires
pub fn update_trade_countdown_display(
    rounds: Res<TradeRounds>,
    trade_ui_state: Res<TradeUiState>,
    mut round_text: Query<&mut Text, (With<TradeCountdownText>, Without<EndRoundLabel>)>,
    mut end_label: Query<&mut Text, (With<EndRoundLabel>, Without<TradeCountdownText>)>,
    waiting: Query<&Name, (With<CanTrade>, Without<RoundSubmitted>)>,
    submitted: Query<(), With<RoundSubmitted>>,
    watchers: Query<(), (With<IsHuman>, Without<AgentControlled>, Without<CanTrade>)>,
) {
    let watching = !watchers.is_empty();
    let line = match rounds.step {
        RoundStep::Settling => format!(
            "Round {} of {MAX_TRADE_ROUNDS}: settling deals",
            rounds.round
        ),
        RoundStep::Planning => {
            let mut names: Vec<String> = waiting.iter().map(ToString::to_string).collect();
            names.sort();
            if watching && names.is_empty() {
                format!(
                    "Round {} of {MAX_TRADE_ROUNDS}: you are not trading, watching the table",
                    rounds.round
                )
            } else if names.is_empty() {
                format!("Round {} of {MAX_TRADE_ROUNDS}", rounds.round)
            } else {
                format!(
                    "Round {} of {MAX_TRADE_ROUNDS}: waiting for {}",
                    rounds.round,
                    names.join(", ")
                )
            }
        }
    };
    for mut text in &mut round_text {
        if text.0 != line {
            text.0.clone_from(&line);
        }
    }
    let ended = trade_ui_state
        .human_player
        .is_some_and(|h| submitted.contains(h));
    let label = if watching {
        "Next round ▶"
    } else if ended {
        "Round ended…"
    } else {
        "End round ▶"
    };
    for mut text in &mut end_label {
        if text.0 != label {
            text.0 = label.to_string();
        }
    }
}

/// Ends the human's round: what they did goes to the table when everyone
/// has ended theirs.
pub fn handle_end_round_button(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<EndRoundButton>>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    trade_phase_state: Res<TradePhaseState>,
    trade_ui_state: Res<TradeUiState>,
    mut rounds: ResMut<TradeRounds>,
    traders: Query<(), With<CanTrade>>,
    watchers: Query<(), (With<IsHuman>, Without<AgentControlled>, Without<CanTrade>)>,
    mut commands: Commands,
) {
    let pressed = activated.read().any(|a| buttons.contains(a.0));
    let dialog_open = trade_phase_state.create_offer_modal_open
        || trade_phase_state.talk_modal_open
        || trade_phase_state.settlement_modal_open;
    let key = !dialog_open && keys.is_some_and(|k| k.just_pressed(KeyCode::Space));
    if !(pressed || key) || rounds.step != RoundStep::Planning {
        return;
    }
    if let Some(human) = trade_ui_state.human_player
        && traders.contains(human)
    {
        commands.entity(human).insert(RoundSubmitted);
    } else if !watchers.is_empty() {
        // Watching only: skip the wait for the rest of this round.
        rounds.seconds = WATCHED_ROUND_SECONDS;
    }
}

/// Update the player trading status display
pub fn update_player_trading_status(
    all_players: Query<(Entity, &Name), With<PlayerTradeCards>>,
    trading_players: Query<Entity, With<CanTrade>>,
    mut status_display: Query<(&mut Text, &mut TextColor), With<PlayerTradingStatusDisplay>>,
) {
    let Ok((mut text, mut color)) = status_display.single_mut() else {
        return;
    };

    let trading_set: bevy::platform::collections::HashSet<Entity> =
        trading_players.iter().collect();

    let mut still_trading: Vec<String> = Vec::new();
    let mut done_trading: Vec<String> = Vec::new();

    for (entity, name) in all_players.iter() {
        if trading_set.contains(&entity) {
            still_trading.push(name.to_string());
        } else {
            done_trading.push(name.to_string());
        }
    }

    if still_trading.is_empty() {
        **text = "Everyone done!".to_string();
        *color = TextColor(Color::srgb(0.5, 0.5, 0.5));
    } else {
        let trading_text = still_trading.join(", ");
        let done_text = if done_trading.is_empty() {
            String::new()
        } else {
            format!(" | Done: {}", done_trading.join(", "))
        };
        **text = format!("{trading_text}{done_text}");
        *color = TextColor(Color::srgb(0.7, 0.9, 0.7));
    }
}

/// Handle "Done Trading" button click - ends trade phase for human player
pub fn handle_done_trading_button(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<DoneTradingButton>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
    trade_ui_state: Res<TradeUiState>,
    mut commands: Commands,
) {
    if trade_phase_state.human_done {
        return;
    }
    if activated.read().any(|a| buttons.contains(a.0)) {
        trade_phase_state.human_done = true;

        // Leaves the table when this round ends; deals already accepted
        // this round still count.
        if let Some(human) = trade_ui_state.human_player {
            commands
                .entity(human)
                .insert((LeavingTrade, RoundSubmitted));
        }
        debug!("Human player finished trading");
    }
}

/// Handle "Create Offer" button click - opens the offer creation modal
pub fn handle_create_offer_button(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<CreateOfferButton>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
) {
    if trade_phase_state.human_done {
        return;
    }
    if activated.read().any(|a| buttons.contains(a.0)) {
        trade_phase_state.create_offer_modal_open = true;
        debug!("Opening Create Offer modal");
    }
}

/// Visually disable buttons and show feedback when human is done trading
pub fn update_human_done_ui(
    trade_phase_state: Res<TradePhaseState>,
    // The palette system owns BackgroundColor on these buttons, so grey them out
    // through their palettes.
    mut done_btn_query: Query<(&mut InteractionPalette, &Children), With<DoneTradingButton>>,
    // The round button stays live: a human who is done can still skip ahead.
    mut create_btn_query: Query<
        &mut InteractionPalette,
        (With<CreateOfferButton>, Without<DoneTradingButton>),
    >,
    mut text_query: Query<&mut Text>,
) {
    if !trade_phase_state.human_done {
        return;
    }
    let grayed = Color::srgb(0.3, 0.3, 0.3);
    let grayed = InteractionPalette {
        none: grayed,
        hovered: grayed,
        pressed: grayed,
    };
    for (mut palette, children) in &mut done_btn_query {
        *palette = grayed.clone();
        for child in children.iter() {
            if let Ok(mut text) = text_query.get_mut(child) {
                **text = "Waiting for AI players...".to_string();
            }
        }
    }
    for mut palette in &mut create_btn_query {
        *palette = grayed.clone();
    }
}

/// Ends the human's round.
#[derive(Component, Default)]
pub struct EndRoundButton;

/// The End round button's text.
#[derive(Component, Default)]
pub struct EndRoundLabel;

/// Marker for the close button on the create offer modal
#[derive(Component, Default)]
pub struct CloseCreateOfferModalButton;

/// Marker for accept offer button in the offers list
#[derive(Component)]
pub struct AcceptOfferButton {
    pub offer: Entity,
}

/// Turns down a proposal made to the human.
#[derive(Component)]
pub struct DeclineOfferButton {
    pub offer: Entity,
}

/// Marker for the player trading status display
#[derive(Component, Default)]
pub struct PlayerTradingStatusDisplay;

/// Marker for the offer summary display
#[derive(Component, Default)]
pub struct OfferSummaryDisplay;

/// Marker for the validation status display
#[derive(Component, Default)]
pub struct OfferValidationDisplay;

/// Marker for the line showing what the offer does to the hand's value
#[derive(Component, Default)]
pub struct OfferValueDisplay;

/// Marker for the publish offer button
#[derive(Component, Default)]
pub struct PublishOfferButton;

/// Handle close button on create offer modal
pub fn handle_close_create_offer_modal(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<CloseCreateOfferModalButton>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
) {
    if activated.read().any(|a| buttons.contains(a.0)) {
        trade_phase_state.create_offer_modal_open = false;
        debug!("Closing Create Offer modal");
    }
}

/// Despawn the create offer modal when the flag is cleared
pub fn despawn_create_offer_modal(
    mut commands: Commands,
    trade_phase_state: Res<TradePhaseState>,
    modal_query: Query<Entity, With<CreateOfferModal>>,
) {
    if trade_phase_state.create_offer_modal_open {
        return;
    }

    for entity in modal_query.iter() {
        commands.entity(entity).despawn();
    }
}

/// Accept (or, pressed again, take back) a proposal made to the human, or
/// confirm a deal that came back to them. It binds when the round ends, and
/// only together with what else they said yes to if their hand covers it all.
pub fn handle_accept_offer_button(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<&AcceptOfferButton>,
    mut offers_query: Query<(Entity, &mut OpenTradeOffer)>,
    trade_ui_state: Res<TradeUiState>,
    player_cards_query: Query<&PlayerTradeCards>,
) {
    let Some(human) = trade_ui_state.human_player else {
        return;
    };
    for accept_btn in activated.read().filter_map(|a| buttons.get(a.0).ok()) {
        let Ok((_, offer)) = offers_query.get(accept_btn.offer) else {
            continue;
        };
        if offer.accept_requested {
            if let Ok((_, mut offer)) = offers_query.get_mut(accept_btn.offer) {
                offer.accept_requested = false;
            }
            continue;
        }
        let Ok(hand) = player_cards_query.get(human) else {
            continue;
        };
        if why_cannot_accept_now(hand, human, accept_btn.offer, &offers_query).is_some() {
            debug!("Human cannot pay for this deal alongside the others");
            continue;
        }
        if let Ok((_, mut offer)) = offers_query.get_mut(accept_btn.offer)
            && offer.request_accept(human)
        {
            debug!(
                "Human accepts the offer from {} this round",
                offer.creator_name
            );
        }
    }
}

/// Why `player` can't say yes to `offer` on top of what it already promised,
/// or `None` when it can.
pub(crate) fn why_cannot_accept_now<'a>(
    hand: &PlayerTradeCards,
    player: Entity,
    offer_entity: Entity,
    offers: impl IntoIterator<Item = (Entity, &'a OpenTradeOffer)> + Copy,
) -> Option<String> {
    let offer = offers.into_iter().find(|(e, _)| *e == offer_entity)?.1;
    let side = if offer.creator == player {
        DealPayment::creator_side(offer)
    } else {
        DealPayment::acceptor_side(offer)
    };
    if let Some(reason) =
        crate::civilization::concepts::trade::trade_inbox::why_cannot_pay(hand, &side)
    {
        return Some(reason);
    }
    let promised = promised_elsewhere(player, Some(offer_entity), offers);
    if promised.is_empty() || can_cover(hand, promised.iter().chain([&side])) {
        None
    } else {
        Some(
            "You can't also accept this: the deals you already said yes to need those cards."
                .to_string(),
        )
    }
}

/// Update offer summary and validation displays
/// What a draft still lacks before it can be proposed, in plain words.
pub fn offer_issues(state: &CreateOfferState) -> Vec<String> {
    let mut issues = Vec::new();
    if state.target.is_none() {
        issues.push("choose who it is for".to_string());
    }
    let more = |n: usize| 2usize.saturating_sub(n);
    match more(state.guaranteed_offering_count()) {
        0 => {}
        n => issues.push(format!("pick {n} more card(s) to give")),
    }
    match more(state.guaranteed_wanting_count()) {
        0 => {}
        n => issues.push(format!("pick {n} more card(s) to ask for")),
    }
    if state.guaranteed_offering_count() >= 2 && state.total_offering() < 3 {
        issues.push("give at least 1 hidden card (3 cards a side)".to_string());
    }
    if state.guaranteed_wanting_count() >= 2 && state.total_wanting() < 3 {
        issues.push("ask for at least 1 hidden card (3 cards a side)".to_string());
    }
    issues
}

pub fn update_offer_summary_display(
    create_offer_state: Res<CreateOfferState>,
    mut summary_query: Query<
        &mut Text,
        (With<OfferSummaryDisplay>, Without<OfferValidationDisplay>),
    >,
    mut validation_query: Query<
        (&mut Text, &mut TextColor),
        (With<OfferValidationDisplay>, Without<OfferSummaryDisplay>),
    >,
    mut value_query: Query<
        &mut Text,
        (
            With<OfferValueDisplay>,
            Without<OfferSummaryDisplay>,
            Without<OfferValidationDisplay>,
        ),
    >,
    mut publish_btn: Query<(&mut BackgroundColor, &Children), With<PublishOfferButton>>,
    mut text_color_query: Query<
        &mut TextColor,
        (
            Without<OfferValidationDisplay>,
            Without<OfferSummaryDisplay>,
        ),
    >,
    trade_ui_state: Res<TradeUiState>,
    human_cards: Query<&PlayerTradeCards, With<IsHuman>>,
    human_round: Res<HumanRound>,
) {
    // What the guaranteed part of the deal does to the human's hand.
    if let Some(cards) = trade_ui_state
        .human_player
        .and_then(|human| human_cards.get(human).ok())
    {
        let holdings: HashMap<TradeCard, usize> = cards.commodity_cards().into_iter().collect();
        let outcome = describe_outcome(
            &holdings,
            &create_offer_state.offering_guaranteed,
            create_offer_state.offering_hidden_count,
            &create_offer_state.wanting_guaranteed,
            create_offer_state.wanting_hidden_count,
        );
        for mut text in &mut value_query {
            text.0.clone_from(&outcome);
        }
    }

    // Build offering text
    let offering_text = if create_offer_state.offering_guaranteed.is_empty()
        && create_offer_state.offering_hidden_count == 0
    {
        "nothing".to_string()
    } else {
        let mut parts = Vec::new();
        for (card, count) in &create_offer_state.offering_guaranteed {
            parts.push(format!("{count}x {card}"));
        }
        let mut text = parts.join(", ");
        text.push_str(&crate::civilization::hidden_text(
            create_offer_state.offering_hidden_count,
            &create_offer_state.claimed(),
        ));
        text
    };

    // Build wanting text
    let wanting_text = if create_offer_state.wanting_guaranteed.is_empty()
        && create_offer_state.wanting_hidden_count == 0
    {
        "nothing".to_string()
    } else {
        let mut parts = Vec::new();
        for (card, count) in &create_offer_state.wanting_guaranteed {
            parts.push(format!("{count}x {card}"));
        }
        if create_offer_state.wanting_hidden_count > 0 {
            parts.push(format!(
                "+{} hidden",
                create_offer_state.wanting_hidden_count
            ));
        }
        parts.join(", ")
    };

    // Update summary
    for mut text in &mut summary_query {
        **text = format!("Offering: {offering_text} | Wanting: {wanting_text}");
    }

    // Update validation
    let blocked = human_round.blocks(create_offer_state.target);
    let is_valid = create_offer_state.is_valid() && !blocked;
    for (mut text, mut color) in &mut validation_query {
        if is_valid {
            **text = if human_round.costs_reply(create_offer_state.target) {
                "Ready: Propose sends it at the end of the round (your one reply).".to_string()
            } else {
                "Ready: Propose sends it at the end of the round.".to_string()
            };
            *color = TextColor(Color::srgb(0.4, 0.8, 0.4));
        } else {
            let mut issues = offer_issues(&create_offer_state);
            if blocked {
                issues.insert(0, REPLY_USED.to_string());
            }
            **text = format!("Still to do: {}.", issues.join(", "));
            *color = TextColor(Color::srgb(0.8, 0.4, 0.4));
        }
    }

    // Update publish button appearance
    for (mut bg, children) in &mut publish_btn {
        if is_valid {
            *bg = BackgroundColor(Color::srgb(0.2, 0.6, 0.3));
            for child in children.iter() {
                if let Ok(mut text_color) = text_color_query.get_mut(child) {
                    *text_color = TextColor(Color::WHITE);
                }
            }
        } else {
            *bg = BackgroundColor(Color::srgb(0.3, 0.3, 0.3));
            for child in children.iter() {
                if let Ok(mut text_color) = text_color_query.get_mut(child) {
                    *text_color = TextColor(Color::srgb(0.5, 0.5, 0.5));
                }
            }
        }
    }
}

/// Handle publish offer button - creates the OpenTradeOffer entity
pub fn handle_publish_offer(
    mut commands: Commands,
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<PublishOfferButton>>,
    create_offer_state: Res<CreateOfferState>,
    mut trade_phase_state: ResMut<TradePhaseState>,
    trade_ui_state: Res<TradeUiState>,
    human_query: Query<&Name, With<IsHuman>>,
    names: Query<&Name>,
    human_round: Res<HumanRound>,
) {
    for _ in activated.read().filter(|a| buttons.contains(a.0)) {
        if !create_offer_state.is_valid() || human_round.blocks(create_offer_state.target) {
            debug!("Cannot publish invalid offer");
            continue;
        }

        let Some(human_entity) = trade_ui_state.human_player else {
            debug!("No human player to create offer");
            continue;
        };

        let human_name = human_query
            .get(human_entity)
            .map_or_else(|_| "Player".to_string(), std::string::ToString::to_string);
        let target = create_offer_state.target;
        let target_name = target
            .and_then(|t| names.get(t).ok())
            .map(std::string::ToString::to_string);

        // Create the offer entity
        let mut offer = OpenTradeOffer::new(human_entity, human_name, target, target_name);
        offer
            .offering_guaranteed
            .clone_from(&create_offer_state.offering_guaranteed);
        offer.offering_hidden_count = create_offer_state.offering_hidden_count;
        offer.claim_hidden(create_offer_state.claimed());
        offer
            .wanting_guaranteed
            .clone_from(&create_offer_state.wanting_guaranteed);
        offer.wanting_hidden_count = create_offer_state.wanting_hidden_count;
        offer.thread = create_offer_state.thread;

        commands.spawn(offer);

        debug!("Published trade offer");

        // Close the modal
        trade_phase_state.create_offer_modal_open = false;
    }
}

/// The human turns down a proposal made to them.
pub fn handle_decline_offer_button(
    mut commands: Commands,
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<&DeclineOfferButton>,
    mut offers: Query<&mut OpenTradeOffer>,
    trade_ui_state: Res<TradeUiState>,
    names: Query<&Name>,
) {
    let Some(human) = trade_ui_state.human_player else {
        return;
    };
    for btn in activated.read().filter_map(|a| buttons.get(a.0).ok()) {
        let Ok(mut offer) = offers.get_mut(btn.offer) else {
            continue;
        };
        if !offer.can_accept(human) && !offer.can_confirm(human) {
            continue;
        }
        // Not taking it: it lapses when the round ends.
        offer.accept_requested = false;
        let to = if offer.creator == human {
            offer.accepted_by.zip(offer.accepted_by_name.clone())
        } else {
            Some((offer.creator, offer.creator_name.clone()))
        };
        let Some((to, to_name)) = to else {
            continue;
        };
        let name = names
            .get(human)
            .map_or_else(|_| "You".to_string(), ToString::to_string);
        commands.spawn(
            TradeTalk::new(human, name, TalkKind::Decline(None))
                .to(to, to_name)
                .in_thread(offer.thread),
        );
    }
}

// ============================================================================
// SETTLEMENT MODAL
// ============================================================================

/// Marker for the close button on the settlement modal
#[derive(Component, Default)]
pub struct CloseSettlementModalButton;

/// Marker for the confirm settlement button
#[derive(Component, Default)]
pub struct ConfirmSettlementButton;

/// Marker for a card button in the settlement modal that can be selected
#[derive(Component)]
pub struct SettlementCardButton {
    pub card: TradeCard,
    pub selected: bool,
}

/// Container for selected cards display in settlement modal
#[derive(Component, Default)]
pub struct SettlementSelectedCardsDisplay;

/// What the settlement will do to the hand, kept up to date while choosing.
#[derive(Component, Default)]
pub struct SettlementOutcomeDisplay;

/// Resource to track selected cards during settlement
#[derive(Resource, Default)]
pub struct SettlementSelection {
    pub selected_cards: HashMap<TradeCard, usize>,
}

/// Check if any accepted offer needs settlement and open the modal
pub fn check_for_settlement_needed(
    offers_query: Query<(Entity, &OpenTradeOffer)>,
    trade_ui_state: Res<TradeUiState>,
    mut trade_phase_state: ResMut<TradePhaseState>,
) {
    // Don't open if already open or no human player
    if trade_phase_state.settlement_modal_open {
        return;
    }

    let Some(human) = trade_ui_state.human_player else {
        return;
    };

    // Find an accepted offer where human is involved and hasn't settled yet
    for (offer_entity, offer) in offers_query.iter() {
        if !offer.is_settling() {
            continue;
        }

        // Check if human is creator and hasn't settled
        if offer.creator == human && offer.creator_actual_cards.is_none() {
            trade_phase_state.settlement_modal_open = true;
            trade_phase_state.settling_offer_entity = Some(offer_entity);
            debug!("Opening settlement modal for human as creator");
            return;
        }

        // Check if human is acceptor and hasn't settled
        if offer.accepted_by == Some(human) && offer.acceptor_actual_cards.is_none() {
            trade_phase_state.settlement_modal_open = true;
            trade_phase_state.settling_offer_entity = Some(offer_entity);
            debug!("Opening settlement modal for human as acceptor");
            return;
        }
    }
}

/// Spawn the settlement modal when the flag is set
pub fn spawn_settlement_modal(
    mut commands: Commands,
    trade_phase_state: Res<TradePhaseState>,
    modal_query: Query<Entity, With<SettlementModal>>,
    trade_ui_state: Res<TradeUiState>,
    human_player_query: Query<(&Name, &PlayerTradeCards), With<IsHuman>>,
    offers_query: Query<(Entity, &OpenTradeOffer)>,
) {
    // Only spawn if modal should be open and doesn't exist yet
    if !trade_phase_state.settlement_modal_open || !modal_query.is_empty() {
        return;
    }

    let Some(offer_entity) = trade_phase_state.settling_offer_entity else {
        return;
    };

    let Ok((_, offer)) = offers_query.get(offer_entity) else {
        return;
    };

    // Get human player's cards
    let (player_name, player_cards) = if let Some(human) = trade_ui_state.human_player {
        human_player_query.get(human).ok()
    } else {
        human_player_query.iter().next()
    }
    .unwrap_or_else(|| {
        panic!("No human player found for settlement modal");
    });

    // Cards the human's other deals of this round need are not theirs to
    // give here.
    let player_cards = &hand_for_settling(
        player_cards,
        trade_ui_state.human_player.unwrap_or(offer.creator),
        offer_entity,
        offers_query,
    );

    // Determine if human is creator or acceptor
    let is_creator = trade_ui_state.human_player == Some(offer.creator);
    let (required_guaranteed, required_hidden) = if is_creator {
        (&offer.offering_guaranteed, offer.offering_hidden_count)
    } else {
        (&offer.wanting_guaranteed, offer.wanting_hidden_count)
    };

    let total_required = required_guaranteed.values().sum::<usize>() + required_hidden;
    let role_text = if is_creator {
        "You offered"
    } else {
        "You must provide"
    };

    // Initialize settlement selection resource
    commands.insert_resource(SettlementSelection::default());

    commands
        .spawn((
            SettlementModal,
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(20.0),
                top: Val::Percent(10.0),
                width: Val::Percent(60.0),
                height: Val::Percent(80.0),
                flex_direction: FlexDirection::Column,
                padding: UiRect::all(Val::Px(20.0)),
                ..Default::default()
            },
            BackgroundColor(Color::srgba(0.12, 0.15, 0.2, 0.98)),
            GlobalZIndex(150),
        ))
        .with_children(|modal| {
            // Header with title and close button
            modal
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(50.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::bottom(Val::Px(16.0)),
                    ..Default::default()
                })
                .with_children(|header| {
                    header.spawn((
                        Text::new("🤝 Settle Trade"),
                        TextFont {
                            font_size: FontSize::Px(26.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.3, 0.8, 0.5)),
                    ));

                    // Close button (cancels settlement)
                    header
                        .spawn((
                            game_button(),
                            CloseSettlementModalButton,
                            Node {
                                padding: UiRect::axes(Val::Px(12.0), Val::Px(6.0)),
                                ..Default::default()
                            },
                            BackgroundColor(Color::srgb(0.5, 0.2, 0.2)),
                        ))
                        .with_child((
                            Text::new("✕ Cancel"),
                            TextFont {
                                font_size: FontSize::Px(14.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));
                });

            // Trade summary
            modal
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    padding: UiRect::all(Val::Px(12.0)),
                    margin: UiRect::bottom(Val::Px(16.0)),
                    ..Default::default()
                })
                .insert(BackgroundColor(Color::srgba(0.1, 0.12, 0.15, 0.8)))
                .with_children(|summary| {
                    // Role description
                    summary.spawn((
                        Text::new(format!("{role_text}: {total_required} cards total")),
                        TextFont {
                            font_size: FontSize::Px(16.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.8, 0.8, 0.8)),
                    ));

                    // Guaranteed cards requirement
                    let guaranteed_text: Vec<String> = required_guaranteed
                        .iter()
                        .map(|(card, count)| format!("{count}x {card}"))
                        .collect();

                    summary.spawn((
                        Text::new(format!(
                            "Guaranteed (must include): {}",
                            guaranteed_text.join(", ")
                        )),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.9, 0.7, 0.3)),
                    ));

                    if required_hidden > 0 {
                        summary.spawn((
                            Text::new(format!("+ {required_hidden} hidden cards (your choice)")),
                            TextFont {
                                font_size: FontSize::Px(14.0),
                                ..Default::default()
                            },
                            TextColor(Color::srgb(0.6, 0.6, 0.6)),
                        ));
                    }
                });

            // Instructions
            modal.spawn((
                Text::new("Click cards below to select them for this trade:"),
                TextFont {
                    font_size: FontSize::Px(14.0),
                    ..Default::default()
                },
                TextColor(Color::srgb(0.7, 0.7, 0.7)),
            ));

            // Your cards section (clickable)
            modal
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    margin: UiRect::top(Val::Px(8.0)),
                    ..Default::default()
                })
                .with_children(|section| {
                    section.spawn((
                        Text::new(format!("Your Cards ({player_name}):")),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.6, 0.6, 0.6)),
                    ));

                    section
                        .spawn(Node {
                            width: Val::Percent(100.0),
                            flex_direction: FlexDirection::Row,
                            flex_wrap: FlexWrap::Wrap,
                            margin: UiRect::top(Val::Px(8.0)),
                            padding: UiRect::all(Val::Px(8.0)),
                            ..Default::default()
                        })
                        .insert(BackgroundColor(Color::srgba(0.08, 0.08, 0.1, 0.6)))
                        .with_children(|cards_row| {
                            // Commodity cards
                            for (card, count) in player_cards.commodity_cards() {
                                for _ in 0..count {
                                    let color = commodity_color(card);
                                    cards_row
                                        .spawn((
                                            game_button(),
                                            SettlementCardButton {
                                                card,
                                                selected: false,
                                            },
                                            Node {
                                                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                                margin: UiRect::all(Val::Px(3.0)),
                                                border: UiRect::all(Val::Px(2.0)),
                                                ..Default::default()
                                            },
                                            BackgroundColor(color),
                                            BorderColor::all(Color::NONE),
                                        ))
                                        .with_child((
                                            Text::new(format!("{card}")),
                                            TextFont {
                                                font_size: FontSize::Px(12.0),
                                                ..Default::default()
                                            },
                                            TextColor(ink_on(color)),
                                        ));
                                }
                            }
                            // Calamity cards. Only tradable ones (29.2: a
                            // non-tradable calamity is retained by whoever drew
                            // it), one button per physical copy.
                            for card in player_cards
                                .calamity_cards()
                                .into_iter()
                                .filter(adv_civ_protocol::TradeCardTrait::is_tradeable)
                            {
                                for _ in 0..player_cards.number_of_cards_for_trade_card(card) {
                                    cards_row
                                        .spawn((
                                            game_button(),
                                            SettlementCardButton {
                                                card,
                                                selected: false,
                                            },
                                            Node {
                                                padding: UiRect::axes(Val::Px(10.0), Val::Px(6.0)),
                                                margin: UiRect::all(Val::Px(3.0)),
                                                border: UiRect::all(Val::Px(2.0)),
                                                ..Default::default()
                                            },
                                            BackgroundColor(Color::srgb(0.7, 0.15, 0.15)),
                                            BorderColor::all(Color::NONE),
                                        ))
                                        .with_child((
                                            Text::new(format!("{card}")),
                                            TextFont {
                                                font_size: FontSize::Px(12.0),
                                                ..Default::default()
                                            },
                                            TextColor(Color::WHITE),
                                        ));
                                }
                            }
                        });
                });

            // Selected cards display
            modal
                .spawn(Node {
                    width: Val::Percent(100.0),
                    flex_direction: FlexDirection::Column,
                    margin: UiRect::top(Val::Px(16.0)),
                    padding: UiRect::all(Val::Px(12.0)),
                    flex_grow: 1.0,
                    ..Default::default()
                })
                .insert(BackgroundColor(Color::srgba(0.1, 0.15, 0.1, 0.6)))
                .with_children(|selected_section| {
                    selected_section.spawn((
                        Text::new("Selected Cards (0):"),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.5, 0.8, 0.5)),
                    ));

                    selected_section.spawn((
                        SettlementSelectedCardsDisplay,
                        Text::new("None selected yet"),
                        TextFont {
                            font_size: FontSize::Px(13.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.5, 0.5, 0.5)),
                    ));
                    selected_section.spawn((
                        SettlementOutcomeDisplay,
                        Text::new(""),
                        TextFont {
                            font_size: FontSize::Px(14.0),
                            ..Default::default()
                        },
                        TextColor(Color::srgb(0.95, 0.85, 0.45)),
                        Node {
                            margin: UiRect::top(Val::Px(8.0)),
                            ..Default::default()
                        },
                    ));
                });

            // Bottom buttons row
            modal
                .spawn(Node {
                    width: Val::Percent(100.0),
                    height: Val::Px(50.0),
                    flex_direction: FlexDirection::Row,
                    justify_content: JustifyContent::SpaceBetween,
                    align_items: AlignItems::Center,
                    margin: UiRect::top(Val::Px(16.0)),
                    ..Default::default()
                })
                .with_children(|btn_row| {
                    // Cancel button (prominent, on the left)
                    btn_row
                        .spawn((
                            game_button(),
                            CloseSettlementModalButton,
                            Node {
                                padding: UiRect::axes(Val::Px(30.0), Val::Px(14.0)),
                                ..Default::default()
                            },
                            BackgroundColor(Color::srgb(0.6, 0.2, 0.2)),
                        ))
                        .with_child((
                            Text::new("✕ Cancel Trade"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::WHITE),
                        ));

                    // Confirm button (on the right)
                    btn_row
                        .spawn((
                            game_button(),
                            ConfirmSettlementButton,
                            Node {
                                padding: UiRect::axes(Val::Px(30.0), Val::Px(14.0)),
                                ..Default::default()
                            },
                            BackgroundColor(Color::srgb(0.3, 0.3, 0.3)),
                        ))
                        .with_child((
                            Text::new("Confirm Settlement"),
                            TextFont {
                                font_size: FontSize::Px(16.0),
                                ..Default::default()
                            },
                            TextColor(Color::srgb(0.6, 0.6, 0.6)),
                        ));
                });
        });
}

/// Handle card selection in settlement modal
pub fn handle_settlement_card_selection(
    mut activated: MessageReader<ButtonActivated>,
    mut buttons: Query<(&mut SettlementCardButton, &mut BorderColor)>,
    mut settlement_selection: Option<ResMut<SettlementSelection>>,
) {
    let Some(ref mut selection) = settlement_selection else {
        return;
    };

    for activation in activated.read() {
        let Ok((mut card_btn, mut border)) = buttons.get_mut(activation.0) else {
            continue;
        };
        card_btn.selected = !card_btn.selected;

        if card_btn.selected {
            *border = BorderColor::all(Color::srgb(0.3, 0.9, 0.4));
            *selection.selected_cards.entry(card_btn.card).or_insert(0) += 1;
        } else {
            *border = BorderColor::all(Color::NONE);
            if let Some(count) = selection.selected_cards.get_mut(&card_btn.card) {
                if *count > 1 {
                    *count -= 1;
                } else {
                    selection.selected_cards.remove(&card_btn.card);
                }
            }
        }
    }
}

/// Update the selected cards display and confirm button state
pub fn update_settlement_display(
    settlement_selection: Option<Res<SettlementSelection>>,
    trade_phase_state: Res<TradePhaseState>,
    offers_query: Query<&OpenTradeOffer>,
    trade_ui_state: Res<TradeUiState>,
    mut selected_display: Query<
        &mut Text,
        (
            With<SettlementSelectedCardsDisplay>,
            Without<SettlementOutcomeDisplay>,
        ),
    >,
    mut outcome_display: Query<
        &mut Text,
        (
            With<SettlementOutcomeDisplay>,
            Without<SettlementSelectedCardsDisplay>,
        ),
    >,
    human_cards: Query<&PlayerTradeCards, With<IsHuman>>,
    mut confirm_btn: Query<(&mut BackgroundColor, &Children), With<ConfirmSettlementButton>>,
    mut text_query: Query<&mut TextColor, Without<SettlementSelectedCardsDisplay>>,
) {
    let Some(ref selection) = settlement_selection else {
        return;
    };

    let Some(offer_entity) = trade_phase_state.settling_offer_entity else {
        return;
    };

    let Ok(offer) = offers_query.get(offer_entity) else {
        return;
    };

    // Determine requirements
    let is_creator = trade_ui_state.human_player == Some(offer.creator);
    let (required_guaranteed, required_hidden) = if is_creator {
        (&offer.offering_guaranteed, offer.offering_hidden_count)
    } else {
        (&offer.wanting_guaranteed, offer.wanting_hidden_count)
    };

    let total_required = required_guaranteed.values().sum::<usize>() + required_hidden;
    let total_selected: usize = selection.selected_cards.values().sum();

    // Check if selection is valid
    let mut is_valid = total_selected == total_required;

    // Check guaranteed cards are included
    for (card, required_count) in required_guaranteed {
        let selected_count = selection.selected_cards.get(card).copied().unwrap_or(0);
        if selected_count < *required_count {
            is_valid = false;
            break;
        }
    }

    // What the deal does to the hand: what is picked goes, any cards still
    // to pick count as the cheapest, and the other side's named cards arrive.
    if let Some(cards) = trade_ui_state
        .human_player
        .and_then(|human| human_cards.get(human).ok())
    {
        let holdings: HashMap<TradeCard, usize> = cards.commodity_cards().into_iter().collect();
        let (receiving, hidden_receiving) = if is_creator {
            (&offer.wanting_guaranteed, offer.wanting_hidden_count)
        } else {
            (&offer.offering_guaranteed, offer.offering_hidden_count)
        };
        let outcome = describe_outcome(
            &holdings,
            &selection.selected_cards,
            total_required.saturating_sub(total_selected),
            receiving,
            hidden_receiving,
        );
        for mut text in &mut outcome_display {
            if text.0 != outcome {
                text.0.clone_from(&outcome);
            }
        }
    }

    // Update display text
    for mut text in &mut selected_display {
        if selection.selected_cards.is_empty() {
            **text = "None selected yet".to_string();
        } else {
            let cards_text: Vec<String> = selection
                .selected_cards
                .iter()
                .map(|(card, count)| format!("{count}x {card}"))
                .collect();
            **text = format!(
                "Selected ({}/{}): {}",
                total_selected,
                total_required,
                cards_text.join(", ")
            );
        }
    }

    // Update confirm button appearance based on validity
    for (mut bg, children) in &mut confirm_btn {
        if is_valid {
            *bg = BackgroundColor(Color::srgb(0.2, 0.6, 0.3));
            for child in children.iter() {
                if let Ok(mut text_color) = text_query.get_mut(child) {
                    *text_color = TextColor(Color::WHITE);
                }
            }
        } else {
            *bg = BackgroundColor(Color::srgb(0.3, 0.3, 0.3));
            for child in children.iter() {
                if let Ok(mut text_color) = text_query.get_mut(child) {
                    *text_color = TextColor(Color::srgb(0.6, 0.6, 0.6));
                }
            }
        }
    }
}

/// Handle confirm settlement button
pub fn handle_confirm_settlement(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<ConfirmSettlementButton>>,
    settlement_selection: Option<Res<SettlementSelection>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
    trade_ui_state: Res<TradeUiState>,
    mut offers_query: Query<&mut OpenTradeOffer>,
) {
    let Some(ref selection) = settlement_selection else {
        return;
    };

    for _ in activated.read().filter(|a| buttons.contains(a.0)) {
        let Some(offer_entity) = trade_phase_state.settling_offer_entity else {
            continue;
        };

        let Ok(mut offer) = offers_query.get_mut(offer_entity) else {
            continue;
        };

        // Validate selection
        let is_creator = trade_ui_state.human_player == Some(offer.creator);
        let (required_guaranteed, required_hidden) = if is_creator {
            (&offer.offering_guaranteed, offer.offering_hidden_count)
        } else {
            (&offer.wanting_guaranteed, offer.wanting_hidden_count)
        };

        let total_required = required_guaranteed.values().sum::<usize>() + required_hidden;
        let total_selected: usize = selection.selected_cards.values().sum();

        if total_selected != total_required {
            debug!("Settlement invalid: wrong card count");
            continue;
        }

        // Check guaranteed cards
        let mut valid = true;
        for (card, required_count) in required_guaranteed {
            let selected_count = selection.selected_cards.get(card).copied().unwrap_or(0);
            if selected_count < *required_count {
                valid = false;
                break;
            }
        }

        if !valid {
            debug!("Settlement invalid: missing guaranteed cards");
            continue;
        }

        // 29.2: non-tradable calamities can never change hands.
        if selection
            .selected_cards
            .iter()
            .any(|(card, count)| *count > 0 && card.is_calamity() && !card.is_tradeable())
        {
            debug!("Settlement invalid: contains a non-tradable calamity");
            continue;
        }

        // Apply settlement
        if is_creator {
            offer.settle_creator(selection.selected_cards.clone());
            debug!("Creator settled trade");
        } else {
            offer.settle_acceptor(selection.selected_cards.clone());
            debug!("Acceptor settled trade");
        }

        // Close modal
        trade_phase_state.settlement_modal_open = false;
        trade_phase_state.settling_offer_entity = None;
    }
}

/// Handle close button on settlement modal
pub fn handle_close_settlement_modal(
    mut activated: MessageReader<ButtonActivated>,
    buttons: Query<(), With<CloseSettlementModalButton>>,
    mut trade_phase_state: ResMut<TradePhaseState>,
    mut offers_query: Query<&mut OpenTradeOffer>,
) {
    if activated.read().any(|a| buttons.contains(a.0)) {
        // Cancel the trade by withdrawing the offer
        if let Some(offer_entity) = trade_phase_state.settling_offer_entity
            && let Ok(mut offer) = offers_query.get_mut(offer_entity)
        {
            offer.withdrawn = true;
            debug!("Trade cancelled during settlement");
        }

        trade_phase_state.settlement_modal_open = false;
        trade_phase_state.settling_offer_entity = None;
        debug!("Closing Settlement modal");
    }
}

/// Despawn the settlement modal when the flag is cleared
pub fn despawn_settlement_modal(
    mut commands: Commands,
    trade_phase_state: Res<TradePhaseState>,
    modal_query: Query<Entity, With<SettlementModal>>,
) {
    if trade_phase_state.settlement_modal_open {
        return;
    }

    for entity in modal_query.iter() {
        commands.entity(entity).despawn();
    }

    // Clean up selection resource
    commands.remove_resource::<SettlementSelection>();
}

// ============================================================================
// AI TRADE BEHAVIOR
// ============================================================================

/// Proposals one AI makes in a round, each to a different player; at most
/// one of them to someone who did not write to it (its one reply).
pub const AI_PROPOSALS_PER_ROUND: usize = 3;
/// Deals an AI weighs per partner.
const AI_DUMP_PLANS: usize = 10;
/// How much asking for cards a partner surely holds beats guessing.
const KNOWN_HOLDINGS_BONUS: f32 = 4.0;

/// Each round an AI proposes deals: to each player who wrote to it (free)
/// and to one more (its reply), asking for cards they are known to hold and
/// giving, where it can, the cards they said they want.
pub fn ai_create_trade_offers(
    mut commands: Commands,
    ai_players: Query<
        (
            Entity,
            &Name,
            &PlayerTradeCards,
            &CanTrade,
            &Personality,
            Option<&TradeTrust>,
        ),
        Without<IsHuman>,
    >,
    traders: Query<(Entity, &Name, &PlayerCities), With<CanTrade>>,
    existing_offers: Query<&OpenTradeOffer>,
    talk: Query<(Entity, &TradeTalk)>,
    rounds: Res<TradeRounds>,
    mut replies: ResMut<RepliesUsed>,
) {
    let mut rng = rand::rng();
    let table = TableKnowledge::from_talk(talk.iter()).with_offers(existing_offers.iter());
    let last_round = rounds.round.saturating_sub(1);
    for (ai_entity, ai_name, ai_cards, _, personality, trust) in &ai_players {
        // Answering who sent us something is free; anyone else costs the
        // round's one reply.
        let free = incoming_senders(
            ai_entity,
            last_round,
            talk.iter().map(|(_, t)| t),
            existing_offers,
        );
        // Personality gate: eager traders propose most rounds, reluctant
        // ones less often -- unless someone is talking to them.
        if free.is_empty() && rng.random::<f32>() > offer_creation_chance(&personality.weights) {
            continue;
        }
        let holds_calamity = ai_cards.has_tradeable_calamity();
        let ai_card_counts: HashMap<TradeCard, usize> =
            ai_cards.commodity_cards().into_iter().collect();
        let allowance = holds_calamity.then(|| calamity_dump_allowance(&personality.weights));
        // A commodity set of n cards is worth face_value x n^2 (rule 28.2):
        // ask for cards that grow our sets, give the ones that cost least.
        // A calamity holder pays to get rid of it.
        let generic = match allowance {
            Some(allowance) => plan_ai_dump_offers(&ai_card_counts, AI_DUMP_PLANS, allowance),
            None => plan_ai_offers(&ai_card_counts, AI_DUMP_PLANS),
        };
        // Holding Treachery: aim one proposal at the player whose city we'd
        // most like to take (rule 30.221).
        let victim = if ai_cards.number_of_cards_for_trade_card(TradeCard::Treachery) > 0 {
            let others: Vec<(Entity, usize)> = traders
                .iter()
                .filter(|(p, _, _)| *p != ai_entity)
                .map(|(p, _, cities)| (p, cities.number_of_cities()))
                .collect();
            best_treachery_victim(&others, trust, &personality.weights)
        } else {
            None
        };
        let partners: Vec<Entity> = match victim {
            Some(v) => vec![v],
            None => traders
                .iter()
                .map(|(p, _, _)| p)
                .filter(|p| *p != ai_entity)
                .collect(),
        };

        // Every (deal, partner) pair, scored: asking for cards the partner
        // is known to hold beats guessing, the talk adds fit, answering who
        // wrote to us comes first, and among equals the richer deal wins.
        // (score, deal, partner, asks only for cards the partner surely has)
        let mut options: Vec<(f32, AiOfferPlan, Entity, bool)> = Vec::new();
        for p in &partners {
            let known = table.holds.get(p).map(|holds| {
                plan_ai_offers_to(
                    &ai_card_counts,
                    holds,
                    table.wants.get(p),
                    AI_DUMP_PLANS,
                    allowance,
                )
            });
            // What they hold is known: ask for that, or nothing. Only a
            // player who said nothing gets a guess.
            let (plans, sure) = match known {
                Some(plans) => (plans, KNOWN_HOLDINGS_BONUS),
                None => (generic.clone(), 0.0),
            };
            let plan_count = plans.len().max(1) as f32;
            for (rank, plan) in plans.into_iter().enumerate() {
                let fit = table.partner_score(ai_entity, *p, &plan.give, &plan.want);
                let answering = if free.contains(p) { 2.0 } else { 0.0 };
                let key = sure
                    + fit
                    + answering
                    + 0.5 * (1.0 - rank as f32 / plan_count)
                    + 0.5 * rng.random::<f32>();
                options.push((key, plan, *p, sure > 0.0));
            }
        }
        options.sort_by(|a, b| b.0.total_cmp(&a.0));

        let mut reply_left = !replies.0.contains(&ai_entity);
        let mut proposed_to: Vec<Entity> = Vec::new();
        for (_, plan, target, sure) in options {
            if proposed_to.len() >= AI_PROPOSALS_PER_ROUND {
                break;
            }
            // A guess at what the partner holds is a long shot: only when
            // nothing surer was proposed this round.
            if !sure && !proposed_to.is_empty() {
                continue;
            }
            let costs_reply = !free.contains(&target);
            if proposed_to.contains(&target) || (costs_reply && !reply_left) {
                continue;
            }

            // Bigger deals to hide a calamity in, or to gamble a poor hand on.
            let tradeable_cards = ai_cards.number_of_tradeable_cards();
            let hidden = hidden_cards_to_trade(
                holds_calamity,
                ai_cards.total_stack_value(),
                &personality.weights,
            )
            .min(tradeable_cards.saturating_sub(2))
            .max(1);
            // The hidden cards it would actually hand over (calamities first).
            let delivered = ai_select_settlement_cards(ai_cards, &plan.give, hidden);
            let lies = holds_calamity && rng.random::<f32>() < deceit(&personality.weights);
            let claimed: HashMap<TradeCard, usize> = if lies {
                // "...and more of the same": dress the calamity up as a set.
                plan.give
                    .keys()
                    .next()
                    .map_or_default(|card| HashMap::from([(*card, hidden)]))
            } else {
                // Honest: name the hidden commodities, keep quiet about calamities.
                delivered
                    .iter()
                    .flatten()
                    .filter(|(card, _)| card.is_commodity())
                    .filter_map(|(card, n)| {
                        let extra = n.saturating_sub(plan.give.get(card).copied().unwrap_or(0));
                        (extra > 0).then_some((*card, extra))
                    })
                    .collect()
            };

            let target_name = traders
                .get(target)
                .ok()
                .map(|(_, name, _)| name.to_string());

            let mut offer =
                OpenTradeOffer::new(ai_entity, ai_name.to_string(), Some(target), target_name);
            offer.thread = table.want_talk.get(&target).copied();
            offer.offering_guaranteed = plan.give;
            offer.offering_hidden_count = hidden;
            offer.offering_claimed = claimed;
            offer.wanting_guaranteed = plan.want;
            // Getting rid of a calamity: ask for no more than the rules require.
            offer.wanting_hidden_count = if holds_calamity { 1 } else { hidden };

            if !offer.is_valid() {
                continue;
            }
            if costs_reply {
                reply_left = false;
                replies.0.insert(ai_entity);
            }
            if holds_calamity {
                info!("[TRADE_DIAG] {ai_name} offers with a calamity, hidden={hidden}");
            }
            debug!(
                "{} proposes to {:?} (expects +{}, bluffing: {lies})",
                ai_name, offer.target_name, plan.gain
            );
            commands.spawn(offer);
            proposed_to.push(target);
        }
        if proposed_to.is_empty() && holds_calamity {
            info!("[TRADE_DIAG] {ai_name} has a calamity but no offer to make");
        }
    }
}

/// What accepting `offer` is worth to `cards`' owner, in stack value: the
/// acceptor gives the named cards plus the hidden ones it would pick at
/// settlement (calamities first, then whatever costs least) and receives the
/// creator's named cards. The creator's hidden cards are valued by how far
/// its word can be trusted: claimed cards count `trust` times their worth, and
/// each hidden card risks being a calamity with chance `1 - trust` (weighed by
/// `calamity_aversion`). `None` when the hand cannot pay. Also says whether a
/// calamity of ours would go out with it.
pub fn acceptor_trade_gain(
    cards: &PlayerTradeCards,
    offer: &OpenTradeOffer,
    has_mining: bool,
    trust: f32,
    calamity_aversion: f32,
) -> Option<(f32, bool)> {
    let given =
        ai_select_settlement_cards(cards, &offer.wanting_guaranteed, offer.wanting_hidden_count)?;
    let mut simulated = cards.clone();
    let mut dumps_calamity = false;
    for (card, count) in &given {
        dumps_calamity |= card.is_calamity();
        simulated.remove_n_trade_cards(*count, *card);
    }
    for (card, count) in &offer.offering_guaranteed {
        simulated.add_trade_cards(*card, *count);
    }
    let before = cards.total_stack_value_with_mining(has_mining) as f32;
    let after = simulated.total_stack_value_with_mining(has_mining) as f32;
    let mut with_claims = simulated.clone();
    for (card, count) in &offer.offering_claimed {
        with_claims.add_trade_cards(*card, *count);
    }
    let claims = with_claims.total_stack_value_with_mining(has_mining) as f32 - after;
    let calamity_risk = offer.offering_hidden_count as f32
        * (1.0 - trust)
        * HIDDEN_CALAMITY_COST
        * calamity_aversion;
    Some((
        after - before + trust * claims - calamity_risk,
        dumps_calamity,
    ))
}

/// Each round an AI answers what is waiting on it. Proposals made to it: it
/// says yes to the most profitable ones its hand can pay for together, and
/// no (out loud) to those not worth taking. Deals of its own that came back
/// to it: it confirms the ones it can still pay for.
/// Criteria: the trade must increase the AI's stack value OR pass on a calamity.
pub fn ai_accept_trade_offers(
    ai_players: Query<
        (
            Entity,
            &Name,
            &PlayerTradeCards,
            &CanTrade,
            &Personality,
            Option<&PlayerCivilizationCards>,
            Option<&TradeTrust>,
        ),
        Without<IsHuman>,
    >,
    mut offers: Query<(Entity, &mut OpenTradeOffer)>,
    // Not the Pirate Nation, which owns cities too.
    cities: Query<&PlayerCities, With<crate::player::Player>>,
    mut commands: Commands,
) {
    let most_cities = cities
        .iter()
        .map(PlayerCities::number_of_cities)
        .max()
        .unwrap_or(0);
    for (ai_entity, ai_name, ai_cards, _, personality, ai_civ_cards, trust) in ai_players.iter() {
        let has_mining = ai_civ_cards.is_some_and(|c| c.owns(&CivCardName::Mining));
        // A poor hand has little to lose: the risk-takers gamble on it.
        let weak_hand = ai_cards.total_stack_value() < 15;
        let margin = trade_accept_margin(&personality.weights)
            - if weak_hand {
                2.0 * personality.weights.risk
            } else {
                0.0
            };
        let aversion = personality.weights.calamity_aversion;
        let holds_treachery = ai_cards.number_of_cards_for_trade_card(TradeCard::Treachery) > 0;

        // Judge every proposal made to us.
        let judged: Vec<(Entity, Option<(f32, bool)>)> = offers
            .iter()
            .filter(|(_, o)| o.can_accept(ai_entity))
            .map(|(e, o)| {
                let partner_trust = trust.map_or(DEFAULT_TRUST, |t| t.of(o.creator));
                let raw = acceptor_trade_gain(ai_cards, o, has_mining, partner_trust, aversion);
                debug!(
                    "[TRADE_JUDGE] {ai_name} on {}'s (asks {:?}): {raw:?}, margin {margin:.1}",
                    o.creator_name, o.wanting_guaranteed,
                );
                let verdict = raw.and_then(|(mut gain, dumps_calamity)| {
                    // Our Treachery goes out with the hidden cards: a
                    // creator with cities to take makes the deal worth more.
                    if holds_treachery && o.wanting_hidden_count > 0 {
                        let victim_cities = cities
                            .get(o.creator)
                            .map_or(0, PlayerCities::number_of_cities);
                        gain += treachery_victim_value(
                            victim_cities,
                            most_cities,
                            partner_trust,
                            &personality.weights,
                        );
                    }
                    let profitable = gain > margin;
                    // Passing on a calamity is worth a small loss to the wary.
                    let dump = dumps_calamity
                        && accepts_calamity_offload(&personality.weights)
                        && gain >= -4.0;
                    (profitable || dump).then_some((gain, dumps_calamity))
                });
                (e, verdict)
            })
            .collect();

        // Our own deals that came back: confirming them comes first, they
        // were our idea. Then the best of what was proposed to us.
        let mut confirm: Vec<Entity> = offers
            .iter()
            .filter(|(_, o)| o.can_confirm(ai_entity))
            .map(|(e, _)| e)
            .collect();
        confirm.sort();
        let mut best: Vec<(Entity, f32, bool)> = judged
            .iter()
            .filter_map(|(e, v)| v.map(|(gain, dumps)| (*e, gain, dumps)))
            .collect();
        best.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut promised: Vec<DealPayment> = Vec::new();
        let mut yes = |offer: &mut OpenTradeOffer, side: DealPayment| -> bool {
            let mut with = promised.clone();
            with.push(side.clone());
            if can_cover(ai_cards, &with) && offer.request_accept(ai_entity) {
                promised.push(side);
                true
            } else {
                false
            }
        };
        for offer_entity in confirm {
            if let Ok((_, mut offer)) = offers.get_mut(offer_entity) {
                let side = DealPayment::creator_side(&offer);
                if yes(&mut offer, side) {
                    debug!(
                        "{ai_name} confirms its deal with {:?}",
                        offer.accepted_by_name
                    );
                }
            }
        }
        for (offer_entity, gain, dumps_calamity) in best {
            if let Ok((_, mut offer)) = offers.get_mut(offer_entity) {
                let side = DealPayment::acceptor_side(&offer);
                if yes(&mut offer, side) {
                    debug!(
                        "{} accepts the trade offer from {} (expected {:+.1}, calamity out: {})",
                        ai_name, offer.creator_name, gain, dumps_calamity
                    );
                }
            }
        }

        // Turn down, out loud, what is not worth taking; it lapses when the
        // round ends and the maker can try someone else.
        for (offer_entity, verdict) in &judged {
            if verdict.is_some() {
                continue;
            }
            let Ok((_, offer)) = offers.get(*offer_entity) else {
                continue;
            };
            commands.spawn(
                TradeTalk::new(ai_entity, ai_name.to_string(), TalkKind::Decline(None))
                    .to(offer.creator, offer.creator_name.clone())
                    .in_thread(offer.thread),
            );
        }
    }
}

/// Finalize fully-settled OpenTradeOffer entities: exchange cards and despawn.
/// Called every frame; each offer is processed exactly once.
pub fn finalize_settled_open_offers(
    mut commands: Commands,
    settled_offers: Query<(Entity, &OpenTradeOffer)>,
    mut command_writer: MessageWriter<SendTradingCardsCommand>,
    mut trust: Query<&mut TradeTrust>,
) {
    // A round's deals change hands together, once all of them are settled:
    // the cards each side chose were picked from the hand as it was.
    if settled_offers.iter().any(|(_, o)| o.is_settling()) {
        return;
    }
    for (offer_entity, offer) in settled_offers.iter() {
        if !offer.is_settled() {
            continue;
        }
        let Some(acceptor) = offer.accepted_by else {
            continue;
        };
        let Some(creator_cards) = &offer.creator_actual_cards else {
            continue;
        };
        let Some(acceptor_cards) = &offer.acceptor_actual_cards else {
            continue;
        };

        // Creator sends their cards to acceptor
        command_writer.write(SendTradingCardsCommand::new(
            offer.creator,
            acceptor,
            creator_cards.clone(),
        ));
        // Acceptor sends their cards to creator
        command_writer.write(SendTradingCardsCommand::new(
            acceptor,
            offer.creator,
            acceptor_cards.clone(),
        ));

        // Each side learns how far the other's word held (claims kept, no
        // calamity slipped in) -- see TradeTrust.
        let acceptor_saw = honesty_of_delivery(
            &offer.offering_claimed,
            &offer.offering_guaranteed,
            creator_cards,
        );
        let creator_saw = honesty_of_delivery(
            &HashMap::default(),
            &offer.wanting_guaranteed,
            acceptor_cards,
        );
        if let Ok(mut t) = trust.get_mut(acceptor) {
            t.observe(offer.creator, acceptor_saw);
        }
        if let Ok(mut t) = trust.get_mut(offer.creator) {
            t.observe(acceptor, creator_saw);
        }
        let calamities = |cards: &HashMap<TradeCard, usize>| -> usize {
            cards
                .iter()
                .filter(|(c, _)| c.is_calamity())
                .map(|(_, n)| n)
                .sum()
        };
        let claimed: usize = offer.offering_claimed.values().sum();
        let lied = claimed > 0 && acceptor_saw < 1.0;

        // Self-play (scripts/selfplay.py) counts these lines.
        info!(
            "[TRADE] {} <-> {}: {:?} for {:?} | claimed {:?} lied={} calamities {}/{}",
            offer.creator_name,
            offer.accepted_by_name.as_deref().unwrap_or("?"),
            creator_cards,
            acceptor_cards,
            offer.offering_claimed,
            lied,
            calamities(creator_cards),
            calamities(acceptor_cards),
        );
        commands.entity(offer_entity).despawn();
    }
}

/// When a round opens, an AI with nothing more to do leaves the table: past
/// the rounds its personality stays for, with no calamity to pass on and
/// nothing waiting on its answer.
pub fn ai_stop_trading_when_ready(
    mut commands: Commands,
    ai_players: Query<
        (Entity, &Personality, &Name, &PlayerTradeCards),
        (With<CanTrade>, Without<IsHuman>),
    >,
    offers: Query<&OpenTradeOffer>,
    talk: Query<&TradeTalk>,
    rounds: Res<TradeRounds>,
) {
    let last_round = rounds.round.saturating_sub(1);
    for (ai_entity, personality, name, cards) in ai_players.iter() {
        if rounds.round < stop_trading_round(&personality.weights) {
            continue;
        }
        if cards.has_tradeable_calamity() && rounds.round < MAX_TRADE_ROUNDS {
            continue;
        }
        let spoken_to = !incoming_senders(ai_entity, last_round, talk, offers).is_empty();
        let has_proposals_out = offers.iter().any(|o| o.creator == ai_entity && o.is_open());
        if spoken_to || has_proposals_out {
            continue;
        }
        if cards.has_tradeable_calamity() {
            info!(
                "[TRADE_DIAG] {name} stops trading with a calamity in round {}",
                rounds.round
            );
        }
        commands.entity(ai_entity).insert(LeavingTrade);
    }
}

/// What `player` can still hand over in deal `settling`: its hand minus the
/// cards its other deals of the round take (the ones it chose for them, or
/// their named cards while it has not chosen yet). All deals of a round
/// change hands together, so the hand itself has not changed yet.
pub fn hand_for_settling<'a>(
    hand: &PlayerTradeCards,
    player: Entity,
    settling: Entity,
    offers: impl IntoIterator<Item = (Entity, &'a OpenTradeOffer)>,
) -> PlayerTradeCards {
    let mut left = hand.clone();
    for (e, o) in offers {
        if e == settling || o.accepted_by.is_none() || o.awaiting_maker || o.withdrawn {
            continue;
        }
        let (chosen, named) = if o.creator == player {
            (&o.creator_actual_cards, &o.offering_guaranteed)
        } else if o.accepted_by == Some(player) {
            (&o.acceptor_actual_cards, &o.wanting_guaranteed)
        } else {
            continue;
        };
        for (card, n) in chosen.as_ref().unwrap_or(named) {
            left.remove_n_trade_cards(*n, *card);
        }
    }
    left
}

/// AI settles trades by selecting cards: one deal after the other, each
/// from what its earlier deals left.
pub fn ai_settle_trades(
    ai_players: Query<(Entity, &Name, &PlayerTradeCards), Without<IsHuman>>,
    mut offers: Query<(Entity, &mut OpenTradeOffer)>,
) {
    for (ai_entity, ai_name, ai_cards) in ai_players.iter() {
        let mut mine: Vec<Entity> = offers
            .iter()
            .filter(|(_, o)| o.is_settling())
            .filter(|(_, o)| {
                (o.creator == ai_entity && o.creator_actual_cards.is_none())
                    || (o.accepted_by == Some(ai_entity) && o.acceptor_actual_cards.is_none())
            })
            .map(|(e, _)| e)
            .collect();
        mine.sort();
        for offer_entity in mine {
            let hand = hand_for_settling(ai_cards, ai_entity, offer_entity, &offers);
            let Ok((_, mut offer)) = offers.get_mut(offer_entity) else {
                continue;
            };
            if offer.creator == ai_entity {
                let cards = ai_select_settlement_cards(
                    &hand,
                    &offer.offering_guaranteed,
                    offer.offering_hidden_count,
                );
                if let Some(cards) = cards {
                    offer.settle_creator(cards);
                    debug!("{} settled trade as creator", ai_name);
                }
            } else {
                let cards = ai_select_settlement_cards(
                    &hand,
                    &offer.wanting_guaranteed,
                    offer.wanting_hidden_count,
                );
                if let Some(cards) = cards {
                    offer.settle_acceptor(cards);
                    debug!("{} settled trade as acceptor", ai_name);
                }
            }
        }
    }
}

/// Helper: AI selects cards for settlement
fn ai_select_settlement_cards(
    player_cards: &PlayerTradeCards,
    required_guaranteed: &HashMap<TradeCard, usize>,
    hidden_count: usize,
) -> Option<HashMap<TradeCard, usize>> {
    let mut selected: HashMap<TradeCard, usize> = HashMap::default();
    let mut available: HashMap<TradeCard, usize> =
        player_cards.commodity_cards().into_iter().collect();

    // First, add all required guaranteed cards
    for (card, count) in required_guaranteed {
        let have = available.get(card).copied().unwrap_or(0);
        if have < *count {
            return None; // Can't fulfill
        }
        selected.insert(*card, *count);
        if have > *count {
            available.insert(*card, have - count);
        } else {
            available.remove(card);
        }
    }

    // Add hidden cards - prefer calamities first, then lowest value commodities
    let mut hidden_left = hidden_count;

    // Try to add tradeable calamities -- every copy held, not just one per type
    for calamity in player_cards.calamity_cards() {
        if hidden_left == 0 {
            break;
        }
        if !calamity.is_tradeable() {
            continue;
        }
        let to_add = player_cards
            .number_of_cards_for_trade_card(calamity)
            .min(hidden_left);
        *selected.entry(calamity).or_insert(0) += to_add;
        hidden_left -= to_add;
    }

    // Fill the rest with whatever costs the least to lose. Face value alone is
    // the wrong measure: a set of n cards is worth face_value x n^2, so the
    // fifth Ochre (value 1) costs 9 to give up while a lone Gem (value 5) costs
    // only 5. Break up singletons, keep the sets.
    let giving = cheapest_cards_to_give(&available, hidden_left);
    for (card, count) in giving {
        *selected.entry(card).or_insert(0) += count;
        hidden_left -= count;
    }

    if hidden_left > 0 {
        return None; // Couldn't fulfill hidden requirement
    }

    Some(selected)
}

#[cfg(test)]
mod trust_tests {
    use super::*;

    /// A human (no `TradeTrust` of their own) who says "2 Salt" and hands
    /// over a calamity loses the AI's trust, the same as an AI liar would.
    #[test]
    fn an_ai_trusts_a_lying_human_less() {
        let mut app = App::new();
        app.add_message::<SendTradingCardsCommand>()
            .add_systems(Update, finalize_settled_open_offers);
        let human = app.world_mut().spawn(IsHuman).id();
        let ai = app.world_mut().spawn(TradeTrust::default()).id();

        let mut offer = OpenTradeOffer::new(human, "Human", Some(ai), Some("AI".to_string()));
        offer.offering_guaranteed = HashMap::from_iter([(TradeCard::Salt, 2)]);
        offer.offering_hidden_count = 2;
        offer.claim_hidden([(TradeCard::Salt, 2)]);
        offer.wanting_guaranteed = HashMap::from_iter([(TradeCard::Ochre, 2)]);
        offer.wanting_hidden_count = 1;
        offer.accept(ai, "AI");
        offer.settle_creator(HashMap::from_iter([
            (TradeCard::Salt, 3),
            (TradeCard::Treachery, 1),
        ]));
        offer.settle_acceptor(HashMap::from_iter([(TradeCard::Ochre, 3)]));
        app.world_mut().spawn(offer);

        app.update();

        let trust = app.world().get::<TradeTrust>(ai).unwrap();
        assert!(trust.of(human) < DEFAULT_TRUST, "trust {}", trust.of(human));
    }
}
