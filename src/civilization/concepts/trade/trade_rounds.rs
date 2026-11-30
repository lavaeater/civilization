//! Trade in rounds (docs/trade-dialog-design.md, step 5).
//!
//! Everyone acts at the same time and sees what the others did when the next
//! round opens. In a round a player keeps or changes their statement to the
//! table, answers everything aimed at them, and replies to one more thing on
//! the table. Accepts are weighed together when the round ends; bound deals
//! settle between rounds.

use crate::civilization::concepts::acquire_trade_cards::{PlayerTradeCards, TradeCard};
use crate::civilization::concepts::trade::trade_components::{CanTrade, OpenTradeOffer};
use crate::civilization::concepts::trade::trade_talk::{TalkKind, TradeTalk};
use crate::stupid_ai::{AgentControlled, IsHuman};
use bevy::platform::collections::{HashMap, HashSet};
use bevy::prelude::*;

/// Trade ends after this many rounds at the latest.
pub const MAX_TRADE_ROUNDS: u32 = 8;
/// Rounds in a row with no new proposal and no deal that end trade.
pub const QUIET_ROUNDS_TO_END: u32 = 2;
/// Real seconds a round waits on players controlled from outside the window
/// (agent API, network seats) before it ends without them.
pub const REMOTE_ROUND_SECONDS: f32 = 120.0;
/// Real seconds a round lasts at least while a human at the window watches
/// without trading (too few cards, or done), so they can follow the table.
pub const WATCHED_ROUND_SECONDS: f32 = 6.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoundStep {
    /// Players decide what to do this round.
    #[default]
    Planning,
    /// The round is resolved; bound deals are being settled.
    Settling,
}

#[derive(Resource, Debug, Default)]
pub struct TradeRounds {
    /// The round being played, from 1. 0 before trade starts.
    pub round: u32,
    pub step: RoundStep,
    /// Rounds in a row in which nothing was proposed and nothing traded.
    pub quiet: u32,
    /// The AIs have made their plans for this round.
    pub ai_planned: bool,
    /// Increases with every statement and proposal: their order at the table.
    pub seq: u32,
    /// Real seconds this round has been open.
    pub seconds: f32,
}

impl TradeRounds {
    pub fn start(&mut self) {
        *self = Self {
            round: 1,
            seq: self.seq,
            ..Self::default()
        };
    }

    /// The round something made now belongs to: made after a round ended, it
    /// counts towards the next one.
    pub fn stamp(&self) -> u32 {
        match self.step {
            RoundStep::Planning => self.round,
            RoundStep::Settling => self.round + 1,
        }
    }

    /// Whether `viewer` sees something `by` made in round `made_in`: the
    /// table sees it once that round is over, its maker at once.
    pub fn seen(&self, made_in: u32, by: Entity, viewer: Entity) -> bool {
        made_in < self.round || by == viewer
    }

    pub fn next_seq(&mut self) -> u32 {
        self.seq += 1;
        self.seq
    }
}

/// This player is done with the current round.
#[derive(Component, Debug, Default)]
pub struct RoundSubmitted;

/// This player leaves the table when the round ends.
#[derive(Component, Debug, Default)]
pub struct LeavingTrade;

/// What one side of a deal hands over: the named cards and how many more.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DealPayment {
    pub named: HashMap<TradeCard, usize>,
    pub hidden: usize,
}

impl DealPayment {
    pub fn total(&self) -> usize {
        self.named.values().sum::<usize>() + self.hidden
    }

    pub fn creator_side(offer: &OpenTradeOffer) -> Self {
        Self {
            named: offer.offering_guaranteed.clone(),
            hidden: offer.offering_hidden_count,
        }
    }

    pub fn acceptor_side(offer: &OpenTradeOffer) -> Self {
        Self {
            named: offer.wanting_guaranteed.clone(),
            hidden: offer.wanting_hidden_count,
        }
    }
}

