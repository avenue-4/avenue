-- scenarios/regress/sat_16_garbage_landfill_incinerator_balance.lua: a landfill zone, a recycling center and a waste-to-energy
-- plant as the town's answers to its garbage: what each costs every month and what it does to the people, the land value
-- and the pollution around it.
--   pairs of towns, each run for six months and read at the end of months 1 and 6 (a plant at 9,12, road x = 11 from
--   z 16, homes x 12..15 z 16..44; the garbage services differ):
--     landfill_zone_costs_upkeep_and_lowers_land_value: no garbage service against a landfill zone beside the homes;
--     recycling_center_adds_its_upkeep_and_people: that landfill alone against the landfill with a recycling center;
--     waste_to_energy_costs_and_burns_nothing_alone: the coal plant against a waste-to-energy plant in its place;
--     landfill_with_industry: a town with industry against the same town with the landfill zone.
-- Behaviour: a landfill zone adds a fixed monthly garbage expense (300) and lowers the homes' land value and
--   population by the pollution it spreads; a recycling center adds its own fixed upkeep (350) and the town it serves
--   grows more people than with the landfill alone; a waste-to-energy plant costs a large upkeep, produces no power
--   while there is no garbage to burn, so a town powered only by it stays empty. A landfill changes the pollution grids.
-- Why: the layouts are those of diff/sim_d5_landfill.lua and diff/sim_d5_plants.lua, which the original game recorded
--   twice (evidence/original-snapshots/sim_d5_landfill.near.txt, .recycling.txt, sim_d5_plants.wte.txt): month 1 expense
--   559 for the landfill, 909 with the recycling center (350 more) and 1009 for the waste-to-energy plant, with no power
--   production (0) and no people there in month 6, all agree with the values here; the original also has more people
--   with the recycling center (176) than with the landfill alone (134). The exact month 1 upkeep differences and the
--   orderings are checked, not the original's pollution grids. The month 6 difference is left to the diff suite: the
--   original's is 348 and the port's 349.
-- Port only (expense, population, land value and the pollution grids are read from the state dump).
-- Run: cargo test --release -p av-test --test scenarios -- regress.sat_16
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local NEED = "port only: expense, population, land value and pollution are read from the state dump"

