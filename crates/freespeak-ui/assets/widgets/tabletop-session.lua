local function whole(value)
  local number = tonumber(value)
  return number and math.tointeger(number)
end

-- Convert a Unix timestamp to a UTC calendar date without an OS clock or timezone.
local function date_utc(seconds)
  local days = seconds // 86400 + 719468
  local era = days // 146097
  local day_of_era = days % 146097
  local year_of_era = (day_of_era - day_of_era // 1460 + day_of_era // 36524 - day_of_era // 146096) // 365
  local year = era * 400 + year_of_era
  local day_of_year = day_of_era - (365 * year_of_era + year_of_era // 4 - year_of_era // 100)
  local part = (5 * day_of_year + 2) // 153
  local day = day_of_year - (153 * part + 2) // 5 + 1
  local month = part < 10 and part + 3 or part - 9
  if month <= 2 then
    year = year + 1
  end
  return ("%04d-%02d-%02d at %02d:%02d UTC"):format(year, month, day, seconds // 3600 % 24, seconds // 60 % 60)
end

local function relative(seconds)
  if seconds <= 0 then
    return "Scheduled time passed"
  elseif seconds >= 86400 then
    return ("In %dd %dh"):format(seconds // 86400, seconds // 3600 % 24)
  elseif seconds >= 3600 then
    return ("In %dh %dm"):format(seconds // 3600, seconds // 60 % 60)
  elseif seconds >= 60 then
    return ("In %dm"):format(seconds // 60)
  end
  return ("In %ds"):format(seconds)
end

local function timing(content, configured, now, empty)
  local start = whole(configured)
  if not start or start < 1 or start > 253402300799 then
    content[#content + 1] = ui.text { empty, colour = "muted" }
    return
  end
  local difference = start - now
  content[#content + 1] = ui.column {
    gap = "small",
    ui.badge { relative(difference), colour = difference > 0 and "good" or "muted" },
    ui.text { date_utc(start), size = "small", colour = "muted" },
  }
end

local function room_button(content, value, label)
  local id = whole(value)
  if id and id > 0 and id <= 4294967295 then
    content[#content + 1] = ui.button { label, id = "destination", action = "room:" .. id }
  end
end

return {
  name = "Tabletop session",
  settings = {
    { key = "campaign", label = "Campaign or story", default = "Your campaign" },
    { key = "title", label = "Session title", default = "Next session" },
    { key = "starts_at", label = "Session starts", type = "time", default = "" },
    { key = "notes", label = "Party notes", default = "" },
    { key = "room", label = "Session node", type = "room" },
    { key = "button_label", label = "Session button label", default = "Gather the party" },
  },
  view = function(ctx)
    local s = ctx.settings
    local content = {
      gap = "small",
      ui.text { "Tabletop session", size = "small", colour = "accent" },
      ui.text { s.campaign or "Your campaign", size = "large" },
      ui.divider {},
      ui.text { s.title or "Next session", bold = true },
    }
    timing(content, s.starts_at, ctx.now, "Choose the next session time in widget settings.")
    if s.notes and s.notes:match("%S") then
      content[#content + 1] = ui.divider {}
      content[#content + 1] = ui.text { "PARTY NOTES", size = "small", colour = "accent" }
      content[#content + 1] = ui.text { s.notes }
    end
    room_button(content, s.room, s.button_label or "Gather the party")
    return ui.column(content)
  end,
}
