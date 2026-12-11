-- scenarios/diff/sim_d12_rail.lua: passenger rail stations with a rail line.
--   A passenger rail station next to a rail line is a transit stop for trains: the original's
--   traffic simulator lets commuters trip by train when the station touches both a rail line and
--   a road, and charges the station's upkeep to the transit budget. The cases compare a rail line
--   alone (no upkeep for stations, rail tiles only), a station with its rail line, a station joined
--   to the town road by a connecting street (trips can start and end there), and a freight station
--   (cargo only, not a commuter stop) over 8 months.
--   Compared: funds, department ideal funding and expenses, population, demand, lots.
-- Run: tools/sc4diff.py scenarios/diff/sim_d12_rail.lua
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
  "sim_d12_rail.line_only",
  "sim_d12_rail.station",
  "sim_d12_rail.station_with_street",
  "sim_d12_rail.freight",
})

-- The town every case starts from: coal plant on 9..12 x 12..15, a road running south from z = 16
-- at x = 11, a residential zone to the east, an industrial zone to the west, and a water tower
-- with its pipe. A branch road along z = 48 leads east for the transit sites.
local function town()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_net("Road", 12, 48, 30, 48, "branch")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

-- The department table of the dump: total ideal funding and total expenses of every department,
-- so a transit building's budget line shows up in the sums.
local function dept_sums()
  local ideal, exp = 0, 0
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then return ideal, exp end
  local f = io.open(path, "r")
  if not f then return ideal, exp end
  for line in f:lines() do
    local _, _, k, i, e = string.find(line, "^dept (%x+) .- ideal=(%S+) expenses=(%S+)")
    if k then
      ideal = ideal + (tonumber(i) or 0)
      exp = exp + (tonumber(e) or 0)
    end
  end
  f:close()
  return ideal, exp
end

local function sample(tag)
  local s = snapshot(tag)
  value(tag .. ".funds", play_funds())
  local i, e = dept_sums()
  value(tag .. ".dept.ideal", i)
  value(tag .. ".dept.expenses", e)
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".buildings.I", count("Building", 7, 16, 10, 40))
  value(tag .. ".buildings.transit", count("Building", 12, 45, 30, 62))
  return s
end

local function run_months(months)
  sample("m0")
  local k = 1
  while k <= months do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    sample("m" .. k)
    k = k + 1
  end
  return true
end

-- A rail line along z = 56 from x = 12 to 30, the station 2x3 sits right above it (z 53..55).
local function rail_line()
  step_net("Rail", 12, 56, 30, 56, "rail")
end

main(function()
  case("sim_d12_rail.line_only", function()
    if not town() then return end
    rail_line()
    if run_months(8) then leave_city() end
  end)
  case("sim_d12_rail.station", function()
    if not town() then return end
    rail_line()
    step_lot("rail_station", 16, 53, 0, "station")
    if run_months(8) then leave_city() end
  end)
  case("sim_d12_rail.station_with_street", function()
    if not town() then return end
    rail_line()
    step_net("Road", 11, 51, 11, 56, "link.south")
    step_net("Road", 12, 52, 20, 52, "link.east")
    step_lot("rail_station", 16, 53, 0, "station")
    if run_months(8) then leave_city() end
  end)
  case("sim_d12_rail.freight", function()
    if not town() then return end
    rail_line()
    step_lot("freight_station", 16, 53, 0, "freight")
    if run_months(8) then leave_city() end
  end)
end)
