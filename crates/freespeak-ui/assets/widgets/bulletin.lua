local function room_action(value)
  local number = tonumber(value)
  local id = number and math.tointeger(number)
  if id and id > 0 and id <= 4294967295 then
    return "room:" .. id
  end
end

return {
  name = "Bulletin",
  settings = {
    { key = "heading", label = "Headline", default = "Hub bulletin" },
    { key = "message", label = "Announcement", default = "Post a message for everyone who opens Home." },
    { key = "tone", label = "Priority", type = "choice", choices = { "Update", "Pinned", "Important" }, default = "Update" },
    { key = "room", label = "Discussion node", type = "room" },
    { key = "button_label", label = "Discussion button label", default = "Open discussion" },
  },
  view = function(ctx)
    local s = ctx.settings
    local tone = s.tone == "Important" and "Important" or s.tone == "Pinned" and "Pinned" or "Update"
    local tone_colour = tone == "Important" and "warn" or tone == "Pinned" and "accent" or "muted"
    local lead = s.heading or "Hub bulletin"
    local body = s.message or "Post a message for everyone who opens Home."
    local content = {
      gap = "normal",
      ui.column {
        gap = "small",
        ui.badge { tone, colour = tone_colour },
        ui.text { lead, size = "large" },
      },
      ui.divider {},
      ui.text { body },
    }
    local target = room_action(s.room)
    if target then
      content[#content + 1] = ui.button { s.button_label or "Open discussion", id = "discussion", action = target }
    end
    return ui.column(content)
  end,
}
