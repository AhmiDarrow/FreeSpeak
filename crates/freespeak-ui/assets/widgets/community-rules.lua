local rules = {
  "Treat other members with respect.",
  "Keep conversations in the appropriate node.",
  "Ask before sharing someone else's information.",
}

return {
  name = "Community rules",
  settings = {
    { key = "heading", label = "Heading", default = "Community rules" },
    { key = "rule_1", label = "First rule", default = rules[1] },
    { key = "rule_2", label = "Second rule", default = rules[2] },
    { key = "rule_3", label = "Third rule", default = rules[3] },
    { key = "rule_4", label = "Fourth rule (optional)", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "COMMUNITY GUIDELINES", size = "small", colour = "accent" },
      ui.text { s.heading or "Community rules", size = "large" },
      ui.divider {},
    }
    local shown = 0
    for i = 1, 4 do
      local rule = s["rule_" .. i] or rules[i] or ""
      if rule:match("%S") then
        shown = shown + 1
        content[#content + 1] = ui.text { ("%d. %s"):format(shown, rule) }
      end
    end
    if shown == 0 then
      content[#content + 1] = ui.text { "Add your first community rule in widget settings.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
