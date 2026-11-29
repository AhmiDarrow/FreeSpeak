#!/usr/bin/env python3
"""Voice playback is intentionally not on the JSON socket.

Start or stop the bot's voice session from here; feed PCM through the
Rust SDK (`inject_pcm` / `send_voice_pcm`) on the bot process itself.
"""
from __future__ import annotations
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from freespeak_bot import Bot

def main() -> None:
    api = sys.argv[1] if len(sys.argv) > 1 else "127.0.0.1:7421"
    host, port = api.rsplit(":", 1)
    bot = Bot(host, int(port))
    bot.register([{"name": "music", "description": "Explain how voice playback works"}])
    for ev in bot.events():
        if ev.get("op") == "command" and ev.get("name") == "music":
            bot.send_text(
                "I can join voice from the bot process. Audio is not accepted on this local JSON port; "
                "use the Rust SDK to play or record PCM.",
                int(ev.get("room_id") or 1),
            )

if __name__ == "__main__":
    main()
