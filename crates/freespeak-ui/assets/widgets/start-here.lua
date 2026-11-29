local function room_action(value)
  local number = tonumber(value)
  local id = number and math.tointeger(number)
  if id and id > 0 and id <= 4294967295 then
    return "room:" .. id
  end
end

local steps = {
  "Read the community guidelines.",
  "Choose a node that matches what you want to talk about.",
  "Say hello when you're ready.",
}

return {
  name = "Start here",
  settings = {
    { key = "heading", label = "Welcome heading", default = "Start here" },
    { key = "step_1", label = "First step", default = steps[1] },
    { key = "step_2", label = "Second step", default = steps[2] },
    { key = "step_3", label = "Third step", default = steps[3] },
    { key = "room", label = "First conversation node", type = "room" },
    { key = "button_label", label = "Start button label", default = "Start a conversation" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { s.heading or "Start here", size = "large" },
      ui.divider {},
    }
    local shown = 0
    for i = 1, 3 do
      local step = s["step_" .. i] or steps[i]
      if step:match("%S") then
        shown = shown + 1
        content[#content + 1] = ui.row {
          gap = "small",
          ui.badge { tostring(shown), colour = "accent" },
          ui.text { step },
        }
      end
    end
    local action = room_action(s.room)
    if action then
      content[#content + 1] = ui.button { s.button_label or "Start a conversation", id = "start", action = action }
    end
    return ui.column(content)
  end,
}
