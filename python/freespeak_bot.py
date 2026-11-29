#!/usr/bin/env python3
"""FreeSpeak local bot API client (stdlib only).

Talks newline-delimited JSON to a bot process already running with
`freespeak bot --listen 127.0.0.1:7421`. Remote hosts are refused by
the bot process; this client is meant for localhost.

The bot writes a new token to `bot-api-token` in its data directory each
time it starts listening, and takes commands only from a client that
presents it. Give this client the token, or the file, or set
FREESPEAK_BOT_TOKEN or FREESPEAK_BOT_TOKEN_FILE.

Example:

    from freespeak_bot import Bot

    bot = Bot("127.0.0.1", 7421, token_file="/path/to/bot-data/bot-api-token")
    bot.register([{"name": "echo", "description": "Repeat text"}])
    for ev in bot.events():
        if ev.get("op") == "command" and ev.get("name") == "echo":
            bot.send_text(ev.get("args") or "", ev.get("room_id") or 1)
"""

from __future__ import annotations

import argparse
import json
import os
import socket
from typing import Iterator, Optional


class Bot:
    def __init__(
        self,
        host: str = "127.0.0.1",
        port: int = 7421,
        timeout: float = 5.0,
        token: Optional[str] = None,
        token_file: Optional[str] = None,
    ):
        token = token or os.environ.get("FREESPEAK_BOT_TOKEN")
        token_file = token_file or os.environ.get("FREESPEAK_BOT_TOKEN_FILE")
        if not token and token_file:
            with open(token_file, "r", encoding="utf-8") as f:
                token = f.read().strip()
        if not token:
            raise ValueError(
                "the bot API needs its token: pass token= or token_file=, "
                "or set FREESPEAK_BOT_TOKEN or FREESPEAK_BOT_TOKEN_FILE"
            )
        self.addr = (host, port)
        self.sock = socket.create_connection(self.addr, timeout=timeout)
        self._buf = b""
        self._eof = False
        # The token goes first. The bot answers with a hello that says whether it was right.
        self.send_json({"op": "auth", "token": token})
        while b"\n" not in self._buf:
            chunk = self.sock.recv(4096)
            if not chunk:
                raise ConnectionError("the bot closed the connection before greeting")
            self._buf += chunk
        line, self._buf = self._buf.split(b"\n", 1)
        hello = json.loads(line.decode("utf-8"))
        if not hello.get("ok"):
            self.sock.close()
            raise PermissionError("the bot refused the token: " + str(hello.get("error", "")))
        self.sock.settimeout(0.3)

    def send_json(self, obj: dict) -> None:
        line = json.dumps(obj, separators=(",", ":")) + "\n"
        self.sock.sendall(line.encode("utf-8"))

    def send_text(self, text: str, room_id: int = 1) -> None:
        self.send_json({"op": "send", "room_id": int(room_id), "text": text})

    def send_card(
        self,
        title: str,
        description: str = "",
        text: str = "",
        room_id: int = 1,
        color: Optional[int] = None,
    ) -> None:
        obj = {
            "op": "send_card",
            "room_id": int(room_id),
            "title": title,
            "description": description,
            "text": text,
        }
        if color is not None:
            obj["color"] = int(color)
        self.send_json(obj)

    def register(self, commands: list[dict]) -> None:
        self.send_json({"op": "register", "commands": commands})

    def join_room(self, room_id: int) -> None:
        self.send_json({"op": "join_room", "room_id": int(room_id)})

    def recv(self) -> Optional[dict]:
        if self._eof:
            return None
        if b"\n" not in self._buf:
            try:
                chunk = self.sock.recv(4096)
            except socket.timeout:
                return None
            if not chunk:
                self._eof = True
                return None
            self._buf += chunk
            if b"\n" not in self._buf:
                return None
        line, self._buf = self._buf.split(b"\n", 1)
        line = line.strip()
        if not line:
            return None
        return json.loads(line.decode("utf-8"))

    def events(self) -> Iterator[dict]:
        while not self._eof:
            ev = self.recv()
            if ev is not None:
                yield ev

    def close(self) -> None:
        try:
            self.sock.close()
        except OSError:
            pass


# Back-compat alias used by older snippets.
BotClient = Bot


def echo_loop(api: str) -> None:
    host, port_s = api.rsplit(":", 1)
    bot = Bot(host, int(port_s))
    print(f"connected to {api}")
    try:
        for ev in bot.events():
            print("event", ev)
            if ev.get("op") == "command" and ev.get("name") == "echo":
                bot.send_text(ev.get("args") or "", int(ev.get("room_id") or 1))
    except KeyboardInterrupt:
        pass
    finally:
        bot.close()


def main() -> None:
    p = argparse.ArgumentParser(description="FreeSpeak local bot API client")
    p.add_argument("--api", default="127.0.0.1:7421")
    p.add_argument("--token-file", help="the bot's bot-api-token file")
    args = p.parse_args()
    if args.token_file:
        os.environ["FREESPEAK_BOT_TOKEN_FILE"] = args.token_file
    echo_loop(args.api)


if __name__ == "__main__":
    main()
