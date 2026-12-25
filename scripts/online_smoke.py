"""Rehearse four and five human seats locally with independent protocol clients."""

import argparse
import json
import os
import re
from pathlib import Path
import subprocess
import tempfile
import time
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target")).resolve() / "debug"
URL = "http://127.0.0.1:18080"


def api(path, body=None):
    data = json.dumps(body).encode() if body is not None else None
    request = Request(URL + path, data, {"Content-Type": "application/json"})
    with urlopen(request, timeout=20) as response:
        return json.load(response)


def wait_for(read, ready, seconds=20):
    deadline = time.monotonic() + seconds
    while True:
        state = read()
        if ready(state):
            return state
        if time.monotonic() >= deadline:
            raise TimeoutError(f"Last observed state: {state}")
        time.sleep(0.15)


def stop(process):
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait()


def trade(clients, count, logs, reconnect):
    """Drive the same ordered messages as the browser through a complete deal."""
    paths = [logs / f"{count}-Tester{i+1}.log" for i in range(count)]

    def expect(i, pattern):
        def match():
            if clients[i].poll() is not None:
                raise RuntimeError(f"Client exited: {paths[i]}")
            return re.search(pattern, paths[i].read_text())
        try:
            return wait_for(match, bool, seconds=30)
        except TimeoutError as error:
            raise TimeoutError(f"{paths[i]} never reported {pattern}") from error

    def send(i, command):
        clients[i].stdin.write((command + "\n").encode())
        clients[i].stdin.flush()

    def end_round(number):
        for i in range(count):
            expect(i, f"Trade round {number} planning")
            send(i, "end")

    for i in range(count):
        expect(i, "Trade round 1 planning")
    send(0, "offer Salt:2 1 Wine:2 1 Crete")
    offer = expect(0, r"#(\d+) Egypt offers").group(1)
    if any(f"#{offer} Egypt offers" in p.read_text() for p in paths[1:]):
        raise RuntimeError("Other seats saw a proposal before the round ended")
    # A second unsolicited proposal in one round must not reach the table.
    send(0, "offer Salt:2 1 Iron:2 1 Africa")
    send(2, "offer Iron:2 1 Grain:2 1 Asia")
    other = expect(2, r"#(\d+) Africa offers").group(1)
    end_round(1)
    expect(1, f"#{offer} Egypt offers")
    expect(2, f"#{offer} Egypt offers")
    if "Egypt offers 2 Salt, 1 hidden for 2 Iron" in paths[2].read_text():
        raise RuntimeError("The reply limit allowed an extra proposal")
    send(1, f"accept {offer}")
    expect(1, r"\[requested\]")
    expect(3, f"#{other} Africa offers")
    send(3, f"accept {other}")
    expect(3, r"\[requested\]")
    end_round(2)
    for i in range(4):
        expect(i, r"\[payment due\]")
    if any("[payment due]" in p.read_text() for p in paths[4:]):
        raise RuntimeError("A bystander received payment choices")
    send(2, f"settle {other} Iron:2 Oil")
    send(3, f"settle {other} Grain:2 Cloth")
    send(0, f"settle {offer} Salt:2 Gold Ochre")  # Oversized payment must fail.
    send(0, f"settle {offer} Salt:2 Ochre")
    send(0, f"settle {offer} Salt:2 Gold")  # A committed payment cannot be replaced.
    paths[1] = reconnect(1)
    expect(1, r"\[payment due\]")
    send(1, f"settle {offer} Wine:2 Hides")
    expected_hands = [
        {"Gold ×1", "Wine ×2", "Hides ×1"},
        {"Ivory ×1", "Salt ×2", "Ochre ×1"},
        {"Grain ×2", "Cloth ×1"},
        {"Iron ×2", "Oil ×1"},
    ]
    for i, expected in enumerate(expected_hands):
        expect(i, "Trade round 3 planning")
        wait_for(lambda: re.findall(r"Your hand: (.*)", paths[i].read_text()),
                 lambda hands: hands and set(hands[-1].split(", ")) == expected)
    for path in paths[2:]:
        if any("Salt" in h or "Wine" in h for h in re.findall(r"Your hand: (.*)", path.read_text())):
            raise RuntimeError(f"Unrelated player received a private hand: {path}")
    end_round(3)
    offsets = [len(p.read_text()) for p in paths]
    end_round(4)
    # Two more game turns with no new proposals. Each quiet table closes
    # after its third planning round. Match fresh snapshots, not old lines.
    for _ in range(2):
        for number in (1, 2, 3):
            marker = f"Trade round {number} planning"
            wait_for(lambda: all(marker in p.read_text()[start:]
                                 for p, start in zip(paths, offsets)), bool)
            offsets = [len(p.read_text()) for p in paths]
            for i in range(count):
                send(i, "end")
    print(f"{count} seats completed simultaneous trades and rejoined during settlement",
          flush=True)


