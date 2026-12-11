-- scenarios/diff/sim_d1_funding.lua: the power department's funding against plant output.
-- The power budget has a funding percentage; a response curve turns it into an output factor
-- that scales every plant's production (and the poles' upkeep), and the plants' wear and age run
-- against it. Cuts cost less money and give less power. Cases:
--   coal_cut: a coal plant at full funding for three months, then 50% for three, 0% for three
--     and back to 100% for three; production, powered counts and funds are compared each month;
--   gas_underfunded: a gas plant funded at 30% from the first day;
--   gas_overfunded: the same plant at 100% (the default is the department's own) for contrast
--     with a month-by-month run on both plants' funds.
-- Run: tools/sc4diff.py scenarios/diff/sim_d1_funding.lua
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
original_gate({ "sim_d1_funding.coal_cut", "sim_d1_funding.gas_underfunded", "sim_d1_funding.gas_overfunded" })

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

local function fund(fraction, tag)
  step_funding({ POWER_DEPT }, fraction, tag)
end

main(function()
  case("sim_d1_funding.coal_cut", function()
    if not city_with_zones() then return end
    step_lot("coal", 9, 12, 0, "plant")
    zones(true)
    look("m0")
    if not run_months(1, 3) then return end
    fund(0.5, "half")
    if not run_months(4, 6) then return end
    fund(0.0, "zero")
    if not run_months(7, 9) then return end
    fund(1.0, "full")
    run_months(10, 12)
    leave_city()
  end)
  case("sim_d1_funding.gas_underfunded", function()
    if not city_with_zones() then return end
    step_lot("gas", 9, 12, 0, "plant")
    zones(true)
    fund(0.3, "low")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d1_funding.gas_overfunded", function()
    if not city_with_zones() then return end
    step_lot("gas", 9, 12, 0, "plant")
    zones(true)
    fund(1.0, "full")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
end)
