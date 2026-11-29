local function https_link(value)
  return value and #value <= 1024 and value:match("^https://[^%s%c]+$") and value or nil
end

local function date_utc(seconds)
  local day = seconds // 86400 + 719468
  local era = day // 146097
  local elapsed = day % 146097
  local ordinal_year = (elapsed - elapsed // 1460 + elapsed // 36524 - elapsed // 146096) // 365
  local year = era * 400 + ordinal_year
  local ordinal_day = elapsed - (365 * ordinal_year + ordinal_year // 4 - ordinal_year // 100)
  local part = (5 * ordinal_day + 2) // 153
  local date = ordinal_day - (153 * part + 2) // 5 + 1
  local month = part < 10 and part + 3 or part - 9
  if month <= 2 then
    year = year + 1
  end
  return ("%04d-%02d-%02d at %02d:%02d UTC"):format(year, month, date, seconds // 3600 % 24, seconds // 60 % 60)
end

return {
  name = "Stream schedule",
  settings = {
    { key = "heading", label = "Heading", default = "Stream schedule" },
    { key = "title_1", label = "First stream title", default = "" },
    { key = "starts_at_1", label = "First stream starts", type = "time", default = "" },
    { key = "title_2", label = "Second stream title", default = "" },
    { key = "starts_at_2", label = "Second stream starts", type = "time", default = "" },
    { key = "url", label = "Broadcast channel HTTPS link", default = "" },
    { key = "button_label", label = "Channel button label", default = "Open channel" },
  },
  view = function(ctx)
    local s = ctx.settings
    local slots = {}
    for i = 1, 2 do
      local title = s["title_" .. i] or ""
      local number = tonumber(s["starts_at_" .. i])
      local start = number and math.tointeger(number)
      if title:match("%S") and start and start > 0 and start <= 253402300799 then
        slots[#slots + 1] = { title = title, start = start }
      end
    end
    if #slots == 2 and slots[2].start < slots[1].start then
      slots[1], slots[2] = slots[2], slots[1]
    end
    local content = {
      gap = "small",
      ui.text { "BROADCAST SCHEDULE", size = "small", colour = "accent" },
      ui.text { s.heading or "Stream schedule", size = "large" },
    }
    local next_slot = true
    for _, slot in ipairs(slots) do
      local upcoming = slot.start > ctx.now
      content[#content + 1] = ui.divider {}
      content[#content + 1] = ui.row {
        ui.text { slot.title, bold = true },
        ui.text { upcoming and (next_slot and "Up next" or "Upcoming") or "Scheduled time passed", size = "small", colour = upcoming and "good" or "muted" },
      }
      content[#content + 1] = ui.text { date_utc(slot.start), size = "small", colour = "muted" }
      if upcoming then
        next_slot = false
      end
    end
    if #slots == 0 then
      content[#content + 1] = ui.text { "Set a title and time for your next stream.", colour = "muted" }
    end
    local action = https_link(s.url)
    if action then
      content[#content + 1] = ui.button { s.button_label or "Open channel", id = "view_schedule_channel", action = action }
    end
    return ui.column(content)
  end,
}
