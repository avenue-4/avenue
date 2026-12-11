-- scenarios/diff/sim_d2_network.lua: the shape of the pipe network.
--   beside: the pipe runs next to the tower, not under it. The monthly flood starts on the water
--     building's own cell and follows pipe connections from there.
--   split_join: two separate pipe networks and one tower. The network without a source stays dry;
--     joining the two in month 4 lets the one tower's supply serve both.
--   split_sources: both networks have a tower; each is supplied only by the producers on it. Tower
--     B is demolished in month 5 and only B's side goes dry.
-- Run: tools/sc4diff.py scenarios/diff/sim_d2_network.lua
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
original_gate({ "sim_d2_network.beside", "sim_d2_network.split_join", "sim_d2_network.split_sources" })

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

-- Two residential strips with their own roads and their own pipes: A (x 12..15, pipe x = 13) and
-- B (x 21..24, pipe x = 22), both reached by power through the road at z = 16.
local function two_strips()
  if not base_city() then return false end
  step_net("Road", 11, 16, 20, 16, "road.link", 0)
  step_net("Road", 20, 16, 20, 44, "road.B")
  step_zone(1, 21, 18, 24, 44, "zone.RB")
  step_net("Pipe", 13, 15, 13, 44, "pipeA")
  step_net("Pipe", 22, 18, 22, 44, "pipeB")
  step_lot("tower", 13, 15, 0, "towerA")
  return true
end

main(function()
  case("sim_d2_network.beside", function()
    if not base_city() then return end
    step_net("Pipe", 14, 15, 14, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    run_months(1, 5)
    leave_city()
  end)
  case("sim_d2_network.split_join", function()
    if not two_strips() then return end
    look("m0")
    if not run_months(1, 4) then return end
    step_net("Pipe", 13, 30, 22, 30, "pipe.join")
    look("joined")
    run_months(5, 8)
    leave_city()
  end)
  case("sim_d2_network.split_sources", function()
    if not two_strips() then return end
    step_lot("tower", 22, 17, 0, "towerB")
    step_net("Pipe", 22, 17, 22, 18, "pipe.towerB")
    look("m0")
    if not run_months(1, 5) then return end
    step_demolish(22, 17, 22, 17, "demolish.towerB")
    look("cut")
    run_months(6, 8)
    leave_city()
  end)
end)
