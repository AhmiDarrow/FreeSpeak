-- Lantern Night: the voice rooms hang as lanterns along a string; press one to join it.
-- The people in your room stand under the string. Sprites follow live state on their own
-- (of = "room:<id>"; seats follow their person), so this view is described again only when
-- rooms or people change, not every time someone starts talking.

local function lantern_art(room)
  -- A host may give a room its own art (Host settings, Theme of this space).
  if room.art == "moon" then return "art/rooms/moon.pixel" end
  return "art/lantern.pixel"
end

return {
  view = function(ctx)
    local children, places, voice = {}, {}, {}
    for _, r in ipairs(ctx.rooms) do
      if r.voice then voice[#voice + 1] = r end
    end
    local n = math.max(#voice, 1)
    for i, r in ipairs(voice) do
      local x = math.floor(40 + (i - 0.5) * (240 / n))
      -- The string sags in the middle.
      local y = math.floor(30 + 20 * math.sin(math.pi * (i - 0.5) / n))
      places[#places + 1] = x .. "," .. y
      children[#children + 1] = ui.room {
        room = r.id, size = 40, look = "tile", on = { go = r.id },
        ui.sprite { art = lantern_art(r), of = "room:" .. r.id, label = r.name, scale = 2 },
      }
    end
    -- You and the people in your room, under the string.
    local me = ctx.me or {}
    local walkers = {}
    for _, p in ipairs(ctx.people) do
      if me.voice_room ~= nil and p.room == me.voice_room then
        walkers[#walkers + 1] = ui.seat { person = p.id, art = "art/walker.pixel", size = 32 }
      end
    end
    walkers.gap = 8
    children[#children + 1] = ui.row(walkers)
    places[#places + 1] = "160,140"
    children.label = "The festival"
    children.design = "320x180"
    children.fit = "contain"
    children.pixel_perfect = true
    children.layers = "art/night.png@0"
    children.places = table.concat(places, " ")
    return ui.scene(children)
  end,

  on = function(ctx, value)
    if type(value) == "table" and value.go then stage.enter(value.go) end
  end,
}
