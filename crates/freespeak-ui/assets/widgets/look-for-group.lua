local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Looking for a group",
  settings = {
    { key = "heading", label = "Listing title", default = "Looking for a group" },
    { key = "game", label = "Game or system", default = "" },
    { key = "seats", label = "Player seats open (0-50)", type = "number", default = "3" },
    { key = "when", label = "Schedule", default = "" },
    { key = "notes", label = "What players should know", default = "" },
    { key = "room", label = "Group node", type = "room" },
    { key = "button_label", label = "Group button label", default = "Open group chat" },
  },
  view = function(ctx)
    local s = ctx.settings
    local amount = tonumber(s.seats)
    local seats = math.max(0, math.min(50, amount and math.tointeger(amount) or 3))
    local listing = seats == 0 and "Roster full" or (seats == 1 and "1 seat open" or seats .. " seats open")
    local content = {
      gap = "small",
      ui.row { gap = "small", ui.badge { "LFG" }, ui.text { listing, bold = true, colour = seats > 0 and "good" or "muted" } },
      ui.text { value(s.heading, "Looking for a group"), size = "large" },
    }
    if value(s.game) then
      content[#content+1] = ui.text { s.game, bold = true }
    else
      content[#content+1] = ui.text { "Set the game or system so players know what they are joining.", colour = "muted" }
    end
    if value(s.when) then
      content[#content+1] = ui.text { "When: " .. s.when, colour = "accent" }
    end
    if value(s.notes) then
      content[#content+1] = ui.divider {}
      content[#content+1] = ui.text { s.notes, colour = "muted" }
    end
    local number = tonumber(s.room)
    local room = number and math.tointeger(number)
    if room and room > 0 and room <= 4294967295 then
      content[#content+1] = ui.button { value(s.button_label, "Open group chat"), id = "group", action = "room:" .. room }
    end
    return ui.column(content)
  end,
}
