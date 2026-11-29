local states = {
  operational = { "Operational", "good" },
  degraded = { "Degraded", "warn" },
  maintenance = { "Maintenance", "warn" },
  offline = { "Offline", "bad" },
  unknown = { "Status unknown", "muted" },
}

local function state(value)
  return value and states[value:lower():match("^%s*(.-)%s*$")]
end

return {
  name = "Service health",
  settings = {
    { key = "heading", label = "Heading", default = "Service health" },
    { key = "name_1", label = "First service name", default = "Hub" },
    { key = "status_1", label = "First manual status", type = "choice", choices = { "Unknown", "Operational", "Degraded", "Maintenance", "Offline" }, default = "Unknown" },
    { key = "key_1", label = "First bot data key", default = "" },
    { key = "name_2", label = "Second service name (optional)", default = "" },
    { key = "status_2", label = "Second manual status", type = "choice", choices = { "Unknown", "Operational", "Degraded", "Maintenance", "Offline" }, default = "Unknown" },
    { key = "key_2", label = "Second bot data key", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { s.heading or "Service health", size = "large" },
    }
    for i = 1, 2 do
      local name = s["name_" .. i] or (i == 1 and "Hub" or "")
      if name:match("%S") then
        local key = s["key_" .. i] or ""
        local status = state(ctx.data[key]) or state(s["status_" .. i]) or states.unknown
        content[#content + 1] = ui.divider {}
        content[#content + 1] = ui.row {
          ui.text { name, bold = true },
          ui.badge { status[1], colour = status[2] },
        }
      end
    end
    return ui.column(content)
  end,
}
