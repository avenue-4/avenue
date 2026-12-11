-- scenarios/diff/sim_d5_landfill.lua: landfill zones, garbage and land value.
-- The pollution simulator tracks garbage (a garbage grid, a garbage supply, active landfill cells and a
-- recycling centre effect that it recomputes) next to its air and water grids. These cases record how a
-- landfill zone and a recycling centre next to a residential zone move pollution, garbage, land value
-- and growth month by month; the direction of each effect is not asserted.
--   near: landfill zone x 7..10 z 16..30 right beside the residential zone.
--   removed: the same landfill, demolished after month 4, to see what happens after removal.
--   recycling: the landfill plus a recycling centre lot.
-- Run: tools/sc4diff.py scenarios/diff/sim_d5_landfill.lua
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
original_gate({ "sim_d5_landfill.near", "sim_d5_landfill.removed", "sim_d5_landfill.recycling" })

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
  case("sim_d5_landfill.near", function()
    if not base_city(true) then return end
    step_zone(14, 7, 16, 10, 30, "zone.landfill")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d5_landfill.removed", function()
    if not base_city(true) then return end
    step_zone(14, 7, 16, 10, 30, "zone.landfill")
    look("m0")
    if not run_months(1, 4) then return end
    step_demolish(7, 16, 10, 30, "demolish.landfill")
    look("cleared")
    run_months(5, 8)
    leave_city()
  end)
  case("sim_d5_landfill.recycling", function()
    if not base_city(true) then return end
    step_zone(14, 7, 16, 10, 30, "zone.landfill")
    step_lot("recycling", 7, 34, 0, "recycling")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
end)
