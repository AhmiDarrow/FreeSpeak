import socket
import unittest
from unittest.mock import Mock, patch

from freespeak_bot import Bot


class BotReceiveTest(unittest.TestCase):
    def test_drains_buffered_events_and_stops_at_disconnect(self):
        sock = Mock()
        sock.recv.side_effect = [
            b'{"op":"hello","ok":true}\n{"op":"first"}\n{"op":"second"}\n{"op":',
            socket.timeout(),
            b'"third"}\n',
            b"",
        ]
        with patch("socket.create_connection", return_value=sock):
            bot = Bot(token="test")

        self.assertEqual(bot.recv(), {"op": "first"})
        self.assertEqual(bot.recv(), {"op": "second"})
        self.assertEqual(sock.recv.call_count, 1)
        self.assertIsNone(bot.recv())
        self.assertEqual(list(bot.events()), [{"op": "third"}])
        self.assertIsNone(bot.recv())
        self.assertEqual(sock.recv.call_count, 4)
