local function https_link(value)
  return value and #value <= 1024 and value:match("^https://[^%s%c]+$") and value or nil
end

return {
  name = "Clip showcase",
  settings = {
    { key = "heading", label = "Heading", default = "Clip showcase" },
    { key = "title_1", label = "First clip title", default = "" },
    { key = "url_1", label = "First clip HTTPS link", default = "" },
    { key = "title_2", label = "Second clip title", default = "" },
    { key = "url_2", label = "Second clip HTTPS link", default = "" },
    { key = "title_3", label = "Third clip title", default = "" },
    { key = "url_3", label = "Third clip HTTPS link", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.badge { "HIGHLIGHTS" },
      ui.text { s.heading or "Clip showcase", size = "large" },
    }
    local shown = 0
    for i = 1, 3 do
      local title = s["title_" .. i] or ""
      local action = https_link(s["url_" .. i])
      if title:match("%S") and action then
        shown = shown + 1
        content[#content + 1] = ui.button { title, id = "clip_" .. i, action = action }
      end
    end
    if shown == 0 then
      content[#content + 1] = ui.text { "Add clip titles and links to share highlights with your hub.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
