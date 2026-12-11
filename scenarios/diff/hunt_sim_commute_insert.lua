-- scenarios/diff/hunt_sim_commute_insert.lua: lots created while the traffic simulator walks its lot list.
--   The traffic simulator visits the lots one by one during its cycle, and a lot created while that
--   walk is in progress is put into the list right after the walk's current position (the walk then
--   steps back one lot); otherwise it goes to the end. Since jobs are handed out first come first
--   served in list order, where a new lot lands decides which homes get the nearby jobs for every
--   later cycle. So the moment a lot appears, measured against the traffic cycle's progress, must be
--   the same as in the original. These cases grow the same town for two months and then zone a
--   second light-industry block (zoning creates the new empty lots at once):
--     day3: 3 days after the month-2 snapshot;
--     day17: 17 days after it, at a different point of the traffic cycle;
--     at_start: both blocks zoned before the first month (no lot appears mid-cycle by zoning).
--   Each month records the frames needed to reach day 10 of the next month (a clock-read probe), and
--   the step itself records the date it ran on.
--   Every case is meant to be compared alone (drill one case per process); the first is the clean one.
-- Run: tools/sc4diff.py scenarios/diff/hunt_sim_commute_insert.lua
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
  "hunt_sim_commute_insert.day3",
  "hunt_sim_commute_insert.day17",
  "hunt_sim_commute_insert.at_start",
})

-- Coal plant on 9..12 x 12..15, a road south from z 16 at x 11, low-density residential on the
-- east side, light industry on the west side (the north block now, the south block later), a pipe
-- beside the homes and a water tower at its north end.
local function town(both)
  step_lot("coal", 9, 12, 0, "plant")
  step_net("Road", 11, 16, 11, 50, "road")
  step_zone(1, 12, 16, 15, 44, "zone.R")
  step_zone(8, 7, 16, 10, 28, "zone.I")
  if both then step_zone(8, 7, 30, 10, 40, "zone.I2") end
  step_net("Pipe", 16, 16, 16, 30, "pipe")
  step_lot("tower", 17, 16, 0, "tower")
end

-- advance_month with a frame count: runs at the play speed until day 10 of the next month and
-- records the frames to the month change and to day 10.
local function month_counted(k)
  local y0, m0 = sim_date()
  if y0 == nil then return false end
  local start = y0 * 12 + m0
  call("SimSpeedFast")
  local n = 0
  local first = nil
  while n < 30000 do
    frames(2)
    n = n + 2
    local y, m, d = sim_date()
    if y ~= nil and y * 12 + m > start then
      if first == nil then first = n end
      if y * 12 + m > start + 1 or (d or 99) >= 10 then break end
    end
  end
  call("SimSpeedPause")
  value("m" .. k .. ".frames_to_month", first or -1)
  value("m" .. k .. ".frames", n)
  return first ~= nil
end

local function look(tag)
  snapshot(tag)
  value(tag .. ".funds", play_funds())
  value(tag .. ".bld.R", count("Building", 12, 16, 15, 44))
  value(tag .. ".bld.I", count("Building", 7, 16, 10, 40))
end

local function months_from(first, last)
  local k = first
  while k <= last do
    if not month_counted(k) then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look("m" .. k)
    k = k + 1
  end
  return true
end

-- Two months of growth, then `wait` days of play before the second industrial block is zoned
-- (nil: both blocks from the start), then six more months.
local function run(wait)
  if not play_new_city("Timbuktu", "small") then return end
  PLAY.speed = argval("speed", "fast")
  town(wait == nil)
  look("m0")
  if not months_from(1, 2) then return end
  if wait ~= nil then
    call("SimSpeedFast")
    local ok = days(wait)
    call("SimSpeedPause")
    value("mid.waited", tostring(ok))
    local y, m, d = sim_date()
    value("mid.date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
    step_zone(8, 7, 30, 10, 40, "zone.I2")
    look("mid")
  end
  if not months_from(3, 8) then return end
  leave_city()
end

main(function()
  case("hunt_sim_commute_insert.day3", function() run(3) end)
  case("hunt_sim_commute_insert.day17", function() run(17) end)
  case("hunt_sim_commute_insert.at_start", function() run(nil) end)
end)
