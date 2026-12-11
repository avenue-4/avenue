-- scenarios/diff/sim_d5_industry.lua: dirty industry next to residential and its land value.
-- The pollution simulator keeps air, water and garbage grids and reads each building's pollution figures
-- from its exemplar when the building is added; the land value simulator adds a list of effect grids to
-- an intrinsic map (terrain, slope, altitude) into the total map. Whether and by how much industry
-- pollution lowers land value is not asserted here: the cases record pollution, land value and growth
-- month by month. Manufacturing and high-tech zones are compared; a zone only has buildings after the
-- first months, so early months show the bare zone and later months the buildings.
--   dirty: manufacturing zone x 7..10 touching the road, residential on the other side.
--   clean: the same layout with high-tech industry.
--   none: no industry at all, with the plant, as the baseline.
-- Run: tools/sc4diff.py scenarios/diff/sim_d5_industry.lua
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
original_gate({ "sim_d5_industry.dirty", "sim_d5_industry.clean", "sim_d5_industry.none" })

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
  case("sim_d5_industry.dirty", function()
    if not base_city(true) then return end
    step_zone(8, 7, 16, 10, 40, "zone.I")
    look("m0")
    run_months(1, 10)
    leave_city()
  end)
  case("sim_d5_industry.clean", function()
    if not base_city(true) then return end
    step_zone(9, 7, 16, 10, 40, "zone.I")
    look("m0")
    run_months(1, 10)
    leave_city()
  end)
  case("sim_d5_industry.none", function()
    if not base_city(true) then return end
    look("m0")
    run_months(1, 10)
    leave_city()
  end)
end)
