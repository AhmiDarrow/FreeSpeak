#!/usr/bin/env node
const path = require("path");
const { Bot } = require(path.join(__dirname, "..", "freespeak_bot.js"));
const api = process.argv[2] || "127.0.0.1:7421";
const [host, port] = api.split(":");
const bot = new Bot(host, Number(port));
bot.register([
  { name: "help", description: "List commands" },
  { name: "echo", description: "Repeat text" },
  { name: "roll", description: "Roll a d6" },
]);
bot.on("command", (ev) => {
  const room = ev.room_id || 1;
  if (ev.name === "help") bot.sendText("Commands: !help, !echo, !roll.", room);
  else if (ev.name === "echo") bot.sendText(ev.args || "(nothing to echo)", room);
  else if (ev.name === "roll") bot.sendText("Rolled d6: " + (1 + Math.floor(Math.random() * 6)), room);
});
