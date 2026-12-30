use super::*;
use bevy::ecs::system::IntoObserverSystem;
use bevy::ui_widgets::Activate;

#[derive(Resource, Default)]
pub(super) struct TradeDraft {
    page: usize,
    compose: bool,
    target: usize,
    give: usize,
    want: [usize; 2],
    extra: [usize; 2],
    claim: usize,
    payment: Option<NetOfferId>,
    hidden: Vec<TradeCard>,
    choice: usize,
}

type Cards = Vec<(TradeCard, usize)>;

fn add(cards: &mut Cards, card: TradeCard) {
    if let Some((_, n)) = cards.iter_mut().find(|(c, _)| *c == card) {
        *n += 1;
    } else {
        cards.push((card, 1));
    }
}

fn pairs(hand: &[(TradeCard, usize)]) -> Vec<Cards> {
    let mut result = Vec::new();
    for (i, &(a, n)) in hand.iter().enumerate() {
        if !a.is_commodity() || n == 0 {
            continue;
        }
        if n >= 2 {
            result.push(vec![(a, 2)]);
        }
        for &(b, m) in &hand[i + 1..] {
            if b.is_commodity() && m > 0 {
                result.push(vec![(a, 1), (b, 1)]);
            }
        }
    }
    result
}

fn remaining(hand: &[(TradeCard, usize)], used: &[(TradeCard, usize)]) -> Vec<TradeCard> {
    hand.iter()
        .filter(|(c, n)| {
            c.is_tradeable() && used.iter().find(|(k, _)| k == c).map_or(0, |(_, n)| *n) < *n
        })
        .map(|(c, _)| *c)
        .collect()
}

fn button<M>(
    ui: &mut UIBuilder,
    label: impl Into<String>,
    handler: impl IntoObserverSystem<Activate, M>,
) {
    ui.add_button_observe(
        label,
        |b| {
            b.size(percent(100.), px(56.0)).font_size(16.0);
        },
        handler,
    );
}

fn edit(
    ui: &mut UIBuilder,
    label: impl Into<String>,
    change: impl Fn(&mut TradeDraft) + Send + Sync + 'static,
) {
    button(
        ui,
        label,
        move |_: On<Activate>, mut draft: ResMut<TradeDraft>, mut net: ResMut<NetGame>| {
            change(&mut draft);
            net.touch();
        },
    );
}

fn payment(
    ui: &mut UIBuilder,
    d: &TradeDraft,
    o: &NetTradeOffer,
    me: GameFaction,
    hand: &[(TradeCard, usize)],
) {
    let (mut cards, count) = if me == o.creator {
        (o.offering_guaranteed.clone(), o.offering_hidden_count)
    } else {
        (o.wanting_guaranteed.clone(), o.wanting_hidden_count)
    };
    let id = o.id;
    let selected = if d.payment == Some(id) {
        d.hidden.as_slice()
    } else {
        &[]
    };
    for &card in selected {
        add(&mut cards, card);
    }
    ui.add_text_child(
        format!("You will send {}", describe_offer_side(&cards, 0)),
        Some(TextStyle::size(18.0)),
    );
    if selected.len() < count {
        let options = remaining(hand, &cards);
        if !options.is_empty() {
            let card = options[d.choice % options.len()];
            edit(ui, format!("Hidden card: {card}   ·   Change"), |d| {
                d.choice += 1
            });
            edit(
                ui,
                format!("Add {card} ({}/{count})", selected.len() + 1),
                move |d| {
                    if d.payment != Some(id) {
                        d.hidden.clear();
                    }
                    d.payment = Some(id);
                    d.hidden.push(card);
                    d.choice = 0;
                },
            );
        }
    } else {
        button(
            ui,
            "Confirm payment",
            move |_: On<Activate>, mut out: MessageWriter<SubmitSettleTradeOffer>| {
                out.write(SubmitSettleTradeOffer(SettleTradeOffer {
                    offer: id,
                    cards: cards.clone(),
                }));
            },
        );
    }
    if !selected.is_empty() {
        edit(ui, "Reset hidden cards", |d| d.hidden.clear());
    }
}

fn compose(ui: &mut UIBuilder, net: &NetGame, d: &TradeDraft) {
    let partners = &net.trade.partners;
    let give = pairs(&net.hand);
    let extras = net
        .hand
        .iter()
        .filter(|(c, _)| c.is_tradeable())
        .map(|(_, n)| n)
        .sum::<usize>()
        .saturating_sub(2);
    edit(ui, "Back to offers", |d| d.compose = false);
    if partners.is_empty() || give.is_empty() || extras == 0 {
        ui.add_text_child(
            "Need a partner, two commodities and one more tradeable card.",
            None,
        );
        return;
    }
    let target = partners[d.target % partners.len()];
    let named = give[d.give % give.len()].clone();
    let mut want = Vec::new();
    let commodity = |i: usize| COMMODITY_CARDS[i % COMMODITY_CARDS.len()];
    edit(ui, format!("Partner: {target}"), |d| d.target += 1);
    edit(
        ui,
        format!("Give: {}", describe_offer_side(&named, 0)),
        |d| d.give += 1,
    );
    let offered = 1 + d.extra[0] % extras;
    edit(ui, format!("Give extra hidden cards: {offered}"), |d| {
        d.extra[0] += 1
    });
    let claim = d.claim % (COMMODITY_CARDS.len() + 1);
    let claimed = if claim == 0 {
        vec![]
    } else {
        vec![(commodity(claim - 1), offered)]
    };
    edit(
        ui,
        format!("Claim about extras: {}", describe_offer_side(&claimed, 0)),
        |d| d.claim += 1,
    );
    for i in 0..2 {
        let card = commodity(d.want[i]);
        add(&mut want, card);
        edit(ui, format!("Request card {}: {card}", i + 1), move |d| {
            d.want[i] += 1
        });
    }
    let wanted = 1 + d.extra[1] % 4;
    edit(ui, format!("Request extra hidden cards: {wanted}"), |d| {
        d.extra[1] += 1
    });
    let round = net.trade.round;
    button(
        ui,
        "Send proposal for next round",
        move |_: On<Activate>,
              mut out: MessageWriter<SubmitProposeTradeOffer>,
              mut d: ResMut<TradeDraft>| {
            out.write(SubmitProposeTradeOffer(ProposeTradeOffer {
                round,
                target,
                offering_guaranteed: named.clone(),
                offering_hidden_count: offered,
                offering_claimed: claimed.clone(),
                wanting_guaranteed: want.clone(),
                wanting_hidden_count: wanted,
            }));
            d.compose = false;
            d.page = 0;
        },
    );
}

