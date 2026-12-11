-- scenarios/play/road_zone_grow.lua: first city, a road, a plant, houses after six months.
-- The play example of test-kernel-design.md section 4 (road_zone_grow.scn) in Lua.
-- Arguments: region:<name> (default Timbuktu), months:<n> (default 6).

local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)

-- Up4x4_CoalPowerPlant: lot configuration exemplar 0x02000002 (SimCity_1.dat, exemplar type 0x10,
-- name property 0x20), a 4x4 lot.
local COAL_POWER_PLANT = tonumber("02000002", 16)

main(function()
  case("play.road_zone_grow", function()
    if not open_region(argval("region", "Timbuktu")) then return end
    local settle = SC4L.settle_frames
    SC4L.settle_frames = 0
    local got = new_city("small")
    SC4L.settle_frames = settle
    if not got then return end
    -- Popups on for the frames after the load, as in a player's game: the power simulator waits
    -- for 0x6ac284f3, which ReconcileEdgesWithNeighboringCities (0x10073f916) only sends with
    -- popup dialogs on (diff/power_line_lot.lua). Without power nothing grows, in the original too.
    call("SetPopupModalDialogsEnabled", true)
    frames(settle)
    call("SetPopupModalDialogsEnabled", false)
    must("SetCityName", "Testville")
    must("SetCityEstablished", true)
    must("SimSpeedPause")

    -- PlaceNetwork <type> x1 z1 x2 z2 <drag> (0x100707c7c): drag=false goes straight to the
    -- network tool's PlaceNetworkOccupants; it returns no cost result.
    must("PlaceNetwork", "Road", 10, 10, 10, 40, false)
    expect((count("Network", 10, 10, 10, 40) or 0) > 0, "no network occupant on the road")
    if sc4test then
      local kind = port("cell", 10, 25)
      expect_eq(kind, "network", "cell 10,25")
    end

    -- PlaceZone <zone> x1 z1 x2 z2 (0x10070711d): result 0 is the cost (invariant 3 when paused).
    -- Houses need jobs to commute to: with a residential zone alone nothing grew in the original
    -- either (U10, 6 months), so the road also gets a light industrial zone (8) at its far end,
    -- touching the houses (zoned lots carry the power on).
    costed("PlaceZone", 1, 11, 10, 14, 30)
    costed("PlaceZone", 8, 11, 31, 14, 40)
    -- The zone developer lays a street across the 21-cell zone at z = 20, so the zone is checked
    -- on a lot cell.
    if sc4test then
      local kind, detail = port("cell", 12, 21)
      expect_eq(kind, "zone", "cell 12,21")
      expect_eq(detail, 1, "zone id at 12,21")
    end

    -- PlaceLot <lot IID> x z <rotation> <flag> <flag> (0x100707ab1), cell coordinates. A status of
    -- 0 does not prove the lot exists (OpenSC4 docs/ops/lua-commands.md), so count the building.
    must("PlaceLot", COAL_POWER_PLANT, 20, 20, 0, false, false)
    frames(5)
    local plant = count("Building", 21, 18, 24, 21)
    value("power_plant_buildings", plant)
    expect((plant or 0) >= 1, "the coal power plant is not there")

    -- A facing-0 4x4 lot placed at (x, z) covers cells x+1..x+4 by z-2..z+1 (measured in
    -- diff/power_line_lot.lua), so the plant is on 21..24 x 18..21 and the line starts next to it.
    must("PlaceNetwork", "PowerLine", 20, 20, 15, 20, false)

    local houses0 = count("Building", 11, 10, 14, 30)
    value("zone_buildings_before", houses0)
    must("SimSpeedFast")
    local grew = months(argnum("months", 6))
    -- Invariant (4): unpaused, the date moves. Only a failure when the date is readable at all.
    expect(grew or sim_day() == nil, "the date did not move " .. argnum("months", 6) .. " months")
    if not grew then
      -- No date (GetSimulationDate gave nothing) or it did not move: wait wall-clock instead,
      -- so the growth check still means something.
      note("months() did not complete; waiting 180 s of frames instead")
      wait_until(function() return false end, 180)
    end
    must("SimSpeedPause")
    local houses = count("Building", 11, 10, 14, 30)
    value("zone_buildings_after", houses)
    value("industry_buildings_after", count("Building", 11, 31, 14, 40))
    expect((houses or 0) >= 1, "no building grew on the zone")

    expect_save_reload_same()
    if sc4test then port("dump", SC4L.result_path .. ".dump") end
  end)
end)
