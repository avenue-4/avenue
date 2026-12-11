-- scenarios/diff/sim_d2_shortage.lua: demand above supply.
--   one_tower: a large dense city on one water tower. The monthly pass floods the pipe network
--     outward from the source and adds up each building's consumption; it stops when the sum would
--     pass the supply, so the buildings reached last stay dry. A second tower and a third one added
--     later add their output to the same network.
--   conservation: the same city with the water conservation ordinance switched on in month 5. The
--     ordinance's effect multiplies every building's consumption, so the same supply reaches
--     further.
-- Run: tools/sc4diff.py scenarios/diff/sim_d2_shortage.lua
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
original_gate({ "sim_d2_shortage.one_tower", "sim_d2_shortage.conservation" })

local WATER_DEPT = "aa4014b4"

-- The water records of one dump that the snapshot does not keep: the plumbing totals (with the
-- demand), the watered grid, and the water department's budget and line items.
local function water_values(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".water", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".water", "dump unreadable")
    return
  end
  local items = 0
  for line in f:lines() do
    if string.find(line, "^sim plumbing ") then value(tag .. ".plumbing", line) end
    if string.find(line, "^grid water ") then value(tag .. ".grid", line) end
    if string.find(line, "^dept " .. WATER_DEPT) then value(tag .. ".dept", line) end
    if string.find(line, "^line " .. WATER_DEPT) then
      items = items + 1
      value(tag .. ".line" .. items, line)
    end
  end
  f:close()
end

local function look(tag)
  local s = snapshot(tag)
  water_values(tag)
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

-- Coal plant on 9..12 x 12..15, road x = 11 southwards, light industry x 7..10, residential
-- x 12..15. The cell (13, 15) touches the plant, so a water building there is powered.
local function base_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 40, "zone.I")
  return true
end

-- Three roads of high density residential zones fed by one pipe comb from the tower.
local function dense_city()
  if not play_new_city("Timbuktu", "small") then return false end
  PLAY.speed = argval("speed", "fast")
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 56, "road1")
  step_net("Road", 11, 16, 38, 16, "road0")
  step_net("Road", 20, 16, 20, 56, "road2")
  step_net("Road", 29, 16, 29, 56, "road3")
  step_net("Road", 38, 16, 38, 56, "road4")
  step_zone(8, 2, 16, 10, 56, "zone.I")
  step_zone(3, 12, 17, 19, 56, "zone.R1")
  step_zone(3, 21, 17, 28, 56, "zone.R2")
  step_zone(6, 30, 17, 37, 56, "zone.C")
  step_net("Pipe", 13, 15, 13, 56, "pipe1")
  step_net("Pipe", 13, 30, 36, 30, "pipe.cross")
  step_net("Pipe", 17, 17, 17, 56, "pipe2")
  step_net("Pipe", 23, 17, 23, 56, "pipe3")
  step_net("Pipe", 26, 17, 26, 56, "pipe4")
  step_net("Pipe", 33, 17, 33, 56, "pipe5")
  step_lot("tower", 13, 15, 0, "tower")
  return true
end

main(function()
  case("sim_d2_shortage.one_tower", function()
    if not dense_city() then return end
    look("m0")
    if not run_months(1, 8) then return end
    step_lot("tower", 14, 15, 0, "tower2")
    step_net("Pipe", 13, 15, 14, 15, "pipe.tower2")
    if not run_months(9, 10) then return end
    step_lot("tower", 15, 15, 0, "tower3")
    step_net("Pipe", 13, 15, 15, 15, "pipe.tower3")
    run_months(11, 12)
    leave_city()
  end)
  case("sim_d2_shortage.conservation", function()
    if not dense_city() then return end
    look("m0")
    if not run_months(1, 5) then return end
    step_ordinances({ tonumber("02bf1dfa", 16) }, true, "conservation")
    if not run_months(6, 8) then return end
    step_ordinances({ tonumber("02bf1dfa", 16) }, false, "conservation.off")
    run_months(9, 10)
    leave_city()
  end)
end)
