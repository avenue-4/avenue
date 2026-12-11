-- scenarios/diff/hunt_hard_year_end.lua: the budget and the date across the first New Year.
--
-- Why: the original's budget keeps, next to the month figures, the totals of the year so far
-- (year-to-date income and expenses) and the estimates for the whole year. At the turn of the year
-- it closes the year: the year-to-date totals move to the last-year figures and start again from
-- zero, and the estimates are worked out again. The simulator clock's yearly interval fires on the
-- same day. No other diff scenario looks at the budget's year rows in the days around the turn of
-- the year. If the yearly pass runs on another day, runs twice, misses a field, or the monthly
-- and yearly passes run in a different order on January 1st, it shows here and in every annual
-- figure the player sees in the budget window.
--
-- The town is the one of hunt_hard_reload (coal plant, road, residential, light industry,
-- commerce, a pipe and a water tower). Steps:
--   eleven months of growth with the rows each month, up to December 10th;
--   the game runs day by day from December 28th to January 4th, with the rows each day;
--   two more months, up to March 10th.
-- One case per file: only the first case of a file starts from a clean random state.
-- Run: tools/sc4diff.py scenarios/diff/hunt_hard_year_end.lua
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
original_gate({ "hunt_hard_year_end.rollover" })

-- The budget rows of one dump (totals, departments, line items) as values; the snapshot keeps
-- only five of the totals and none of the year ones.
local function budget_rows(tag)
  local ok, path = port("dump")
  if not ok or type(path) ~= "string" then
    value(tag .. ".budget", "no dump")
    return
  end
  local f = io.open(path, "r")
  if not f then
    value(tag .. ".budget", "dump unreadable")
    return
  end
  for line in f:lines() do
    local _, _, w, a, b = string.find(line, "^(%a+) (%S+) ?(%S*)")
    if w == "budget" or w == "dept" then
      value(tag .. "." .. w .. "." .. a, line)
    elseif w == "line" then
      value(tag .. ".line." .. a .. "." .. b, line)
    end
  end
  f:close()
end

local function date_value(tag)
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
end

local function look(tag)
  local s = snapshot(tag)
  budget_rows(tag)
  value(tag .. ".funds", play_funds())
  date_value(tag)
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

-- A date as one number that grows with the date.
local function stamp(y, m, d)
  return (y * 13 + m) * 32 + d
end

-- Runs at full speed until the date reaches (y, m, d) or `cap` frames passed, then pauses.
local function run_until(y, m, d, cap)
  call("SimSpeedFast")
  local want = stamp(y, m, d)
  local n = 0
  local reached = false
  while n < cap do
    frames(1)
    n = n + 1
    local cy, cm, cd = sim_date()
    if cy ~= nil and stamp(cy, cm, cd) >= want then
      reached = true
      break
    end
  end
  call("SimSpeedPause")
  frames(2)
  return reached
end

-- The days sampled around the turn of the year (year offset from the start year, month, day).
local DAYS = { { 0, 12, 28 }, { 0, 12, 29 }, { 0, 12, 30 }, { 0, 12, 31 },
  { 1, 1, 1 }, { 1, 1, 2 }, { 1, 1, 3 }, { 1, 1, 4 } }

main(function()
  case("hunt_hard_year_end.rollover", function()
    if not play_new_city("Timbuktu", "small") then return end
    PLAY.speed = argval("speed", "fast")
    step_lot("coal", 9, 12, 0, "plant")
    step_net("Road", 11, 16, 11, 50, "road")
    step_zone(1, 12, 16, 15, 44, "zone.R")
    step_zone(8, 7, 16, 10, 40, "zone.I")
    step_zone(4, 12, 45, 15, 50, "zone.C")
    step_net("Pipe", 13, 15, 13, 44, "pipe")
    step_lot("tower", 13, 15, 0, "tower")
    look("m0")
    local y0 = sim_date()
    if y0 == nil then
      fail_at(1, "no simulation date")
      return
    end
    if not run_months(1, 11) then return end
    local i = 1
    while DAYS[i] do
      local e = DAYS[i]
      local tag = "d" .. e[2] .. "." .. e[3]
      value(tag .. ".reached", tostring(run_until(y0 + e[1], e[2], e[3], 3000)))
      look(tag)
      i = i + 1
    end
    run_months(13, 14)
    leave_city()
  end)
end)
