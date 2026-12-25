//! Bridges lightyear connections to game seats, and translates between the
//! Entity-based `GameMove`s of the rules engine and the stable-id network
//! protocol. This is the seam described in docs/multiplayer.md: clients only
//! ever pick from moves the server offered.

use crate::game::{Seats, find_seat_for_join};
use adv_civ::civilization::*;
use adv_civ::player::Player;
use adv_civ::{GameActivity, GameState};
use adv_civ_protocol::*;
use bevy::prelude::*;
use core::net::{IpAddr, Ipv4Addr, SocketAddr};
use lightyear::prelude::server::*;
use lightyear::prelude::*;

fn server_addr() -> SocketAddr {
    SocketAddr::new(
        IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1)),
        crate::server_port(),
    )
}

pub struct NetBridgePlugin;

impl Plugin for NetBridgePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<NeedsFullSync>();
        app.add_systems(Startup, start_server).add_systems(
            Update,
            (
                handle_joins,
                sync_joined_clients.after(handle_joins),
                receive_moves,
                send_available_moves,
                send_hands,
                broadcast_phase_changes,
                broadcast_board_state,
            ),
        );
        app.add_systems(
            Update,
            (
                receive_propose_trade_offers,
                receive_accept_trade_offers,
                receive_settle_trade_offers,
                receive_end_trade_rounds,
                broadcast_trade_offers,
            )
                .chain()
                .before(resolve_trade_round),
        );
        app.add_observer(on_client_disconnected);
    }
}

fn start_server(mut commands: Commands, keys: Res<crate::http::NetcodeKeys>) {
    // Plain ws:// for now. TLS terminates at a reverse proxy in the Docker
    // deployment (docs/multiplayer.md, "Transport").
    let addr = server_addr();
    let config = ServerConfig::builder()
        .with_bind_default(crate::server_port())
        .with_no_encryption();
    let server = commands
        .spawn((
            NetcodeServer::new(
                NetcodeConfig::default()
                    .with_protocol_id(keys.protocol_id)
                    .with_key(keys.key),
            ),
            LocalAddr(addr),
            WebSocketEndpoint { config },
        ))
        .id();
    commands.trigger(Start { entity: server });
    // The transport binds all interfaces on the port (verified: `*:PORT`);
    // `addr` above is just the informational LocalAddr. Report what clients
    // actually need: the port to reach and the URL we advertise to them.
    info!(
        "WebSocket game server listening on 0.0.0.0:{} (advertised to clients as {})",
        crate::server_port(),
        crate::http::public_ws_url()
    );
}

/// Assign joining clients to free seats; once every seat is claimed, leave
/// the lobby and start the game proper (Loading→Menu happened at boot).
///
/// Two join paths land here: an explicit `JoinGame` message (dev clients
/// with manual auth), and netcode connections whose client id was
/// registered through the HTTP join endpoint (`PendingJoins`).
#[allow(clippy::type_complexity)]
fn handle_joins(
    mut receivers: Query<(Entity, &RemoteId, &mut MessageReceiver<JoinGame>), With<ClientOf>>,
    connected: Query<(Entity, &RemoteId), (With<ClientOf>, Added<Connected>)>,
    mut pending: ResMut<crate::http::PendingJoins>,
    mut seats: ResMut<Seats>,
    mut player_names: Query<&mut Name, With<Player>>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
    game_state: Res<State<GameState>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut needs_sync: ResMut<NeedsFullSync>,
) -> Result {
    let server = server.into_inner();
    let mut lobby_changed = false;

    let mut joins: Vec<(Entity, PeerId, String, Option<String>)> = Vec::new();
    for (client_entity, remote_id, mut receiver) in receivers.iter_mut() {
        for join in receiver.receive() {
            joins.push((
                client_entity,
                remote_id.0,
                join.player_name,
                join.reconnect_token,
            ));
        }
    }
    for (client_entity, remote_id) in connected.iter() {
        if let PeerId::Netcode(client_id) = remote_id.0
            && let Some((name, token)) = pending.0.remove(&client_id)
        {
            joins.push((client_entity, remote_id.0, name, token));
        }
    }

    for (client_entity, peer, player_name, token) in joins {
        if seats.by_client(client_entity).is_some() {
            continue;
        }
        // Session-token hardening (docs/multiplayer.md): a name match alone
        // only claims a seat that's never had a token bound; reclaiming a
        // bound identity needs the matching token. See `find_seat_for_join`.
        let seat_index = find_seat_for_join(&seats.0, &player_name, token.as_deref());
        let Some(seat) = seat_index.map(|i| &mut seats.0[i]) else {
            info!("Rejecting {player_name}: all seats taken");
            continue;
        };
        seat.client = Some(client_entity);
        seat.peer = Some(peer);
        seat.name = Some(player_name.clone());
        // Bind a token to this identity the first time one is available —
        // whether newly minted (HTTP join) or already on file (a genuine
        // reconnect); a seat that already has one keeps it.
        if seat.reconnect_token.is_none()
            && let Some(token) = token
        {
            seat.reconnect_token = Some(token);
        }
        // Mid-game (re)join: the seat's player exists, rename it now.
        // In the lobby, bind_seats applies the name at StartGame instead.
        if let Some(player) = seat.player
            && let Ok(mut name) = player_names.get_mut(player)
        {
            *name = Name::new(player_name.clone());
        }
        info!("{player_name} claimed seat {}", seat.faction);
        sender.send::<_, ControlChannel>(
            &JoinAccepted {
                player_name,
                faction: seat.faction,
            },
            server,
            &NetworkTarget::Single(peer),
        )?;
        // Mid-game (re)joiners would otherwise see nothing until the next
        // state change; push them everything.
        needs_sync.0.push(peer);
        lobby_changed = true;
    }

    if lobby_changed {
        let lobby = LobbyState {
            players: seats
                .0
                .iter()
                .map(|s| LobbyPlayer {
                    name: s.name.clone().unwrap_or_else(|| "open".into()),
                    faction: s.faction,
                    connected: s.client.is_some(),
                })
                .collect(),
            seats_total: seats.0.len(),
        };
        sender.send::<_, ControlChannel>(&lobby, server, &NetworkTarget::All)?;

        if seats.all_claimed() && *game_state.get() == GameState::Menu {
            info!("All seats claimed — starting the game");
            next_state.set(GameState::Playing);
        }
    }
    Ok(())
}

