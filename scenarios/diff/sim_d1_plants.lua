-- scenarios/diff/sim_d1_plants.lua: what each kind of power plant gives a growing city.
-- Every plant has its own nominal output, and the power simulator adds the output of all plants
-- (scaled by the plant's funding, age and wear) into the city's production, then spends it on the
-- consumption of the powered buildings. A plant powers the buildings that touch it directly and
-- everything connected to them, so each case puts one plant on the row z 12..15, a road and
-- residential and industrial zones touching it, and compares production, consumption, powered and
-- unpowered counts and funds month by month as the city grows:
--   coal, oil, gas: the three 4x4 fuel plants (different output, cost and pollution);
--   wind: eight small turbines side by side, whose output is a small fraction of a fuel plant;
--   solar: the 6x6 solar plant, whose output depends on the plant being sunlit.
-- Run: tools/sc4diff.py scenarios/diff/sim_d1_plants.lua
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
  "sim_d1_plants.coal",
  "sim_d1_plants.oil",
  "sim_d1_plants.gas",
  "sim_d1_plants.wind",
  "sim_d1_plants.solar",
})

local POWER_DEPT = tonumber("8910bc8a", 16)

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Roads and zones shared by every case: road x = 11 from z 16 southwards, residential x 12..15
-- and light industry x 7..10 beside it, both touching the row z = 15 where a plant sits.
local function city_with_zones(with_industry)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  return true
end

local function zones(ind)
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  if ind then step_zone(8, 7, 16, 10, 40, "zone.I") end
end

local function plant_case(role, x, z, months)
  if not city_with_zones() then return end
  step_lot(role, x, z, 0, "plant")
  zones(true)
  look("m0")
  run_months(1, months)
  leave_city()
end

main(function()
  case("sim_d1_plants.coal", function() plant_case("coal", 9, 12, 12) end)
  case("sim_d1_plants.oil", function() plant_case("oil", 9, 12, 8) end)
  case("sim_d1_plants.gas", function() plant_case("gas", 9, 12, 8) end)
  case("sim_d1_plants.wind", function()
    if not city_with_zones() then return end
    local x = 12
    while x <= 14 do
      local z = 12
      while z <= 15 do
        step_lot("wind", x, z, 0, "wind." .. x .. "." .. z)
        z = z + 1
      end
      x = x + 2
    end
    zones(true)
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d1_plants.solar", function() plant_case("solar", 9, 10, 8) end)
end)
