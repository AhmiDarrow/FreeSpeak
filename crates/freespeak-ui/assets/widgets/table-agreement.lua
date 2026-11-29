local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

local function note(content, label, text)
  if value(text) then
    content[#content+1] = ui.divider {}
    content[#content+1] = ui.text { label, size = "small", colour = "accent" }
    content[#content+1] = ui.text { text }
  end
end

return {
  name = "Table agreement",
  settings = {
    { key = "heading", label = "Heading", default = "Table agreement" },
    { key = "boundaries", label = "Topics to avoid or keep off-screen", default = "" },
    { key = "pause", label = "How to pause play", default = "Anyone can ask for a pause at any time." },
    { key = "check_in", label = "Check-in or support note", default = "" },
    { key = "help_room", label = "Check-in node", type = "room" },
    { key = "button_label", label = "Check-in button label", default = "Open check-in" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "PLAYING TOGETHER", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Table agreement"), size = "large" },
    }
    note(content, "BOUNDARIES", s.boundaries)
    note(content, "PAUSE PLAY", value(s.pause, "Anyone can ask for a pause at any time."))
    note(content, "CHECK IN", s.check_in)
    local number = tonumber(s.help_room)
    local room = number and math.tointeger(number)
    if room and room > 0 and room <= 4294967295 then
      content[#content+1] = ui.button { value(s.button_label, "Open check-in"), id = "check_in", action = "room:" .. room }
    end
    return ui.column(content)
  end,
}
