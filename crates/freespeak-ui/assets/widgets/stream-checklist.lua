local defaults = {
  "Check microphone and audio levels",
  "Set the title and category",
  "Review what will be visible on screen",
  "Share the stream link with the hub",
}

return {
  name = "Stream checklist",
  settings = {
    { key = "heading", label = "Heading", default = "Stream checklist" },
    { key = "item_1", label = "First task", default = defaults[1] },
    { key = "ready_1", label = "First task complete", type = "switch", default = false },
    { key = "item_2", label = "Second task", default = defaults[2] },
    { key = "ready_2", label = "Second task complete", type = "switch", default = false },
    { key = "item_3", label = "Third task", default = defaults[3] },
    { key = "ready_3", label = "Third task complete", type = "switch", default = false },
    { key = "item_4", label = "Fourth task", default = defaults[4] },
    { key = "ready_4", label = "Fourth task complete", type = "switch", default = false },
  },
  view = function(ctx)
    local s = ctx.settings
    local tasks = { gap = "small" }
    local checked = 0
    for i = 1, 4 do
      local label = s["item_" .. i] or defaults[i]
      if label:match("%S") then
        local ready = s["ready_" .. i] == "yes"
        if ready then
          checked = checked + 1
        end
        tasks[#tasks + 1] = ui.row {
          ui.text { ready and "Done" or "To do", size = "small", bold = true, colour = ready and "good" or "warn" },
          ui.text { label, colour = ready and "muted" or "text" },
        }
      end
    end
    local content = {
      gap = "small",
      ui.text { "BEFORE YOU GO LIVE", size = "small", colour = "accent" },
      ui.text { s.heading or "Stream checklist", size = "large" },
    }
    if #tasks > 0 then
      content[#content + 1] = ui.progress { value = checked / #tasks }
      content[#content + 1] = ui.text { ("%d of %d complete"):format(checked, #tasks), size = "small", colour = "muted" }
      content[#content + 1] = ui.column(tasks)
    else
      content[#content + 1] = ui.text { "Add a task in widget settings to start a checklist.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
