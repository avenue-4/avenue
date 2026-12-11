-- scenarios/diff/e2e_utility_cut.lua: e2e feed (T38). The growth layout of diff/growth.lua (coal plant
-- 9..12 x 2..5, road x=11 z 6..40, R x 12..15, I x 7..10) plus the water of diff/zoning_abandonment.lua
-- (pipe x=16 z 6..12, water tower at 17,6). 6 months of growth, then the plant and the tower are
-- demolished (as zoning_abandonment's no-power/no-water stages) and 3 more months run. Each month
-- `value()`s the dump's powered/unpowered and watered/unwatered counts (sim power / sim plumbing),
-- so both sides compare how the counts fall once the utilities are gone.
-- Arguments: the prelude's, region:<name> (Timbuktu), grow:<n> (6), cut:<n> (3), stay.
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "diff.e2e_utility_cut" })

local COAL = tonumber("02000002", 16)

local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".powered", snapnum(s, "powered"))
  value(tag .. ".unpowered", snapnum(s, "unpowered"))
  value(tag .. ".watered", snapnum(s, "watered"))
  value(tag .. ".unwatered", snapnum(s, "unwatered"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  value(tag .. ".buildings.I", count("Building", 7, 6, 10, 40))
end

main(function()
  case("diff.e2e_utility_cut", function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    value("plant.status", call("PlaceLot", COAL, 8, 4, 0, false, false))
    frames(5)
    value("road.status", call("PlaceNetwork", "Road", 11, 6, 11, 40, false))
    frames(5)
    local zr, zrc = call("PlaceZone", 1, 12, 6, 15, 40)
    value("zone.R", tostring(zr) .. " " .. tostring(zrc))
    frames(5)
    local zi, zic = call("PlaceZone", 8, 7, 6, 10, 40)
    value("zone.I", tostring(zi) .. " " .. tostring(zic))
    frames(5)
    step_net("Pipe", 16, 6, 16, 12, "pipe")
    step_lot("tower", 17, 6, 0, "tower")
    month_values("m00")

    call("SimSpeedFast")
    local grow, cut = argnum("grow", 6), argnum("cut", 3)
    local k = 1
    while k <= grow do
      if not months(1) then note("month " .. k .. " did not complete") break end
      month_values(string.format("g%02d", k))
      k = k + 1
    end
    call("SimSpeedPause")
    step_demolish(9, 2, 12, 5, "demolish.plant")
    step_demolish(17, 6, 17, 6, "demolish.tower")
    value("cut.plant", count("Building", 9, 2, 12, 5))
    value("cut.tower", count("Building", 17, 6, 17, 6))
    call("SimSpeedFast")
    k = 1
    while k <= cut do
      if not months(1) then note("cut month " .. k .. " did not complete") break end
      month_values(string.format("c%02d", k))
      k = k + 1
    end
    call("SimSpeedPause")
    if not argval("stay") then leave_city() end
  end)
end)
