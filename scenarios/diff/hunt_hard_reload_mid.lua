-- scenarios/diff/hunt_hard_reload_mid.lua: a town saved and loaded again in the middle of a month,
-- when the simulator's periodic timers are half run.
--
-- Why: the original's simulator clock saves its date, its speed, its tick length and, for each of
-- its eleven periodic intervals (the daily, monthly and yearly passes and the others), the count
-- reached so far and whether it is armed. On load it reads them back, so the work due at the end of
-- the month (the budget's monthly pass, demand, the power and plumbing passes, growth) happens on
-- the same day it would have happened without the save. If the port restarts an interval on load
-- instead of restoring it, or reads the date with another width, the month-end work moves to
-- another day. Then the month figures (income, expense, funds, demand, watered counts) taken on the
-- 10th of the next months differ. The save made on the 10th (hunt_hard_reload) does not show this,
-- because there the intervals are near their start.
--
-- The town is the one of hunt_hard_reload. Steps:
--   two months of growth, then the game runs to the 20th of the month;
--   the rows `pre` and the date;
--   SaveCity, QuitCity, then LoadCity with popups on for the settle frames;
--   the rows `post` and the date;
--   the game runs to the 1st of the next month and a little past it, with the rows `turn`;
--   three more months, with the rows each month.
-- One case per file: only the first case of a file starts from a clean random state.
-- Run: tools/sc4diff.py scenarios/diff/hunt_hard_reload_mid.lua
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
original_gate({ "hunt_hard_reload_mid.day20" })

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

local function look(tag)
  local s = snapshot(tag)
  budget_rows(tag)
  value(tag .. ".funds", play_funds())
  local y, m, d = sim_date()
  value(tag .. ".date", tostring(y) .. "-" .. tostring(m) .. "-" .. tostring(d))
  return s
end

local function run_months(first, last, prefix)
  local k = first
  while k <= last do
    if not advance_month() then
      fail_at(1, "the date did not move in month " .. k)
      return false
    end
    look(prefix .. k)
    k = k + 1
  end
  return true
end

-- A date as one number that grows with the date.
local function stamp(y, m, d)
  return (y * 13 + m) * 32 + d
end

-- Runs at full speed until the date reaches (y, m, d) or `cap` frames passed, then pauses.
-- Returns whether the date was reached.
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

local function reenter(name)
  value("save.status", call("SaveCity"))
  frames(10)
  if not leave_city() then return false end
  local settle = SC4L.settle_frames
  SC4L.settle_frames = 0
  local got = enter_city(name, "any")
  SC4L.settle_frames = settle
  if not got then return false end
  call("SimSpeedPause")
  call("SetPopupModalDialogsEnabled", true)
  frames(settle)
  call("SetPopupModalDialogsEnabled", false)
  call("SimSpeedPause")
  frames(5)
  return true
end

main(function()
  case("hunt_hard_reload_mid.day20", function()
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
    if not run_months(1, 2, "m") then return end
    local y, m = sim_date()
    value("mid.reached", tostring(run_until(y, m, 20, 6000)))
    local _, name = call("GetCityName")
    name = name or "Playville"
    value("city.name", tostring(name))
    look("pre")
    if not reenter(name) then return end
    look("post")
    local ny, nm = y, m + 1
    if nm > 12 then ny, nm = y + 1, 1 end
    value("turn.reached", tostring(run_until(ny, nm, 2, 6000)))
    look("turn")
    run_months(3, 5, "m")
    leave_city()
  end)
end)