/// Whenever the rules engine computes fresh `AvailableMoves` for a seated
/// player, translate them to stable ids and send them to that client only.
fn send_available_moves(
    changed: Query<(Entity, &AvailableMoves), Changed<AvailableMoves>>,
    seats: Res<Seats>,
    areas: Query<&GameArea>,
    factions: Query<&Faction>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    let server = server.into_inner();
    for (player, available) in changed.iter() {
        let Some(seat) = seats.by_player(player) else {
            continue;
        };
        let Some(peer) = seat.peer else { continue };

        let mut moves: Vec<(usize, NetGameMove)> = available
            .moves
            .iter()
            .filter_map(|(index, game_move)| {
                to_net_move(game_move, &areas, &factions).map(|net| (*index, net))
            })
            .collect();
        moves.sort_by_key(|(index, _)| *index);

        info!("Sending {} moves to {}", moves.len(), seat.faction);
        sender.send::<_, ControlChannel>(
            &YourMoves { moves },
            server,
            &NetworkTarget::Single(peer),
        )?;
    }
    Ok(())
}

fn to_net_move(
    game_move: &GameMove,
    areas: &Query<&GameArea>,
    factions: &Query<&Faction>,
) -> Option<NetGameMove> {
    let area_id = |entity: Entity| areas.get(entity).ok().map(|a| AreaId(a.id));
    Some(match game_move {
        GameMove::PopulationExpansion(pop_exp) => NetGameMove::PopulationExpansion {
            area: area_id(pop_exp.area)?,
            max_tokens: pop_exp.max_tokens,
        },
        GameMove::Movement(m) => NetGameMove::Movement {
            source: area_id(m.source)?,
            target: area_id(m.target)?,
            max_tokens: m.max_tokens,
        },
        GameMove::ShipFerry(m) => NetGameMove::ShipFerry {
            source: area_id(m.source)?,
            target: area_id(m.target)?,
            max_tokens: m.max_tokens,
        },
        GameMove::AttackArea(m) => NetGameMove::AttackArea {
            source: area_id(m.source)?,
            target: area_id(m.target)?,
            max_tokens: m.max_tokens,
        },
        GameMove::AttackCity(m) => NetGameMove::AttackCity {
            source: area_id(m.source)?,
            target: area_id(m.target)?,
            max_tokens: m.max_tokens,
        },
        GameMove::EndMovement => NetGameMove::EndMovement,
        GameMove::CityConstruction(build) => NetGameMove::BuildCity {
            area: area_id(build.target)?,
        },
        GameMove::EndCityConstruction => NetGameMove::EndCityConstruction,
        GameMove::EliminateCity(elim) => NetGameMove::EliminateCity {
            area: area_id(elim.area)?,
            tokens_gained: elim.tokens_gained,
            tokens_needed: elim.tokens_needed,
        },
        GameMove::Trade(trade) => NetGameMove::Trade(match trade {
            TradeMove::ProposeTrade(receiver, matching) => NetTradeMove::ProposeTrade {
                to: factions.get(*receiver).ok()?.faction,
                matching_cards: matching.iter().map(|(c, n)| (*c, *n)).collect(),
            },
            TradeMove::AcceptOrDeclineTrade(offer) => NetTradeMove::AcceptOrDeclineTrade {
                offer: NetOfferId(offer.to_bits()),
            },
            TradeMove::AutoDeclineTrade(offer) => NetTradeMove::AutoDeclineTrade {
                offer: NetOfferId(offer.to_bits()),
            },
            TradeMove::StopTrading => NetTradeMove::StopTrading,
            TradeMove::SettleTrade(offer) => NetTradeMove::SettleTrade {
                offer: NetOfferId(offer.to_bits()),
            },
        }),
        GameMove::AcquireCivilizationCards(civ) => match civ {
            AcquireCivilizationCardsMove::AcquireCard(card) => {
                NetGameMove::AcquireCivCards { cards: vec![*card] }
            }
            AcquireCivilizationCardsMove::AcquireCards(cards) => NetGameMove::AcquireCivCards {
                cards: cards.clone(),
            },
            AcquireCivilizationCardsMove::DoneAcquiringCards => NetGameMove::DoneAcquiringCivCards,
        },
    })
}