pub(super) fn render(ui: &mut UIBuilder, net: &NetGame, d: &TradeDraft) {
    let Some((_, me)) = net.seated_as else { return };
    let t = &net.trade;
    if t.round == 0 {
        return;
    }
    let active = !t.settling && t.waiting.contains(&me);
    let names = t
        .waiting
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let status = if names.is_empty() {
        "Resolving…".to_string()
    } else if t.settling {
        format!("Payment due from {names}")
    } else if active {
        format!("Waiting for {names}")
    } else {
        format!("Watching · waiting for {names}")
    };
    ui.add_text_child(
        format!("Round {} · {status}", t.round),
        Some(TextStyle::size(17.0)),
    );
    if active && d.compose && !t.partners.is_empty() {
        compose(ui, net, d);
        return;
    }
    if active {
        if !t.partners.is_empty() {
            edit(ui, "New proposal", |d| d.compose = true);
        } else {
            ui.add_text_child(
                "No more proposals available this round.",
                Some(TextStyle::size(16.0)),
            );
        }
        let round = t.round;
        button(
            ui,
            "End round",
            move |_: On<Activate>, mut out: MessageWriter<SubmitEndTradeRound>| {
                out.write(SubmitEndTradeRound(round));
            },
        );
    }
    if let Some((o, hand)) = t
        .offers
        .iter()
        .find_map(|o| o.payment_hand.as_ref().map(|h| (o, h)))
    {
        summary(ui, o);
        payment(ui, d, o, me, hand);
        return;
    }
    if t.settling {
        ui.add_text_child("No payment due from you.", Some(TextStyle::size(16.0)));
        return;
    }
    if t.offers.is_empty() {
        ui.add_text_child(
            "No offers yet. Proposals appear next round.",
            Some(TextStyle::size(16.0)),
        );
        return;
    }
    let page = d.page % t.offers.len();
    let o = &t.offers[page];
    if t.offers.len() > 1 {
        edit(
            ui,
            format!("Next offer · {} of {}", page + 1, t.offers.len()),
            |d| d.page += 1,
        );
    }
    summary(ui, o);
    let confirm = o.awaiting_maker && me == o.creator;
    if o.requested {
        ui.add_text_child(
            "Answer recorded. Deals bind at round end.",
            Some(TextStyle::size(16.0)),
        );
    } else if active && (confirm || (o.target == Some(me) && o.accepted_by.is_none())) {
        let (cards, hidden) = if confirm {
            (&o.offering_guaranteed, o.offering_hidden_count)
        } else {
            (&o.wanting_guaranteed, o.wanting_hidden_count)
        };
        let enough = cards
            .iter()
            .all(|(c, n)| net.hand.iter().any(|(k, m)| k == c && m >= n))
            && net
                .hand
                .iter()
                .filter(|(c, _)| c.is_tradeable())
                .map(|(_, n)| n)
                .sum::<usize>()
                >= 2 + hidden;
        if enough {
            let id = o.id;
            button(
                ui,
                if confirm {
                    "Confirm deal"
                } else {
                    "Accept offer"
                },
                move |_: On<Activate>, mut out: MessageWriter<SubmitAcceptTradeOffer>| {
                    out.write(SubmitAcceptTradeOffer(id));
                },
            );
        } else {
            ui.add_text_child("You lack the cards for this deal.", None);
        }
    }
}

fn summary(ui: &mut UIBuilder, o: &NetTradeOffer) {
    let give = describe_claim(
        describe_offer_side(&o.offering_guaranteed, o.offering_hidden_count),
        &o.offering_claimed,
    );
    let want = describe_offer_side(&o.wanting_guaranteed, o.wanting_hidden_count);
    let target = o.target.map_or_else(|| "?".into(), |f| f.to_string());
    ui.add_text_child(
        format!("{} gives {give}\n{target} gives {want}", o.creator),
        Some(TextStyle::size(17.0)),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_owned_pairs_and_spare_tradeable_cards_are_selectable() {
        use TradeCard::*;
        let hand = [(Salt, 2), (Wine, 1), (Flood, 1), (Treachery, 1)];
        assert_eq!(
            pairs(&hand),
            vec![vec![(Salt, 2)], vec![(Salt, 1), (Wine, 1)]]
        );
        assert_eq!(remaining(&hand, &[(Salt, 2), (Wine, 1)]), vec![Treachery]);
    }
}
