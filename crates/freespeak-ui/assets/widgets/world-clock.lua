-- Proleptic Gregorian date from a signed Unix day. No system time or timezone is involved.
local function calendar_day(seconds)
  local days = seconds // 86400 + 719468
  local era = days // 146097
  local days_in_era = days % 146097
  local year_in_era = (days_in_era - days_in_era // 1460 + days_in_era // 36524 - days_in_era // 146096) // 365
  local year = era * 400 + year_in_era
  local day_in_year = days_in_era - (365 * year_in_era + year_in_era // 4 - year_in_era // 100)
  local part = (5 * day_in_year + 2) // 153
  local day = day_in_year - (153 * part + 2) // 5 + 1
  local month = part < 10 and part + 3 or part - 9
  if month <= 2 then
    year = year + 1
  end
  return ("%04d-%02d-%02d"):format(year, month, day)
end

local function value(text, fallback)
  return text and text:match("%S") and text or fallback
end

return {
  name = "World clock",
  settings = {
    { key = "zone", label = "Location or zone name", default = "Campaign time" },
    { key = "offset_minutes", label = "Fixed UTC offset in minutes (-720 to 840)", type = "number", default = "0" },
    { key = "format", label = "Clock format", type = "choice", choices = { "24-hour", "12-hour" }, default = "24-hour" },
    { key = "show_date", label = "Show calendar date", type = "switch", default = "yes" },
  },
  view = function(ctx)
    local s = ctx.settings
    local number = tonumber(s.offset_minutes)
    local offset = number and math.tointeger(number) or 0
    offset = math.max(-720, math.min(840, offset))
    local magnitude = math.abs(offset)
    local zone = ("UTC%s%02d:%02d"):format(offset < 0 and "-" or "+", magnitude // 60, magnitude % 60)
    local content = {
      gap = "small",
      ui.row { gap = "small", ui.badge { "WORLD CLOCK" }, ui.text { zone, size = "small", colour = "muted" } },
      ui.text { value(s.zone, "Campaign time"), bold = true },
    }
    local now = math.tointeger(ctx.now)
    if not now or now < 1 or now > 253402300799 then
      content[#content+1] = ui.text { "Waiting for the local clock.", colour = "muted" }
    else
      local shifted = now + offset * 60
      local hour, minute = shifted // 3600 % 24, shifted // 60 % 60
      local clock
      if s.format == "12-hour" then
        clock = ("%d:%02d %s"):format((hour + 11) % 12 + 1, minute, hour >= 12 and "PM" or "AM")
      else
        clock = ("%02d:%02d"):format(hour, minute)
      end
      content[#content+1] = ui.text { clock, size = "large" }
      if s.show_date ~= "no" then
        content[#content+1] = ui.text { calendar_day(shifted), colour = "muted" }
      end
    end
    return ui.column(content)
  end,
}
