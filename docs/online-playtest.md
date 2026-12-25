# Four- and five-player online rehearsal

## Before inviting players

Run these commands from the repository root on Linux with ports 18080 and
18100–18103 free.

```sh
cargo test -p adv_civ --lib network_client
cargo build -p adv_civ_server --bins -p civ_lobby
python3 scripts/online_smoke.py
```

The smoke test starts a temporary lobby and creates separate 4/4 and 5/5 games.
Each human seat uses its own HTTP join and WebSocket client. The clients choose
moves automatically. The check fails if the lobby starts early, seat counts
diverge, or play stalls before round two. It then disconnects the final client,
rejoins with its saved token and checks that the faction matches. The test
prints a temporary log directory. It does not exercise browser UI or trade.
Keep logs private because clients see their own hands.

## Browser playtest

Use a matching web build, lobby and game server behind the same HTTPS origin.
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
Tap empty sea to cancel. Check that dragging, using two fingers or tapping
a panel button never submits a map move. Rotate and repeat near both edges.
Background Safari, return and verify that play can continue.

The online map now handles taps. Local play has separate mouse handlers.
Prioritize any failures that prevent joining or ending a turn. If typing fails,
use browser text fields for setup. If targets overlap, add a zoomable board
and a choice list for ambiguous taps. Test a collapsible panel and scrolling
with a full trade hand before relying on portrait mode. Reuse the tested
gesture handling for local starting areas, expansion and movement.
