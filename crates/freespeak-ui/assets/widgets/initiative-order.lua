local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Initiative order",
  settings = {
    { key = "heading", label = "Heading", default = "Initiative order" },
    { key = "encounter", label = "Encounter name", default = "" },
    { key = "actor_1", label = "First acting character", default = "" },
    { key = "actor_2", label = "Second acting character", default = "" },
    { key = "actor_3", label = "Third acting character", default = "" },
    { key = "actor_4", label = "Fourth acting character", default = "" },
    { key = "active_position", label = "Current position", type = "choice", choices = { "1", "2", "3", "4" }, default = "1" },
  },
  view = function(ctx)
    local s = ctx.settings
    local active = tonumber(s.active_position) or 1
    local content = {
      gap = "small",
      ui.text { "TURN ORDER", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Initiative order"), size = "large" },
    }
    if value(s.encounter) then
      content[#content+1] = ui.text { s.encounter, colour = "muted" }
    end
    local count = 0
    local active_present = false
    for i = 1, 4 do
      local actor = value(s["actor_" .. i])
      if actor then
        count = count + 1
        local row = {
          gap = "small",
          ui.text { ("%02d"):format(i), size = "small", colour = "muted" },
          ui.text { actor, bold = i == active, colour = i == active and "accent" or "text" },
        }
        if i == active then
          active_present = true
          row[#row+1] = ui.badge { "CURRENT" }
        end
        content[#content+1] = ui.divider {}
        content[#content+1] = ui.row(row)
      end
    end
    if count == 0 then
      content[#content+1] = ui.text { "Enter up to four actors in turn order.", colour = "muted" }
    elseif not active_present then
      content[#content+1] = ui.text { "The selected turn has no actor.", size = "small", colour = "warn" }
    end
    return ui.column(content)
  end,
}
