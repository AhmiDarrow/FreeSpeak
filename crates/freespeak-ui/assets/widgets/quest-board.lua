local states = { "Open", "In progress", "On hold", "Complete" }
local colour = { Open = "accent", ["In progress"] = "good", ["On hold"] = "warn", Complete = "muted" }

local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Quest board",
  settings = {
    { key = "heading", label = "Heading", default = "Quest board" },
    { key = "quest_1", label = "First quest title", default = "" },
    { key = "objective_1", label = "First quest objective", default = "" },
    { key = "state_1", label = "First quest status", type = "choice", choices = states, default = "Open" },
    { key = "quest_2", label = "Second quest title", default = "" },
    { key = "objective_2", label = "Second quest objective", default = "" },
    { key = "state_2", label = "Second quest status", type = "choice", choices = states, default = "Open" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "QUEST JOURNAL", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Quest board"), size = "large" },
    }
    local count = 0
    for i = 1, 2 do
      local title = value(s["quest_" .. i])
      if title then
        count = count + 1
        local state = s["state_" .. i]
        if not colour[state or ""] then
          state = "Open"
        end
        content[#content+1] = ui.divider {}
        content[#content+1] = ui.row {
          gap = "small",
          ui.text { title, bold = true },
          ui.text { state, size = "small", colour = colour[state] },
        }
        local objective = value(s["objective_" .. i])
        if objective then
          content[#content+1] = ui.text { objective, colour = "muted" }
        end
      end
    end
    if count == 0 then
      content[#content+1] = ui.text { "Add an objective and a status for each quest you are tracking.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