/// All the per-phase command writers the move dispatch can feed. Same
/// messages the AI writes — the rules engine can't tell humans and AI apart.
#[derive(bevy::ecs::system::SystemParam)]
struct MoveCommandWriters<'w> {
    expand: MessageWriter<'w, ExpandPopulationManuallyCommand>,
    move_tokens: MessageWriter<'w, MoveTokenFromAreaToAreaCommand>,
    ship_ferry: MessageWriter<'w, ShipFerryCommand>,
    end_movement: MessageWriter<'w, PlayerMovementEnded>,
    build_city: MessageWriter<'w, BuildCityCommand>,
    end_city_construction: MessageWriter<'w, EndPlayerCityConstruction>,
    eliminate_city: MessageWriter<'w, EliminateCity>,
    confirm_civ_purchase: MessageWriter<'w, ConfirmCivCardPurchase>,
    done_acquiring_civ: MessageWriter<'w, PlayerDoneAcquiringCivilizationCards>,
}

/// Validate a submitted move against the offering in `AvailableMoves` and
/// feed it to the rules engine through the same command the AI uses. The
/// client echoes the server's move index, so the original Entity-based
/// `GameMove` is replayed — no inbound id translation exists at all.
fn receive_moves(
    mut receivers: Query<(Entity, &mut MessageReceiver<SubmitMove>), With<ClientOf>>,
    seats: Res<Seats>,
    available: Query<&AvailableMoves>,
    mut writers: MoveCommandWriters,
    mut commands: Commands,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    let server = server.into_inner();
    for (client_entity, mut receiver) in receivers.iter_mut() {
        for submit in receiver.receive() {
            let Some(seat) = seats.by_client(client_entity) else {
                continue;
            };
            let Some(peer) = seat.peer else { continue };

            let reject = |reason: &str, sender: &mut ServerMultiMessageSender| {
                sender.send::<_, ControlChannel>(
                    &MoveRejected {
                        move_index: submit.move_index,
                        reason: reason.into(),
                    },
                    server,
                    &NetworkTarget::Single(peer),
                )
            };

            let Some(player) = seat.player else {
                reject("game has not started yet", &mut sender)?;
                continue;
            };
            let Ok(moves) = available.get(player) else {
                reject("no moves available", &mut sender)?;
                continue;
            };
            let Some(game_move) = moves.moves.get(&submit.move_index) else {
                reject("unknown move index", &mut sender)?;
                continue;
            };
            info!("{} submits: {:?}", seat.faction, game_move);

            // Token-count choice for moves that allow one. Default mirrors
            // the AI: move everything but leave one token behind if possible.
            let pick_tokens = |max: usize, leave_one_default: bool| {
                let default = if leave_one_default {
                    max.saturating_sub(1).max(1)
                } else {
                    max
                };
                submit.tokens.unwrap_or(default).clamp(1, max.max(1))
            };

            match game_move {
                GameMove::PopulationExpansion(pop_exp) => {
                    let tokens = pick_tokens(pop_exp.max_tokens, false);
                    writers.expand.write(ExpandPopulationManuallyCommand::new(
                        player,
                        pop_exp.area,
                        tokens,
                    ));
                }
                GameMove::Movement(m) | GameMove::AttackArea(m) | GameMove::AttackCity(m) => {
                    let tokens = pick_tokens(m.max_tokens, true);
                    writers
                        .move_tokens
                        .write(MoveTokenFromAreaToAreaCommand::new(
                            m.source, m.target, tokens, player,
                        ));
                }
                GameMove::ShipFerry(m) => {
                    let tokens = pick_tokens(m.max_tokens, true);
                    writers
                        .ship_ferry
                        .write(ShipFerryCommand::new(m.source, m.target, tokens, player));
                }
                GameMove::EndMovement => {
                    writers.end_movement.write(PlayerMovementEnded::new(player));
                }
                GameMove::CityConstruction(build) => {
                    writers
                        .build_city
                        .write(BuildCityCommand::new(player, build.target));
                }
                GameMove::EndCityConstruction => {
                    writers
                        .end_city_construction
                        .write(EndPlayerCityConstruction::new(player));
                }
                GameMove::EliminateCity(elim) => {
                    writers
                        .eliminate_city
                        .write(EliminateCity::new(player, elim.city, elim.area, false));
                }
                GameMove::Trade(TradeMove::StopTrading) => {
                    // Leaving the table when this trade round ends; the trade
                    // gate ends the phase once no player still has CanTrade.
                    commands
                        .entity(player)
                        .insert((LeavingTrade, RoundSubmitted));
                }
                GameMove::Trade(_) => {
                    // Interactive trading (propose/accept/settle) is the
                    // acknowledged hard case — deferred to its own milestone.
                    reject("interactive trading not yet supported", &mut sender)?;
                }
                GameMove::AcquireCivilizationCards(civ) => match civ {
                    AcquireCivilizationCardsMove::AcquireCard(card) => {
                        writers.confirm_civ_purchase.write(ConfirmCivCardPurchase {
                            player,
                            cards_to_buy: vec![*card],
                            payment: submit.payment.iter().copied().collect(),
                            // Protocol doesn't expose treasury-token payment yet;
                            // networked purchases pay in commodity cards only.
                            treasury_tokens: 0,
                        });
                    }
                    AcquireCivilizationCardsMove::AcquireCards(cards) => {
                        writers.confirm_civ_purchase.write(ConfirmCivCardPurchase {
                            player,
                            cards_to_buy: cards.clone(),
                            payment: submit.payment.iter().copied().collect(),
                            treasury_tokens: 0,
                        });
                    }
                    AcquireCivilizationCardsMove::DoneAcquiringCards => {
                        writers
                            .done_acquiring_civ
                            .write(PlayerDoneAcquiringCivilizationCards(player));
                    }
                },
            }
        }
    }
    Ok(())
}

