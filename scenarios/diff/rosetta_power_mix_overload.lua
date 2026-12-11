-- scenarios/diff/rosetta_power_mix_overload.lua: more than one kind of power plant on one grid, and a grid whose
--   demand outgrows what is left of it. The power simulator sums every connected plant's output against the
--   consumption of the powered buildings; the mix decides when the town falls into shortage.
--   coal_with_wind_assist: a coal plant and a wind turbine feeding the same zones from the first day;
--   wind_farm_then_gas: four turbines feed high-density homes and industry (shortage expected as they grow), then a
--     natural gas plant joins the grid in month 3;
--   coal_removed_wind_left: a coal plant plus four turbines for three months, then the coal plant is demolished
--     and only the turbines' output is left for the grown town (a partial brownout, not a blackout);
--   gas_dense_overload: one natural gas plant under high-density residential and commercial blocks with water.
--   Each month records the snapshot (production, consumption, plants, powered/unpowered, lots by state), the funds
--   and the power department's dump record.
-- Not gated yet: the original's recording (tools/sc4record.py, two runs) comes first, then original_gate.
-- Run: tools/sc4diff.py scenarios/diff/rosetta_power_mix_overload.lua
-- sc4test: timeout 900
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

local POWER_DEPT = "8910bc8a"

-- The power department's dump record and its line items.
local function power_dept(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return end
  local f = io.open(path, "r")
  if not f then return end
  local n = 0
  for line in f:lines() do
    if string.find(line, "^dept " .. POWER_DEPT) then value(tag .. ".dept", line) end
    if string.find(line, "^line " .. POWER_DEPT) then
      n = n + 1
      value(tag .. ".line" .. n, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  if s then
    value(tag .. ".margin", snapnum(s, "power_prod") - snapnum(s, "power_cons"))
    expect(snapnum(s, "power_cons") >= 0, tag .. ": negative consumption")
  end
  power_dept(tag)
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

local function fresh()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  PLAY.debt = false
  PLAY.snaps, PLAY.last = {}, nil
  return true
end

-- Road x = 11 southwards from z = 16, homes of `rdensity` east of it, light industry west of it.
local function zones(rdensity)
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(rdensity, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
end

local function water()
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
end

-- Four wind turbines (2x1 each) stacked at x = 14..15, z = 12..15: the last touches the homes at z = 16.
local function wind_farm()
  local z = 12
  while z <= 15 do
    step_lot("wind", 14, z, 0, "wind." .. z)
    z = z + 1
  end
end

main(function()
  case("rosetta_power_mix_overload.coal_with_wind_assist", function()
    if not fresh() then return end
    step_lot("wind", 14, 15, 0, "wind")
    step_lot("coal", 9, 12, 0, "coal")
    zones(1)
    look("m0")
    if not run_months(1, 6) then return end
    expect(snapnum(PLAY.snaps[2], "power_prod") > 0, "no production in the first month with two plants (snapshot m1)")
    leave_city()
  end)

  case("rosetta_power_mix_overload.wind_farm_then_gas", function()
    if not fresh() then return end
    wind_farm()
    zones(3)
    water()
    look("m0")
    if not run_months(1, 3) then return end
    local wind_only = snapnum(PLAY.last, "power_prod")
    step_lot("gas", 9, 12, 0, "gas")
    look("gas")
    if not run_months(4, 7) then return end
    expect(snapnum(PLAY.last, "power_prod") > wind_only, "the gas plant added no production to the turbines'")
    leave_city()
  end)

  case("rosetta_power_mix_overload.coal_removed_wind_left", function()
    if not fresh() then return end
    wind_farm()
    step_lot("coal", 9, 12, 0, "coal")
    zones(2)
    water()
    look("m0")
    if not run_months(1, 3) then return end
    local with_coal = snapnum(PLAY.last, "power_prod")
    expect(step_demolish(9, 12, 12, 15, "demolish.coal"), "Demolish of the coal plant")
    look("removed")
    if not run_months(4, 7) then return end
    expect(snapnum(PLAY.last, "power_prod") < with_coal, "the production did not fall without the coal plant")
    leave_city()
  end)

  case("rosetta_power_mix_overload.gas_dense_overload", function()
    if not fresh() then return end
    step_lot("gas", 9, 12, 0, "gas")
    zones(3)
    step_net("Road", 20, 16, 20, 50, "road2")
    step_zone(6, 16, 16, 19, 44, "zone.C")
    water()
    look("m0")
    if not run_months(1, 8) then return end
    expect(snapnum(PLAY.last, "power_prod") > 0, "the gas plant produced nothing")
    leave_city()
  end)
end)
