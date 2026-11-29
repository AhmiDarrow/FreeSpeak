#!/usr/bin/env python3
"""Log messages that look like spam. This client cannot kick anyone unless
the host granted the moderate scope to the bot process itself."""
from __future__ import annotations
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from freespeak_bot import Bot

FLAGS = ("free nitro", "airdrop", "claim prize")

def main() -> None:
    api = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:7421"
    host, port = api.rsplit(":", 1)
    bot = Bot(host, int(port))
    for ev in bot.events():
        if ev.get("op") != "message":
            continue
        text = (ev.get("text") or "").lower()
        if any(f in text for f in FLAGS):
            sender = ev.get("sender") or "someone"
            bot.send_text(f"Flagged a message from {sender} for the host to review.", int(ev.get("room_id") or 1))

if __name__ == "__main__":
    main()