/// Tell clients about phase transitions so they can drive their UI flow.
fn broadcast_phase_changes(
    activity: Option<Res<State<GameActivity>>>,
    mut last_seen: Local<Option<GameActivity>>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    let current = activity.map(|s| s.get().clone());
    if current != *last_seen {
        if let Some(phase) = current.as_ref() {
            info!("Phase changed: {phase:?}");
            sender.send::<_, ControlChannel>(
                &PhaseChanged {
                    phase: phase.into(),
                },
                server.into_inner(),
                &NetworkTarget::All,
            )?;
        }
        *last_seen = current;
    }
    Ok(())
}

type BoardAreaQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static GameArea,
        &'static Name,
        &'static Population,
        Option<&'static BuiltCity>,
    ),
>;
type BoardPlayerQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Name,
        &'static Faction,
        &'static TokenStock,
        Option<&'static PlayerCivilizationCards>,
        Option<&'static PlayerTradeCards>,
    ),
    With<Player>,
>;

/// Compose the public board state. Hidden information (hands) must never go
/// in here — it travels per-seat via [`send_hands`]/[`sync_joined_clients`].
fn compose_board_view(
    areas: &BoardAreaQuery,
    players: &BoardPlayerQuery,
    factions: &Query<&Faction>,
) -> GameStateView {
    let mut area_views: Vec<AreaView> = areas
        .iter()
        .map(|(area, name, population, built_city)| AreaView {
            area: AreaId(area.id),
            name: name.to_string(),
            max_population: population.max_population,
            population: population
                .players()
                .into_iter()
                .filter_map(|player| {
                    let faction = factions.get(player).ok()?.faction;
                    Some((faction, population.population_for_player(player)))
                })
                .collect(),
            city: built_city.and_then(|c| factions.get(c.player).ok().map(|f| f.faction)),
        })
        .collect();
    area_views.sort_by_key(|view| view.area);

    GameStateView {
        areas: area_views,
        players: players
            .iter()
            .map(
                |(name, faction, stock, civ_cards, trade_cards)| PlayerView {
                    name: name.to_string(),
                    faction: faction.faction,
                    tokens_in_stock: stock.tokens_in_stock(),
                    civ_cards: civ_cards
                        .map(|c| c.cards.iter().copied().collect())
                        .unwrap_or_default(),
                    trade_card_count: trade_cards
                        .map(|t| t.number_of_trade_cards())
                        .unwrap_or_default(),
                },
            )
            .collect(),
    }
}

