local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "Party roster",
  settings = {
    { key = "heading", label = "Heading", default = "Party roster" },
    { key = "party", label = "Party name", default = "" },
    { key = "name_1", label = "First character name", default = "" },
    { key = "role_1", label = "First character role", default = "" },
    { key = "name_2", label = "Second character name", default = "" },
    { key = "role_2", label = "Second character role", default = "" },
    { key = "name_3", label = "Third character name", default = "" },
    { key = "role_3", label = "Third character role", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local cast = {}
    for i = 1, 3 do
      local name = value(s["name_" .. i])
      if name then
        cast[#cast+1] = { name = name, role = value(s["role_" .. i]) }
      end
    end
    local content = {
      gap = "small",
      ui.text { "THE PARTY", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Party roster"), size = "large" },
    }
    local party = value(s.party)
    if party then
      content[#content+1] = ui.text { party, colour = "muted" }
    end
    if #cast == 0 then
      content[#content+1] = ui.text { "Add up to three character names and roles in widget settings.", colour = "muted" }
    else
      content[#content+1] = ui.badge { #cast == 1 and "1 character" or (#cast .. " characters") }
      for _, member in ipairs(cast) do
        content[#content+1] = ui.divider {}
        local row = { gap = "small", ui.text { member.name, bold = true } }
        if member.role then
          row[#row+1] = ui.text { member.role, size = "small", colour = "muted" }
        end
        content[#content+1] = ui.row(row)
      end
    end
    return ui.column(content)
  end,
}
