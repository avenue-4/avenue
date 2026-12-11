-- scenarios/diff/sim_d16_wealth.lua: low, medium and high wealth residents.
-- The original's residential simulator tracks three wealth classes (R$, R$$, R$$$) with a separate
-- demand, tax rate and proximity map each; a new house is picked for the wealth class whose demand is
-- highest, and the residents who move in follow the building's wealth. Which class a zone ends up with
-- therefore depends on the three demands, and the demands depend on the tax rate of each class. These
-- cases play the same town with a different residential density and different per-wealth taxes, and
-- compare every month the population, the three residential demands, land value and the money.
--   low_density_cheap    low density zone, every tax at 3 percent: demand stays high for all classes.
--   high_density_default high density zone with the default taxes (the baseline for the wealth split).
--   rich_taxed           medium density, only the high wealth tax raised: its demand falls first.
--   poor_taxed           medium density, only the low wealth tax raised: the low class demand falls.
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
  "sim_d16_wealth.high_density_default",
  "sim_d16_wealth.low_density_cheap",
  "sim_d16_wealth.poor_taxed",
  "sim_d16_wealth.rich_taxed",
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

-- Plan: coal plant, road x=11, residential zone 12..15 of the given density, a second road x=21.
local function build_town(zone)
  step_lot("coal", 7, 2, 0, "plant")
  step_net("Road", 11, 6, 11, 40, "road")
  step_net("Road", 21, 6, 21, 40, "road2")
  step_zone(zone, 12, 6, 15, 40, "zoneR")
end

local function play(name, zone, rates, months)
  case(name, function()
    if not play_new_city(argval("region", "Timbuktu"), "small") then return end
    PLAY.speed = argval("speed", "fast")
    build_town(zone)
    if rates then step_taxes(rates, "taxes") end
    month_values("m00")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  play("sim_d16_wealth.low_density_cheap", 1, { all = 3 }, 10)
  play("sim_d16_wealth.high_density_default", 3, nil, 10)
  play("sim_d16_wealth.rich_taxed", 2, { [2] = 15 }, 10)
  play("sim_d16_wealth.poor_taxed", 2, { [0] = 15 }, 10)
end)
