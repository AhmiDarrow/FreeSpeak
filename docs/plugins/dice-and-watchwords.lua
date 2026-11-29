-- Dice and watchwords: an example FreeSpeak app plugin (docs/design/plugins.md).
--
-- /roll 2d6 rolls dice and says the result in the node you typed it in. The panel has
-- buttons for the usual rolls. When someone says one of the words you watch for, you get
-- a notification. It also carries a host part: a host bot that answers !roll for everyone
-- in a space, for people who have not installed the plugin.

local function roll(spec)
  local n, sides = string.match(spec or "", "^(%d*)d(%d+)$")
  n, sides = tonumber(n ~= "" and n or "1"), tonumber(sides)
  if not n or not sides or n < 1 or n > 20 or sides < 2 or sides > 1000 then
    return nil
  end
  local parts, total = {}, 0
  for i = 1, n do
    local r = math.random(sides)
    parts[i] = tostring(r)
    total = total + r
  end
  if n == 1 then
    return "I rolled d" .. sides .. ": " .. total
  end
  return "I rolled " .. n .. "d" .. sides .. ": " .. table.concat(parts, " + ") .. " = " .. total
end

local function watched()
  local words = {}
  for w in string.gmatch(string.lower(app.setting("words") or ""), "%S+") do
    words[#words + 1] = w
  end
  return words
end

local function said(text, word)
  -- A whole word, not part of one.
  return string.find(" " .. string.lower(text) .. " ", "[^%w]" .. word .. "[^%w]") ~= nil
end

return {
  id = "dice-and-watchwords",
  name = "Dice and watchwords",
  version = "1.0.0",
  about = "Roll dice with /roll, and get a notification when someone says a word you watch for.",
  permissions = { "messages", "notify", "send" },
  commands = {
    { name = "roll", about = "Roll dice, like /roll 2d6" },
    { name = "watching", about = "Show the words you watch for" },
  },
  settings = {
    { key = "words", type = "text", label = "Words to watch for, split by spaces", default = "" },
  },
  panel = "Dice",

  on_command = function(ev)
    if ev.command == "roll" then
      local result = roll(ev.args[1] or "d20")
      if result then
        app.send(result)
        store.add("rolls", 1)
        app.refresh()
      else
        app.say("Roll like this: /roll d20, /roll 2d6 (up to 20 dice of up to 1000 sides).")
      end
    elseif ev.command == "watching" then
      local words = watched()
      if #words == 0 then
        app.say("You are not watching for any words. Add some in this plugin's settings.")
      else
        app.say("Watching for: " .. table.concat(words, ", "))
      end
    end
  end,

  on_message = function(ev)
    for _, w in ipairs(watched()) do
      if said(ev.text, w) then
        app.notify("Someone said " .. w, ev.author .. ": " .. ev.text)
        return
      end
    end
  end,

  on_button = function(id, ev)
    local result = roll(id)
    if result then
      app.send(result)
      store.add("rolls", 1)
      app.refresh()
    end
  end,

  view = function()
    local rolls = tonumber(store.get("rolls") or "0")
    return ui.column {
      ui.text { "Dice", size = "large" },
      ui.row {
        ui.button { "d20", id = "d20" },
        ui.button { "2d6", id = "2d6" },
        ui.button { "d100", id = "d100" },
      },
      ui.text { "Rolls so far: " .. rolls, colour = "muted" },
    }
  end,

  host = {
    name = "Dice keeper",
    script = [[
function on_command(ev)
  if ev.command ~= "roll" then return end
  local n, sides = string.match(ev.args[1] or "d20", "^(%d*)d(%d+)$")
  n, sides = tonumber(n ~= "" and n or "1"), tonumber(sides)
  if not n or not sides or n < 1 or n > 20 or sides < 2 or sides > 1000 then
    bot.reply(ev, "Roll like this: !roll d20 or !roll 2d6")
    return
  end
  local total = 0
  for _ = 1, n do total = total + math.random(sides) end
  bot.reply(ev, ev.member.name .. " rolled " .. n .. "d" .. sides .. ": " .. total)
end
]],
  },
}