/// Broadcast the public board state whenever populations or stocks change.
#[allow(clippy::type_complexity)]
fn broadcast_board_state(
    changed: Query<
        (),
        Or<(
            Changed<Population>,
            Changed<TokenStock>,
            Changed<BuiltCity>,
            Changed<PlayerTradeCards>,
            Changed<PlayerCivilizationCards>,
        )>,
    >,
    areas: BoardAreaQuery,
    players: BoardPlayerQuery,
    factions: Query<&Faction>,
    seats: Res<Seats>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    if changed.is_empty() || seats.0.iter().all(|s| s.client.is_none()) {
        return Ok(());
    }
    let view = compose_board_view(&areas, &players, &factions);
    sender.send::<_, ControlChannel>(&view, server.into_inner(), &NetworkTarget::All)?;
    Ok(())
}

/// Peers that just claimed a seat and need the complete current state.
#[derive(Resource, Default)]
struct NeedsFullSync(Vec<PeerId>);

/// Push phase + board + private hand + pending moves to fresh (re)joiners,
/// so reconnecting mid-game resumes instantly instead of waiting for the
/// next state change.
fn sync_joined_clients(
    mut needs_sync: ResMut<NeedsFullSync>,
    seats: Res<Seats>,
    activity: Option<Res<State<GameActivity>>>,
    areas: BoardAreaQuery,
    players: BoardPlayerQuery,
    factions: Query<&Faction>,
    area_ids: Query<&GameArea>,
    hands: Query<&PlayerTradeCards>,
    available: Query<&AvailableMoves>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    if needs_sync.0.is_empty() {
        return Ok(());
    }
    let server = server.into_inner();
    let board = compose_board_view(&areas, &players, &factions);
    for peer in needs_sync.0.drain(..) {
        let target = NetworkTarget::Single(peer);
        if let Some(activity) = &activity {
            sender.send::<_, ControlChannel>(
                &PhaseChanged {
                    phase: activity.get().into(),
                },
                server,
                &target,
            )?;
        }
        sender.send::<_, ControlChannel>(&board, server, &target)?;

        let Some(seat) = seats.0.iter().find(|s| s.peer == Some(peer)) else {
            continue;
        };
        let Some(player) = seat.player else { continue };
        if let Ok(hand) = hands.get(player) {
            sender.send::<_, ControlChannel>(
                &YourHand {
                    cards: hand.cards_with_counts(),
                },
                server,
                &target,
            )?;
        }
        if let Ok(moves) = available.get(player) {
            let mut net_moves: Vec<(usize, NetGameMove)> = moves
                .moves
                .iter()
                .filter_map(|(index, game_move)| {
                    to_net_move(game_move, &area_ids, &factions).map(|net| (*index, net))
                })
                .collect();
            net_moves.sort_by_key(|(index, _)| *index);
            sender.send::<_, ControlChannel>(&YourMoves { moves: net_moves }, server, &target)?;
        }
        info!("Synced full state to rejoined seat {}", seat.faction);
    }
    Ok(())
}

/// Hidden information: each seat gets its own trade-card hand, nobody
/// else's. Never part of any broadcast message.
fn send_hands(
    changed: Query<(Entity, &PlayerTradeCards), Changed<PlayerTradeCards>>,
    seats: Res<Seats>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    let server = server.into_inner();
    for (player, hand) in changed.iter() {
        let Some(seat) = seats.by_player(player) else {
            continue;
        };
        let Some(peer) = seat.peer else { continue };
        sender.send::<_, ControlChannel>(
            &YourHand {
                cards: hand.cards_with_counts(),
            },
            server,
            &NetworkTarget::Single(peer),
        )?;
    }
    Ok(())
}

/// Free the seat when its client disconnects so a reconnecting client can
/// claim it again — `name`/`reconnect_token` stay bound, so only the same
/// client (or one presenting the right token) can reclaim it; see
/// `find_seat_for_join` and docs/multiplayer.md's session-token section.
fn on_client_disconnected(trigger: On<Remove<Connected>>, mut seats: ResMut<Seats>) {
    if let Some(seat) = seats
        .0
        .iter_mut()
        .find(|s| s.client == Some(trigger.entity))
    {
        info!("Client for seat {} disconnected", seat.faction);
        seat.client = None;
        seat.peer = None;
    }
}