/// Whether `hand` can pay all of `payments` together: every named card and
/// the number of cards of all of them added up.
pub fn can_cover<'a>(
    hand: &PlayerTradeCards,
    payments: impl IntoIterator<Item = &'a DealPayment>,
) -> bool {
    let mut named: HashMap<TradeCard, usize> = HashMap::default();
    let mut total = 0;
    for p in payments {
        for (card, n) in &p.named {
            *named.entry(*card).or_insert(0) += n;
        }
        total += p.total();
    }
    named
        .iter()
        .all(|(card, n)| hand.number_of_cards_for_trade_card(*card) >= *n)
        && hand.number_of_tradeable_cards() >= total
}

/// What `player` has promised in its deals other than `except`: the side it
/// pays of every deal that is bound or waiting on its maker, and of every
/// proposal it has said yes to this round.
pub fn promised_elsewhere<'a>(
    player: Entity,
    except: Option<Entity>,
    offers: impl IntoIterator<Item = (Entity, &'a OpenTradeOffer)>,
) -> Vec<DealPayment> {
    offers
        .into_iter()
        .filter(|(e, o)| Some(*e) != except && !o.withdrawn && !o.is_settled())
        .filter_map(|(_, o)| {
            let promised = o.accepted_by.is_some() || o.accept_requested;
            if !promised {
                return None;
            }
            if o.creator == player {
                Some(DealPayment::creator_side(o))
            } else if o.accepted_by == Some(player) || o.target == Some(player) {
                Some(DealPayment::acceptor_side(o))
            } else {
                None
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DealKind {
    /// The addressee said yes to a proposal this round.
    Accepted,
    /// The maker confirmed a deal that came back to them.
    Confirmed,
}

#[derive(Debug, Clone)]
pub struct RoundDeal {
    pub id: Entity,
    pub creator: Entity,
    pub acceptor: Entity,
    pub creator_pays: DealPayment,
    pub acceptor_pays: DealPayment,
    pub kind: DealKind,
}

impl RoundDeal {
    fn involves(&self, p: Entity) -> bool {
        self.creator == p || self.acceptor == p
    }

    fn pays(&self, p: Entity) -> &DealPayment {
        if self.creator == p {
            &self.creator_pays
        } else {
            &self.acceptor_pays
        }
    }

    /// The deal was the player's own choice this round, not someone taking
    /// their proposal.
    fn chosen_by(&self, p: Entity) -> bool {
        match self.kind {
            DealKind::Accepted => self.acceptor == p,
            DealKind::Confirmed => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DealVerdict {
    /// Both sides can pay: it goes through.
    Bind,
    /// Its maker can't pay for everything accepted of theirs: they choose
    /// next round.
    BackToMaker,
    /// It can't be paid.
    Drop,
}

/// Weighs all of a round's accepts together. A deal goes through when both
/// sides can pay for it alongside their other deals. A player who can't pay
/// for all of theirs keeps the ones they chose themselves; proposals of theirs
/// that others accepted go back to them to choose from.
pub fn resolve_deals(
    hands: &HashMap<Entity, PlayerTradeCards>,
    deals: &[RoundDeal],
) -> HashMap<Entity, DealVerdict> {
    let mut verdict: HashMap<Entity, DealVerdict> =
        deals.iter().map(|d| (d.id, DealVerdict::Bind)).collect();
    let mut players: Vec<Entity> = deals
        .iter()
        .flat_map(|d| [d.creator, d.acceptor])
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    players.sort();
    let empty = PlayerTradeCards::default();
    loop {
        let bound = |p: Entity, verdict: &HashMap<Entity, DealVerdict>| -> Vec<&RoundDeal> {
            let mut v: Vec<&RoundDeal> = deals
                .iter()
                .filter(|d| d.involves(p) && verdict[&d.id] == DealVerdict::Bind)
                .collect();
            v.sort_by_key(|d| d.id);
            v
        };
        let overloaded = players.iter().copied().find(|p| {
            let hand = hands.get(p).unwrap_or(&empty);
            !can_cover(hand, bound(*p, &verdict).iter().map(|d| d.pays(*p)))
        });
        let Some(p) = overloaded else {
            break;
        };
        let hand = hands.get(&p).unwrap_or(&empty);
        let mine = bound(p, &verdict);
        let passive: Vec<Entity> = mine
            .iter()
            .filter(|d| !d.chosen_by(p))
            .map(|d| d.id)
            .collect();
        if passive.is_empty() {
            // Its own choices don't fit together: keep them in order while
            // they do.
            let mut kept: Vec<&DealPayment> = Vec::new();
            let mut dropped = Vec::new();
            for d in mine {
                let mut with = kept.clone();
                with.push(d.pays(p));
                if can_cover(hand, with.iter().copied()) {
                    kept.push(d.pays(p));
                } else {
                    dropped.push(d.id);
                }
            }
            for id in dropped {
                verdict.insert(id, DealVerdict::Drop);
            }
        } else {
            for id in passive {
                verdict.insert(id, DealVerdict::BackToMaker);
            }
        }
    }
    verdict
}

/// Who sent `me` something in round `round`: their answers to it are free.
pub fn incoming_senders<'a>(
    me: Entity,
    round: u32,
    talk: impl IntoIterator<Item = &'a TradeTalk>,
    offers: impl IntoIterator<Item = &'a OpenTradeOffer>,
) -> HashSet<Entity> {
    let mut senders: HashSet<Entity> = talk
        .into_iter()
        .filter(|t| t.round == round && t.to == Some(me) && t.speaker != me)
        .map(|t| t.speaker)
        .collect();
    for o in offers {
        if o.withdrawn {
            continue;
        }
        if o.round == round && o.target == Some(me) {
            senders.insert(o.creator);
        }
        // A deal that came back to us: we answer its acceptor.
        if o.creator == me
            && o.awaiting_maker
            && let Some(by) = o.accepted_by
        {
            senders.insert(by);
        }
    }
    senders
}

/// Whether `me` has used its one reply in round `round`: a line or proposal
/// to someone who sent it nothing.
pub fn reply_used<'a>(
    me: Entity,
    round: u32,
    free: &HashSet<Entity>,
    talk: impl IntoIterator<Item = &'a TradeTalk>,
    offers: impl IntoIterator<Item = &'a OpenTradeOffer>,
) -> bool {
    let costs = |to: Option<Entity>| to.is_some_and(|to| !free.contains(&to));
    talk.into_iter()
        .any(|t| t.speaker == me && t.round == round && costs(t.to))
        || offers
            .into_iter()
            .any(|o| o.creator == me && o.round == round && !o.withdrawn && costs(o.target))
}

/// A statement to the table, not a line said to someone.
pub fn is_statement(t: &TradeTalk) -> bool {
    t.to.is_none() && !matches!(t.kind, TalkKind::Decline(_))
}

/// The human's round so far: who sent them something (answering those is
/// free) and whether they have used their one reply.
#[derive(Resource, Debug, Default)]
pub struct HumanRound {
    pub free: HashSet<Entity>,
    pub reply_used: bool,
}

impl HumanRound {
    /// Saying something to `to` (or proposing to them) needs a reply the
    /// human no longer has.
    pub fn blocks(&self, to: Option<Entity>) -> bool {
        self.reply_used && to.is_some_and(|to| !self.free.contains(&to))
    }

    /// Saying something to `to` would use up the reply.
    pub fn costs_reply(&self, to: Option<Entity>) -> bool {
        to.is_some_and(|to| !self.free.contains(&to))
    }
}

pub const REPLY_USED: &str =
    "you have used your one reply this round: answer those who sent you something";

// ── Systems ────────────────────────────────────────────────────────────────

/// Keeps [`HumanRound`] up to date.
pub fn track_human_round(
    trade_ui_state: Res<crate::civilization::concepts::trade::TradeUiState>,
    rounds: Res<TradeRounds>,
    talk: Query<&TradeTalk>,
    offers: Query<&OpenTradeOffer>,
    mut human_round: ResMut<HumanRound>,
) {
    let Some(human) = trade_ui_state.human_player else {
        return;
    };
    let free = incoming_senders(human, rounds.round.saturating_sub(1), talk, offers);
    let used = reply_used(human, rounds.stamp(), &free, talk, offers);
    if human_round.free != free || human_round.reply_used != used {
        *human_round = HumanRound {
            free,
            reply_used: used,
        };
    }
}

/// Gives every statement its round and its place at the table.
pub fn stamp_talk(
    trigger: On<Add<TradeTalk>>,
    mut talk: Query<&mut TradeTalk>,
    rounds: Option<ResMut<TradeRounds>>,
) {
    let (Ok(mut t), Some(mut rounds)) = (talk.get_mut(trigger.event().entity), rounds) else {
        return;
    };
    t.round = rounds.stamp();
    t.said_at = rounds.next_seq();
}

/// Gives every proposal its round and its place at the table.
pub fn stamp_offer(
    trigger: On<Add<OpenTradeOffer>>,
    mut offers: Query<&mut OpenTradeOffer>,
    rounds: Option<ResMut<TradeRounds>>,
) {
    let (Ok(mut o), Some(mut rounds)) = (offers.get_mut(trigger.event().entity), rounds) else {
        return;
    };
    o.round = rounds.stamp();
    o.posted_at = rounds.next_seq();
}

pub fn ai_should_plan(rounds: Res<TradeRounds>) -> bool {
    rounds.step == RoundStep::Planning && rounds.round > 0 && !rounds.ai_planned
}

/// The AIs start planning a round: nobody has replied yet.
pub fn begin_ai_planning(mut replies: ResMut<crate::civilization::concepts::trade::RepliesUsed>) {
    replies.0.clear();
}

/// Trade is over: nobody is in a round any more.
pub fn end_trade_rounds(
    mut commands: Commands,
    mut rounds: ResMut<TradeRounds>,
    players: Query<Entity, Or<(With<RoundSubmitted>, With<LeavingTrade>)>>,
) {
    for p in &players {
        commands
            .entity(p)
            .remove::<(RoundSubmitted, LeavingTrade)>();
    }
    rounds.round = 0;
    rounds.step = RoundStep::Planning;
}

/// The AIs are done planning: they have ended the round.
pub fn finish_ai_planning(
    mut commands: Commands,
    mut rounds: ResMut<TradeRounds>,
    ais: Query<Entity, (With<CanTrade>, Without<IsHuman>)>,
) {
    for ai in &ais {
        commands.entity(ai).insert(RoundSubmitted);
    }
    rounds.ai_planned = true;
}

/// Ends the round once everyone still trading has ended it: statements
/// replace older ones, accepts are weighed, what nobody took lapses and
/// players who are done leave.
#[allow(clippy::too_many_arguments)]
pub fn resolve_trade_round(
    mut commands: Commands,
    time: Res<Time>,
    mut rounds: ResMut<TradeRounds>,
    traders: Query<(Entity, Has<RoundSubmitted>, Has<AgentControlled>), With<CanTrade>>,
    watchers: Query<(), (With<IsHuman>, Without<AgentControlled>, Without<CanTrade>)>,
    leaving: Query<Entity, With<LeavingTrade>>,
    submitted: Query<Entity, With<RoundSubmitted>>,
    hands: Query<&PlayerTradeCards>,
    names: Query<&Name>,
    mut offers: Query<(Entity, &mut OpenTradeOffer)>,
    mut talk: Query<(Entity, &mut TradeTalk)>,
) {
    if rounds.step != RoundStep::Planning || rounds.round == 0 || !rounds.ai_planned {
        return;
    }
    rounds.seconds += time.delta_secs();
    let timed_out = rounds.seconds > REMOTE_ROUND_SECONDS;
    let ready = traders
        .iter()
        .all(|(_, done, remote)| done || (remote && timed_out));
    let watched = !watchers.is_empty() && rounds.seconds < WATCHED_ROUND_SECONDS;
    if !ready || watched {
        return;
    }
    let round = rounds.round;

    // Statements: the newest of each speaker counts, older ones go quiet.
    let mut newest: HashMap<Entity, (u32, Entity)> = HashMap::default();
    for (e, t) in &talk {
        if is_statement(t) && t.round == round {
            let entry = newest.entry(t.speaker).or_insert((t.said_at, e));
            if t.said_at > entry.0 {
                *entry = (t.said_at, e);
            }
        }
    }
    for (e, mut t) in &mut talk {
        if !is_statement(&t) || !newest.contains_key(&t.speaker) {
            continue;
        }
        if t.round == round && newest[&t.speaker].1 != e {
            // Changed again within the round: only the last one was said.
            commands.entity(e).despawn();
        } else if t.round < round && t.live {
            t.live = false;
        }
    }

    // Accepts and confirmations, weighed together.
    let deals: Vec<RoundDeal> = offers
        .iter()
        .filter(|(_, o)| o.accept_requested && !o.withdrawn)
        .filter_map(|(e, o)| {
            let (acceptor, kind) = if o.awaiting_maker {
                (o.accepted_by?, DealKind::Confirmed)
            } else {
                (o.target?, DealKind::Accepted)
            };
            Some(RoundDeal {
                id: e,
                creator: o.creator,
                acceptor,
                creator_pays: DealPayment::creator_side(o),
                acceptor_pays: DealPayment::acceptor_side(o),
                kind,
            })
        })
        .collect();
    let involved: HashMap<Entity, PlayerTradeCards> = deals
        .iter()
        .flat_map(|d| [d.creator, d.acceptor])
        .filter_map(|p| hands.get(p).ok().map(|h| (p, h.clone())))
        .collect();
    let verdicts = resolve_deals(&involved, &deals);
    let mut traded = 0;
    for (e, mut o) in &mut offers {
        let name_of = |p: Entity| {
            names
                .get(p)
                .map_or_else(|_| "?".to_string(), ToString::to_string)
        };
        match verdicts.get(&e) {
            Some(DealVerdict::Bind) => {
                if !o.awaiting_maker
                    && let Some(target) = o.target
                {
                    o.accept(target, name_of(target));
                }
                o.awaiting_maker = false;
                traded += 1;
                info!(
                    "[ROUND] {round}: {} and {} trade",
                    o.creator_name,
                    o.accepted_by_name.as_deref().unwrap_or("?")
                );
            }
            Some(DealVerdict::BackToMaker) => {
                if let Some(target) = o.target {
                    o.accepted_by = Some(target);
                    o.accepted_by_name = Some(name_of(target));
                }
                o.awaiting_maker = true;
                o.awaiting_since = round;
                info!(
                    "[ROUND] {round}: {} must choose which accepted deal to keep",
                    o.creator_name
                );
            }
            Some(DealVerdict::Drop) => o.withdraw(),
            None => {
                // Not answered: a proposal lapses once its round to be
                // answered in is over; a deal that came back lapses unless
                // its maker confirms it.
                let lapses = if o.awaiting_maker {
                    o.awaiting_since < round
                } else {
                    o.accepted_by.is_none() && o.round < round
                };
                if lapses && !o.withdrawn {
                    o.withdraw();
                }
            }
        }
        o.accept_requested = false;
    }

    let proposed = offers.iter().filter(|(_, o)| o.round == round).count();
    rounds.quiet = if proposed == 0 && traded == 0 {
        rounds.quiet + 1
    } else {
        0
    };
    for p in &leaving {
        commands.entity(p).remove::<(CanTrade, LeavingTrade)>();
    }
    for p in &submitted {
        commands.entity(p).remove::<RoundSubmitted>();
    }
    info!(
        "[ROUND] {round} ends: {proposed} proposed, {traded} traded, {} leave",
        leaving.iter().len()
    );
    rounds.step = RoundStep::Settling;
}

/// Opens the next round once every bound deal has changed hands, or ends
/// trade.
pub fn advance_trade_round(
    mut commands: Commands,
    mut rounds: ResMut<TradeRounds>,
    offers: Query<&OpenTradeOffer>,
    traders: Query<Entity, With<CanTrade>>,
) {
    if rounds.step != RoundStep::Settling {
        return;
    }
    if offers.iter().any(|o| o.is_settling() || o.is_settled()) || traders.is_empty() {
        return;
    }
    let over = rounds.round >= MAX_TRADE_ROUNDS
        || (rounds.quiet >= QUIET_ROUNDS_TO_END && rounds.round > QUIET_ROUNDS_TO_END)
        || traders.iter().len() < 2;
    if over {
        info!("[ROUND] trade ends after round {}", rounds.round);
        for p in &traders {
            commands.entity(p).remove::<CanTrade>();
        }
        return;
    }
    rounds.round += 1;
    rounds.step = RoundStep::Planning;
    rounds.ai_planned = false;
    rounds.seconds = 0.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(n: u32) -> Entity {
        Entity::from_raw_u32(n).unwrap()
    }

    fn hand(cards: &[(TradeCard, usize)]) -> PlayerTradeCards {
        PlayerTradeCards::from_cards_vec(cards.to_vec())
    }

    fn pays(named: &[(TradeCard, usize)], hidden: usize) -> DealPayment {
        DealPayment {
            named: named.iter().copied().collect(),
            hidden,
        }
    }

    fn deal(id: u32, creator: Entity, acceptor: Entity, kind: DealKind) -> RoundDeal {
        RoundDeal {
            id: e(id),
            creator,
            acceptor,
            creator_pays: pays(&[(TradeCard::Salt, 2)], 1),
            acceptor_pays: pays(&[(TradeCard::Ochre, 2)], 1),
            kind,
        }
    }

    #[test]
    #[allow(clippy::many_single_char_names)]
    fn a_hand_covers_deals_only_with_their_named_cards_and_count_added_up() {
        let h = hand(&[(TradeCard::Salt, 3), (TradeCard::Ochre, 3)]);
        let a = pays(&[(TradeCard::Salt, 2)], 1);
        let b = pays(&[(TradeCard::Salt, 1), (TradeCard::Ochre, 1)], 1);
        assert!(can_cover(&h, [&a, &b]), "3 Salt and 6 cards in all");
        let c = pays(&[(TradeCard::Salt, 2)], 0);
        assert!(!can_cover(&h, [&a, &c]), "4 Salt named");
        let d = pays(&[(TradeCard::Ochre, 2)], 2);
        assert!(!can_cover(&h, [&a, &d]), "7 cards");
    }

    #[test]
    fn two_proposals_accepted_of_one_maker_both_go_through_when_it_can_pay() {
        let (a, b, c) = (e(1), e(2), e(3));
        let rich = hand(&[(TradeCard::Salt, 4), (TradeCard::Grain, 2)]);
        let other = hand(&[(TradeCard::Ochre, 3)]);
        let hands = HashMap::from([(a, rich), (b, other.clone()), (c, other)]);
        let deals = [
            deal(10, a, b, DealKind::Accepted),
            deal(11, a, c, DealKind::Accepted),
        ];
        let v = resolve_deals(&hands, &deals);
        assert_eq!(v[&e(10)], DealVerdict::Bind);
        assert_eq!(v[&e(11)], DealVerdict::Bind);
    }

    #[test]
    fn when_the_maker_cannot_pay_for_both_it_chooses() {
        let (a, b, c) = (e(1), e(2), e(3));
        let only_one = hand(&[(TradeCard::Salt, 2), (TradeCard::Grain, 2)]);
        let other = hand(&[(TradeCard::Ochre, 3)]);
        let hands = HashMap::from([(a, only_one), (b, other.clone()), (c, other)]);
        let deals = [
            deal(10, a, b, DealKind::Accepted),
            deal(11, a, c, DealKind::Accepted),
        ];
        let v = resolve_deals(&hands, &deals);
        assert_eq!(v[&e(10)], DealVerdict::BackToMaker);
        assert_eq!(v[&e(11)], DealVerdict::BackToMaker);
    }

    #[test]
    fn what_a_player_accepted_itself_comes_before_what_others_took_of_its_own() {
        let (a, b, z) = (e(1), e(2), e(3));
        // A pays 2 Ochre + 1 accepting Z's proposal, and 2 Salt + 1 when B
        // takes A's: 6 cards, A holds 5.
        let a_hand = hand(&[(TradeCard::Salt, 2), (TradeCard::Ochre, 3)]);
        let other = hand(&[(TradeCard::Ochre, 3), (TradeCard::Salt, 3)]);
        let hands = HashMap::from([(a, a_hand), (b, other.clone()), (z, other)]);
        let mut from_z = deal(10, z, a, DealKind::Accepted);
        from_z.creator_pays = pays(&[(TradeCard::Salt, 2)], 1);
        let deals = [from_z, deal(11, a, b, DealKind::Accepted)];
        let v = resolve_deals(&hands, &deals);
        assert_eq!(v[&e(10)], DealVerdict::Bind, "A chose it");
        assert_eq!(v[&e(11)], DealVerdict::BackToMaker, "A chooses next round");
    }

    #[test]
    fn a_deal_its_acceptor_can_no_longer_pay_is_dropped() {
        let (a, b) = (e(1), e(2));
        let hands = HashMap::from([
            (a, hand(&[(TradeCard::Salt, 3)])),
            (b, hand(&[(TradeCard::Ochre, 1)])),
        ]);
        let v = resolve_deals(&hands, &[deal(10, a, b, DealKind::Confirmed)]);
        assert_eq!(v[&e(10)], DealVerdict::Drop);
    }

    #[test]
    fn answering_what_was_sent_to_you_is_free_but_one_more_line_is_the_reply() {
        let (me, b, c, d) = (e(1), e(2), e(3), e(4));
        let mut said_to_me = TradeTalk::new(b, "B", TalkKind::Want(vec![])).to(me, "Me");
        said_to_me.round = 2;
        let mut proposal = OpenTradeOffer::new(c, "C", Some(me), Some("Me".into()));
        proposal.round = 2;
        let free = incoming_senders(me, 2, [&said_to_me], [&proposal]);
        assert_eq!(free, HashSet::from([b, c]));

        let mut answer = TradeTalk::new(me, "Me", TalkKind::Decline(None)).to(b, "B");
        answer.round = 3;
        let mut statement = TradeTalk::new(me, "Me", TalkKind::Want(vec![TradeCard::Iron]));
        statement.round = 3;
        assert!(!reply_used(me, 3, &free, [&answer, &statement], []));
        let mut to_d = OpenTradeOffer::new(me, "Me", Some(d), Some("D".into()));
        to_d.round = 3;
        assert!(reply_used(me, 3, &free, [&answer], [&to_d]));
    }

    mod flow {
        use super::*;
        use crate::civilization::concepts::trade::trade_components::OpenTradeOffer;

        fn app() -> App {
            let mut app = App::new();
            app.add_plugins(bevy::time::TimePlugin)
                .init_resource::<TradeRounds>()
                .add_observer(stamp_talk)
                .add_observer(stamp_offer)
                .add_systems(Update, (resolve_trade_round, advance_trade_round).chain());
            app.world_mut().resource_mut::<TradeRounds>().start();
            app.world_mut().resource_mut::<TradeRounds>().ai_planned = true;
            app
        }

        fn proposal(from: Entity, to: Entity) -> OpenTradeOffer {
            let mut o = OpenTradeOffer::new(from, "From", Some(to), Some("To".into()));
            o.offering_guaranteed = HashMap::from([(TradeCard::Salt, 2)]);
            o.offering_hidden_count = 1;
            o.wanting_guaranteed = HashMap::from([(TradeCard::Ochre, 2)]);
            o.wanting_hidden_count = 1;
            o
        }

        fn end_round(app: &mut App) {
            let mut q = app.world_mut().query_filtered::<Entity, With<CanTrade>>();
            let players: Vec<Entity> = q.iter(app.world()).collect();
            for p in players {
                app.world_mut().entity_mut(p).insert(RoundSubmitted);
            }
            app.update();
            app.update();
            app.world_mut().resource_mut::<TradeRounds>().ai_planned = true;
        }

        #[test]
        fn a_human_who_only_watches_gets_time_to_read_each_round() {
            let mut app = app();
            for cards in [TradeCard::Salt, TradeCard::Ochre] {
                app.world_mut().spawn((CanTrade, hand(&[(cards, 3)])));
            }
            app.world_mut().spawn(IsHuman);
            end_round(&mut app);
            assert_eq!(
                app.world().resource::<TradeRounds>().round,
                1,
                "the AIs are done, the watcher is still reading"
            );
            app.world_mut().resource_mut::<TradeRounds>().seconds = WATCHED_ROUND_SECONDS;
            end_round(&mut app);
            assert_eq!(app.world().resource::<TradeRounds>().round, 2);
        }

        #[test]
        fn the_round_waits_for_everyone_and_an_unanswered_proposal_lapses() {
            let mut app = app();
            let a = app
                .world_mut()
                .spawn((CanTrade, hand(&[(TradeCard::Salt, 3)])))
                .id();
            let b = app
                .world_mut()
                .spawn((CanTrade, hand(&[(TradeCard::Ochre, 3)])))
                .id();
            let offer = app.world_mut().spawn(proposal(a, b)).id();
            assert_eq!(app.world().get::<OpenTradeOffer>(offer).unwrap().round, 1);

            app.world_mut().entity_mut(a).insert(RoundSubmitted);
            app.update();
            assert_eq!(app.world().resource::<TradeRounds>().round, 1, "B thinks");

            end_round(&mut app);
            assert_eq!(app.world().resource::<TradeRounds>().round, 2);
            assert!(
                app.world().get_entity(offer).is_ok(),
                "B answers it in round 2"
            );

            end_round(&mut app);
            assert!(
                app.world().get::<OpenTradeOffer>(offer).unwrap().withdrawn,
                "not answered in round 2: lapsed"
            );
        }

        #[test]
        fn an_accept_binds_when_the_round_ends() {
            let mut app = app();
            let a = app
                .world_mut()
                .spawn((CanTrade, hand(&[(TradeCard::Salt, 3)])))
                .id();
            let b = app
                .world_mut()
                .spawn((CanTrade, hand(&[(TradeCard::Ochre, 3)])))
                .id();
            let offer = app.world_mut().spawn(proposal(a, b)).id();
            end_round(&mut app);
            assert!(
                app.world_mut()
                    .get_mut::<OpenTradeOffer>(offer)
                    .unwrap()
                    .request_accept(b)
            );
            end_round(&mut app);
            let o = app.world().get::<OpenTradeOffer>(offer).unwrap();
            assert_eq!(o.accepted_by, Some(b));
            assert!(o.is_settling());
            assert_eq!(
                app.world().resource::<TradeRounds>().step,
                RoundStep::Settling,
                "the next round waits for the settlement"
            );
        }

        #[test]
        fn a_changed_statement_replaces_the_old_one_when_the_round_ends() {
            let mut app = app();
            let a = app.world_mut().spawn(CanTrade).id();
            app.world_mut().spawn(CanTrade);
            let first = app
                .world_mut()
                .spawn(TradeTalk::new(
                    a,
                    "A",
                    TalkKind::Want(vec![TradeCard::Iron]),
                ))
                .id();
            end_round(&mut app);
            let typo = app
                .world_mut()
                .spawn(TradeTalk::new(a, "A", TalkKind::Want(vec![TradeCard::Oil])))
                .id();
            let second = app
                .world_mut()
                .spawn(TradeTalk::new(
                    a,
                    "A",
                    TalkKind::Want(vec![TradeCard::Gems]),
                ))
                .id();
            end_round(&mut app);
            assert!(!app.world().get::<TradeTalk>(first).unwrap().live);
            assert!(app.world().get_entity(typo).is_err());
            assert!(app.world().get::<TradeTalk>(second).unwrap().live);
        }

        #[test]
        fn trade_ends_after_quiet_rounds() {
            let mut app = app();
            app.world_mut().spawn(CanTrade);
            app.world_mut().spawn(CanTrade);
            for _ in 0..3 {
                end_round(&mut app);
            }
            let mut q = app.world_mut().query::<&CanTrade>();
            assert_eq!(q.iter(app.world()).count(), 0);
        }
    }
}
