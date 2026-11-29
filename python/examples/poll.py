#!/usr/bin/env python3
"""Start a yes/no poll as a card. Button clicks arrive as callbacks."""
from __future__ import annotations
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from freespeak_bot import Bot

def main() -> None:
    api = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:7421"
    host, port = api.rsplit(":", 1)
    bot = Bot(host, int(port))
    bot.register([{"name": "poll", "description": "Start a yes/no poll"}])
    votes = {"yes": 0, "no": 0}
    for ev in bot.events():
        room = int(ev.get("room_id") or 1)
        if ev.get("op") == "command" and ev.get("name") == "poll":
            q = ev.get("args") or "Yes or no?"
            bot.send_card(title="Poll", description=q, text="Use the buttons in the app, or reply yes/no.", room_id=room)
        elif ev.get("op") == "callback":
            action = ev.get("action_id") or ""
            if action in votes:
                votes[action] += 1
                bot.send_text(f"Votes — yes {votes['yes']}, no {votes['no']}", room)

if __name__ == "__main__":
    main()
