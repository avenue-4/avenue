-- scenarios/diff/sim_d2_sources.lua: what each kind of water building gives the city.
--   tower: a water tower with a pipe under it. Capacity is the building's nominal output scaled by
--     a curve of the water department funding; water spreads from the producer through connected
--     pipe cells and then a limited number of rings around them, and only up to the supply, so the
--     buildings' consumption is what gets used.
--   pump: a pumping station on a tile away from open water. A pump looks for water within a fixed
--     radius: none gives no output, water that is not close gives only a percentage.
--   no_pipes: a tower with no pipe at all. It counts as capacity, but with no pipe network nothing
--     is carried to the buildings; pipes laid in month 4 connect it.
-- Run: tools/sc4diff.py scenarios/diff/sim_d2_sources.lua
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
original_gate({ "sim_d2_sources.tower", "sim_d2_sources.pump", "sim_d2_sources.no_pipes" })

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

main(function()
  case("sim_d2_sources.tower", function()
    if not base_city() then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    run_months(1, 8)
    leave_city()
  end)
  case("sim_d2_sources.pump", function()
    if not base_city() then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("pump", 13, 15, 0, "pump")
    look("m0")
    run_months(1, 6)
    leave_city()
  end)
  case("sim_d2_sources.no_pipes", function()
    if not base_city() then return end
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    if not run_months(1, 3) then return end
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    look("piped")
    run_months(4, 7)
    leave_city()
  end)
end)
