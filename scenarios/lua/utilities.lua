-- scenarios/lua/utilities.lua: the town the utilities scenarios (diff/utilities_power.lua,
-- utilities_water.lua, utilities_garbage.lua) share. Loaded with use("play") before it.
--
-- One road along x = 20 (z 4..44); residential 21..24 x 6..44 (east of the road), commercial
-- 16..19 x 6..22 and industrial 16..19 x 24..44 (west of it). Every zone has road access; what
-- reaches it as power, water or garbage service is the case's own business.

UT = { ROAD_X = 20 }

--- A fresh small Timbuktu tile, no budget guard (bonds would be a second thing to compare).
function ut_city(stage)
  PLAY.stage = stage
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.debt = true
  return true
end

--- Road and the three zones.
function ut_town()
  step_net("Road", UT.ROAD_X, 4, UT.ROAD_X, 44, "road")
  step_zone(1, 21, 6, 24, 44, "zoneR")
  step_zone(4, 16, 6, 19, 22, "zoneC")
  step_zone(8, 16, 24, 19, 44, "zoneI")
end

--- One game month and the player's view of the city.
function ut_month(tag)
  value("moved." .. tag, tostring(advance_month()))
  snapshot(tag)
end

--- `n` months after the placing, a snapshot of the placed state first.
function ut_run(n)
  snapshot("m00")
  local k = 1
  while k <= n do
    ut_month("m0" .. k)
    k = k + 1
  end
end

--- Buildings per zone kind, `value`d (growth is what power/water/garbage changes).
function ut_counts(tag)
  value(tag .. ".buildings.R", count("Building", 21, 6, 24, 44))
  value(tag .. ".buildings.C", count("Building", 16, 6, 19, 22))
  value(tag .. ".buildings.I", count("Building", 16, 24, 19, 44))
end
