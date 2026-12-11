-- scenarios/diff/sim_d18_park_mix.lua: how many parks, and where, over a longer run.
-- Effects from several parks add into the land value total map, and the park manager runs once a month
-- (it compares the parks' funding with its tuned level and may trigger events), so a dense belt of parks
-- is compared with a single one and with parks placed far from the homes. Ten months each, recording the
-- land value record, demand, population, crime, funds and the mayor-rating-related snapshot fields.
--   belt: six small parks every 6 rows along x 16.
--   both_sides: a 2x2 park on the east edge and a plaza on the west side of the road.
--   far: a park about 14 cells east of the zone, outside its likely reach.
-- Run: tools/sc4diff.py scenarios/diff/sim_d18_park_mix.lua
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
original_gate({ "sim_d18_park_mix.belt", "sim_d18_park_mix.both_sides", "sim_d18_park_mix.far" })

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
  run_case("sim_d18_park_mix.belt", 10, function()
    local z = 17
    while z <= 42 do
      step_lot("park_small", 16, z, 0, "park" .. z)
      z = z + 5
    end
  end)
  run_case("sim_d18_park_mix.both_sides", 10, function()
    step_lot("park", 16, 24, 0, "park")
    step_lot("plaza", 8, 30, 0, "plaza")
  end)
  run_case("sim_d18_park_mix.far", 10, function()
    step_lot("park", 30, 28, 0, "park")
  end)
end)
