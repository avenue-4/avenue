-- scenarios/diff/sim_d18_park_sizes.lua: park size next to residents, land value and demand.
-- The aura simulator turns each park-like lot into an effect grid whose strength and reach come from the
-- lot's own exemplar properties, so a bigger park (or the same park next to more homes) must move the
-- average land value and the residential demand by a different amount than a small one. The cases place
-- one park size at a time along the east edge of the residential zone (x 16) and record the land value
-- record, the snapshot (demand, population, mayor rating inputs) and funds for 6 months.
--   park_1x1: one flower garden.   park_2x2: one 2x2 greens.   park_3x3: one 3x3 greens.
--   park_baseball: a 3x3 baseball field (a sport park, a different effect than greens).
-- Run: tools/sc4diff.py scenarios/diff/sim_d18_park_sizes.lua
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")

-- Gate (prelude original_gate): every case compares its values with the original's recording
-- (evidence/original-snapshots/<case>.txt); each one, and every case before it, matches it.
original_gate({
  "sim_d18_park_sizes.park_1x1",
  "sim_d18_park_sizes.park_2x2",
  "sim_d18_park_sizes.park_3x3",
  "sim_d18_park_sizes.park_baseball",
})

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

-- Coal plant powers the residential zone x 12..15 z 16..44 through the road x = 11.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  return true
end

local function run_case(name, months, setup)
  case(name, function()
    if not base_city() then return end
    if setup then setup() end
    look("m0")
    run_months(1, months)
    leave_city()
  end)
end

main(function()
  run_case("sim_d18_park_sizes.park_1x1", 6, function() step_lot("park_small", 16, 28, 0, "park") end)
  run_case("sim_d18_park_sizes.park_2x2", 6, function() step_lot("park", 16, 28, 0, "park") end)
  run_case("sim_d18_park_sizes.park_3x3", 6, function() step_lot("PZ3x3_ParkGreens3", 16, 28, 0, "park") end)
  run_case("sim_d18_park_sizes.park_baseball", 6, function() step_lot("PZ3x3_ParkBaseBall1", 16, 28, 0, "park") end)
end)
