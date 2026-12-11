-- scenarios/diff/sim_d2_funding.lua: the water department's funding.
--   half: funding cut to 50% in month 3. Every producer's output is its nominal output times a
--     curve of the funding, so capacity and the department's expenses fall; underfunded pipes also
--     become distressed month by month, a share of all pipes that moves gradually toward the level
--     the funding calls for.
--   zero_restore: funding cut to 0% in month 3 and restored to 100% in month 6: output and watered
--     buildings fall at the next monthly pass and come back after the restore.
-- Run: tools/sc4diff.py scenarios/diff/sim_d2_funding.lua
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
original_gate({ "sim_d2_funding.half", "sim_d2_funding.zero_restore" })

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

local function fund_water(fraction, tag)
  step_funding({ tonumber(WATER_DEPT, 16) }, fraction, tag)
end

local function watered_city()
  if not base_city() then return false end
  step_net("Pipe", 13, 15, 13, 44, "pipe")
  step_lot("tower", 13, 15, 0, "tower")
  look("m0")
  return run_months(1, 3)
end

main(function()
  case("sim_d2_funding.half", function()
    if not watered_city() then return end
    fund_water(0.5, "funding50")
    look("cut")
    run_months(4, 10)
    leave_city()
  end)
  case("sim_d2_funding.zero_restore", function()
    if not watered_city() then return end
    fund_water(0, "funding0")
    look("cut")
    if not run_months(4, 6) then return end
    fund_water(1, "funding100")
    look("restored")
    run_months(7, 9)
    leave_city()
  end)
end)
