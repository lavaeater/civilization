# Dialog-based trade

Status: steps 1 (rules, data, AI adapter), 2 and 2b (human screen, inbox)
built on branch `trade-dialog`; step 5 (trade in rounds, below) replaces the
clock that drove steps 1–2b. Replaces the "open offer anyone can accept"
model in `concepts/trade` with a table conversation that works like trading
around a real board.

## The idea

At a real table people mostly shout what they want, answer with what they
have, haggle, and undercut each other. Every statement is a bid; nobody can
simply take someone's open offer. A deal is always the end of an
offer / counter-offer exchange, and while two players haggle, a third can jump
in and sweeten the deal.

## Two kinds of statement

**Talk** is free and never binding, and it may be a lie ("I have Wine" proves
nothing):

| Kind | Example |
|---|---|
| Want | "I want Iron!" (starts a thread) |
| Reply | "I have Iron; I want Grain, Wine or Salt — got any?" |
| Decline | "No, I want Grain and Salt myself." (reason optional) |

**A proposal** is a complete deal that one player can accept. It must satisfy
rule 28.3: at least 3 cards each side, and the 2 named cards on each side are
truthful and checked against the proposer's hand. Hidden cards and claims
("...and two more Salt") stay bluffable, exactly as today. A proposal may also
carry a non-binding *request* for the other side's hidden card ("you can give
me Hides as the third").

**Every proposal is addressed to exactly one player, and only that player can
accept it.** Anyone may still post their own proposal to the same player; that
is how a third player undercuts or sweetens.

## Example session

| Who | Message | Kind |
|---|---|---|
| A | I want Iron | Want (new thread) |
| B → A | I have Iron; I want Grain, Wine or Salt | Reply |
| A → B | No, I want Grain and Salt myself | Decline |
| C → B | I have Wine and Salt, got Oil? | Reply |
| B → C | My 2 Oil + 1 hidden for your Wine + Salt + 1 hidden | Proposal to C |
| D → B | My Wine + Salt + 1 hidden ("it's Salt") for your 2 Oil + 1 hidden ("Hides would be nice") | Counter-proposal to B |
| B | Accepts D's proposal | → settlement |

Once B accepts, any other live proposal from or to B that B's (or the other
party's) hand can no longer cover is withdrawn automatically.

## Decisions (recommended defaults, to confirm)

1. Talk is never binding. Only proposals bind, and only on the named cards.
2. A proposal is addressed to one player, never to "anyone in the thread".
3. A player may have several proposals out at once. Accepting one withdraws
   the others it makes impossible to fulfil.
4. Declines take an optional reason; quick buttons cover the common ones.

## Screen

- **Table feed**: messages grouped by thread, newest activity first, each line
  showing who said it to whom.
- **Composer**: "I want…", "I have…", or a full proposal. Clicking a message
  starts a reply pre-filled from it: clicking "I have Wine and Salt, got Oil?"
  opens a proposal to that player with those cards filled in.
- **Accept / Decline** only on proposals addressed to you, each showing the
  hand-value line (value before → after, net) already used in the offer dialog.
- The trade clock pauses while a lone human composes or settles (already done).

## AI

The valuation and offer planning in `trade_functions.rs` / `stupid_ai/scoring/
trade.rs` carry over. New is taking part in the conversation:

1. Announce wants from its hand.
2. Answer wants it can fill with "I have X, I want Y".
3. Turn a promising reply into a proposal.
4. Judge proposals addressed to it with today's acceptor scoring; accept or
   decline.
5. Undercut or sweeten in others' threads. Personalities show here: Merchants
   jump in, Turtles mostly answer.

Wants reveal hands, so an AI can later remember "C wants Oil".

Pacing: each AI speaks at most every 1–2 s and talk per thread is capped, so
nine AIs still produce a readable feed.

## Build steps