// ── Trade over the network ───────────────────────────────────────────────
//
// The one real trade model is `OpenTradeOffer` (see agent-api-design.md — the
// `NetTradeMove`/`TradeMove` pair is dead). `ProposeTradeOffer`/
// `AcceptTradeOffer`/`SettleTradeOffer` are dedicated messages, not
// `SubmitMove` picks, because the card selections are free-form input rather
// than a choice from an enumerated move list — same reasoning as the agent
// API's dedicated `/trade/*` endpoints, which this mirrors closely.

fn card_map(
    cards: &[(TradeCard, usize)],
) -> bevy::platform::collections::HashMap<TradeCard, usize> {
    cards.iter().copied().collect()
}

fn card_vec(
    cards: &bevy::platform::collections::HashMap<TradeCard, usize>,
) -> Vec<(TradeCard, usize)> {
    let mut v: Vec<(TradeCard, usize)> = cards.iter().map(|(c, n)| (*c, *n)).collect();
    v.sort_by_key(|(c, _)| format!("{c}"));
    v
}

fn valid_cards(cards: &[(TradeCard, usize)], total: usize, named: bool) -> bool {
    cards
        .iter()
        .enumerate()
        .try_fold(0usize, |sum, (i, (card, n))| {
            if *n == 0
                || !card.is_tradeable()
                || (named && !card.is_commodity())
                || cards[..i].iter().any(|(c, _)| c == card)
            {
                return None;
            }
            sum.checked_add(*n)
        })
        == Some(total)
}

/// Match local play: answering a partner from the last round is free.
/// One additional proposal may go to another player.
fn proposal_options<'a>(
    player: Entity,
    round: u32,
    offers: impl Iterator<Item = &'a OpenTradeOffer> + Clone,
) -> HumanRound {
    let free = incoming_senders(player, round.saturating_sub(1), [], offers.clone());
    let reply_used = reply_used(player, round, &free, [], offers);
    HumanRound { free, reply_used }
}

fn receive_propose_trade_offers(
    mut receivers: Query<(Entity, &mut MessageReceiver<ProposeTradeOffer>), With<ClientOf>>,
    seats: Res<Seats>,
    rounds: Res<TradeRounds>,
    traders: Query<(&Name, &PlayerTradeCards, Has<RoundSubmitted>), With<CanTrade>>,
    offers: Query<&OpenTradeOffer>,
    mut commands: Commands,
) {
    for (client, mut receiver) in &mut receivers {
        let Some(player) = seats.by_client(client).and_then(|s| s.player) else {
            // Keep draining messages from unseated connections.
            receiver.receive().for_each(drop);
            continue;
        };
        let mut options = proposal_options(player, rounds.round, offers.iter());
        for msg in receiver.receive() {
            let Some(target) = seats
                .0
                .iter()
                .find(|s| s.faction == msg.target)
                .and_then(|s| s.player)
            else {
                continue;
            };
            let (Ok((name, hand, false)), Ok((other, _, _))) =
                (traders.get(player), traders.get(target))
            else {
                continue;
            };
            if target == player
                || options.blocks(Some(target))
                || rounds.step != RoundStep::Planning
                || rounds.round == 0
                || rounds.round != msg.round
                || !valid_cards(&msg.offering_guaranteed, 2, true)
                || !valid_cards(&msg.wanting_guaranteed, 2, true)
                || msg.offering_hidden_count == 0
                || msg.offering_hidden_count > hand.number_of_tradeable_cards().saturating_sub(2)
                || !(1..=usize::from(u8::MAX)).contains(&msg.wanting_hidden_count)
            {
                continue;
            }
            let mut offer = OpenTradeOffer::new(
                player,
                name.to_string(),
                Some(target),
                Some(other.to_string()),
            );
            offer.offering_guaranteed = card_map(&msg.offering_guaranteed);
            offer.offering_hidden_count = msg.offering_hidden_count;
            offer.claim_hidden(msg.offering_claimed);
            offer.wanting_guaranteed = card_map(&msg.wanting_guaranteed);
            offer.wanting_hidden_count = msg.wanting_hidden_count;
            if can_cover(hand, [&DealPayment::creator_side(&offer)]) {
                options.reply_used |= options.costs_reply(Some(target));
                commands.spawn(offer);
            }
        }
    }
}

