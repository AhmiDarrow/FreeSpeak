#!/usr/bin/env node
/**
 * FreeSpeak local bot API client for Node (no dependencies).
 *
 *   const { Bot } = require("./freespeak_bot");
 *   const bot = new Bot("127.0.0.1", 7421, { tokenFile: "/path/to/bot-data/bot-api-token" });
 *   bot.on("command", (ev) => {
 *     if (ev.name === "echo") bot.sendText(ev.args || "", ev.room_id || 1);
 *   });
 *
 * The bot writes a new token to `bot-api-token` in its data directory each
 * time it starts listening, and takes commands only from a client that
 * presents it. Pass { token } or { tokenFile }, or set FREESPEAK_BOT_TOKEN
 * or FREESPEAK_BOT_TOKEN_FILE.
 */
"use strict";

const fs = require("fs");
const net = require("net");
const { EventEmitter } = require("events");

class Bot extends EventEmitter {
  constructor(host = "127.0.0.1", port = 7421, { token, tokenFile } = {}) {
    super();
    token = token || process.env.FREESPEAK_BOT_TOKEN;
    tokenFile = tokenFile || process.env.FREESPEAK_BOT_TOKEN_FILE;
    if (!token && tokenFile) token = fs.readFileSync(tokenFile, "utf8").trim();
    if (!token) {
      throw new Error(
        "the bot API needs its token: pass { token } or { tokenFile }, or set FREESPEAK_BOT_TOKEN or FREESPEAK_BOT_TOKEN_FILE"
      );
    }
    this.buf = "";
    this.sock = net.connect({ host, port });
    this.sock.setEncoding("utf8");
    // The token goes first. The bot's hello says whether it was right.
    this.sock.write(JSON.stringify({ op: "auth", token }) + "\n");
    this.once("hello", (ev) => {
      if (!ev.ok) this.emit("error", new Error("the bot refused the token: " + (ev.error || "")));
    });
    this.sock.on("data", (chunk) => {
      this.buf += chunk;
      let nl;
      while ((nl = this.buf.indexOf("\n")) >= 0) {
        const line = this.buf.slice(0, nl).trim();
        this.buf = this.buf.slice(nl + 1);
        if (!line) continue;
        let ev;
        try {
          ev = JSON.parse(line);
        } catch {
          continue;
        }
        this.emit("event", ev);
        if (ev.op) this.emit(ev.op, ev);
      }
    });
    this.sock.on("error", (err) => this.emit("error", err));
  }

  sendJson(obj) {
    this.sock.write(JSON.stringify(obj) + "\n");
  }
  sendText(text, roomId = 1) {
    this.sendJson({ op: "send", room_id: roomId, text });
  }
  sendCard({ title, description = "", text = "", roomId = 1, color } = {}) {
    const obj = { op: "send_card", room_id: roomId, title, description, text };
    if (color != null) obj.color = color;
    this.sendJson(obj);
  }
  register(commands) {
    this.sendJson({ op: "register", commands });
  }
  joinRoom(roomId) {
    this.sendJson({ op: "join_room", room_id: roomId });
  }
  close() {
    this.sock.end();
  }
}

if (require.main === module) {
  const api = process.argv[2] || "127.0.0.1:7421";
  const [host, port] = api.split(":");
  const bot = new Bot(host, Number(port), { tokenFile: process.argv[3] });
  bot.on("command", (ev) => {
    if (ev.name === "echo") bot.sendText(ev.args || "", ev.room_id || 1);
  });
  bot.on("event", (ev) => console.log("event", ev));
}

module.exports = { Bot };
