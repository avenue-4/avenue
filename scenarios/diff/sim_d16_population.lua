-- scenarios/diff/sim_d16_population.lua: population per lot as the city fills.
-- In the original every residential building holds a number of residents set by its lot size and
-- density; each month the simulator moves residents in or out against the residential demand
-- (population change is capped per step and follows the demand), and buildings only appear on zoned
-- cells that have road, power and enough demand. These cases compare, per month, the population
-- and the number of residential buildings, so a lot with the wrong capacity or a growth step with
-- the wrong cap shows as a different population on the same month.
--   full_strip     a long medium density strip next to the road (many lots, steady growth).
--   one_block      a small 4x4 block only (few lots: population is bounded by the block).
--   mixed_density  low density in the north half and high density in the south half of the strip.
--   long_run       the full strip run for 12 months to reach the demand limit.
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt).
original_gate({
  "sim_d16_population.full_strip",
  "sim_d16_population.long_run",
  "sim_d16_population.mixed_density",
  "sim_d16_population.one_block",
})

local COAL = tonumber("02000002", 16)

-- The values compared every month: residents, the three residential demands, quality grids, money.
local function month_values(tag)
  local s = snapshot(tag)
  value(tag .. ".pop", snapnum(s, "pop"))
  value(tag .. ".dR1", snapnum(s, "dR1"))
  value(tag .. ".dR2", snapnum(s, "dR2"))
  value(tag .. ".dR3", snapnum(s, "dR3"))
  value(tag .. ".eq", snapnum(s, "eq"))
  value(tag .. ".hq", snapnum(s, "hq"))
  value(tag .. ".le", snapnum(s, "le"))
  value(tag .. ".landvalue", snapnum(s, "landvalue"))
  value(tag .. ".crime", snapnum(s, "crime"))
  value(tag .. ".funds", snapnum(s, "funds"))
  value(tag .. ".month_income", snapnum(s, "month_income"))
  value(tag .. ".month_expense", snapnum(s, "month_expense"))
  value(tag .. ".buildings.R", count("Building", 12, 6, 15, 40))
  return s
end

local function run_months(first, last)
  local k = first
  while k <= last do
    if not advance_month() then note("month " .. k .. " did not complete") return false end
    month_values(string.format("m%02d", k))
    k = k + 1
  end
  return true
end

local function build_road()
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
end

local function play(name, plan, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_road()
    plan()
    month_values("m00")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  play("sim_d16_population.full_strip", function() step_zone(2, 12, 6, 15, 40, "zoneR") end, 10)
  play("sim_d16_population.one_block", function() step_zone(2, 12, 6, 15, 9, "zoneR") end, 8)
  play("sim_d16_population.mixed_density", function()
    step_zone(1, 12, 6, 15, 22, "zoneLow")
    step_zone(3, 12, 23, 15, 40, "zoneHigh")
  end, 10)
  play("sim_d16_population.long_run", function() step_zone(2, 12, 6, 15, 40, "zoneR") end, 12)
end)
