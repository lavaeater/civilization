"""Rehearse four and five human seats locally with independent protocol clients."""

import json
import os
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


def rehearse(count, logs):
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
                [BIN / "spike_client", name, "--auto", "--token",
                 join["connect_token"], "--ws", join["ws_url"]],
                stdin=subprocess.DEVNULL, stdout=log, stderr=subprocess.STDOUT,
            ))
        return join["reconnect_token"]

    try:
        for i in range(count):
            name = f"Tester{i + 1}"
            token = connect(name)
            state = wait_for(status, lambda s: s["connected"] == i + 1)
            if i + 1 < count and state["started"]:
                raise RuntimeError(f"Started without all players: {state}")

        def advanced(s):
            if any(s[key] != count for key in
                   ("total_players", "human_seats", "joined", "connected")):
                raise RuntimeError(f"Unexpected seat counts: {s}")
            return s["started"] and s["round"] >= 2

        state = wait_for(status, advanced, seconds=60)
        stop(clients.pop())
        wait_for(status, lambda s: s["connected"] == count - 1)
        connect(name, token)
        state = wait_for(status, lambda s: s["connected"] == count)
        if not advanced(state):
            raise RuntimeError(f"Lost game after rejoining: {state}")

        def seat(path):
            return next((line for line in path.read_text().splitlines()
                         if "Seated as" in line), None)

        original = seat(logs / f"{count}-{name}.log")
        restored = wait_for(lambda: seat(logs / f"{count}-{name}-rejoin.log"), bool)
        if original != restored:
            raise RuntimeError(f"Seat changed from {original} to {restored}")
        print(f"{count} seats and reconnect passed: {state}", flush=True)
    finally:
        for client in clients:
            stop(client)


def main():
    logs = Path(tempfile.mkdtemp(prefix="civ-online-"))
    print(f"Session logs: {logs}", flush=True)
    env = dict(os.environ, LOBBY_PORT="18080", GAME_PORT_BASE="18100",
               GAMES_DIR=str(logs), GAME_BIN=str(BIN / "adv_civ_server"),
               PUBLIC_WS_BASE="ws://127.0.0.1:18080", PUBLIC_ADDR="127.0.0.1:18080",
               BEVY_ASSET_ROOT=str(ROOT))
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
            rehearse(count, logs)
    finally:
        stop(lobby)


if __name__ == "__main__":
    main()
