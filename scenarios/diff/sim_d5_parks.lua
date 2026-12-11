-- scenarios/diff/sim_d5_parks.lua: what parks do to land value around residential.
-- The land value simulator builds a total map from an intrinsic map (terrain, slope, altitude) plus a
-- list of effect grids; which grids a park contributes to and how much is not asserted here. The cases
-- record the average land value and growth of the residential zone month by month with and without parks.
--   control: the residential zone and its power only; the baseline average and growth.
--   small_parks: three small flower gardens along the east edge of the zone (x 16, every 8 rows).
--   big_parks: a row of 2x2 greens and a plaza along the same edge, plus a 3x3 flower park.
-- Run: tools/sc4diff.py scenarios/diff/sim_d5_parks.lua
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
original_gate({ "sim_d5_parks.control", "sim_d5_parks.small_parks", "sim_d5_parks.big_parks" })

-- The land value record of the dump, as the dump writes it (the average and what comes with it).
local function lv_line(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".lv", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".lv", "dump unreadable")
    return
  end
  for line in f:lines() do
    if string.find(line, "^sim landvalue ") then value(tag .. ".lv", line) end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  lv_line(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".buildings.R", count("Building", 12, 16, 15, 44))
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

-- Coal plant on 9..12 x 12..15 powers the residential zone x 12..15 z 16..44 through the road
-- x = 11. A case adds its own neighbours after this.
local function base_city(with_plant)
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  if with_plant then step_lot("coal", 9, 12, 0, "plant") end
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  return true
end

main(function()
  case("sim_d5_parks.control", function()
    if not base_city(true) then return end
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d5_parks.small_parks", function()
    if not base_city(true) then return end
    step_lot("park_small", 16, 20, 0, "park1")
    step_lot("park_small", 16, 28, 0, "park2")
    step_lot("park_small", 16, 36, 0, "park3")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d5_parks.big_parks", function()
    if not base_city(true) then return end
    step_lot("park", 16, 18, 0, "park1")
    step_lot("plaza", 16, 22, 0, "plaza")
    step_lot("park", 16, 26, 0, "park2")
    step_lot("ParkFlowerGarden3", 16, 30, 0, "park3")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
end)
