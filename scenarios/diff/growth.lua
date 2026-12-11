-- scenarios/diff/growth.lua: U10 (nothing grows). The owner's layout (.tasks/port-ui/U10-no-growth.png)
-- on a fresh tile: a coal power plant, one road, a residential zone on one side of it and an
-- industrial zone on the other, both touching the plant (zones conduct power), then 12-24 months at
-- the fastest speed. One dump per month (date, funds, demand, population, lots with their state,
-- occupant counts per type) plus value lines that read the same on both sides.
--
--   x:  7..10   11    12..15
--   z 2..5      plant (9..12)            Up4x4_CoalPowerPlant, lot IID 0x02000002, facing 0
--   z 6..40     I     road   R
--
-- PlaceLot <IID> <x> <z> <facing> <bool> <bool> (0x100707ab1) puts a facing-0 4x4 lot on cells
-- x+1..x+4 by z-2..z+1 (measured in diff/power_line_lot.lua), so x=8 z=4 gives 9..12 x 2..5.
-- PlaceNetwork <type> x1 z1 x2 z2 <drag> (0x100707c7c), PlaceZone <zone> x1 z1 x2 z2 (0x10070711d;
-- zone 1 = residential low, 8 = light industrial, gen/zones.lua).
-- Arguments: those of the prelude, plus region:<name> (Timbuktu), months:<n> (18), ox:<n> oz:<n>
-- (shift the whole layout; default 0 0), zoomin:<n> (ZoomIn that many times, for a screenshot
-- run; default 0) and stay (keep the city open, paused, at the end).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
original_gate({ "diff.growth" })

local COAL = tonumber("02000002", 16)

main(function()
  case("diff.growth", function()
    if not open_region(argval("region", "Timbuktu")) then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = new_city("small")
    SC4L.settle_frames = settle
    if not got then return end
    must("SimSpeedPause")
    -- Popups on for the frames after the load, as in a player's game (diff/power_line_lot.lua:
    -- the power simulator waits for 0x6ac284f3, which ReconcileEdgesWithNeighboringCities
    -- 0x10073f916 only sends with popup dialogs on), off again for the rest.
    call("SetPopupModalDialogsEnabled", true)
    frames(settle)
    call("SetPopupModalDialogsEnabled", false)
    must("SetCityName", "Growville")
    must("SetCityEstablished", true)
    frames(5)

    local ox, oz = argnum("ox", 0), argnum("oz", 0)
    value("plant.status", call("PlaceLot", COAL, 8 + ox, 4 + oz, 0, false, false))
    frames(5)
    value("road.status", call("PlaceNetwork", "Road", 11 + ox, 6 + oz, 11 + ox, 40 + oz, false))
    frames(5)
    local zr, zrc = call("PlaceZone", 1, 12 + ox, 6 + oz, 15 + ox, 40 + oz)
    value("zone.R", tostring(zr) .. " " .. tostring(zrc))
    frames(5)
    local zi, zic = call("PlaceZone", 8, 7 + ox, 6 + oz, 10 + ox, 40 + oz)
    value("zone.I", tostring(zi) .. " " .. tostring(zic))
    frames(5)
    value("buildings.plant", count("Building", 9 + ox, 2 + oz, 12 + ox, 5 + oz))
    local zoom = argnum("zoomin", 0)
    while zoom > 0 do
      call("ZoomIn")
      zoom = zoom - 1
    end
    port("dump")

    call("SimSpeedFast")
    local n = argnum("months", 18)
    local y0, m0 = sim_date()
    local k = 1
    while k <= n do
      if not months(1) then
        note("month " .. k .. " did not complete")
        break
      end
      local y, m, d = sim_date()
      local tag = "m" .. (k < 10 and "0" or "") .. k
      value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
      value(tag .. ".funds", port("funds"))
      value(tag .. ".buildings.R", count("Building", 12 + ox, 6 + oz, 15 + ox, 40 + oz))
      value(tag .. ".buildings.I", count("Building", 7 + ox, 6 + oz, 10 + ox, 40 + oz))
      port("dump")
      k = k + 1
    end
    call("SimSpeedPause")
    local total = (count("Building", 12 + ox, 6 + oz, 15 + ox, 40 + oz) or 0)
      + (count("Building", 7 + ox, 6 + oz, 10 + ox, 40 + oz) or 0)
    value("buildings.zones", total)
    expect(total >= 1, "no building grew on the zones")
    if not argval("stay") then leave_city() end
  end)
end)
