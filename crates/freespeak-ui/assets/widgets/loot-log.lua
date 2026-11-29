local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

local function quantity(value)
  local amount = tonumber(value)
  amount = amount and math.tointeger(amount) or 1
  return math.min(1000000, math.max(1, amount))
end

return {
  name = "Loot log",
  settings = {
    { key = "heading", label = "Heading", default = "Loot log" },
    { key = "item_1", label = "First item", default = "" },
    { key = "quantity_1", label = "First item quantity", type = "number", default = "1" },
    { key = "owner_1", label = "First item held by", default = "" },
    { key = "item_2", label = "Second item", default = "" },
    { key = "quantity_2", label = "Second item quantity", type = "number", default = "1" },
    { key = "owner_2", label = "Second item held by", default = "" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "PARTY INVENTORY", size = "small", colour = "accent" },
      ui.text { value(s.heading, "Loot log"), size = "large" },
    }
    local count = 0
    for i = 1, 2 do
      local item = value(s["item_" .. i])
      if item then
        count = count + 1
        local owner = value(s["owner_" .. i], "Shared by the party")
        content[#content+1] = ui.divider {}
        content[#content+1] = ui.row {
          gap = "small",
          ui.badge { "x" .. quantity(s["quantity_" .. i]) },
          ui.text { item, bold = true },
        }
        content[#content+1] = ui.text { owner, size = "small", colour = "muted" }
      end
    end
    if count == 0 then
      content[#content+1] = ui.text { "Record item names, quantities, and who is carrying them.", colour = "muted" }
    end
    return ui.column(content)
  end,
}
