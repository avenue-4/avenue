-- scenarios/diff/sim_d11_road_types.lua: the same residential + commercial + industrial strip served by
-- each road type, so the monthly traffic volume, congestion and commute figures of the snapshot
-- (and the population/lot states that depend on commute reachability) are compared per road type.
--   The traffic simulator moves trips along the network and every network type has its own trip
--   capacity per tile: a street carries the least, a road more, an avenue the most, and a one-way road
--   only carries trips in its own direction. A zone grows only when its trips can reach a
--   destination, so the capacity difference shows in the growth and in the traffic numbers.
-- Cases: street, road, avenue, one-way road (each 8 months, power and water on).
-- Run: tools/sc4diff.py scenarios/diff/sim_d11_road_types.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); every recorded case is gated.
original_gate({
  "sim_d11_road_types.street",
  "sim_d11_road_types.road",
  "sim_d11_road_types.avenue",
  "sim_d11_road_types.oneway",
})

local function months_run(n)
  local k = 1
  while k <= n do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    snapshot("m" .. k)
    value("m" .. k .. ".funds", play_funds())
    k = k + 1
  end
  return true
end


local function build(net, x1, x2)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net(net, 11, 16, 11, 50, "net")
  step_zone(1, x1, 16, x2, 30, "zone.res")
  step_zone(4, x1, 31, x2, 38, "zone.com")
  step_zone(8, 7, 16, 10, 40, "zone.ind")
  step_net("Pipe", x1 + 1, 15, x1 + 1, 40, "pipe")
  step_lot("tower", x1 + 1, 15, 0, "tower")
  return true
end

local function run(net, x1, x2)
  if not build(net, x1, x2) then return end
  snapshot("m0")
  value("m0.funds", play_funds())
  if not months_run(8) then return end
  leave_city()
end

main(function()
  case("sim_d11_road_types.street", function() run("Street", 12, 15) end)
  case("sim_d11_road_types.road", function() run("Road", 12, 15) end)
  case("sim_d11_road_types.avenue", function() run("Avenue", 13, 16) end)
  case("sim_d11_road_types.oneway", function() run("OneWayRoad", 12, 15) end)
end)
