-- scenarios/diff/zone_res_matrix.lua: residential zones at each density against utilities and amenities.
--   One single-hypothesis case per cell of the matrix, each played a few months beside a road:
--   low/medium/high density with everything; low without water; low without power; medium with a park;
--   medium with a school; medium and low with the residential tax at 20 and 2 percent. Each month
--   compares the funds, population, demand, lot states and building counts.
-- Run: tools/sc4diff.py scenarios/diff/zone_res_matrix.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "zone_res_matrix.high_full", "zone_res_matrix.low_full", "zone_res_matrix.low_no_power", "zone_res_matrix.low_no_water", "zone_res_matrix.low_tax2", "zone_res_matrix.medium_full", "zone_res_matrix.medium_park", "zone_res_matrix.medium_school", "zone_res_matrix.medium_tax20" })

-- Layout: coal plant on 9..12 x 12..15, road x = 11 from z 16, the zone on x 12..15 (east side),
-- pipe at x = 13 with a water tower, park and school on the west side of the road.
local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".lots.R", lots_of(s, "R"))
  value(tag .. ".bld.R", count("Building", 12, 16, 15, 44))
  return s
end

local function run(opt, months)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  if opt.power ~= false then step_lot("coal", 9, 12, 0, "plant") end
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(opt.dens, 12, 16, 15, 44, "zone")
  if opt.water ~= false then
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
  end
  if opt.park then step_lot("park", 9, 24, 0, "park") end
  if opt.school then step_lot("school", 8, 20, 0, "school") end
  if opt.tax then step_taxes({ [0] = opt.tax, [1] = opt.tax, [2] = opt.tax }, "tax") end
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
  case("zone_res_matrix.low_full", function() run({ dens = 1 }, 4) end)
  case("zone_res_matrix.medium_full", function() run({ dens = 2 }, 4) end)
  case("zone_res_matrix.high_full", function() run({ dens = 3 }, 4) end)
  case("zone_res_matrix.low_no_water", function() run({ dens = 1, water = false }, 4) end)
  case("zone_res_matrix.low_no_power", function() run({ dens = 1, power = false }, 4) end)
  case("zone_res_matrix.medium_park", function() run({ dens = 2, park = true }, 4) end)
  case("zone_res_matrix.medium_school", function() run({ dens = 2, school = true }, 4) end)
  case("zone_res_matrix.medium_tax20", function() run({ dens = 2, tax = 20 }, 4) end)
  case("zone_res_matrix.low_tax2", function() run({ dens = 1, tax = 2 }, 4) end)
end)
