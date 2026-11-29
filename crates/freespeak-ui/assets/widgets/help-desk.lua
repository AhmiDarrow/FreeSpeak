local function room_action(value)
  local number = tonumber(value)
  local id = number and math.tointeger(number)
  if id and id > 0 and id <= 4294967295 then
    return "room:" .. id
  end
end

local topics = { "Joining voice or testing your microphone", "Finding the right node", "Getting help with hub settings" }

return {
  name = "Help desk",
  settings = {
    { key = "heading", label = "Heading", default = "Help desk" },
    { key = "topic_1", label = "First help topic", default = topics[1] },
    { key = "topic_2", label = "Second help topic", default = topics[2] },
    { key = "topic_3", label = "Third help topic", default = topics[3] },
    { key = "room", label = "Help node", type = "room" },
    { key = "button_label", label = "Help button label", default = "Open the help node" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "GET HELP", size = "small", colour = "accent" },
      ui.text { s.heading or "Help desk", size = "large" },
      ui.text { "Common topics", size = "small", bold = true },
    }
    for i = 1, 3 do
      local topic = s["topic_" .. i] or topics[i]
      if topic:match("%S") then
        content[#content + 1] = ui.text { topic, colour = "muted" }
      end
    end
    local action = room_action(s.room)
    if action then
      content[#content + 1] = ui.button { s.button_label or "Open the help node", id = "open_help", action = action }
    end
    return ui.column(content)
  end,
}
