#!/usr/bin/env python3
"""Welcome / echo / dice bot over the local FreeSpeak API."""
from __future__ import annotations
import random, sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from freespeak_bot import Bot

def roll(spec: str) -> str:
    s = (spec or "1d6").strip().lower() or "1d6"
    if "d" not in s:
        s = "1d" + s
    a, b = s.split("d", 1)
    n = max(1, min(20, int(a or 1)))
    sides = max(2, min(1000, int(b or 6)))
    vals = [random.randint(1, sides) for _ in range(n)]
    if n == 1:
        return f"Rolled d{sides}: {vals[0]}"
    return f"Rolled {n}d{sides}: {', '.join(map(str, vals))} (total {sum(vals)})"

def main() -> None:
    api = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:7421"
    host, port = api.rsplit(":", 1)
    bot = Bot(host, int(port))
    bot.register([
        {"name": "help", "description": "List commands"},
        {"name": "echo", "description": "Repeat text"},
        {"name": "roll", "description": "Roll dice, e.g. 2d6"},
    ])
    bot.send_text("Hi, I am a bot. Try !help, !echo hi, or !roll 2d6.")
    for ev in bot.events():
        if ev.get("op") != "command":
            continue
        name, args, room = ev.get("name"), ev.get("args") or "", int(ev.get("room_id") or 1)
        if name == "help":
            bot.send_text("Commands: !help, !echo <text>, !roll [NdM].", room)
        elif name == "echo":
            bot.send_text(args or "(nothing to echo)", room)
        elif name in ("roll", "dice"):
            bot.send_text(roll(args), room)

if __name__ == "__main__":
    main()
