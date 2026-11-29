local function https_link(value)
  return value and #value <= 1024 and value:match("^https://[^%s%c]+$") and value or nil
end

return {
  name = "Creator handoff",
  settings = {
    { key = "heading", label = "Heading", default = "Creator handoff" },
    { key = "creator", label = "Next creator or channel", default = "" },
    { key = "topic", label = "What they are covering", default = "" },
    { key = "note", label = "Transition or co-stream note", default = "" },
    { key = "url", label = "Destination channel HTTPS link", default = "" },
    { key = "button_label", label = "Handoff button label", default = "Visit channel" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.badge { "HANDOFF" },
      ui.text { s.heading or "Creator handoff", size = "large" },
    }
    if s.creator and s.creator:match("%S") then
      content[#content + 1] = ui.text { s.creator, bold = true, colour = "accent" }
    else
      content[#content + 1] = ui.text { "Name the creator or channel taking over.", colour = "muted" }
    end
    if s.topic and s.topic:match("%S") then
      content[#content + 1] = ui.text { s.topic }
    end
    if s.note and s.note:match("%S") then
      content[#content + 1] = ui.text { s.note, size = "small", colour = "muted" }
    end
    local action = https_link(s.url)
    if action then
      content[#content + 1] = ui.button { s.button_label or "Visit channel", id = "handoff", action = action }
    end
    return ui.column(content)
  end,
}