-- One town with `plant` at 9,12, a road and homes; `setup` adds its garbage services; returns what the dump reads at
-- the end of month 1 and month 6, or nil.
local function town(tag, plant, setup)
  if not play_new_city("Timbuktu", "small") then return nil end
  PLAY.speed = argval("speed", "fast")
  step_lot(plant, 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  setup()
  local res = {}
  local k = 1
  while k <= 6 do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return nil
    end
    if k == 1 or k == 6 then
      local s = snapshot(tag .. ".m" .. k)
      if not s then return nil end
      local r = {}
      r.exp = snapnum(s, "month_expense")
      r.pop = snapnum(s, "pop")
      r.lv = snapnum(s, "landvalue")
      r.power = snapnum(s, "power_prod")
      r.lots = snapnum(s, "lots_X_s3") + snapnum(s, "lots_X_s1")
      r.pol = tostring(s.grid_pollution0) .. "/" .. tostring(s.grid_pollution1) .. "/" .. tostring(s.grid_pollution2)
      res[k] = r
    end
    k = k + 1
  end
  leave_city()
  return res
end

local function landfill() step_zone(14, 7, 16, 10, 30, "zone.landfill") end
local function nothing() end

main(function()
  case("regress.sat_16_garbage_landfill_incinerator_balance.landfill_zone_costs_upkeep_and_lowers_land_value", function()
    if not port_has("dump") then return skip(NEED) end
    local bare = town("bare", "coal", nothing)
    local lf = town("landfill", "coal", landfill)
    if not (bare and lf) then return end
    expect_eq(lf[1].exp, 559, "month 1 expense with the landfill zone")
    expect_eq(lf[1].exp - bare[1].exp, 300, "the landfill zone's monthly upkeep in month 1")
    expect_eq(lf[6].exp - bare[6].exp, 325, "the landfill zone's expense above the bare town in month 6")
    expect(bare[6].pop > 0, "nobody lives in the town with no landfill")
    expect(bare[6].pop > lf[6].pop, "people with no landfill " .. bare[6].pop .. ", with it " .. lf[6].pop)
    expect(bare[6].lv > lf[6].lv, "land value with no landfill " .. bare[6].lv .. ", with it " .. lf[6].lv)
    expect(bare[1].pol ~= lf[1].pol, "the landfill left the pollution grids unchanged in month 1")
    expect(bare[6].pol ~= lf[6].pol, "the landfill left the pollution grids unchanged in month 6")
  end)

  case("regress.sat_16_garbage_landfill_incinerator_balance.recycling_center_adds_its_upkeep_and_people", function()
    if not port_has("dump") then return skip(NEED) end
    local lf = town("landfill", "coal", landfill)
    local rc = town("recycling", "coal", function() landfill(); step_lot("recycling", 7, 34, 0, "recycling") end)
    if not (lf and rc) then return end
    expect_eq(rc[1].exp, 909, "month 1 expense with the recycling center")
    expect_eq(rc[1].exp - lf[1].exp, 350, "the recycling center's upkeep in month 1")
    expect_eq(rc[6].lots, lf[6].lots + 1, "the recycling center stands as one more lot")
    expect(rc[6].pop > lf[6].pop, "people with the recycling center " .. rc[6].pop .. ", landfill alone " .. lf[6].pop)
    expect(rc[1].pol ~= lf[1].pol, "the recycling center left the pollution grids unchanged")
  end)

  case("regress.sat_16_garbage_landfill_incinerator_balance.waste_to_energy_costs_and_burns_nothing_alone", function()
    if not port_has("dump") then return skip(NEED) end
    local coal = town("coal", "coal", nothing)
    local wte = town("wte", "wte", nothing)
    if not (coal and wte) then return end
    expect_eq(wte[1].exp, 1009, "month 1 expense of the waste-to-energy plant")
    expect_eq(wte[6].exp, 1009, "month 6 expense of the waste-to-energy plant")
    expect_eq(wte[1].power, 0, "power produced by the waste-to-energy plant with no garbage to burn")
    expect_eq(wte[6].power, 0, "power produced by the waste-to-energy plant in month 6")
    expect_eq(wte[6].pop, 0, "people in a town powered only by the waste-to-energy plant")
    expect(coal[1].power > 5000, "the coal plant produces " .. coal[1].power)
    expect(coal[6].pop > 0, "nobody lives in the coal-powered town")
    expect(wte[1].exp > coal[1].exp * 3, "the waste-to-energy plant " .. wte[1].exp .. " is not far above the coal plant " .. coal[1].exp)
    expect_eq(wte[1].lots, 1, "the waste-to-energy plant stands")
  end)

  case("regress.sat_16_garbage_landfill_incinerator_balance.landfill_with_industry", function()
    if not port_has("dump") then return skip(NEED) end
    local function industry() step_zone(8, 7, 32, 10, 44, "zone.I") end
    local plain = town("industry", "coal", industry)
    local lf = town("industry_landfill", "coal", function() industry(); landfill() end)
    if not (plain and lf) then return end
    expect_eq(lf[1].exp - plain[1].exp, 300, "the landfill zone's upkeep next to industry, month 1")
    expect(plain[6].pop > 0, "nobody lives in the town with industry")
    expect(plain[6].pop > lf[6].pop, "people with no landfill " .. plain[6].pop .. ", with it " .. lf[6].pop)
    expect(plain[6].lv > lf[6].lv, "land value with no landfill " .. plain[6].lv .. ", with it " .. lf[6].lv)
    expect(plain[1].pol ~= lf[1].pol, "the landfill left the pollution grids unchanged next to industry")
  end)
end)