fn receive_accept_trade_offers(
    mut receivers: Query<(Entity, &mut MessageReceiver<AcceptTradeOffer>), With<ClientOf>>,
    seats: Res<Seats>,
    rounds: Res<TradeRounds>,
    traders: Query<(&PlayerTradeCards, Has<RoundSubmitted>), With<CanTrade>>,
    mut offers: Query<&mut OpenTradeOffer>,
) {
    for (client, mut receiver) in &mut receivers {
        for msg in receiver.receive() {
            let Some(player) = seats.by_client(client).and_then(|s| s.player) else {
                continue;
            };
            let Ok((hand, false)) = traders.get(player) else {
                continue;
            };
            let Some(id) = Entity::try_from_bits(msg.offer.0) else {
                continue;
            };
            let Ok(mut offer) = offers.get_mut(id) else {
                continue;
            };
            let payment = if offer.creator == player {
                DealPayment::creator_side(&offer)
            } else {
                DealPayment::acceptor_side(&offer)
            };
            if rounds.step == RoundStep::Planning
                && offer.round < rounds.round
                && !offer.accept_requested
                && can_cover(hand, [&payment])
            {
                offer.request_accept(player);
            }
        }
    }
}

fn receive_end_trade_rounds(
    mut receivers: Query<(Entity, &mut MessageReceiver<EndTradeRound>), With<ClientOf>>,
    seats: Res<Seats>,
    rounds: Res<TradeRounds>,
    traders: Query<(), With<CanTrade>>,
    mut commands: Commands,
) {
    for (client, mut receiver) in &mut receivers {
        for msg in receiver.receive() {
            let Some(player) = seats.by_client(client).and_then(|s| s.player) else {
                continue;
            };
            if rounds.step == RoundStep::Planning
                && rounds.round > 0
                && msg.round == rounds.round
                && traders.contains(player)
            {
                commands.entity(player).insert(RoundSubmitted);
            }
        }
    }
}

fn payment_due(offer: &OpenTradeOffer, player: Entity) -> Option<DealPayment> {
    if !offer.is_settling() {
        return None;
    }
    if offer.creator == player && offer.creator_actual_cards.is_none() {
        Some(DealPayment::creator_side(offer))
    } else if offer.accepted_by == Some(player) && offer.acceptor_actual_cards.is_none() {
        Some(DealPayment::acceptor_side(offer))
    } else {
        None
    }
}

fn valid_payment(hand: &PlayerTradeCards, due: &DealPayment, cards: &[(TradeCard, usize)]) -> bool {
    valid_cards(cards, due.total(), false)
        && cards
            .iter()
            .all(|(c, n)| hand.number_of_cards_for_trade_card(*c) >= *n)
        && due
            .named
            .iter()
            .all(|(c, n)| cards.iter().any(|(k, m)| k == c && m >= n))
}

fn receive_settle_trade_offers(
    mut receivers: Query<(Entity, &mut MessageReceiver<SettleTradeOffer>), With<ClientOf>>,
    seats: Res<Seats>,
    rounds: Res<TradeRounds>,
    hands: Query<&PlayerTradeCards>,
    mut offers: Query<(Entity, &mut OpenTradeOffer)>,
) {
    for (client, mut receiver) in &mut receivers {
        for msg in receiver.receive() {
            if rounds.step != RoundStep::Settling {
                continue;
            }
            let Some(player) = seats.by_client(client).and_then(|s| s.player) else {
                continue;
            };
            let Some(id) = Entity::try_from_bits(msg.offer.0) else {
                continue;
            };
            let (Ok(hand), Ok((_, offer))) = (hands.get(player), offers.get(id)) else {
                continue;
            };
            let Some(due) = payment_due(offer, player) else {
                continue;
            };
            let available = hand_for_settling(hand, player, id, &offers);
            if !valid_payment(&available, &due, &msg.cards) {
                continue;
            }
            let Ok((_, mut offer)) = offers.get_mut(id) else {
                continue;
            };
            if offer.creator == player {
                offer.settle_creator(card_map(&msg.cards));
            } else {
                offer.settle_acceptor(card_map(&msg.cards));
            }
        }
    }
}

fn to_net_trade_offer(
    entity: Entity,
    offer: &OpenTradeOffer,
    seats: &Seats,
) -> Option<NetTradeOffer> {
    let creator = seats.by_player(offer.creator)?.faction;
    let target = offer
        .target
        .and_then(|p| seats.by_player(p))
        .map(|s| s.faction);
    let accepted_by = offer
        .accepted_by
        .and_then(|p| seats.by_player(p))
        .map(|s| s.faction);
    Some(NetTradeOffer {
        id: NetOfferId(entity.to_bits()),
        creator,
        target,
        accepted_by,
        settling: offer.is_settling(),
        requested: false,
        awaiting_maker: offer.awaiting_maker,
        payment_hand: None,
        offering_guaranteed: card_vec(&offer.offering_guaranteed),
        offering_hidden_count: offer.offering_hidden_count,
        offering_claimed: card_vec(&offer.offering_claimed),
        wanting_guaranteed: card_vec(&offer.wanting_guaranteed),
        wanting_hidden_count: offer.wanting_hidden_count,
    })
}

