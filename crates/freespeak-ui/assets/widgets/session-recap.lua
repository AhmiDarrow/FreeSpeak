local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

local function add(content, label, text, colour)
  if value(text) then
    content[#content+1] = ui.divider {}
    content[#content+1] = ui.text { label, size = "small", colour = colour }
    content[#content+1] = ui.text { text }
    return 1
  end
  return 0
end

return {
  name = "Session recap",
  settings = {
    { key = "heading", label = "Recap title", default = "Session recap" },
    { key = "session", label = "Session number or date", default = "" },
    { key = "summary", label = "What happened", default = "" },
    { key = "decisions", label = "Decisions and consequences", default = "" },
    { key = "next_hook", label = "Next hook", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "PREVIOUSLY", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Session recap"), size = "large" },
    }
    if value(s.session) then
      content[#content+1] = ui.badge { s.session }
    end
    local sections = add(content, "WHAT HAPPENED", s.summary, "accent")
    sections = sections + add(content, "DECISIONS", s.decisions, "muted")
    sections = sections + add(content, "NEXT HOOK", s.next_hook, "accent")
    if sections == 0 then
      content[#content+1] = ui.text { "Capture the session's key moments, what changed, and where the party picks up.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
