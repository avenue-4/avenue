-- scenarios/diff/fix_B0423_simdate.lua: the SimDate cheat (community fix B0423, setting
-- b0423_simdate_cheat).
-- The simulator's cheat handler parses "SimDate <month> <day> [<year>]", sets the simulation date
-- to the typed day and then runs one time-passage step, which advances the date by a day: the
-- original always lands one day after the typed date. The community fix sets the day before the
-- typed one, so the step lands on the typed date. With fixes off the port must land where the
-- original does; with the fix on, on the typed date.
--   paused_full: the cheat with month, day and year while the game is paused (the clean first case).
--   paused_no_year: the cheat with month and day only (the year stays the current one).
--   running: the cheat while the simulation runs at slow speed.
-- Recorded: the cheat's status, the date before, right after and 2 frames after the cheat.
-- Checked: every case against the original's recording (original_gate; the recordings are the fixes-off behaviour), and
-- in every setting the cheat answers 0 or 2, the date reads, and it never goes back: right after the cheat it is on or
-- after the date before it (every typed date lies ahead of the new town's date), and 2 frames later on or after that.
-- Run: tools/sc4diff.py scenarios/diff/fix_B0423_simdate.lua
-- Arguments: the prelude's, region:<name> (Timbuktu).
local P = arg and arg.prelude
if not P then
  local s, n = string.gsub(arg and arg[0] or "", "[^/]*/[^/]*$", "lua/prelude.lua")
  P = s
  if n == 0 then P = "../lua/prelude.lua" end
end
dofile(P)
use("play")
original_gate({ "fix_B0423.paused_full", "fix_B0423.paused_no_year", "fix_B0423.running" })

--- The date as one number (days counted as 31 per month, 372 per year): only its order matters.
local function date_key()
  local y, m, d = sim_date()
  if y == nil then return nil end
  return y * 372 + m * 31 + d
end

local function date_text()
  local y, m, d = sim_date()
  if y == nil then return "none" end
  return y .. "-" .. m .. "-" .. d
end

-- Runs the cheat text once and records the dates around it.
local function cheat(tag, text)
  value(tag .. ".before", date_text())
  local k0 = date_key()
  local st = call("ExecuteCheat", text)
  value(tag .. ".status", tostring(st))
  value(tag .. ".after", date_text())
  local k1 = date_key()
  frames(2)
  value(tag .. ".after2", date_text())
  local k2 = date_key()
  expect(st == 0 or st == 2, "ExecuteCheat answered " .. tostring(st) .. ", not 0 (done) or 2 (refused)")
  if expect(k0 ~= nil and k1 ~= nil and k2 ~= nil, "the simulation date is not readable around the cheat") then
    expect(k1 >= k0, "the date went back right after the cheat: " .. date_text() .. " from " .. k0)
    expect(k2 >= k1, "the date went back after the cheat: " .. k2 .. " after " .. k1)
  end
end

main(function()
  local region = argval("region", "Timbuktu")

  case("fix_B0423.paused_full", function()
    if not play_new_city(region, "small") then return end
    cheat("cheat", "SimDate 6 15 2001")
  end)

  case("fix_B0423.paused_no_year", function()
    if not play_new_city(region, "small") then return end
    cheat("cheat", "SimDate 3 1")
  end)

  case("fix_B0423.running", function()
    if not play_new_city(region, "small") then return end
    call("SimSpeedSlow")
    frames(10)
    cheat("cheat", "SimDate 12 31 2002")
    call("SimSpeedPause")
  end)
end)
