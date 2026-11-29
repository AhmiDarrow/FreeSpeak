local function https_link(value)
  return value and #value <= 1024 and value:match("^https://[^%s%c]+$") and value or nil
end

return {
  name = "Release notes",
  settings = {
    { key = "title", label = "Release title", default = "Release notes" },
    { key = "version", label = "Version", default = "" },
    { key = "date", label = "Display date", default = "" },
    { key = "change_1", label = "First change", default = "" },
    { key = "change_2", label = "Second change", default = "" },
    { key = "url", label = "Full release notes HTTPS link", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "WHAT'S NEW", size = "small", colour = "accent" },
      ui.text { s.title or "Release notes", size = "large" },
    }
    local release = { gap = "small" }
    if s.version and s.version:match("%S") then
      release[#release + 1] = ui.badge { s.version }
    end
    if s.date and s.date:match("%S") then
      release[#release + 1] = ui.text { s.date, size = "small", colour = "muted" }
    end
    if #release > 0 then
      content[#content + 1] = ui.row(release)
    end
    local shown = 0
    for i = 1, 2 do
      local change = s["change_" .. i] or ""
      if change:match("%S") then
        shown = shown + 1
        content[#content + 1] = ui.text { ("%d. %s"):format(shown, change) }
      end
    end
    if shown == 0 then
      content[#content + 1] = ui.text { "Add the highlights of your latest release in widget settings.", colour = "muted" }
    end
    local action = https_link(s.url)
    if action then
      content[#content + 1] = ui.button { "Read full release notes", id = "release_notes", action = action }
    end
    return ui.column(content)
  end,
}