/// A fresh connection always gets its own snapshot. Compare contents because
/// the round clock changes every frame even when nobody acts.
fn broadcast_trade_offers(
    offers: Query<(Entity, &OpenTradeOffer)>,
    seats: Res<Seats>,
    rounds: Res<TradeRounds>,
    traders: Query<Has<RoundSubmitted>, With<CanTrade>>,
    hands: Query<&PlayerTradeCards>,
    mut sent: Local<std::collections::HashMap<Entity, TradeOffersView>>,
    mut sender: ServerMultiMessageSender,
    server: Single<&Endpoint, With<Server>>,
) -> Result {
    sent.retain(|client, _| seats.by_client(*client).is_some());
    if rounds.round == 0 && sent.is_empty() {
        return Ok(());
    }
    let server = server.into_inner();
    let mut table = TradeOffersView {
        round: rounds.round,
        settling: rounds.step == RoundStep::Settling,
        ..default()
    };
    for seat in &seats.0 {
        if let Some(player) = seat.player
            && let Ok(done) = traders.get(player)
        {
            table.partners.push(seat.faction);
            let waiting = if table.settling {
                offers.iter().any(|(_, o)| payment_due(o, player).is_some())
            } else {
                !done
            };
            if waiting {
                table.waiting.push(seat.faction);
            }
        }
    }
    for seat in &seats.0 {
        let (Some(client), Some(peer), Some(player)) = (seat.client, seat.peer, seat.player) else {
            continue;
        };
        let mut view = table.clone();
        let options = proposal_options(player, rounds.round, offers.iter().map(|(_, o)| o));
        view.partners.retain(|f| {
            *f != seat.faction
                && !options.blocks(
                    seats
                        .0
                        .iter()
                        .find(|s| s.faction == *f)
                        .and_then(|s| s.player),
                )
        });
        for (id, o) in &offers {
            if o.withdrawn || !rounds.seen(o.round, o.creator, player) {
                continue;
            }
            let Some(mut item) = to_net_trade_offer(id, o, &seats) else {
                continue;
            };
            item.requested = o.accept_requested && (o.can_accept(player) || o.can_confirm(player));
            if payment_due(o, player).is_some()
                && let Ok(hand) = hands.get(player)
            {
                item.payment_hand =
                    Some(hand_for_settling(hand, player, id, &offers).cards_with_counts());
            }
            view.offers.push(item);
        }
        view.offers.sort_by_key(|o| o.id.0);
        if sent.get(&client) != Some(&view) {
            sender.send::<_, ControlChannel>(&view, server, &NetworkTarget::Single(peer))?;
            sent.insert(client, view);
        }
    }
    if rounds.round == 0 {
        sent.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_proposal_leaves_replies_to_incoming_partners_available() {
        let me = Entity::from_raw_u32(1).unwrap();
        let other = Entity::from_raw_u32(2).unwrap();
        let partner = Entity::from_raw_u32(3).unwrap();
        let mut sent = OpenTradeOffer::new(me, "Me", Some(other), None);
        sent.round = 2;
        let mut received = OpenTradeOffer::new(partner, "Partner", Some(me), None);
        received.round = 1;
        let options = proposal_options(me, 2, [&sent, &received].into_iter());
        assert!(options.blocks(Some(other)));
        assert!(!options.blocks(Some(partner)));
    }

    #[test]
    fn settlement_requires_exact_count_named_cards_and_owned_tradeable_extras() {
        use TradeCard::*;
        let hand = PlayerTradeCards::from_cards_vec(vec![
            (Salt, 2),
            (Ochre, 2),
            (Flood, 1),
            (Treachery, 1),
        ]);
        let due = DealPayment {
            named: card_map(&[(Salt, 2)]),
            hidden: 1,
        };
        assert!(valid_payment(&hand, &due, &[(Salt, 2), (Treachery, 1)]));
        for bad in [
            vec![(Salt, 2), (Flood, 1)],
            vec![(Salt, 2), (Ochre, 2)],
            vec![(Salt, 1), (Ochre, 2)],
            vec![(Salt, 3)],
            vec![(Salt, 2), (Salt, 1)],
            vec![(Salt, usize::MAX), (Ochre, 4)],
        ] {
            assert!(!valid_payment(&hand, &due, &bad));
        }
    }
}
