local function destination(value)
  if not value or #value > 1024 then
    return
  end
  if value:match("^https://[^%s%c]+$") then
    return value
  end
  local room = value:match("^room:(%d+)$")
  local page = value:match("^page:(%d+)$")
  local raw = room or page
  local number = raw and tonumber(raw)
  local id = number and math.tointeger(number)
  if id and id > 0 and (not room or id <= 4294967295) then
    return (room and "room:" or "page:") .. id
  end
end

return {
  name = "Quick links",
  settings = {
    { key = "heading", label = "Heading", default = "Quick links" },
    { key = "intro", label = "Short introduction", default = "" },
    { key = "label_1", label = "First link label", default = "" },
    { key = "target_1", label = "First destination (HTTPS, room:<ID>, or page:<ID>)", default = "" },
    { key = "label_2", label = "Second link label", default = "" },
    { key = "target_2", label = "Second destination (HTTPS, room:<ID>, or page:<ID>)", default = "" },
    { key = "label_3", label = "Third link label", default = "" },
    { key = "target_3", label = "Third destination (HTTPS, room:<ID>, or page:<ID>)", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "SHORTCUTS", size = "small", colour = "accent" },
      ui.text { s.heading or "Quick links", size = "large" },
    }
    if s.intro and s.intro ~= "" then
      content[#content + 1] = ui.text { s.intro, colour = "muted" }
    end
    local links = { gap = "small" }
    for i = 1, 3 do
      local label = s["label_" .. i]
      local target = destination(s["target_" .. i])
      if label and label ~= "" and target then
        links[#links + 1] = ui.button { label, id = "link_" .. i, action = target }
      end
    end
    if #links == 0 then
      content[#content + 1] = ui.text { "Add links to resources, nodes, or Home pages in widget settings.", colour = "muted" }
    else
      content[#content + 1] = ui.row(links)
    end
    return ui.column(content)
  end,
}
