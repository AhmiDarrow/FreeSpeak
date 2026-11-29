local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Campaign milestones",
  settings = {
    { key = "heading", label = "Heading", default = "Campaign milestones" },
    { key = "campaign", label = "Campaign name", default = "" },
    { key = "step_1", label = "First milestone", default = "" },
    { key = "done_1", label = "First milestone complete", type = "switch", default = "no" },
    { key = "step_2", label = "Second milestone", default = "" },
    { key = "done_2", label = "Second milestone complete", type = "switch", default = "no" },
    { key = "step_3", label = "Third milestone", default = "" },
    { key = "done_3", label = "Third milestone complete", type = "switch", default = "no" },
  },
  view = function(ctx)
    local s = ctx.settings
    local rows = {}
    local complete = 0
    for i = 1, 3 do
      local step = value(s["step_" .. i])
      if step then
        local done = s["done_" .. i] == "yes"
        complete = complete + (done and 1 or 0)
        rows[#rows+1] = ui.row {
          gap = "small",
          ui.text { step, bold = true },
          ui.text { done and "Complete" or "Ahead", size = "small", colour = done and "good" or "muted" },
        }
      end
    end
    local content = {
      gap = "small",
      ui.text { "THE STORY SO FAR", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Campaign milestones"), size = "large" },
    }
    if value(s.campaign) then
      content[#content+1] = ui.text { s.campaign, colour = "muted" }
    end
    if #rows == 0 then
      content[#content+1] = ui.text { "Add up to three milestones, then check them off as the story advances.", colour = "muted" }
    else
      content[#content+1] = ui.text { ("%d of %d complete"):format(complete, #rows), size = "small", colour = complete == #rows and "good" or "accent" }
      content[#content+1] = ui.progress { value = complete / #rows }
      for _, row in ipairs(rows) do
        content[#content+1] = ui.divider {}
        content[#content+1] = row
      end
    end
    return ui.column(content)
  end,
}
