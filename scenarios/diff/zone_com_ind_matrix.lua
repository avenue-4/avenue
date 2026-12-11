-- scenarios/diff/zone_com_ind_matrix.lua: commercial and industrial zones at each density.
--   Commercial (4 low, 5 medium, 6 high) and industrial (7 agriculture, 8 light, 9 high-tech) zones
--   beside a road, with a residential zone across the road that supplies customers and workers.
--   Single-hypothesis variants: no water, no road (the zone is not on a street), a park nearby.
--   Each month compares the funds, jobs-side lot states, building counts and demand.
-- Run: tools/sc4diff.py scenarios/diff/zone_com_ind_matrix.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "zone_com_ind_matrix.com_high", "zone_com_ind_matrix.com_low", "zone_com_ind_matrix.com_medium", "zone_com_ind_matrix.com_no_water", "zone_com_ind_matrix.com_park", "zone_com_ind_matrix.ind_agriculture", "zone_com_ind_matrix.ind_high_tech", "zone_com_ind_matrix.ind_medium", "zone_com_ind_matrix.ind_no_road" })

-- Layout: coal plant on 9..12 x 12..15, road x = 11 from z 16, `kind` zone on x 12..15 (east),
-- residential (the same density index) on x 7..10 (west); opt.water adds pipe and tower on the east;
-- opt.off moves the east zone to x 20..23, away from any road.
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".lots.C", lots_of(s, "C"))
  value(tag .. ".lots.I", lots_of(s, "I"))
  value(tag .. ".bld.east", count("Building", 12, 16, 23, 44))
  value(tag .. ".bld.west", count("Building", 7, 16, 10, 44))
  return s
end

local function run(opt, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(opt.res or 2, 7, 16, 10, 44, "zone.res")
  if opt.off then
    step_zone(opt.kind, 20, 16, 23, 44, "zone.east")
  else
    step_zone(opt.kind, 12, 16, 15, 44, "zone.east")
  end
  if opt.water ~= false then
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
  end
  if opt.park then step_lot("park", 16, 24, 0, "park") end
  look("m0")
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return
    end
    look("m" .. k)
    k = k + 1
  end
  leave_city()
end

main(function()
  case("zone_com_ind_matrix.com_low", function() run({ kind = 4, res = 1 }, 4) end)
  case("zone_com_ind_matrix.com_medium", function() run({ kind = 5, res = 2 }, 4) end)
  case("zone_com_ind_matrix.com_high", function() run({ kind = 6, res = 3 }, 4) end)
  case("zone_com_ind_matrix.ind_agriculture", function() run({ kind = 7 }, 4) end)
  case("zone_com_ind_matrix.ind_medium", function() run({ kind = 8 }, 4) end)
  case("zone_com_ind_matrix.ind_high_tech", function() run({ kind = 9 }, 4) end)
  case("zone_com_ind_matrix.com_no_water", function() run({ kind = 4, res = 1, water = false }, 4) end)
  case("zone_com_ind_matrix.ind_no_road", function() run({ kind = 8, off = true }, 4) end)
  case("zone_com_ind_matrix.com_park", function() run({ kind = 4, res = 1, park = true }, 4) end)
end)
