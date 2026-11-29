return {
  name = "Hub presence",
  settings = {
    { key = "heading", label = "Heading", default = "Who is around?" },
    { key = "show_total", label = "Show total members", type = "switch", default = true },
    { key = "note", label = "Footer note", default = "" },
    { key = "room", label = "Conversation node", type = "room" },
    { key = "button_label", label = "Conversation button label", default = "Open conversation" },
  },
  view = function(ctx)
    local s = ctx.settings
    local online = math.max(ctx.online, 0)
    local total = math.max(ctx.members, online)
    local content = {
      gap = "small",
      ui.text { s.heading or "Who is around?", size = "large" },
      ui.divider {},
      ui.row {
        ui.text { tostring(online), size = "large" },
        ui.badge { online == 1 and "member online" or "members online", colour = online > 0 and "good" or "muted" },
      },
    }
    if s.show_total ~= "no" then
      if total > 0 then
        content[#content + 1] = ui.progress { value = online / total }
      end
      content[#content + 1] = ui.text { total .. (total == 1 and " member in this hub" or " members in this hub"), size = "small", colour = "muted" }
    end
    if s.note and s.note:match("%S") then
      content[#content + 1] = ui.divider {}
      content[#content + 1] = ui.text { s.note, colour = "muted" }
    end
    local number = tonumber(s.room)
    local room = number and math.tointeger(number)
    if room and room > 0 and room <= 4294967295 then
      content[#content + 1] = ui.button { s.button_label or "Open conversation", id = "conversation", action = "room:" .. room }
    end
    return ui.column(content)
  end,
}