1. **Rules and data**: messages, threads, addressed proposals, accept-only-by-
   addressee, withdrawal of proposals that can no longer be fulfilled; unit
   tests. `OpenTradeOffer` becomes a proposal and the accept-anything button
   goes. AIs get a simple adapter: post wants, propose to whoever replies,
   accept or decline what is addressed to them.
   *Done:* `trade_talk.rs` (`TradeTalk`, `TalkKind`, `TableKnowledge`,
   `ai_trade_talk`, `withdraw_unfulfillable_proposals`, `clear_withdrawn_offers`,
   `prune_old_talk`, `[TALK]` log lines); `OpenTradeOffer::can_accept` only for
   the addressee, `thread` field; AI proposals pick (deal, partner) by talk fit;
   AIs decline unwanted proposals after 1.5 s; the offer dialog has a "Proposal
   to" chooser; Accept/Decline only on proposals to you; the feed shows talk
   (others' declines hidden); `/trade/offer` requires `target`.
2. **Human screen**: feed and composer with pre-filled replies.
   *Done:* `trade_table_ui.rs`. The feed groups talk and proposals by thread,
   with threads holding a proposal to you first, then the liveliest (10
   threads, opening line plus the latest 5 each). Others' talk lines have
   Reply (opens the composer to that player, filled from what they asked
   for and have) and Propose (opens the offer dialog addressed to them,
   filled from the line). Proposals to you show the hand-value line and
   Accept / Decline / Counter (the deal turned around); your own have
   Withdraw; others' have "Outbid to X" (the same terms from you to the
   same player). "💬 Say…" opens the composer: chips for "I want" and
   "I have"; a bare want said to the table is a Want, anything else a Reply.
   The composer pauses the clock like the other dialogs. Drafts are pure
   functions in `trade_talk.rs` (`ProposalDraft`, `TalkDraft`).
2b. **Inbox** (play-test: the threaded feed still jumped around too much to
   follow). `trade_inbox.rs` replaces the feed with one card at a time:
   - Only what concerns you is queued: proposals to you first, then what is
     said to you and news about your deals (a proposal taken), then wants
     for cards you hold. Everything else goes to the table log.
   - Nothing replaces the card until you act on it. New arrivals only move
     the "N more waiting" counter; a proposal goes first in line.
   - A card that goes stale while shown (withdrawn, speaker left) greys out
     and waits for Next; stale cards still in the queue are dropped unseen.
   - Talk cards: Dismiss (silent; mutes that conversation), No thanks (says
     no out loud), Mute <player>, Reply, Propose. Proposal cards: Accept,
     No thanks, Counter. Keys D, N, M, R, P, A, C and Enter.
   - "Your deals" shows your current want and every proposal you have out,
     with Withdraw. The table log is collapsed behind a one-line ticker of
     the latest statement and only grows at the bottom.
   - Each AI has at most one proposal waiting on a human at a time.
3. **AI conversation**: replying, countering, undercutting, declining; compare
   self-play pass-on rate and trade value with today.
4. **Later**: multiplayer — messages are moves, so they fit the move-based
   protocol in `docs/multiplayer.md`.

## Step 5: trade in rounds

Play-test: even with the inbox, the clock made trading a matter of reaction
time. Trade now goes in rounds, tit for tat.

### A round

Everyone acts at the same time; what anyone does in a round is seen by the
others when the next round opens. In a round a player may:

1. **Keep or change their statement to the table**: "I have…", "I want…", or
   "I have…, I want…". It stays on the table until they say another.
2. **Answer everything aimed at them** (free): Accept, Counter or Dismiss each
   proposal made to them; reply to or propose on each thing said to them.
3. **Reply to ONE thing on the table**: one statement, one conversation or
   one proposal between others (outbid). A talk line or a proposal to anyone
   who did not send them something this round costs that reply.

A round resolves when every player still trading has ended it. AIs plan at
once when a round opens; the human takes as long as they like. With no
human at the table the rounds run back to back.

### Proposals and accepts

- A proposal stands for one round: its addressee answers it in the round
  after it was made, or it lapses. Not answering is dismissing.
- A player may accept several proposals at once if their hand covers them
  together (the named cards and the card count of all of them added up).
  The dialog only lets them tick what they can pay.
- At the end of a round all accepts are weighed together. A deal whose two
  sides can pay goes through. When the maker of proposals can't pay for all
  that were accepted, those deals go back to the maker, who chooses next
  round which to confirm (or counters); unconfirmed ones lapse. Deals a
  player accepted themselves come before deals others accepted of theirs.
- Bound deals settle between rounds (hidden cards are chosen then), and all
  cards change hands together before the next round opens.

### Ending

Trade ends when every player has said Done, after two rounds in a row with
no new proposal and no deal, or after `MAX_TRADE_ROUNDS` rounds.

### What went

The countdown, the human reading pace, the hold on proposals to a human,
the AI talk and proposal budgets, and the "stay at the table" timers.
Players controlled from outside the window (agent API, network seats) end
a round with an explicit call; their rounds time out after a while so a
lost connection can't stall the table.
