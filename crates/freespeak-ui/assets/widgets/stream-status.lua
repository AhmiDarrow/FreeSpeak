local states = {
  live = { "Live now", "good" },
  starting = { "Starting soon", "warn" },
  paused = { "On a break", "warn" },
  offline = { "Offline", "muted" },
}

return {
  name = "Stream status",
  settings = {
    { key = "channel", label = "Channel or broadcast name", default = "Community stream" },
    { key = "status", label = "Manual status", type = "choice", choices = { "Offline", "Starting", "Live", "Paused" }, default = "Offline" },
    { key = "status_key", label = "Bot data key (live, offline, starting, or paused)", default = "" },
    { key = "description", label = "Stream details", default = "" },
    { key = "url", label = "Stream HTTPS link", default = "" },
    { key = "button_label", label = "Link button label", default = "Open stream" },
  },
  view = function(ctx)
    local s = ctx.settings
    local published = ctx.data[s.status_key or ""]
    local remote = published and states[published:lower():match("^%s*(.-)%s*$")]
    local state = remote or states[(s.status or "Offline"):lower()] or states.offline
    local content = {
      gap = "small",
      ui.row {
        ui.text { "Broadcast", size = "small", colour = "accent" },
        ui.badge { state[1], colour = state[2] },
      },
      ui.text { s.channel or "Community stream", size = "large" },
    }
    if s.description and s.description:match("%S") then
      content[#content + 1] = ui.divider {}
      content[#content + 1] = ui.text { s.description }
    end
    local url = s.url or ""
    if #url <= 1024 and url:match("^https://[^%s%c]+$") then
      content[#content + 1] = ui.button { s.button_label or "Open stream", id = "stream", action = url }
    end
    return ui.column(content)
  end,
}
