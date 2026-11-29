local function count(value)
  local number = tonumber(value)
  if number and number >= 0 and number <= 1000000000 then
    return math.floor(number)
  end
end

return {
  name = "Supporter goal",
  settings = {
    { key = "heading", label = "Goal heading", default = "Community goal" },
    { key = "unit", label = "What you are counting", default = "supporters" },
    { key = "current", label = "Manual count", type = "number", default = 0 },
    { key = "goal", label = "Target count", type = "number", default = 50 },
    { key = "count_key", label = "Bot data key for the count", default = "" },
    { key = "description", label = "Goal details", default = "" },
    { key = "url", label = "Optional details HTTPS link", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local current = count(ctx.data[s.count_key or ""]) or count(s.current) or 0
    local goal = math.max(count(s.goal) or 50, 1)
    local complete = current >= goal
    local ratio = math.min(current / goal, 1)
    local unit = s.unit or "supporters"
    local content = {
      gap = "small",
      ui.text { s.heading or "Community goal", size = "large" },
      ui.row {
        ui.text { ("%d%%"):format(math.floor(ratio * 100)), size = "large" },
        ui.badge { complete and "Goal reached" or "In progress", colour = complete and "good" or "accent" },
      },
      ui.progress { value = ratio },
      ui.text { ("%d of %d %s"):format(current, goal, unit), bold = true },
    }
    if complete and current > goal then
      content[#content + 1] = ui.text { ("%d above goal"):format(current - goal), size = "small", colour = "good" }
    end
    if s.description and s.description:match("%S") then
      content[#content + 1] = ui.divider {}
      content[#content + 1] = ui.text { s.description, size = "small", colour = "muted" }
    end
    local url = s.url or ""
    if #url <= 1024 and url:match("^https://[^%s%c]+$") then
      content[#content + 1] = ui.button { "Goal details", id = "goal_details", action = url }
    end
    return ui.column(content)
  end,
}