def play_normal_turns(clients, count, logs, status, advanced):
    """Use normal starting hands and let the CLI split stacks and build cities."""
    paths = [logs / f"{count}-Tester{i+1}.log" for i in range(count)]
    offsets = [0] * count
    planning = [0] * count
    moved = set()

    def poll():
        for i, client in enumerate(clients):
            if client.poll() is not None:
                raise RuntimeError(f"Client exited: {paths[i]}")
            with paths[i].open("rb") as stream:
                stream.seek(offsets[i])
                for raw in stream:
                    if not raw.endswith(b"\n"):
                        break
                    offsets[i] += len(raw)
                    line = raw.decode()
                    if "rejected:" in line:
                        raise RuntimeError(f"Seat {i+1}: {line}")
                    if line.startswith("Expansion move "):
                        moved.add(i)
                    match = re.match(r"Trade round (\d+) planning", line)
                    if match and int(match[1]) != planning[i]:
                        planning[i] = int(match[1])
                        if planning[i]:
                            client.stdin.write(b"end\n")
                            client.stdin.flush()
        return status()

    wait_for(poll, advanced, seconds=90)
    if len(moved) != count:
        raise RuntimeError(f"Only {len(moved)} of {count} seats attempted movement")


def check_server_log(path, count, normal):
    """The game records each player's token accounting at round start."""
    text = path.read_text()
    if " ERROR " in text or "panicked at" in text:
        raise RuntimeError(f"Game server reported errors in {path}")
    balances = re.findall(r"tokens=(\d+) accounted=(\d+)", text)
    if len(balances) < count * (8 if normal else 3):
        raise RuntimeError(f"Missing round-start token counts in {path}")
    if any(total != accounted for total, accounted in balances):
        raise RuntimeError(f"Unaccounted tokens in {path}")
    builds = text.count("submits: CityConstruction(")
    print(f"{len(balances)} balanced player snapshots, {builds} city build commands",
          flush=True)


def rehearse(count, logs, normal):
    game = api("/api/games", {"total_players": count, "human_seats": count})
    base = game["api_base"]
    clients = []

    def status():
        return api(base + "/api/status")

    def connect(name, token=None):
        join = api(base + "/api/join", {"name": name, "token": token})
        suffix = "-rejoin" if token else ""
        with (logs / f"{count}-{name}{suffix}.log").open("w") as log:
            clients.append(subprocess.Popen(
                [BIN / "spike_client", name, "--auto", *(["--expand"] if normal else []), "--token",
                 join["connect_token"], "--ws", join["ws_url"]],
                stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT,
            ))
        return join["reconnect_token"]

    tokens = []
    try:
        for i in range(count):
            name = f"Tester{i + 1}"
            tokens.append(connect(name))
            state = wait_for(status, lambda s: s["connected"] == i + 1)
            if i + 1 < count and state["started"]:
                raise RuntimeError(f"Started without all players: {state}")

        def advanced(s):
            if any(s[key] != count for key in
                   ("total_players", "human_seats", "joined", "connected")):
                raise RuntimeError(f"Unexpected seat counts: {s}")
            return s["started"] and s["round"] >= (9 if normal else 4)

        def reconnect(i):
            stop(clients[i])
            wait_for(status, lambda s: s["connected"] == count - 1)
            connect(f"Tester{i+1}", tokens[i])
            clients[i] = clients.pop()
            wait_for(status, lambda s: s["connected"] == count)
            return logs / f"{count}-Tester{i+1}-rejoin.log"

        if normal:
            play_normal_turns(clients, count, logs, status, advanced)
        else:
            trade(clients, count, logs, reconnect)
            wait_for(status, advanced, seconds=60)
        restored_path = reconnect(count - 1)
        state = status()
        if not advanced(state):
            raise RuntimeError(f"Lost game after rejoining: {state}")

        def seat(path):
            return next((line for line in path.read_text().splitlines()
                         if "Seated as" in line), None)

        original = seat(logs / f"{count}-{name}.log")
        restored = wait_for(lambda: seat(restored_path), bool)
        if original != restored:
            raise RuntimeError(f"Seat changed from {original} to {restored}")
        check_server_log(logs / game["code"] / "server.log", count, normal)
        print(f"{count} seats and reconnect passed: {state}", flush=True)
    finally:
        for client in clients:
            stop(client)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--normal", action="store_true",
                        help="Play eight turns with normal hands and active movement")
    normal = parser.parse_args().normal
    logs = Path(tempfile.mkdtemp(prefix="civ-online-"))
    print(f"Session logs: {logs}", flush=True)
    env = dict(os.environ, LOBBY_PORT="18080", GAME_PORT_BASE="18100",
               GAMES_DIR=str(logs), GAME_BIN=str(BIN / "adv_civ_server"),
               PUBLIC_WS_BASE="ws://127.0.0.1:18080", PUBLIC_ADDR="127.0.0.1:18080",
               BEVY_ASSET_ROOT=str(ROOT), RUST_LOG="info", CIV_TRADE_FIXTURE="0" if normal else "1")
    with (logs / "lobby.log").open("w") as log:
        lobby = subprocess.Popen([BIN / "civ_lobby"], env=env, stdout=log, stderr=log)
    try:
        def healthy():
            if lobby.poll() is not None:
                raise RuntimeError("Lobby exited. Check lobby.log and port 18080.")
            try:
                return api("/api/health")
            except OSError:
                return None

        wait_for(healthy, bool)
        for count in (4, 5):
            rehearse(count, logs, normal)
    finally:
        stop(lobby)


if __name__ == "__main__":
    main()
