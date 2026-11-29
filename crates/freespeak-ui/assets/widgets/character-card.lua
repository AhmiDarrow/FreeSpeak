local states = {
  ["In character"] = "good",
  Ready = "accent",
  Away = "warn",
  ["Off scene"] = "muted",
}

return {
  name = "Character card",
  settings = {
    { key = "character", label = "Character name", default = "Your character" },
    { key = "role", label = "Role or archetype", default = "" },
    { key = "pronouns", label = "Pronouns (optional)", default = "" },
    { key = "status", label = "Scene status", type = "choice", choices = { "Ready", "In character", "Away", "Off scene" }, default = "Ready" },
    { key = "intro", label = "Character introduction", default = "Introduce your character and give the party a reason to seek them out." },
    { key = "room", label = "Scene node", type = "room" },
    { key = "button_label", label = "Scene button label", default = "Open scene" },
  },
  view = function(ctx)
    local s = ctx.settings
    local status = states[s.status or ""] and s.status or "Ready"
    local content = {
      gap = "small",
      ui.row { ui.badge { "CHARACTER" }, ui.text { status, bold = true, colour = states[status] } },
      ui.text { s.character or "Your character", size = "large" },
    }
    local details = { gap = "small" }
    if s.role and s.role ~= "" then
      details[#details + 1] = ui.text { s.role, colour = "accent" }
    end
    if s.pronouns and s.pronouns ~= "" then
      details[#details + 1] = ui.text { s.pronouns, size = "small", colour = "muted" }
    end
    if #details > 0 then
      content[#content + 1] = ui.row(details)
    end
    content[#content + 1] = ui.divider {}
    content[#content + 1] = ui.text { s.intro or "Introduce your character and give the party a reason to seek them out.", colour = "muted" }
    local number = tonumber(s.room)
    local room = number and math.tointeger(number)
    if room and room > 0 and room <= 4294967295 then
      content[#content + 1] = ui.button { s.button_label or "Open scene", id = "scene", action = "room:" .. room }
    end
    return ui.column(content)
  end,
}
