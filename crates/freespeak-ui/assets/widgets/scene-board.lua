local moods = { "Quiet", "Tense", "Playful", "Mysterious", "High stakes" }
local colours = { Quiet = "muted", Tense = "warn", Playful = "good", Mysterious = "accent", ["High stakes"] = "warn" }

local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Scene board",
  settings = {
    { key = "scene", label = "Scene title", default = "Current scene" },
    { key = "location", label = "Location", default = "" },
    { key = "mood", label = "Mood", type = "choice", choices = moods, default = "Quiet" },
    { key = "turn", label = "Whose turn or focus", default = "" },
    { key = "notes", label = "Scene note", default = "" },
    { key = "room", label = "Scene node", type = "room" },
    { key = "button_label", label = "Scene button label", default = "Open scene" },
  },
  view = function(ctx)
    local s = ctx.settings
    local mood = colours[s.mood or ""] and s.mood or "Quiet"
    local content = {
      gap = "small",
      ui.row { gap = "small", ui.badge { "ON SCENE" }, ui.text { mood, size = "small", colour = colours[mood] } },
      ui.text { value(s.scene, "Current scene"), size = "large" },
    }
    local location, turn, notes = value(s.location), value(s.turn), value(s.notes)
    if location then
      content[#content+1] = ui.text { "Location: " .. location, colour = "muted" }
    end
    if turn or notes then
      content[#content+1] = ui.divider {}
      if turn then
        content[#content+1] = ui.text { "Focus: " .. turn, bold = true }
      end
      if notes then
        content[#content+1] = ui.text { notes }
      end
    elseif not location then
      content[#content+1] = ui.text { "Set the location, current focus, and scene note before play.", colour = "muted" }
    end
    local number = tonumber(s.room)
    local room = number and math.tointeger(number)
    if room and room > 0 and room <= 4294967295 then
      content[#content+1] = ui.button { value(s.button_label, "Open scene"), id = "scene", action = "room:" .. room }
    end
    return ui.column(content)
  end,
}
