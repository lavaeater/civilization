# Four- and five-player online rehearsal

## Before inviting players

Run these commands from the repository root on Linux with ports 18080 and
18100–18103 free.

```sh
cargo test -p adv_civ --lib network_client
cargo test -p adv_civ_server --bin adv_civ_server
cargo check -p adv_civ --target wasm32-unknown-unknown
cargo build -p adv_civ_server --bins -p civ_lobby
python3 scripts/online_smoke.py
python3 scripts/online_smoke.py --normal
```

The script starts a temporary lobby and creates 4/4 and 5/5 games. Each
human seat has an independent HTTP join and WebSocket client. The script
sets `CIV_TRADE_FIXTURE=1` for the debug server to give players predictable
hands on the first turn. Release builds exclude this fixture.

The clients make two simultaneous deals, attempt an oversized payment,
rejoin during settlement and verify the resulting hands. They finish two
quiet trade phases, reach game round four and reconnect the final seat.
The separate `--normal` run disables the fixture. Clients split stacks, try
to build cities and end trade rounds without making offers. They must reach
game round nine and reconnect with the same faction. Map and card draws
vary. Both runs check the server log for errors and unaccounted tokens
and report how many city builds the players submitted.
Keep the printed log directory private because it contains player hands.

## Trading with the debug fixture

1. In **New proposal**, tap each field to cycle its value. Have Egypt offer
   two Salt and one hidden card to Crete for two Wine and one hidden card.
   Have Africa offer two Iron and one hidden card to Asia for two Grain and
   one hidden card. If present, Assyria can watch and end each round.
2. Everyone taps **End round**. Crete and Asia find their offers with
   **Next offer** and tap **Accept offer**. Everyone ends the round again.
3. Choose the hidden card and tap **Add**. Egypt sends Ochre, Crete sends
   Hides, Africa sends Oil and Asia sends Cloth. Check the preview and tap
   **Confirm payment**. Reload one browser before it pays and verify that
   the same payment is still due.
4. Verify Egypt kept Gold and Crete kept Ivory. Each player should see only
   their own hand. Check that the next planning round opens after all four
   payments and that two quiet rounds end trade.

## Browser playtest

Use a matching web build, lobby and game server behind the same HTTPS origin.
Leave `CIV_TRADE_FIXTURE` unset for the normal playtest.
Keep them running throughout the test. A lobby restart loses active sessions.
Use a separate device or browser profile per player because tabs share the
reconnect token for a game.

1. Choose **Play Online** and set both counts to four. Repeat with five.
   Give everyone a distinct name. An invite like `/?game=CODE&name=Lin`
   prefills both fields if the iPad keyboard fails to appear.
2. Hold the final player outside. Check the lobby roster, then join and verify
   unique factions, no AI seats and the same phase on every screen.
3. Choose starting areas, expand, move and finish turns. Exercise a list with
   multiple pages. Have one player wait while the others act.
4. Reload one browser mid-turn using the same profile, name and game link.
   Check the faction, hand, legal moves and board, then play the next move.
5. Continue until trade. Make an offer, accept it, settle and end the round.
   Compare public outcomes and check that private cards stayed private.
   Finish another round before calling the session successful.

Record build revision, player count, round, phase, faction, device and last
action for any stall. Check `/g/CODE/api/status` for connected seats and
compare with the server log. Avoid sharing tokens or private hands.

## iPad Safari checks and next steps

Start in landscape. Test setup buttons, keyboard entry and joining via link.
Tap a highlighted area once. For movement, tap a source then a destination.
Tap empty sea to cancel a source selection. When several tokens can move,
adjust the count in the panel. Test **Cancel** first, then move one token
and check that the rest stay behind. Check that dragging, using two fingers or tapping
a panel button never submits a map move. Rotate and repeat near both edges.
Background Safari and return. If the connection dropped, tap **Reconnect**
and verify that the same seat and actions return.

The online map now handles taps. Local play has separate mouse handlers.
Prioritize any failures that prevent joining or ending a turn. If typing fails,
use browser text fields for setup. If targets overlap, add a zoomable board
and a choice list for ambiguous taps. Test a collapsible panel and scrolling
with a full trade hand before relying on portrait mode. Reuse the tested
gesture handling for local starting areas, expansion and movement.
