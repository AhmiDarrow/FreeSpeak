return {
  name = "Voice stage",
  settings = {
    { key = "stage", label = "Stage name", default = "Voice stage" },
    { key = "topic", label = "Topic or format", default = "A place for live conversations and community gatherings." },
    { key = "host", label = "Host or panelists", default = "" },
    { key = "room", label = "Voice node", type = "room" },
    { key = "button_label", label = "Join button label", default = "Join voice" },
  },
  view = function(ctx)
    local s = ctx.settings
    local number = tonumber(s.room)
    local room = number and math.tointeger(number)
    local linked = room and room > 0 and room <= 4294967295
    local content = {
      gap = "small",
      ui.text { s.stage or "Voice stage", size = "large" },
      ui.badge { linked and "Voice node linked" or "Voice node needed", colour = linked and "accent" or "muted" },
      ui.text { s.topic or "A place for live conversations and community gatherings." },
    }
    if s.host and s.host:match("%S") then
      content[#content + 1] = ui.row { ui.text { "Hosted by", size = "small", colour = "muted" }, ui.text { s.host, bold = true } }
    end
    content[#content + 1] = ui.divider {}
    if linked then
      content[#content + 1] = ui.button { s.button_label or "Join voice", id = "join_stage", action = "room:" .. room }
    else
      content[#content + 1] = ui.text { "Choose a voice node in widget settings.", size = "small", colour = "muted" }
    end
    return ui.column(content)
  end,
}
