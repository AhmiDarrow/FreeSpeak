local function https_link(value)
  return value and #value <= 1024 and value:match("^https://[^%s%c]+$") and value or nil
end

return {
  name = "Moderation resources",
  settings = {
    { key = "heading", label = "Heading", default = "Moderation resources" },
    { key = "intro", label = "Resource instructions", default = "Share your public rules, reporting instructions, and appeals process." },
    { key = "label_1", label = "First resource title", default = "Community guidelines" },
    { key = "url_1", label = "First resource HTTPS link", default = "" },
    { key = "label_2", label = "Second resource title", default = "How to report a concern" },
    { key = "url_2", label = "Second resource HTTPS link", default = "" },
    { key = "label_3", label = "Third resource title", default = "Appeals process" },
    { key = "url_3", label = "Third resource HTTPS link", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "COMMUNITY SAFETY", size = "small", colour = "accent" },
      ui.text { s.heading or "Moderation resources", size = "large" },
      ui.text { s.intro or "Share your public rules, reporting instructions, and appeals process.", colour = "muted" },
    }
    for i = 1, 3 do
      local label = s["label_" .. i] or ""
      local action = https_link(s["url_" .. i])
      if label:match("%S") and action then
        content[#content + 1] = ui.button { label, id = "resource_" .. i, action = action }
      end
    end
    return ui.column(content)
  end,
}
