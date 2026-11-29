return {
  name = "Spotlight",
  settings = {
    { key = "category", label = "Label", default = "Spotlight" },
    { key = "feature", label = "Featured title", default = "Featured resource" },
    { key = "byline", label = "Credit or byline", default = "" },
    { key = "description", label = "Short description", default = "Highlight a creator, guide, or project for your hub." },
    { key = "url", label = "Featured HTTPS link", default = "" },
    { key = "button_label", label = "Link button label", default = "Explore" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.badge { s.category or "Spotlight" },
      ui.text { s.feature or "Featured resource", size = "large" },
    }
    if s.byline and s.byline ~= "" then
      content[#content + 1] = ui.text { s.byline, size = "small", colour = "accent" }
    end
    content[#content + 1] = ui.text { s.description or "Highlight a creator, guide, or project for your hub.", colour = "muted" }
    local url = s.url or ""
    if #url <= 1024 and url:match("^https://[^%s%c]+$") then
      content[#content + 1] = ui.button { s.button_label or "Explore", id = "featured_link", action = url }
    end
    return ui.column(content)
  end,
}
